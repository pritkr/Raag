//! Zero-Setup Desktop Ephemeral Hidden WebView BotGuard Runner (`nsh_core::prelude::web_view_html`).
//!
//! Bridges the Tokio background `AttestationOrchestrator` with a hidden `1x1` ephemeral
//! native WebView (`WKWebView` on macOS, `WebView2` on Windows, `WebKitGTK` on Linux)
//! mounted inside `app_shell()` on the NSH engine thread:
//! - Non-blocking `crossbeam_channel` + `Waker` dispatch (never blocks the NSH UI thread).
//! - Serialized single-slot execution (`tokio::sync::Mutex`) so at most one ephemeral
//!   `1x1` WebView exists at a time and is immediately destroyed after minting/timeout.
//! - CSP-locked incognito HTML harness (`connect-src 'none'`) bound to a per-job
//!   `(request_id, 128-bit random hex nonce)`.
//! - Fast-fails immediately (`PoTokenError::Unavailable`) in headless/CLI/fixture modes
//!   or when the host OS reports no WebView runtime.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::task::{Poll, Waker};
use std::time::Duration;

use async_trait::async_trait;
use nsh_core::prelude::*;
use resonance_contract::PoTokenError;
use resonance_core::innertube::auth::redact_secrets;
use resonance_core::innertube::clients::WEB_REMIX;
use resonance_core::potoken::{
    BotguardChallenge, BotguardExecutionOutput, DEFAULT_WEBVIEW_TIMEOUT, WebViewBotguardRunner,
    WebViewMessageDecision, build_botguard_harness_html, parse_botguard_webview_message,
};
use tokio::sync::oneshot;

use crate::store;

const WEBVIEW_AVAIL_UNKNOWN: u8 = 0;
const WEBVIEW_AVAIL_YES: u8 = 1;
const WEBVIEW_AVAIL_NO: u8 = 2;
const ATTESTATION_BASE_URL: &str = "https://music.youtube.com/";

type JobOutcome = Result<BotguardExecutionOutput, PoTokenError>;

/// Active ephemeral WebView attestation job held on the NSH engine thread.
#[derive(Clone)]
pub struct DesktopBotguardJob {
    pub request_id: u64,
    pub nonce: String,
    pub html: String,
    reply: Arc<Mutex<Option<oneshot::Sender<JobOutcome>>>>,
}

impl PartialEq for DesktopBotguardJob {
    fn eq(&self, other: &Self) -> bool {
        self.request_id == other.request_id
    }
}

impl DesktopBotguardJob {
    pub fn finish(&self, outcome: JobOutcome) {
        if let Some(tx) = self.reply.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ignored = tx.send(outcome).is_ok();
        }
    }
}

/// Commands dispatched from `DesktopWebViewBotguardRunner` (Tokio) to
/// `desktop_potoken_webview_host()` (NSH engine thread).
pub enum DesktopBotguardCommand {
    Start(DesktopBotguardJob),
    Cancel(u64),
}

/// Lock-free bus connecting background PO-token minting with the hidden Desktop WebView host.
pub struct DesktopBotguardBus {
    cmd_tx: crossbeam_channel::Sender<DesktopBotguardCommand>,
    cmd_rx: crossbeam_channel::Receiver<DesktopBotguardCommand>,
    cmd_waker: Mutex<Option<Waker>>,
    host_mounted: AtomicBool,
    webview_availability: AtomicU8,
    next_request_id: AtomicU64,
}

impl Default for DesktopBotguardBus {
    fn default() -> Self {
        Self::new()
    }
}

impl DesktopBotguardBus {
    pub fn new() -> Self {
        let (cmd_tx, cmd_rx) = crossbeam_channel::unbounded();
        Self {
            cmd_tx,
            cmd_rx,
            cmd_waker: Mutex::new(None),
            host_mounted: AtomicBool::new(false),
            webview_availability: AtomicU8::new(WEBVIEW_AVAIL_UNKNOWN),
            next_request_id: AtomicU64::new(1),
        }
    }

    pub fn next_request_id(&self) -> u64 {
        self.next_request_id.fetch_add(1, Ordering::Relaxed)
    }

    pub fn set_host_mounted(&self, mounted: bool) {
        self.host_mounted.store(mounted, Ordering::SeqCst);
    }

    pub fn is_host_mounted(&self) -> bool {
        self.host_mounted.load(Ordering::SeqCst)
    }

    pub fn set_webview_available(&self, available: bool) {
        let state = if available {
            WEBVIEW_AVAIL_YES
        } else {
            WEBVIEW_AVAIL_NO
        };
        self.webview_availability.store(state, Ordering::SeqCst);
    }

    /// Returns `false` only once the OS has explicitly reported no WebView runtime.
    pub fn is_webview_potentially_available(&self) -> bool {
        self.webview_availability.load(Ordering::SeqCst) != WEBVIEW_AVAIL_NO
    }

    pub fn send_command(&self, cmd: DesktopBotguardCommand) {
        let _ignored = self.cmd_tx.send(cmd).is_ok();
        self.wake_control();
    }

    pub fn try_recv_command(&self) -> Option<DesktopBotguardCommand> {
        self.cmd_rx.try_recv().ok()
    }

    pub fn register_waker(&self, waker: Waker) {
        *self.cmd_waker.lock().unwrap_or_else(|e| e.into_inner()) = Some(waker);
    }

    pub fn clear_waker(&self) {
        *self.cmd_waker.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    pub fn wake_control(&self) {
        if let Some(w) = self
            .cmd_waker
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            w.wake();
        }
    }

    pub fn drain_pending_with_error(&self, reason: &str) {
        while let Ok(cmd) = self.cmd_rx.try_recv() {
            if let DesktopBotguardCommand::Start(job) = cmd {
                job.finish(Err(PoTokenError::Unavailable(reason.to_owned())));
            }
        }
    }
}

static DESKTOP_BOTGUARD_BUS: OnceLock<Arc<DesktopBotguardBus>> = OnceLock::new();

pub fn desktop_botguard_bus() -> &'static Arc<DesktopBotguardBus> {
    DESKTOP_BOTGUARD_BUS.get_or_init(|| Arc::new(DesktopBotguardBus::new()))
}

fn generate_attestation_nonce() -> String {
    let bytes: [u8; 16] = rand::random();
    hex::encode(bytes)
}

struct CancelJobGuard {
    bus: Arc<DesktopBotguardBus>,
    request_id: u64,
    armed: bool,
}

impl Drop for CancelJobGuard {
    fn drop(&mut self) {
        if self.armed {
            self.bus
                .send_command(DesktopBotguardCommand::Cancel(self.request_id));
        }
    }
}

/// Desktop implementation of [`WebViewBotguardRunner`] backed by NSH's native `web_view_html`.
pub struct DesktopWebViewBotguardRunner {
    bus: Arc<DesktopBotguardBus>,
    exec_gate: tokio::sync::Mutex<()>,
}

impl Default for DesktopWebViewBotguardRunner {
    fn default() -> Self {
        Self::new()
    }
}

impl DesktopWebViewBotguardRunner {
    pub fn new() -> Self {
        Self::with_bus(Arc::clone(desktop_botguard_bus()))
    }

    pub fn with_bus(bus: Arc<DesktopBotguardBus>) -> Self {
        Self {
            bus,
            exec_gate: tokio::sync::Mutex::new(()),
        }
    }
}

#[async_trait]
impl WebViewBotguardRunner for DesktopWebViewBotguardRunner {
    async fn execute_challenge(
        &self,
        interpreter_js: &str,
        challenge: &BotguardChallenge,
        timeout: Duration,
    ) -> Result<BotguardExecutionOutput, PoTokenError> {
        if !self.bus.is_host_mounted() {
            return Err(PoTokenError::Unavailable(
                "desktop attestation webview host is not mounted".to_owned(),
            ));
        }
        if !self.bus.is_webview_potentially_available() {
            return Err(PoTokenError::Unavailable(
                "native desktop webview runtime unavailable".to_owned(),
            ));
        }

        // Serialize executions so at most one ephemeral 1x1 WebView exists at a time.
        let _gate = self.exec_gate.lock().await;

        // Re-check after acquiring the gate in case the host unmounted or reported unavailability.
        if !self.bus.is_host_mounted() {
            return Err(PoTokenError::Unavailable(
                "desktop attestation webview host is not mounted".to_owned(),
            ));
        }
        if !self.bus.is_webview_potentially_available() {
            return Err(PoTokenError::Unavailable(
                "native desktop webview runtime unavailable".to_owned(),
            ));
        }

        let effective_timeout = if timeout.is_zero() {
            DEFAULT_WEBVIEW_TIMEOUT
        } else {
            timeout
        };
        let request_id = self.bus.next_request_id();
        let nonce = generate_attestation_nonce();
        let html = build_botguard_harness_html(request_id, &nonce, interpreter_js, challenge)?;

        let (tx, rx) = oneshot::channel();
        let job = DesktopBotguardJob {
            request_id,
            nonce,
            html,
            reply: Arc::new(Mutex::new(Some(tx))),
        };

        let mut cancel_guard = CancelJobGuard {
            bus: Arc::clone(&self.bus),
            request_id,
            armed: true,
        };
        self.bus.send_command(DesktopBotguardCommand::Start(job));

        match tokio::time::timeout(effective_timeout, rx).await {
            Ok(Ok(outcome)) => {
                cancel_guard.armed = false;
                outcome
            }
            Ok(Err(_closed)) => {
                cancel_guard.armed = false;
                Err(PoTokenError::Unavailable(
                    "desktop attestation host closed before responding".to_owned(),
                ))
            }
            Err(_elapsed) => {
                // Dropping `cancel_guard` dispatches `Cancel(request_id)` to unmount the WebView.
                Err(PoTokenError::Timeout {
                    timeout_ms: u64::try_from(effective_timeout.as_millis()).unwrap_or(u64::MAX),
                })
            }
        }
    }

    fn runner_name(&self) -> &'static str {
        "desktop-webview-botguard"
    }
}

fn clear_if_active(active_job: Signal<Option<DesktopBotguardJob>>, request_id: u64) {
    let matches = active_job.with(|cur| cur.as_ref().is_some_and(|j| j.request_id == request_id));
    if matches {
        active_job.set(None);
    }
}

/// Mounts the hidden ephemeral `1x1` Desktop WebView attestation host inside `app_shell()`.
///
/// On Android (which uses JNI `ResonanceNativeBridge`) and in headless fixture tests,
/// this renders an inert empty `view()` with zero WebView overhead.
pub fn desktop_potoken_webview_host() -> impl IntoElement {
    if cfg!(target_os = "android") || store::is_fixture_mode() {
        return view();
    }

    let bus = Arc::clone(desktop_botguard_bus());
    bus.set_host_mounted(true);

    let bus_probe = Arc::clone(&bus);
    spawn(async move {
        let available = web_view_available().await;
        bus_probe.set_webview_available(available);
        if !available {
            log::info!(
                "DesktopBotguardHost: native WebView runtime not available; falling back to next PO-token tier"
            );
            bus_probe.drain_pending_with_error("native desktop webview runtime unavailable");
        }
    });

    let active_job: Signal<Option<DesktopBotguardJob>> = signal(None);
    let shutdown = Rc::new(Cell::new(false));

    let bus_loop = Arc::clone(&bus);
    let shutdown_loop = Rc::clone(&shutdown);
    spawn(async move {
        loop {
            let next_cmd = std::future::poll_fn(|cx| {
                if shutdown_loop.get() {
                    return Poll::Ready(None);
                }
                if let Some(cmd) = bus_loop.try_recv_command() {
                    return Poll::Ready(Some(cmd));
                }
                bus_loop.register_waker(cx.waker().clone());
                if let Some(cmd) = bus_loop.try_recv_command() {
                    bus_loop.clear_waker();
                    return Poll::Ready(Some(cmd));
                }
                Poll::Pending
            })
            .await;

            let Some(cmd) = next_cmd else {
                break;
            };

            match cmd {
                DesktopBotguardCommand::Start(new_job) => {
                    if let Some(prev) = active_job.get() {
                        prev.finish(Err(PoTokenError::Unavailable(
                            "superseded by newer attestation request".to_owned(),
                        )));
                    }
                    active_job.set(Some(new_job));
                }
                DesktopBotguardCommand::Cancel(cancel_id) => {
                    if let Some(cur) = active_job.get()
                        && cur.request_id == cancel_id
                    {
                        cur.finish(Err(PoTokenError::Unavailable(
                            "desktop attestation canceled".to_owned(),
                        )));
                        active_job.set(None);
                    }
                }
            }
        }
    });

    let bus_cleanup = Arc::clone(&bus);
    let shutdown_cleanup = Rc::clone(&shutdown);
    cleanup(move || {
        shutdown_cleanup.set(true);
        bus_cleanup.set_host_mounted(false);
        bus_cleanup.wake_control();
        if let Some(cur) = active_job.get() {
            cur.finish(Err(PoTokenError::Unavailable(
                "desktop attestation host unmounted".to_owned(),
            )));
            active_job.set(None);
        }
        bus_cleanup.drain_pending_with_error("desktop attestation host unmounted");
    });

    let bus_render = Arc::clone(&bus);
    view()
        .absolute()
        .top(px(0.0))
        .left(px(0.0))
        .w(px(1.0))
        .h(px(1.0))
        .opacity(0.0)
        .pointer_events(PointerEvents::None)
        .overflow_hidden()
        .accessibility_elements_hidden(true)
        .child(when(
            move || active_job.with(Option::is_some),
            move || {
                let bus_for_job = Arc::clone(&bus_render);
                dynamic(move || {
                    let Some(job) = active_job.get() else {
                        return view().into_element();
                    };

                    let job_msg = job.clone();
                    let job_err = job.clone();
                    let job_unavail = job.clone();
                    let job_term = job.clone();
                    let bus_unavail = Arc::clone(&bus_for_job);

                    web_view_html(job.html, Some(ATTESTATION_BASE_URL))
                        .incognito(true)
                        .java_script_enabled(true)
                        .scrollable(false)
                        .zoomable(false)
                        .user_agent(WEB_REMIX.user_agent.to_owned())
                        .w(px(1.0))
                        .h(px(1.0))
                        .on_message(move |raw: &str| {
                            match parse_botguard_webview_message(
                                raw,
                                job_msg.request_id,
                                &job_msg.nonce,
                            ) {
                                WebViewMessageDecision::Accepted(Ok(output)) => {
                                    job_msg.finish(Ok(output));
                                    clear_if_active(active_job, job_msg.request_id);
                                }
                                WebViewMessageDecision::Accepted(Err(err_msg)) => {
                                    let safe = redact_secrets(&err_msg);
                                    log::debug!(
                                        "DesktopBotguardHost: challenge {} failed: {}",
                                        job_msg.request_id,
                                        safe
                                    );
                                    job_msg.finish(Err(PoTokenError::MintFailed(safe)));
                                    clear_if_active(active_job, job_msg.request_id);
                                }
                                WebViewMessageDecision::Ignored(reason) => {
                                    log::debug!(
                                        "DesktopBotguardHost: ignored message for job {}: {}",
                                        job_msg.request_id,
                                        reason
                                    );
                                }
                            }
                        })
                        .on_error(move |msg: &str| {
                            let safe = redact_secrets(msg);
                            log::warn!(
                                "DesktopBotguardHost: WebView error on job {}: {}",
                                job_err.request_id,
                                safe
                            );
                            job_err.finish(Err(PoTokenError::MintFailed(format!(
                                "desktop webview error: {safe}"
                            ))));
                            clear_if_active(active_job, job_err.request_id);
                        })
                        .on_unavailable(move |msg: &str| {
                            let safe = redact_secrets(msg);
                            log::info!(
                                "DesktopBotguardHost: WebView runtime unavailable: {}",
                                safe
                            );
                            bus_unavail.set_webview_available(false);
                            job_unavail.finish(Err(PoTokenError::Unavailable(format!(
                                "desktop webview unavailable: {safe}"
                            ))));
                            clear_if_active(active_job, job_unavail.request_id);
                        })
                        .on_process_terminated(move |msg: &str| {
                            let safe = redact_secrets(msg);
                            log::warn!(
                                "DesktopBotguardHost: WebView renderer terminated on job {}: {}",
                                job_term.request_id,
                                safe
                            );
                            job_term.finish(Err(PoTokenError::MintFailed(format!(
                                "desktop webview process terminated: {safe}"
                            ))));
                            clear_if_active(active_job, job_term.request_id);
                        })
                        .into_element()
                })
            },
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_challenge() -> BotguardChallenge {
        BotguardChallenge {
            interpreter_url: "https://www.google.com/js/bg/test_interp.js".to_owned(),
            program: "PROGRAM_PAYLOAD".to_owned(),
            global_name: "bgGlobal".to_owned(),
            challenge: "CHALLENGE_PAYLOAD".to_owned(),
            request_key: "REQ_KEY".to_owned(),
        }
    }

    #[tokio::test]
    async fn fast_fails_when_host_not_mounted() {
        let bus = Arc::new(DesktopBotguardBus::new());
        let runner = DesktopWebViewBotguardRunner::with_bus(bus);
        let err = runner
            .execute_challenge(
                "window.bgGlobal = {};",
                &sample_challenge(),
                Duration::from_secs(2),
            )
            .await
            .unwrap_err();
        assert!(matches!(err, PoTokenError::Unavailable(_)));
    }

    #[tokio::test]
    async fn fast_fails_when_webview_reported_unavailable() {
        let bus = Arc::new(DesktopBotguardBus::new());
        bus.set_host_mounted(true);
        bus.set_webview_available(false);
        let runner = DesktopWebViewBotguardRunner::with_bus(bus);
        let err = runner
            .execute_challenge(
                "window.bgGlobal = {};",
                &sample_challenge(),
                Duration::from_secs(2),
            )
            .await
            .unwrap_err();
        assert!(matches!(err, PoTokenError::Unavailable(_)));
    }

    #[tokio::test]
    async fn completes_job_through_bus_with_nonce_validation() {
        let bus = Arc::new(DesktopBotguardBus::new());
        bus.set_host_mounted(true);
        bus.set_webview_available(true);

        let bus_host = Arc::clone(&bus);
        let host_task = tokio::spawn(async move {
            loop {
                if let Some(DesktopBotguardCommand::Start(job)) = bus_host.try_recv_command() {
                    let msg = serde_json::json!({
                        "v": 1,
                        "id": job.request_id,
                        "nonce": job.nonce,
                        "ok": true,
                        "botguardResponse": "BG_RESP_OK_999"
                    })
                    .to_string();
                    let decision = parse_botguard_webview_message(&msg, job.request_id, &job.nonce);
                    assert!(
                        matches!(&decision, WebViewMessageDecision::Accepted(Ok(_))),
                        "expected accepted botguard payload"
                    );
                    if let WebViewMessageDecision::Accepted(Ok(out)) = decision {
                        job.finish(Ok(out));
                    }
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        });

        let runner = DesktopWebViewBotguardRunner::with_bus(bus);
        let out = runner
            .execute_challenge(
                "window.bgGlobal = {};",
                &sample_challenge(),
                Duration::from_secs(2),
            )
            .await
            .expect("job should succeed");
        assert_eq!(out.botguard_response, "BG_RESP_OK_999");
        host_task.await.expect("host task should join");
    }

    #[tokio::test]
    async fn timeout_dispatches_cancel_command_for_ephemeral_unmount() {
        let bus = Arc::new(DesktopBotguardBus::new());
        bus.set_host_mounted(true);
        bus.set_webview_available(true);
        let runner = DesktopWebViewBotguardRunner::with_bus(Arc::clone(&bus));

        let err = runner
            .execute_challenge(
                "window.bgGlobal = {};",
                &sample_challenge(),
                Duration::from_millis(40),
            )
            .await
            .unwrap_err();
        assert!(matches!(err, PoTokenError::Timeout { .. }));

        let mut saw_start = None;
        let mut saw_cancel = None;
        while let Some(cmd) = bus.try_recv_command() {
            match cmd {
                DesktopBotguardCommand::Start(job) => saw_start = Some(job.request_id),
                DesktopBotguardCommand::Cancel(id) => saw_cancel = Some(id),
            }
        }
        assert!(saw_start.is_some());
        assert_eq!(saw_start, saw_cancel);
    }
}
