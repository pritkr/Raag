//! Pure Rust NSH Live Preview Host (`nsh_preview`).
//!
//! Runs the REAL Pure Rust NSH `resonance::App` (`nsh-engine =0.9.0`, `nsh-core`,
//! `nsh-base`, `theme.json`, `src/screens/*.rs`, `src/store.rs`) inside a real
//! `nsh_engine::Engine` instance, captures every `MountBatch` frame emitted by
//! NSH's Taffy layout & reactive signal engine, and serves the live Native View
//! Tree + bidirectional event dispatch over HTTP (`127.0.0.1:3001`).
//!
//! This ensures 100% of the UI, state, theming, layout, and user journeys shown
//! in the AI Studio preview are powered directly by Pure Rust + NSH — with zero
//! duplicated screens or mock state in TypeScript.

#[cfg(target_os = "android")]
fn main() {}

#[cfg(not(target_os = "android"))]
mod host {
    use std::collections::HashMap;
    use std::convert::Infallible;
    use std::net::SocketAddr;
    use std::path::Path;
    use std::pin::Pin;
    use std::sync::{Arc, Mutex};
    use std::task::{Context, Poll};
    use std::time::{Duration, Instant};

    use bytes::Bytes;
    use crossbeam_channel::{Receiver, Sender};
    use http_body_util::{BodyExt, Full};
    use hyper::body::{Body as HttpBody, Frame};
    use hyper::server::conn::http1;
    use hyper::service::service_fn;
    use hyper::{Method, Request, Response, StatusCode, header};
    use hyper_util::rt::TokioIo;
    use nsh_core::audio::{AudioBackend as NshAudioTrait, AudioCommand, AudioEvent, AudioSink};
    use nsh_core::platform::Os;
    use nsh_core::{
        ApproxTextEngine, Bounds, Color, EdgeInsets, EventKind, EventPayload, MountBatch,
        MountItem, NodeId, Point, PointerType, Points, PressEvent, ROOT_ID, Size, TextAlign,
        TouchEvent, TouchPhase, TouchPoint, ViewKind,
    };
    use nsh_engine::{
        ColorScheme, Engine, EngineConfig, EngineControl, Environment, MountSink, Root,
    };
    use serde::{Deserialize, Serialize};
    use tokio::net::TcpListener;
    use tokio::sync::{broadcast, mpsc};

    /// Real-time wall-clock `nsh_core::audio::AudioBackend` for the interactive web preview.
    ///
    /// Keeps headless unit tests 100% deterministic (lives only in `nsh_preview`), while letting
    /// users in the live preview leave songs playing and watch elapsed time tick forward, synced
    /// lyrics highlight in real time, Pause/Resume/Seek/Loop take effect, and `AudioEvent::Ended`
    /// naturally auto-advance to the next track in Up Next.
    struct PreviewTrackClock {
        id: u32,
        sink: AudioSink,
        duration_ms: u64,
        position_ms: u64,
        playing: bool,
        looped: bool,
        rate: f32,
        last_tick: Instant,
    }

    struct PreviewAudioClockBackend {
        state: Arc<Mutex<Option<PreviewTrackClock>>>,
        initial_track_opened: std::sync::atomic::AtomicBool,
    }

    impl PreviewAudioClockBackend {
        fn start() -> std::io::Result<Arc<Self>> {
            let state: Arc<Mutex<Option<PreviewTrackClock>>> = Arc::new(Mutex::new(None));
            let state_bg = Arc::clone(&state);
            std::thread::Builder::new()
                .name("nsh-preview-audio-clock".into())
                .spawn(move || {
                    loop {
                        std::thread::sleep(Duration::from_millis(200));
                        let now = Instant::now();
                        let mut guard = state_bg.lock().unwrap_or_else(|e| e.into_inner());
                        let Some(clock) = guard.as_mut() else {
                            continue;
                        };
                        if !clock.playing {
                            clock.last_tick = now;
                            continue;
                        }
                        let dt_ms =
                            now.saturating_duration_since(clock.last_tick).as_millis() as f64;
                        clock.last_tick = now;
                        if dt_ms <= 0.0 {
                            continue;
                        }
                        let rate = (clock.rate as f64).clamp(0.25, 3.0);
                        let advance = (dt_ms * rate).round() as u64;
                        clock.position_ms = clock.position_ms.saturating_add(advance);
                        if clock.duration_ms > 0 && clock.position_ms >= clock.duration_ms {
                            if clock.looped {
                                clock.position_ms = 0;
                                let _ = clock.sink.send(AudioEvent::Progress {
                                    position: Duration::from_millis(0),
                                    duration: Some(Duration::from_millis(clock.duration_ms)),
                                });
                            } else {
                                clock.position_ms = clock.duration_ms;
                                clock.playing = false;
                                let _ = clock.sink.send(AudioEvent::Progress {
                                    position: Duration::from_millis(clock.duration_ms),
                                    duration: Some(Duration::from_millis(clock.duration_ms)),
                                });
                                let _ = clock.sink.send(AudioEvent::Ended);
                            }
                        } else {
                            let _ = clock.sink.send(AudioEvent::Progress {
                                position: Duration::from_millis(clock.position_ms),
                                duration: (clock.duration_ms > 0)
                                    .then(|| Duration::from_millis(clock.duration_ms)),
                            });
                        }
                    }
                })?;
            Ok(Arc::new(Self {
                state,
                initial_track_opened: std::sync::atomic::AtomicBool::new(false),
            }))
        }

        fn lookup_duration_ms(src: &str) -> u64 {
            let track_id = src
                .split("/stream/")
                .nth(1)
                .map(|rest| rest.split(['?', '#']).next().unwrap_or(rest))
                .unwrap_or_default();
            resonance_core::fixture::fixture_tracks()
                .into_iter()
                .find(|t| t.id == track_id)
                .map(|t| t.duration_ms)
                .filter(|&d| d > 0)
                .unwrap_or(240_000)
        }
    }

    impl NshAudioTrait for PreviewAudioClockBackend {
        fn available(&self) -> bool {
            true
        }

        fn command(&self, command: AudioCommand, events: &AudioSink) {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            match command {
                AudioCommand::Open { id, src, settings } => {
                    let duration_ms = Self::lookup_duration_ms(&src);
                    let is_first = !self
                        .initial_track_opened
                        .swap(true, std::sync::atomic::Ordering::SeqCst);
                    let start_pos_ms = if is_first && src.contains("fix-long-70") {
                        26_000.min(duration_ms)
                    } else {
                        0
                    };
                    let _ = events.send(AudioEvent::Load {
                        duration: Some(Duration::from_millis(duration_ms)),
                    });
                    *guard = Some(PreviewTrackClock {
                        id,
                        sink: events.clone(),
                        duration_ms,
                        position_ms: start_pos_ms,
                        playing: false,
                        looped: settings.looped,
                        rate: settings.rate,
                        last_tick: Instant::now(),
                    });
                }
                AudioCommand::Resume { id } => {
                    if let Some(clock) = guard.as_mut()
                        && clock.id == id
                    {
                        clock.playing = true;
                        clock.last_tick = Instant::now();
                        let _ = events.send(AudioEvent::Playing);
                    }
                }
                AudioCommand::Pause { id } => {
                    if let Some(clock) = guard.as_mut()
                        && clock.id == id
                    {
                        clock.playing = false;
                        clock.last_tick = Instant::now();
                        let _ = events.send(AudioEvent::Paused);
                    }
                }
                AudioCommand::Seek { id, position } => {
                    if let Some(clock) = guard.as_mut()
                        && clock.id == id
                    {
                        let target = (position.as_millis() as u64).min(clock.duration_ms);
                        clock.position_ms = target;
                        clock.last_tick = Instant::now();
                        let _ = events.send(AudioEvent::Progress {
                            position: Duration::from_millis(target),
                            duration: Some(Duration::from_millis(clock.duration_ms)),
                        });
                    }
                }
                AudioCommand::Set { id, settings } => {
                    if let Some(clock) = guard.as_mut()
                        && clock.id == id
                    {
                        clock.looped = settings.looped;
                        clock.rate = settings.rate;
                    }
                }
                AudioCommand::Close { id } if guard.as_ref().is_some_and(|c| c.id == id) => {
                    *guard = None;
                }
                _ => {}
            }
        }
    }

    const THEME_JSON: &str = include_str!("../../theme.json");

    struct ChannelSink {
        tx: Sender<MountBatch>,
    }

    impl MountSink for ChannelSink {
        fn submit(&self, batch: MountBatch) {
            if let Err(err) = self.tx.send(batch) {
                eprintln!("[nsh_preview] mount channel closed: {err}");
            }
        }

        fn report_error(&self, message: &str) {
            eprintln!("[nsh_preview] NSH engine error: {message}");
        }
    }

    fn color_to_css(c: Color) -> Option<String> {
        let raw = c.0;
        let a = raw & 0xff;
        if a == 0 {
            return None;
        }
        let r = (raw >> 24) & 0xff;
        let g = (raw >> 16) & 0xff;
        let b = (raw >> 8) & 0xff;
        if a == 255 {
            Some(format!("#{r:02x}{g:02x}{b:02x}"))
        } else {
            Some(format!("rgba({r},{g},{b},{:.3})", a as f32 / 255.0))
        }
    }

    fn encode_base64(input: &[u8]) -> String {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
        for chunk in input.chunks(3) {
            let b0 = chunk[0] as u32;
            let b1 = *chunk.get(1).unwrap_or(&0) as u32;
            let b2 = *chunk.get(2).unwrap_or(&0) as u32;
            let triple = (b0 << 16) | (b1 << 8) | b2;
            out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
            out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
            if chunk.len() > 1 {
                out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
            } else {
                out.push('=');
            }
            if chunk.len() > 2 {
                out.push(TABLE[(triple & 0x3f) as usize] as char);
            } else {
                out.push('=');
            }
        }
        out
    }

    fn image_source_to_browser_uri(source: &nsh_core::ImageSource) -> Option<String> {
        if let Some(data) = source.data.as_ref() {
            let mime = source
                .uri
                .strip_prefix("data:")
                .and_then(|rest| rest.split([';', ',']).next())
                .filter(|m| !m.is_empty())
                .unwrap_or("image/svg+xml");
            return Some(format!(
                "data:{mime};base64,{}",
                encode_base64(data.bytes())
            ));
        }
        if !source.uri.is_empty() && !source.uri.contains(";nsh-key=") {
            Some(source.uri.to_string())
        } else {
            None
        }
    }

    #[derive(Clone, Debug, Default, Serialize)]
    #[serde(rename_all = "camelCase")]
    struct SerializedBorderSide {
        width: f32,
        color: Option<String>,
    }

    #[derive(Clone, Debug, Default, Serialize)]
    #[serde(rename_all = "camelCase")]
    struct SerializedSpan {
        text: String,
        color: Option<String>,
        font_size: f32,
        font_weight: u16,
        italic: bool,
        tabular_nums: bool,
        line_height: f32,
    }

    #[derive(Clone, Debug, Default, Serialize)]
    #[serde(rename_all = "camelCase")]
    struct SerializedNode {
        id: u32,
        kind: String,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        bg: Option<String>,
        radii: [f32; 4],
        borders: [SerializedBorderSide; 4],
        opacity: f32,
        backdrop_blur_px: f32,
        overflow_hidden: bool,
        text: Option<String>,
        spans: Vec<SerializedSpan>,
        text_align: String,
        max_lines: u32,
        content_x: f32,
        content_y: f32,
        content_w: f32,
        content_h: f32,
        image_uri: Option<String>,
        pressable: bool,
        scrollable: bool,
        scroll_horizontal: bool,
        scroll_content_w: f32,
        scroll_content_h: f32,
        scroll_x: f32,
        scroll_y: f32,
        is_input: bool,
        input_value: String,
        input_placeholder: String,
        input_color: Option<String>,
        input_placeholder_color: Option<String>,
        input_font_size: f32,
        test_id: Option<String>,
        a11y_label: Option<String>,
        pointer_none: bool,
        children: Vec<SerializedNode>,
    }

    #[derive(Clone, Debug)]
    struct NodeState {
        id: NodeId,
        kind: ViewKind,
        parent: Option<NodeId>,
        children: Vec<NodeId>,
        bounds: Bounds<Points>,
        bg: Option<String>,
        radii: [f32; 4],
        borders: [SerializedBorderSide; 4],
        opacity: f32,
        backdrop_blur_px: f32,
        overflow_hidden: bool,
        text: Option<String>,
        spans: Vec<SerializedSpan>,
        text_align: String,
        max_lines: u32,
        content_bounds: Bounds<Points>,
        image_uri: Option<String>,
        pressable: bool,
        wants_touch: bool,
        scrollable: bool,
        scroll_horizontal: bool,
        scroll_content: Size<Points>,
        scroll_offset: Point<Points>,
        scroll_applied: u32,
        is_input: bool,
        input_value: String,
        input_count: u32,
        input_placeholder: String,
        input_color: Option<String>,
        input_placeholder_color: Option<String>,
        input_font_size: f32,
        test_id: Option<String>,
        a11y_label: Option<String>,
        pointer_none: bool,
    }

    impl NodeState {
        fn new(id: NodeId, kind: ViewKind) -> Self {
            Self {
                id,
                kind,
                parent: None,
                children: Vec::new(),
                bounds: Bounds::default(),
                bg: None,
                radii: [0.0; 4],
                borders: std::array::from_fn(|_| SerializedBorderSide::default()),
                opacity: 1.0,
                backdrop_blur_px: 0.0,
                overflow_hidden: false,
                text: None,
                spans: Vec::new(),
                text_align: "left".into(),
                max_lines: 0,
                content_bounds: Bounds::default(),
                image_uri: None,
                pressable: false,
                wants_touch: false,
                scrollable: matches!(kind, ViewKind::Scroll),
                scroll_horizontal: false,
                scroll_content: Size::default(),
                scroll_offset: Point::default(),
                scroll_applied: 0,
                is_input: matches!(kind, ViewKind::Input),
                input_value: String::new(),
                input_count: 0,
                input_placeholder: String::new(),
                input_color: None,
                input_placeholder_color: None,
                input_font_size: 14.0,
                test_id: None,
                a11y_label: None,
                pointer_none: false,
            }
        }
    }

    fn utf16_slice(s: &str, start: u32, end: u32) -> String {
        let mut idx = 0u32;
        let mut out = String::new();
        for ch in s.chars() {
            let len = ch.len_utf16() as u32;
            if idx >= start && idx + len <= end {
                out.push(ch);
            }
            idx += len;
        }
        out
    }

    struct NshScene {
        nodes: HashMap<NodeId, NodeState>,
        sub_roots: Vec<NodeId>,
        pending_sub_roots: Vec<NodeId>,
        version: u64,
        device: String,
        scheme: String,
        width: f32,
        height: f32,
        safe_area: EdgeInsets,
    }

    impl NshScene {
        fn new(width: f32, height: f32, safe_area: EdgeInsets) -> Self {
            let mut nodes = HashMap::new();
            let mut root = NodeState::new(ROOT_ID, ViewKind::View);
            root.bounds = Bounds::new(
                Point::new(Points(0.0), Points(0.0)),
                Size::new(Points(width), Points(height)),
            );
            nodes.insert(ROOT_ID, root);
            Self {
                nodes,
                sub_roots: Vec::new(),
                pending_sub_roots: Vec::new(),
                version: 0,
                device: "desktop".into(),
                scheme: "dark".into(),
                width,
                height,
                safe_area,
            }
        }

        fn register_sub_root(&mut self, id: NodeId) {
            if id != ROOT_ID && !self.sub_roots.contains(&id) {
                self.sub_roots.push(id);
                self.pending_sub_roots.push(id);
            }
        }

        fn apply(&mut self, batch: MountBatch) {
            if batch.items.is_empty() {
                return;
            }
            self.version += 1;
            for item in batch.items {
                match item {
                    MountItem::Create { id, kind } => {
                        if matches!(kind, ViewKind::Modal | ViewKind::Screen) {
                            self.register_sub_root(id);
                        }
                        self.nodes.insert(id, NodeState::new(id, kind));
                    }
                    MountItem::Insert {
                        parent,
                        child,
                        before,
                    } => {
                        if let Some(prev_parent) = self.nodes.get(&child).and_then(|n| n.parent)
                            && let Some(p) = self.nodes.get_mut(&prev_parent)
                        {
                            p.children.retain(|&c| c != child);
                        }
                        if let Some(c) = self.nodes.get_mut(&child) {
                            c.parent = Some(parent);
                        }
                        if let Some(p) = self.nodes.get_mut(&parent) {
                            p.children.retain(|&c| c != child);
                            if let Some(b) = before {
                                if let Some(pos) = p.children.iter().position(|&c| c == b) {
                                    p.children.insert(pos, child);
                                } else {
                                    p.children.push(child);
                                }
                            } else {
                                p.children.push(child);
                            }
                        }
                    }
                    MountItem::Remove { id } => {
                        if let Some(parent) = self.nodes.get_mut(&id).and_then(|n| n.parent.take())
                            && let Some(p) = self.nodes.get_mut(&parent)
                        {
                            p.children.retain(|&c| c != id);
                        }
                    }
                    MountItem::Delete { id } => {
                        if let Some(parent) = self.nodes.get(&id).and_then(|n| n.parent)
                            && let Some(p) = self.nodes.get_mut(&parent)
                        {
                            p.children.retain(|&c| c != id);
                        }
                        self.nodes.remove(&id);
                        self.sub_roots.retain(|&rid| rid != id);
                        self.pending_sub_roots.retain(|&rid| rid != id);
                    }
                    MountItem::Frame { id, frame } => {
                        if let Some(n) = self.nodes.get_mut(&id) {
                            n.bounds = frame;
                        }
                    }
                    MountItem::ViewStyle { id, style } => {
                        if let Some(n) = self.nodes.get_mut(&id) {
                            n.bg = color_to_css(style.background_color);
                            let base_r = style.border_radius.0;
                            n.radii = [
                                style.corner_radius.top_left.map_or(base_r, |p| p.0),
                                style.corner_radius.top_right.map_or(base_r, |p| p.0),
                                style.corner_radius.bottom_right.map_or(base_r, |p| p.0),
                                style.corner_radius.bottom_left.map_or(base_r, |p| p.0),
                            ];
                            let w = style.borders.widths.to_array();
                            for (i, border_w) in w.iter().enumerate() {
                                n.borders[i] = SerializedBorderSide {
                                    width: border_w.0,
                                    color: color_to_css(style.borders.colors[i]),
                                };
                            }
                            n.opacity = style.opacity;
                            n.backdrop_blur_px = style
                                .effects
                                .as_ref()
                                .map(|e| nsh_core::blur_radius(&e.backdrop_filters).0)
                                .unwrap_or(0.0);
                            n.overflow_hidden = style.overflow_hidden;
                        }
                    }
                    MountItem::Text {
                        id, text, content, ..
                    } => {
                        if let Some(n) = self.nodes.get_mut(&id) {
                            n.text = Some(text.text.clone());
                            n.max_lines = text.max_lines;
                            n.text_align = match text.align {
                                TextAlign::Center => "center",
                                TextAlign::Right => "right",
                                TextAlign::Justify => "justify",
                                _ => "left",
                            }
                            .into();
                            n.content_bounds = content;
                            n.spans = text
                                .spans
                                .iter()
                                .map(|s| SerializedSpan {
                                    text: utf16_slice(&text.text, s.start, s.end),
                                    color: color_to_css(s.style.color),
                                    font_size: s.style.font_size.0,
                                    font_weight: s.style.font_weight,
                                    italic: s.style.italic,
                                    tabular_nums: s
                                        .style
                                        .font_variant
                                        .has(nsh_core::FontVariant::TABULAR_NUMS),
                                    line_height: s.style.line_height.0,
                                })
                                .collect();
                        }
                    }
                    MountItem::Image { id, source, .. } => {
                        if let Some(n) = self.nodes.get_mut(&id) {
                            n.image_uri = source.as_ref().and_then(image_source_to_browser_uri);
                        }
                    }
                    MountItem::Events { id, events } => {
                        if let Some(n) = self.nodes.get_mut(&id) {
                            n.wants_touch = events.contains(EventKind::Touch);
                            n.pressable = events.contains(EventKind::Press)
                                || events.contains(EventKind::PressDown)
                                || n.wants_touch;
                        }
                    }
                    MountItem::ScrollConfig { id, horizontal, .. } => {
                        if let Some(n) = self.nodes.get_mut(&id) {
                            n.scrollable = true;
                            n.scroll_horizontal = horizontal;
                        }
                    }
                    MountItem::ScrollContent { id, size } => {
                        if let Some(n) = self.nodes.get_mut(&id) {
                            n.scroll_content = size;
                        }
                    }
                    MountItem::ViewProps { id, props } => {
                        if let Some(n) = self.nodes.get_mut(&id) {
                            n.test_id = props.test_id.as_ref().map(|s| s.to_string());
                            n.a11y_label =
                                props.accessibility.label.as_ref().map(|s| s.to_string());
                            n.pointer_none =
                                matches!(props.pointer_events, nsh_core::PointerEvents::None);
                        }
                    }
                    MountItem::AccessibilityLabel { id, label } => {
                        if let Some(n) = self.nodes.get_mut(&id) {
                            n.a11y_label = label.as_ref().map(|s| s.to_string());
                        }
                    }
                    MountItem::Input { id, config } => {
                        if let Some(n) = self.nodes.get_mut(&id) {
                            n.is_input = true;
                            n.input_placeholder = config.placeholder.clone();
                            n.input_color = color_to_css(config.style.color);
                            n.input_placeholder_color =
                                config.placeholder_color.and_then(color_to_css);
                            n.input_font_size = config.style.font_size.0;
                        }
                    }
                    MountItem::InputValue { id, text, count } => {
                        if let Some(n) = self.nodes.get_mut(&id)
                            && count >= n.input_count
                        {
                            n.input_value = text;
                            n.input_count = count;
                        }
                    }
                    MountItem::InputContent { id, content } => {
                        if let Some(n) = self.nodes.get_mut(&id) {
                            n.content_bounds = content;
                        }
                    }
                    MountItem::ModalConfig { id, .. } => {
                        self.register_sub_root(id);
                    }
                    _ => {}
                }
            }
        }

        fn serialize_node(&self, id: NodeId) -> Option<SerializedNode> {
            let n = self.nodes.get(&id)?;
            let kind = match n.kind {
                ViewKind::View => "view",
                ViewKind::Text => "text",
                ViewKind::Scroll => "scroll",
                ViewKind::Input => "input",
                ViewKind::Image => "image",
                _ => "view",
            }
            .to_string();
            let children = n
                .children
                .iter()
                .filter_map(|&cid| self.serialize_node(cid))
                .collect();

            Some(SerializedNode {
                id: n.id,
                kind,
                x: n.bounds.origin.x.0,
                y: n.bounds.origin.y.0,
                w: n.bounds.size.width.0,
                h: n.bounds.size.height.0,
                bg: n.bg.clone(),
                radii: n.radii,
                borders: n.borders.clone(),
                opacity: n.opacity,
                backdrop_blur_px: n.backdrop_blur_px,
                overflow_hidden: n.overflow_hidden,
                text: n.text.clone(),
                spans: n.spans.clone(),
                text_align: n.text_align.clone(),
                max_lines: n.max_lines,
                content_x: n.content_bounds.origin.x.0,
                content_y: n.content_bounds.origin.y.0,
                content_w: n.content_bounds.size.width.0,
                content_h: n.content_bounds.size.height.0,
                image_uri: n.image_uri.clone(),
                pressable: n.pressable,
                scrollable: n.scrollable,
                scroll_horizontal: n.scroll_horizontal,
                scroll_content_w: n.scroll_content.width.0,
                scroll_content_h: n.scroll_content.height.0,
                scroll_x: n.scroll_offset.x.0,
                scroll_y: n.scroll_offset.y.0,
                is_input: n.is_input,
                input_value: n.input_value.clone(),
                input_placeholder: n.input_placeholder.clone(),
                input_color: n.input_color.clone(),
                input_placeholder_color: n.input_placeholder_color.clone(),
                input_font_size: n.input_font_size,
                test_id: n.test_id.clone(),
                a11y_label: n.a11y_label.clone(),
                pointer_none: n.pointer_none,
                children,
            })
        }

        fn page_origin(&self, id: NodeId) -> (f32, f32) {
            let mut x = 0.0_f32;
            let mut y = 0.0_f32;
            let mut cur = Some(id);
            let mut depth = 0usize;
            while let Some(nid) = cur {
                if depth > 128 {
                    break;
                }
                depth += 1;
                let Some(n) = self.nodes.get(&nid) else {
                    break;
                };
                x += n.bounds.origin.x.0;
                y += n.bounds.origin.y.0;
                if let Some(pid) = n.parent {
                    if let Some(p) = self.nodes.get(&pid)
                        && p.scrollable
                    {
                        x -= p.scroll_offset.x.0;
                        y -= p.scroll_offset.y.0;
                    }
                    cur = Some(pid);
                } else {
                    break;
                }
            }
            (x, y)
        }

        fn touch_path(&self, id: NodeId) -> Vec<NodeId> {
            let mut path = Vec::new();
            let mut cur = Some(id);
            let mut depth = 0usize;
            while let Some(nid) = cur {
                if depth > 128 {
                    break;
                }
                depth += 1;
                let Some(n) = self.nodes.get(&nid) else {
                    break;
                };
                if n.wants_touch {
                    path.push(nid);
                }
                cur = n.parent;
            }
            path
        }
    }

    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct AmbientPayload {
        base: String,
        accent: String,
        complementary: String,
        dynamic_enabled: bool,
        reduced_motion: bool,
        is_playing: bool,
        immersive_stage: bool,
    }

    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct PlaybackTelemetryPayload {
        position_ms: u64,
        duration_ms: u64,
        rate: f32,
        is_playing: bool,
        server_time_ms: u64,
        has_toast: bool,
        toast_key: Option<String>,
    }

    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct VideoChapterDto {
        start_secs: u64,
        title: String,
    }

    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct StoryboardSpecDto {
        template_url: String,
        frame_width: u32,
        frame_height: u32,
        cols: u32,
        rows: u32,
        interval_ms: u64,
        frame_count: u32,
    }

    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct VideoSponsorSegmentDto {
        category: String,
        start_secs: f64,
        end_secs: f64,
    }

    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct VideoPlayerTelemetryPayload {
        app_mode: &'static str,
        video_tab: &'static str,
        video_id: Option<String>,
        is_playing: bool,
        position_ms: u64,
        duration_ms: u64,
        buffered_ms: u64,
        base_rate: f32,
        effective_rate: f32,
        is_holding_2x: bool,
        volume: f32,
        muted: bool,
        is_fullscreen: bool,
        is_pip: bool,
        audio_only: bool,
        active_quality: String,
        active_caption_lang: Option<String>,
        loading_started_at_ms: Option<u64>,
        chapters: Vec<VideoChapterDto>,
        storyboard: Option<StoryboardSpecDto>,
        sponsor_segments: Vec<VideoSponsorSegmentDto>,
        video_theme_preset: &'static str,
        title: Option<String>,
        channel_name: Option<String>,
        thumbnail_url: Option<String>,
    }

    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct TreeResponse {
        version: u64,
        engine: &'static str,
        device: String,
        scheme: String,
        width: f32,
        height: f32,
        apk_available: bool,
        apk_size_bytes: u64,
        ambient: AmbientPayload,
        playback: PlaybackTelemetryPayload,
        #[serde(skip_serializing_if = "Option::is_none")]
        video_player: Option<VideoPlayerTelemetryPayload>,
        root: Option<SerializedNode>,
    }

    fn rgb_css(c: [u8; 3]) -> String {
        format!("rgb({},{},{})", c[0], c[1], c[2])
    }

    fn unix_time_ms() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }

    struct HostState {
        _engine: Engine,
        control: EngineControl,
        rx: Receiver<MountBatch>,
        scene: NshScene,
    }

    impl HostState {
        fn drain_ready(&mut self) {
            while let Ok(batch) = self.rx.try_recv() {
                self.scene.apply(batch);
            }
        }

        fn flush_once(&mut self) {
            let (done_tx, done_rx) = crossbeam_channel::bounded::<()>(1);
            self.control.flush(move |_| {
                if let Err(err) = done_tx.send(()) {
                    eprintln!("[nsh_preview] flush ack receiver closed: {err}");
                }
            });
            if let Err(err) = done_rx.recv_timeout(Duration::from_secs(2)) {
                eprintln!("[nsh_preview] flush barrier timed out: {err}");
            }
            self.drain_ready();
        }

        /// Deterministic NSH engine barrier: processes all queued control messages
        /// (`dispatch_event`, `resize`, `set_root_size`, `set_environment`), applies
        /// every committed `MountBatch`, sizes any newly mounted sub-roots, and
        /// flushes once more if new sub-roots required layout.
        fn sync_flush(&mut self) {
            self.flush_once();
            if !self.scene.pending_sub_roots.is_empty() {
                let size = Size::new(Points(self.scene.width), Points(self.scene.height));
                let safe_area = self.scene.safe_area;
                let pending = std::mem::take(&mut self.scene.pending_sub_roots);
                for rid in pending {
                    self.control.set_root_size(rid, size, safe_area);
                }
                self.flush_once();
            }
        }

        fn snapshot(&mut self) -> TreeResponse {
            self.drain_ready();
            if !self.scene.pending_sub_roots.is_empty() {
                self.sync_flush();
            }
            let apk_meta = std::fs::metadata(Path::new("public/raag-arm64-debug.apk"))
                .or_else(|_| std::fs::metadata(Path::new("public/resonance-arm64-debug.apk")))
                .ok();
            let amb = resonance::ui::controls::latest_ambient_snapshot();
            let effective_scheme = amb
                .theme_override
                .unwrap_or(self.scene.scheme.as_str())
                .to_owned();
            let is_light = effective_scheme == "light";
            let (base_rgb, accent_rgb, comp_rgb) = if is_light {
                (amb.light_base, amb.light_accent, amb.light_comp)
            } else {
                (amb.dark_base, amb.dark_accent, amb.dark_comp)
            };
            let tel = resonance::ui::controls::latest_preview_telemetry();
            let host_reduced = resonance::store::host_reduced_motion();
            let app_mode_str = match resonance::store::app_mode() {
                resonance_contract::AppMode::Video => "video",
                resonance_contract::AppMode::Music => "music",
            };
            let video_tab_str = match resonance::store::active_video_tab() {
                resonance::store::VideoTab::VideoHome => "home",
                resonance::store::VideoTab::Subscriptions => "subscriptions",
                resonance::store::VideoTab::Shorts => "shorts",
                resonance::store::VideoTab::Trending => "trending",
                resonance::store::VideoTab::Watch => "watch",
                resonance::store::VideoTab::Channel => "channel",
                resonance::store::VideoTab::VideoSearch => "search",
                resonance::store::VideoTab::VideoLibrary => "library",
            };
            let vp = resonance::store::video_player_snapshot();
            let vdetail = resonance::store::active_video_detail();
            let video_chapters = vdetail
                .as_ref()
                .map(|d| {
                    d.chapters
                        .iter()
                        .map(|c| VideoChapterDto {
                            start_secs: c.start_secs,
                            title: c.title.clone(),
                        })
                        .collect()
                })
                .unwrap_or_default();
            let video_storyboard = vdetail
                .as_ref()
                .and_then(|d| d.best_storyboard())
                .map(|sb| StoryboardSpecDto {
                    template_url: sb.template_url.clone(),
                    frame_width: sb.frame_width,
                    frame_height: sb.frame_height,
                    cols: sb.cols,
                    rows: sb.rows,
                    interval_ms: sb.interval_ms,
                    frame_count: sb.frame_count,
                });
            let video_sponsors = vdetail
                .as_ref()
                .map(|d| {
                    d.sponsor_segments
                        .iter()
                        .map(|s| VideoSponsorSegmentDto {
                            category: s.category.api_name().to_owned(),
                            start_secs: s.start_secs,
                            end_secs: s.end_secs,
                        })
                        .collect()
                })
                .unwrap_or_default();
            let video_title = vdetail.as_ref().map(|d| d.summary.title.clone());
            let video_channel = vdetail.as_ref().map(|d| d.summary.channel_name.clone());
            let video_thumb = vdetail.as_ref().and_then(|d| {
                resonance::store::resolve_artwork_url(d.summary.thumbnail_url.clone())
            });
            let video_player = Some(VideoPlayerTelemetryPayload {
                app_mode: app_mode_str,
                video_tab: video_tab_str,
                video_id: vp.video_id.clone(),
                is_playing: vp.is_playing,
                position_ms: vp.position_ms,
                duration_ms: vp.duration_ms,
                buffered_ms: vp.buffered_ms,
                base_rate: vp.base_rate,
                effective_rate: vp.effective_rate(),
                is_holding_2x: vp.is_holding_2x,
                volume: vp.volume,
                muted: vp.muted,
                is_fullscreen: vp.is_fullscreen,
                is_pip: vp.is_pip,
                audio_only: vp.audio_only,
                active_quality: vp.active_quality,
                active_caption_lang: vp.active_caption_lang,
                loading_started_at_ms: vp.loading_started_at_ms,
                chapters: video_chapters,
                storyboard: video_storyboard,
                sponsor_segments: video_sponsors,
                video_theme_preset: resonance::store::video_theme_preset().key(),
                title: video_title,
                channel_name: video_channel,
                thumbnail_url: video_thumb,
            });
            TreeResponse {
                version: self.scene.version,
                engine: "Pure Rust NSH 0.9.0 (nsh-engine + nsh-core + nsh-base)",
                device: self.scene.device.clone(),
                scheme: effective_scheme,
                width: self.scene.width,
                height: self.scene.height,
                apk_available: apk_meta.is_some(),
                apk_size_bytes: apk_meta.map(|m| m.len()).unwrap_or(0),
                ambient: AmbientPayload {
                    base: rgb_css(base_rgb),
                    accent: rgb_css(accent_rgb),
                    complementary: rgb_css(comp_rgb),
                    dynamic_enabled: amb.dynamic_enabled,
                    reduced_motion: amb.reduced_motion || host_reduced,
                    is_playing: amb.is_playing,
                    immersive_stage: amb.immersive_stage,
                },
                playback: PlaybackTelemetryPayload {
                    position_ms: tel.position_ms,
                    duration_ms: tel.duration_ms,
                    rate: tel.rate,
                    is_playing: tel.is_playing,
                    server_time_ms: unix_time_ms(),
                    has_toast: tel.toast_key.is_some(),
                    toast_key: tel.toast_key,
                },
                video_player,
                root: self.scene.serialize_node(ROOT_ID),
            }
        }
    }

    #[derive(Deserialize)]
    struct PressReq {
        id: u32,
        #[serde(default)]
        x: Option<f32>,
        #[serde(default)]
        y: Option<f32>,
    }

    #[derive(Deserialize)]
    struct InputReq {
        id: u32,
        text: String,
    }

    #[derive(Deserialize)]
    struct ScrollReq {
        id: u32,
        x: f32,
        y: f32,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct ConfigReq {
        device: Option<String>,
        scheme: Option<String>,
        width: Option<f32>,
        height: Option<f32>,
        reduced_motion: Option<bool>,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct VideoEventReq {
        action: String,
        #[serde(default)]
        now_ms: Option<u64>,
        #[serde(default)]
        toggle_short_tap: Option<bool>,
        #[serde(default)]
        increase: Option<bool>,
        #[serde(default)]
        forward: Option<bool>,
        #[serde(default)]
        position_ms: Option<u64>,
        #[serde(default)]
        hover_ms: Option<u64>,
        #[serde(default)]
        side: Option<String>,
        #[serde(default)]
        buffering: Option<bool>,
        #[serde(default)]
        video_id: Option<String>,
        #[serde(default)]
        saved_secs: Option<u64>,
        #[serde(default)]
        delta: Option<i32>,
    }

    fn is_safe_video_id(s: &str) -> bool {
        !s.is_empty()
            && s.len() <= 64
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    }

    fn is_safe_lang_code(s: &str) -> bool {
        (2..=12).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphabetic() || b == b'-')
    }

    fn text_response(
        status: StatusCode,
        content_type: &'static str,
        body: String,
    ) -> Response<PreviewBody> {
        Response::builder()
            .status(status)
            .header(header::CONTENT_TYPE, content_type)
            .header(header::CACHE_CONTROL, "public, max-age=300")
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
            .body(PreviewBody::Full(Full::new(Bytes::from(body))))
            .unwrap_or_else(|_| {
                Response::new(PreviewBody::Full(Full::new(Bytes::from_static(b""))))
            })
    }

    fn render_storyboard_svg(video_id: &str, sheet: u32) -> String {
        let mut hash: u32 = 2166136261;
        for b in video_id.bytes() {
            hash ^= u32::from(b);
            hash = hash.wrapping_mul(16777619);
        }
        let cols = 5u32;
        let rows = 5u32;
        let fw = 160u32;
        let fh = 90u32;
        let mut svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"0 0 {} {}\">",
            cols * fw,
            rows * fh,
            cols * fw,
            rows * fh
        );
        for row in 0..rows {
            for col in 0..cols {
                let frame_idx = sheet.saturating_mul(cols * rows) + row * cols + col;
                let hue = (hash.wrapping_add(frame_idx.wrapping_mul(17))) % 360;
                let x = col * fw;
                let y = row * fh;
                let secs = frame_idx.saturating_mul(10);
                let mm = secs / 60;
                let ss = secs % 60;
                svg.push_str(&format!(
                    "<g transform=\"translate({x},{y})\">\
                     <rect width=\"{fw}\" height=\"{fh}\" fill=\"hsl({hue},36%,14%)\"/>\
                     <rect x=\"6\" y=\"6\" width=\"{}\" height=\"{}\" rx=\"4\" fill=\"hsl({},52%,24%)\" opacity=\"0.78\"/>\
                     <rect x=\"108\" y=\"64\" width=\"44\" height=\"18\" rx=\"4\" fill=\"rgba(0,0,0,0.72)\"/>\
                     <text x=\"130\" y=\"77\" text-anchor=\"middle\" fill=\"#f4f4f5\" font-family=\"monospace\" font-size=\"11\">{mm}:{ss:02}</text>\
                     </g>",
                    fw - 12,
                    fh - 12,
                    (hue + 28) % 360,
                ));
            }
        }
        svg.push_str("</svg>");
        svg
    }

    fn render_sample_vtt(video_id: &str, lang: &str) -> String {
        format!(
            "WEBVTT\n\n\
             00:00:01.000 --> 00:00:05.500\n\
             [{lang}] On-device playback initialized for {video_id}.\n\n\
             00:00:06.000 --> 00:00:12.000\n\
             Hardware-accelerated video & native Opus audio stay in sync.\n\n\
             00:00:12.500 --> 00:00:19.000\n\
             Hold Space or the video canvas to preview at 2x speed.\n"
        )
    }

    enum PreviewBody {
        Full(Full<Bytes>),
        Sse(mpsc::Receiver<Bytes>),
    }

    impl HttpBody for PreviewBody {
        type Data = Bytes;
        type Error = Infallible;

        fn poll_frame(
            self: Pin<&mut Self>,
            cx: &mut Context<'_>,
        ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
            match self.get_mut() {
                Self::Full(full) => Pin::new(full).poll_frame(cx),
                Self::Sse(rx) => match Pin::new(rx).poll_recv(cx) {
                    Poll::Ready(Some(chunk)) => Poll::Ready(Some(Ok(Frame::data(chunk)))),
                    Poll::Ready(None) => Poll::Ready(None),
                    Poll::Pending => Poll::Pending,
                },
            }
        }
    }

    fn json_response<T: Serialize>(status: StatusCode, body: &T) -> Response<PreviewBody> {
        let bytes = serde_json::to_vec(body).unwrap_or_else(|_| b"{}".to_vec());
        Response::builder()
            .status(status)
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
            .header(header::ACCESS_CONTROL_ALLOW_HEADERS, "content-type")
            .header(header::ACCESS_CONTROL_ALLOW_METHODS, "GET, POST, OPTIONS")
            .body(PreviewBody::Full(Full::new(Bytes::from(bytes))))
            .unwrap_or_else(|_| {
                Response::new(PreviewBody::Full(Full::new(Bytes::from_static(b"{}"))))
            })
    }

    fn sse_response(rx: mpsc::Receiver<Bytes>) -> Response<PreviewBody> {
        Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "text/event-stream")
            .header(header::CACHE_CONTROL, "no-cache, no-transform")
            .header(header::CONNECTION, "keep-alive")
            .header("x-accel-buffering", "no")
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
            .body(PreviewBody::Sse(rx))
            .unwrap_or_else(|_| {
                Response::new(PreviewBody::Full(Full::new(Bytes::from_static(b""))))
            })
    }

    fn make_environment(device: &str, scheme: &str) -> (Size<Points>, Environment) {
        let color_scheme = if scheme == "light" {
            ColorScheme::Light
        } else {
            ColorScheme::Dark
        };
        if device == "desktop" {
            let size = Size::new(Points(1200.0), Points(800.0));
            (
                size,
                Environment {
                    color_scheme,
                    os: Os::Linux,
                    window: size,
                    safe_area: EdgeInsets::default(),
                    ..Environment::default()
                },
            )
        } else if device == "compact" {
            let size = Size::new(Points(320.0), Points(640.0));
            (
                size,
                Environment {
                    color_scheme,
                    os: Os::Android,
                    window: size,
                    safe_area: EdgeInsets {
                        top: Points(24.0),
                        right: Points(0.0),
                        bottom: Points(14.0),
                        left: Points(0.0),
                    },
                    ..Environment::default()
                },
            )
        } else {
            let size = Size::new(Points(390.0), Points(844.0));
            (
                size,
                Environment {
                    color_scheme,
                    os: Os::Android,
                    window: size,
                    safe_area: EdgeInsets {
                        top: Points(24.0),
                        right: Points(0.0),
                        bottom: Points(14.0),
                        left: Points(0.0),
                    },
                    ..Environment::default()
                },
            )
        }
    }

    async fn handle_request(
        req: Request<hyper::body::Incoming>,
        state: Arc<Mutex<HostState>>,
        version_tx: broadcast::Sender<u64>,
    ) -> Result<Response<PreviewBody>, Infallible> {
        if req.method() == Method::OPTIONS {
            return Ok(json_response(
                StatusCode::NO_CONTENT,
                &serde_json::json!({}),
            ));
        }
        let path = req.uri().path().to_string();
        let method = req.method().clone();

        if method == Method::GET && path == "/api/nsh/events" {
            let initial_ver = {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                st.drain_ready();
                st.scene.version
            };
            let (tx, rx) = mpsc::channel::<Bytes>(32);
            let mut sub = version_tx.subscribe();
            tokio::spawn(async move {
                let first = format!("data: {{\"version\":{initial_ver}}}\n\n");
                if tx.send(Bytes::from(first)).await.is_err() {
                    return;
                }
                let mut keepalive = tokio::time::interval(Duration::from_secs(15));
                keepalive.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                let _ = keepalive.tick().await;
                loop {
                    tokio::select! {
                        recv = sub.recv() => {
                            match recv {
                                Ok(ver) => {
                                    let msg = format!("data: {{\"version\":{ver}}}\n\n");
                                    if tx.send(Bytes::from(msg)).await.is_err() {
                                        break;
                                    }
                                }
                                Err(broadcast::error::RecvError::Lagged(_)) => {
                                    let msg = "data: {\"refresh\":true}\n\n";
                                    if tx.send(Bytes::from_static(msg.as_bytes())).await.is_err() {
                                        break;
                                    }
                                }
                                Err(broadcast::error::RecvError::Closed) => break,
                            }
                        }
                        _ = keepalive.tick() => {
                            if tx.send(Bytes::from_static(b": keepalive\n\n")).await.is_err() {
                                break;
                            }
                        }
                    }
                }
            });
            return Ok(sse_response(rx));
        }

        let body_bytes = req
            .into_body()
            .collect()
            .await
            .map(|b| b.to_bytes())
            .unwrap_or_default();

        let resp = match (method, path.as_str()) {
            (Method::GET, "/api/nsh/tree") => {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                json_response(StatusCode::OK, &st.snapshot())
            }
            (Method::POST, "/api/nsh/press") => {
                if let Ok(p) = serde_json::from_slice::<PressReq>(&body_bytes) {
                    resonance::ui::controls::mark_pointer_interaction();
                    let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                    let lx = p.x.unwrap_or(8.0);
                    let ly = p.y.unwrap_or(8.0);
                    let (ox, oy) = st.scene.page_origin(p.id);
                    let loc = Point::new(Points(lx), Points(ly));
                    let page = Point::new(Points(ox + lx), Points(oy + ly));

                    let touch_path = st.scene.touch_path(p.id);
                    if !touch_path.is_empty() {
                        let ts = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_secs_f64() * 1000.0)
                            .unwrap_or(0.0);
                        let make_touch = |phase: TouchPhase, pressure: f32| {
                            EventPayload::Touch(Box::new(TouchEvent {
                                phase,
                                timestamp: ts,
                                points: vec![TouchPoint {
                                    id: 1,
                                    target: p.id,
                                    path: touch_path.clone(),
                                    page,
                                    location: loc,
                                    changed: true,
                                    pointer_type: PointerType::Mouse,
                                    pressure,
                                    tilt_x: 0.0,
                                    tilt_y: 0.0,
                                    coalesced: Vec::new(),
                                    eraser: false,
                                    barrel: false,
                                }],
                                activated: None,
                                modifiers: Default::default(),
                            }))
                        };
                        st.control.dispatch_event(
                            ROOT_ID,
                            EventKind::Touch,
                            make_touch(TouchPhase::Start, 0.5),
                        );
                        st.control.dispatch_event(
                            ROOT_ID,
                            EventKind::Touch,
                            make_touch(TouchPhase::End, 0.0),
                        );
                    }

                    let payload = EventPayload::Press(PressEvent {
                        position: loc,
                        page_position: page,
                        modifiers: Default::default(),
                        clicks: 1,
                    });
                    st.control
                        .dispatch_event(p.id, EventKind::PressDown, payload.clone());
                    st.control
                        .dispatch_event(p.id, EventKind::PressUp, payload.clone());
                    st.control.dispatch_event(p.id, EventKind::Press, payload);
                    st.sync_flush();
                    let snap = st.snapshot();
                    let _ignored = version_tx.send(snap.version);
                    json_response(StatusCode::OK, &snap)
                } else {
                    json_response(
                        StatusCode::BAD_REQUEST,
                        &serde_json::json!({"error": "invalid press payload"}),
                    )
                }
            }
            (Method::POST, "/api/nsh/focus") => {
                if let Ok(p) = serde_json::from_slice::<PressReq>(&body_bytes) {
                    let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                    st.control
                        .dispatch_event(p.id, EventKind::Focus, EventPayload::None);
                    st.sync_flush();
                    let snap = st.snapshot();
                    let _ignored = version_tx.send(snap.version);
                    json_response(StatusCode::OK, &snap)
                } else {
                    json_response(
                        StatusCode::BAD_REQUEST,
                        &serde_json::json!({"error": "invalid focus payload"}),
                    )
                }
            }
            (Method::POST, "/api/nsh/input") => {
                if let Ok(inp) = serde_json::from_slice::<InputReq>(&body_bytes) {
                    let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                    let count = if let Some(n) = st.scene.nodes.get_mut(&inp.id) {
                        n.input_count += 1;
                        n.input_value = inp.text.clone();
                        n.input_count
                    } else {
                        1
                    };
                    st.control.dispatch_event(
                        inp.id,
                        EventKind::ChangeText,
                        EventPayload::Text {
                            text: inp.text,
                            count,
                        },
                    );
                    st.sync_flush();
                    let snap = st.snapshot();
                    let _ignored = version_tx.send(snap.version);
                    json_response(StatusCode::OK, &snap)
                } else {
                    json_response(
                        StatusCode::BAD_REQUEST,
                        &serde_json::json!({"error": "invalid input payload"}),
                    )
                }
            }
            (Method::POST, "/api/nsh/submit") => {
                if let Ok(inp) = serde_json::from_slice::<InputReq>(&body_bytes) {
                    let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                    let count = st
                        .scene
                        .nodes
                        .get(&inp.id)
                        .map(|n| n.input_count)
                        .unwrap_or(1);
                    st.control.dispatch_event(
                        inp.id,
                        EventKind::SubmitEditing,
                        EventPayload::Text {
                            text: inp.text,
                            count,
                        },
                    );
                    st.sync_flush();
                    let snap = st.snapshot();
                    let _ignored = version_tx.send(snap.version);
                    json_response(StatusCode::OK, &snap)
                } else {
                    json_response(
                        StatusCode::BAD_REQUEST,
                        &serde_json::json!({"error": "invalid submit payload"}),
                    )
                }
            }
            (Method::POST, "/api/nsh/scroll") => {
                if let Ok(sc) = serde_json::from_slice::<ScrollReq>(&body_bytes) {
                    let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                    let applied = if let Some(n) = st.scene.nodes.get_mut(&sc.id) {
                        n.scroll_offset = Point::new(Points(sc.x), Points(sc.y));
                        n.scroll_applied += 1;
                        n.scroll_applied
                    } else {
                        1
                    };
                    st.control
                        .scroll(sc.id, Point::new(Points(sc.x), Points(sc.y)), applied);
                    st.sync_flush();
                    let snap = st.snapshot();
                    let _ignored = version_tx.send(snap.version);
                    json_response(StatusCode::OK, &snap)
                } else {
                    json_response(
                        StatusCode::BAD_REQUEST,
                        &serde_json::json!({"error": "invalid scroll payload"}),
                    )
                }
            }
            (Method::POST, "/api/nsh/dismiss-toast") => {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                st.drain_ready();
                let dismiss_id = st
                    .scene
                    .nodes
                    .values()
                    .find(|n| n.test_id.as_deref() == Some("dismiss-toast"))
                    .map(|n| n.id);
                if let Some(id) = dismiss_id {
                    let payload = EventPayload::Press(PressEvent {
                        position: Point::new(Points(8.0), Points(8.0)),
                        page_position: Point::new(Points(8.0), Points(8.0)),
                        modifiers: Default::default(),
                        clicks: 1,
                    });
                    st.control.dispatch_event(id, EventKind::Press, payload);
                    st.sync_flush();
                }
                let snap = st.snapshot();
                let _ignored = version_tx.send(snap.version);
                json_response(StatusCode::OK, &snap)
            }
            (Method::POST, "/api/nsh/config") => {
                if let Ok(cfg) = serde_json::from_slice::<ConfigReq>(&body_bytes) {
                    let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(d) = cfg.device {
                        st.scene.device = d;
                    }
                    if let Some(s) = cfg.scheme {
                        st.scene.scheme = s;
                    }
                    if let Some(rm) = cfg.reduced_motion {
                        resonance::store::set_host_reduced_motion(rm);
                    }
                    let (mut size, mut env) = make_environment(&st.scene.device, &st.scene.scheme);
                    if let Some(w) = cfg.width {
                        size.width = Points(w.clamp(300.0, 2560.0));
                    }
                    if let Some(h) = cfg.height {
                        size.height = Points(h.clamp(480.0, 1600.0));
                    }
                    env.window = size;
                    st.scene.width = size.width.0;
                    st.scene.height = size.height.0;
                    st.scene.safe_area = env.safe_area;
                    if let Some(root) = st.scene.nodes.get_mut(&ROOT_ID) {
                        root.bounds = Bounds::new(Point::new(Points(0.0), Points(0.0)), size);
                    }
                    st.control.resize(size);
                    for rid in st.scene.sub_roots.clone() {
                        st.control.set_root_size(rid, size, env.safe_area);
                    }
                    st.control.set_environment(env);
                    st.sync_flush();
                    for rid in st.scene.sub_roots.clone() {
                        st.control.set_root_size(rid, size, env.safe_area);
                    }
                    st.sync_flush();
                    let snap = st.snapshot();
                    let _ignored = version_tx.send(snap.version);
                    json_response(StatusCode::OK, &snap)
                } else {
                    json_response(
                        StatusCode::BAD_REQUEST,
                        &serde_json::json!({"error": "invalid config payload"}),
                    )
                }
            }
            (Method::POST, "/api/nsh/video-event") => {
                if let Ok(ev) = serde_json::from_slice::<VideoEventReq>(&body_bytes) {
                    let now_ms = ev.now_ms.unwrap_or_else(unix_time_ms);
                    let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                    match ev.action.as_str() {
                        "hold2xStart" => resonance::store::video_hold_2x_start(now_ms),
                        "hold2xCheck" => resonance::store::video_hold_2x_check(now_ms),
                        "hold2xEnd" => resonance::store::video_hold_2x_end(
                            now_ms,
                            ev.toggle_short_tap.unwrap_or(true),
                        ),
                        "volumeArrow" => resonance::store::video_volume_arrow(
                            ev.increase.unwrap_or(true),
                            now_ms,
                        ),
                        "arrowSkip" => {
                            resonance::store::video_arrow_skip(ev.forward.unwrap_or(true), now_ms)
                        }
                        "seekMs" => {
                            resonance::store::video_seek_ms(ev.position_ms.unwrap_or(0));
                        }
                        "scrubHover" => resonance::store::video_scrub_hover(ev.hover_ms),
                        "mobileTap" => {
                            let side = match ev.side.as_deref() {
                                Some("left") => resonance_contract::TouchSide::Left,
                                Some("right") => resonance_contract::TouchSide::Right,
                                _ => resonance_contract::TouchSide::Center,
                            };
                            resonance::store::video_mobile_tap(side, now_ms);
                        }
                        "toggleFullscreen" => resonance::store::video_toggle_fullscreen(),
                        "togglePip" => resonance::store::video_toggle_pip(),
                        "togglePlayPause" => resonance::store::video_toggle_play_pause(),
                        "toggleMute" => resonance::store::video_toggle_mute(),
                        "setBuffering" => resonance::store::video_set_buffering(
                            ev.buffering.unwrap_or(false),
                            now_ms,
                        ),
                        "restoreResume" => {
                            if let Some(vid) = ev.video_id.as_deref()
                                && is_safe_video_id(vid)
                            {
                                resonance::store::video_restore_resume_secs(
                                    vid,
                                    ev.saved_secs.unwrap_or(0),
                                );
                            }
                        }
                        "saveProgress" => {
                            if let Some(vid) = ev.video_id
                                && is_safe_video_id(&vid)
                            {
                                resonance::store::video_save_progress_now(
                                    vid,
                                    ev.saved_secs.unwrap_or(0),
                                );
                            }
                        }
                        "stepShort" => {
                            let delta = ev.delta.unwrap_or(1).clamp(-10, 10);
                            resonance::store::step_short(delta);
                        }
                        "unskipSponsor" => resonance::store::video_unskip_sponsor(),
                        "dismissSponsorToast" => resonance::store::video_dismiss_sponsor_toast(),
                        "openWatch" => {
                            resonance::store::set_video_tab(resonance::store::VideoTab::Watch);
                        }
                        "restartFromBeginning" => {
                            resonance::store::video_restart_from_beginning();
                        }
                        "closeMenus" => {
                            resonance::store::video_close_menus();
                        }
                        _ => {}
                    }
                    st.sync_flush();
                    let snap = st.snapshot();
                    let _ignored = version_tx.send(snap.version).is_ok();
                    json_response(StatusCode::OK, &snap)
                } else {
                    json_response(
                        StatusCode::BAD_REQUEST,
                        &serde_json::json!({"error": "invalid video-event payload"}),
                    )
                }
            }
            (Method::GET, p) if p.starts_with("/api/nsh/storyboard/") => {
                let parts: Vec<&str> = p
                    .trim_start_matches("/api/nsh/storyboard/")
                    .split('/')
                    .collect();
                if parts.len() == 2
                    && is_safe_video_id(parts[0])
                    && let Ok(sheet) = parts[1].parse::<u32>()
                    && sheet <= 99
                {
                    text_response(
                        StatusCode::OK,
                        "image/svg+xml; charset=utf-8",
                        render_storyboard_svg(parts[0], sheet),
                    )
                } else {
                    json_response(
                        StatusCode::BAD_REQUEST,
                        &serde_json::json!({"error": "invalid storyboard request"}),
                    )
                }
            }
            (Method::GET, p) if p.starts_with("/api/nsh/captions/") => {
                let parts: Vec<&str> = p
                    .trim_start_matches("/api/nsh/captions/")
                    .split('/')
                    .collect();
                if parts.len() == 2 && is_safe_video_id(parts[0]) && is_safe_lang_code(parts[1]) {
                    text_response(
                        StatusCode::OK,
                        "text/vtt; charset=utf-8",
                        render_sample_vtt(parts[0], parts[1]),
                    )
                } else {
                    json_response(
                        StatusCode::BAD_REQUEST,
                        &serde_json::json!({"error": "invalid caption request"}),
                    )
                }
            }
            _ => json_response(
                StatusCode::NOT_FOUND,
                &serde_json::json!({"error": "not found"}),
            ),
        };
        Ok(resp)
    }

    pub async fn run() -> Result<(), Box<dyn std::error::Error>> {
        // Seed deterministic QA dataset in Pure Rust store
        resonance::store::enable_fixture_mode(true);

        let (tx, rx) = crossbeam_channel::unbounded();
        let (initial_size, initial_env) = make_environment("desktop", "dark");
        let tokens = nsh_base::tokens_of(Some(THEME_JSON))
            .map_err(|err| format!("theme.json must parse into valid NSH tokens: {err}"))?;

        let audio_clock = PreviewAudioClockBackend::start()?;
        let config = EngineConfig {
            viewport: initial_size,
            environment: initial_env,
            audio: Some(audio_clock),
            ..EngineConfig::new(Root::of::<resonance::App>())
        };

        let engine = Engine::start_with(
            config,
            ApproxTextEngine::default,
            ChannelSink { tx },
            move |ctrl| {
                ctrl.set_tokens(Some(tokens));
            },
        )
        .map_err(|err| format!("Pure Rust NSH engine failed to start: {err:?}"))?;

        let control = engine.control();
        let mut host = HostState {
            _engine: engine,
            control,
            rx,
            scene: NshScene::new(
                initial_size.width.0,
                initial_size.height.0,
                initial_env.safe_area,
            ),
        };
        // Wait for initial NSH mount commit deterministically
        host.sync_flush();

        let shared = Arc::new(Mutex::new(host));
        let (version_tx, _initial_rx) = broadcast::channel::<u64>(64);

        // Push SSE version notifications whenever the NSH engine commits new MountBatches
        // (e.g., playback clock ticks, synced lyric highlights, track auto-advance).
        let watcher_state = Arc::clone(&shared);
        let watcher_tx = version_tx.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_millis(500));
            let mut last_broadcast = 0u64;
            loop {
                ticker.tick().await;
                if watcher_tx.receiver_count() == 0 {
                    continue;
                }
                let video_playing = resonance::store::video_player_snapshot().is_playing;
                if video_playing {
                    resonance::store::video_tick_advance(500);
                }
                let next_ver = {
                    let mut st = watcher_state.lock().unwrap_or_else(|e| e.into_inner());
                    if video_playing {
                        st.sync_flush();
                    } else {
                        st.drain_ready();
                    }
                    st.scene.version
                };
                if next_ver != last_broadcast {
                    last_broadcast = next_ver;
                    let _ignored = watcher_tx.send(next_ver);
                }
            }
        });

        let port: u16 = std::env::var("NSH_PREVIEW_PORT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(3001);
        let addr = SocketAddr::from(([127, 0, 0, 1], port));
        let listener = TcpListener::bind(addr).await?;
        println!("Raag Pure Rust NSH Preview Engine listening on http://{addr}");

        loop {
            let (stream, _) = listener.accept().await?;
            let io = TokioIo::new(stream);
            let st = Arc::clone(&shared);
            let vtx = version_tx.clone();
            tokio::spawn(async move {
                let svc = service_fn(move |req| handle_request(req, Arc::clone(&st), vtx.clone()));
                if let Err(err) = http1::Builder::new().serve_connection(io, svc).await {
                    eprintln!("[nsh_preview] HTTP connection error: {err}");
                }
            });
        }
    }
}

#[cfg(not(target_os = "android"))]
#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    host::run().await
}
