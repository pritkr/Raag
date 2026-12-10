//! Pure Rust NSH Local Subscriptions feed screen:
//! - Horizontal subscribed channel filter strip (`All` + per-channel avatars)
//! - Chronological uploads grid from subscribed channels
//! - Local-only NewPipe-compatible JSON Export & Import panel (zero Google account required).

use nsh_base::{button, input, theme};
use nsh_core::prelude::*;

use crate::store;
use crate::ui::controls::{
    channel_avatar, glass_pill_button, primary_button, set_text_input_focused, ui_press_ms,
    ui_press_scale, video_card,
};
use crate::ui::icons::{IconKind, icon};
use crate::ui::tokens::{
    MOBILE_MIN_TOUCH_TARGET, glass_hairline, is_desktop_layout, pill_glass_hover,
    pill_glass_surface, radius_card, radius_inset, radius_pill, section_title_label,
    sidebar_active_surface, video_grid_columns, video_surface_card,
};

pub fn video_subscriptions_screen() -> impl IntoElement {
    let desktop = is_desktop_layout;
    let show_import = signal(false);
    let import_draft = signal(String::new());
    let import_error = signal(Option::<String>::None);

    scroll()
        .test_id("screen-video-subscriptions")
        .flex_1()
        .min_h(px(0.0))
        .child(
            view()
                .w_full()
                .style_when(desktop, |s| s.px_6().py_5())
                .style_when(move || !desktop(), |s| s.px_4().py_4())
                .pb_safe_area()
                .gap_5()
                // Header + NewPipe JSON Import/Export actions
                .child(
                    view()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            view()
                                .gap_0p5()
                                .child(section_title_label("Subscriptions"))
                                .child(
                                    text(move || {
                                        let count = store::video_subscriptions().len();
                                        SharedString::from(format!(
                                            "{count} local channels · stored privately on device"
                                        ))
                                    })
                                    .text_xs()
                                    .text_color(move || theme().muted_foreground),
                                ),
                        )
                        .child(
                            view()
                                .flex_row()
                                .flex_wrap()
                                .gap_2()
                                .child(glass_pill_button(
                                    "Export NewPipe JSON",
                                    Some(IconKind::Download),
                                    || {
                                        let _json = store::export_subscriptions_json();
                                    },
                                ))
                                .child(glass_pill_button(
                                    "Export OPML",
                                    Some(IconKind::Download),
                                    || {
                                        let _xml = store::export_subscriptions_opml();
                                    },
                                ))
                                .child(glass_pill_button(
                                    move || {
                                        if show_import.get() {
                                            SharedString::from("Hide Import")
                                        } else {
                                            SharedString::from("Import JSON / OPML")
                                        }
                                    },
                                    Some(IconKind::Upload),
                                    move || {
                                        show_import.set(!show_import.get_untracked());
                                        import_error.set(None);
                                    },
                                )),
                        ),
                )
                // Collapsible NewPipe JSON Import Drawer
                .child(when(
                    move || show_import.get(),
                    move || {
                        view()
                            .test_id("subs-import-panel")
                            .p_4()
                            .gap_3()
                            .rounded(radius_card)
                            .bg(video_surface_card)
                            .border_1()
                            .border_color(glass_hairline)
                            .child(
                                text("Paste NewPipe JSON or OPML XML")
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().foreground),
                            )
                            .child(
                                view()
                                    .w_full()
                                    .min_h(px(MOBILE_MIN_TOUCH_TARGET))
                                    .px_3()
                                    .py_2()
                                    .rounded(radius_inset)
                                    .bg(pill_glass_surface)
                                    .border_1()
                                    .border_color(move || theme().input)
                                    .child(
                                        input()
                                            .test_id("subs-import-input")
                                            .label("Import subscriptions JSON or OPML")
                                            .value(move || import_draft.get())
                                            .on_focus(|| set_text_input_focused(true))
                                            .on_blur(|| set_text_input_focused(false))
                                            .on_change(move |txt: &str| {
                                                import_draft.set(txt.to_owned());
                                                import_error.set(None);
                                            })
                                            .placeholder("{\"subscriptions\":[...]} or <opml version=\"1.1\">...</opml>")
                                            .placeholder_color(|| color(theme().muted_foreground))
                                            .caret_color(|| color(theme().primary))
                                            .w_full()
                                            .text_xs()
                                            .text_color(move || theme().foreground),
                                    ),
                            )
                            .child(when(
                                move || import_error.get().is_some(),
                                move || {
                                    text(move || {
                                        SharedString::from(
                                            import_error.get().unwrap_or_default(),
                                        )
                                    })
                                    .text_xs()
                                    .text_color(move || theme().destructive)
                                },
                            ))
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(primary_button("Import Channels", move || {
                                        let raw = import_draft.get_untracked();
                                        match store::import_subscriptions_json(&raw) {
                                            Ok(_) => {
                                                import_draft.set(String::new());
                                                import_error.set(None);
                                                show_import.set(false);
                                            }
                                            Err(err) => {
                                                import_error.set(Some(err));
                                            }
                                        }
                                    }))
                                    .child(glass_pill_button("Cancel", None, move || {
                                        show_import.set(false);
                                        import_error.set(None);
                                    })),
                            )
                    },
                ))
                // Subscribed channels avatar filter strip
                .child(dynamic(|| {
                    let subs = store::video_subscriptions();
                    if subs.is_empty() {
                        return view().into_element();
                    }
                    let all_selected = move || store::selected_subscription_channel().is_none();

                    view()
                        .test_id("subs-channel-strip")
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(
                            button()
                                .test_id("subs-filter-all")
                                .accessibility_label("All subscribed channels")
                                .selected(all_selected)
                                .min_h(move || {
                                    px(if is_desktop_layout() {
                                        40.0
                                    } else {
                                        MOBILE_MIN_TOUCH_TARGET
                                    })
                                })
                                .px_3p5()
                                .items_center()
                                .justify_center()
                                .rounded(radius_pill)
                                .bg(move || {
                                    if all_selected() {
                                        sidebar_active_surface()
                                    } else {
                                        pill_glass_surface()
                                    }
                                })
                                .border_1()
                                .border_color(move || {
                                    if all_selected() {
                                        theme().primary
                                    } else {
                                        glass_hairline()
                                    }
                                })
                                .hover(|s| s.bg(pill_glass_hover))
                                .focus_visible(|s| {
                                    s.outline(px(2.0)).outline_color(move || theme().ring)
                                })
                                .on_press(|| store::set_subscription_channel_filter(None))
                                .child(
                                    text("All")
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().foreground),
                                ),
                        )
                        .children(subs.into_iter().map(|sub| {
                            let cid_chk = sub.channel_id.clone();
                            let cid_sel = sub.channel_id.clone();
                            let cid_open = sub.channel_id.clone();
                            let is_sel = move || {
                                store::selected_subscription_channel().as_deref()
                                    == Some(cid_chk.as_str())
                            };
                            let is_sel_selected = is_sel.clone();
                            let is_sel_bg = is_sel.clone();
                            let name = sub.name.clone();
                            let avatar = sub.avatar_url.clone();

                            view()
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .child(
                                    button()
                                        .test_id(&format!("subs-filter-{}", sub.channel_id))
                                        .accessibility_label(format!("Filter by {}", name))
                                        .selected(is_sel_selected)
                                        .min_h(move || {
                                            px(if is_desktop_layout() {
                                                40.0
                                            } else {
                                                MOBILE_MIN_TOUCH_TARGET
                                            })
                                        })
                                        .pl_1p5()
                                        .pr_3()
                                        .flex_row()
                                        .items_center()
                                        .gap_2()
                                        .rounded(radius_pill)
                                        .bg(move || {
                                            if is_sel_bg() {
                                                sidebar_active_surface()
                                            } else {
                                                pill_glass_surface()
                                            }
                                        })
                                        .border_1()
                                        .border_color(move || {
                                            if is_sel() {
                                                theme().primary
                                            } else {
                                                glass_hairline()
                                            }
                                        })
                                        .transition()
                                        .duration(ui_press_ms)
                                        .ease_out()
                                        .hover(|s| s.bg(pill_glass_hover))
                                        .active(|s| s.scale(ui_press_scale))
                                        .focus_visible(|s| {
                                            s.outline(px(2.0)).outline_color(move || theme().ring)
                                        })
                                        .on_press(move || {
                                            let next = if store::selected_subscription_channel()
                                                .as_deref()
                                                == Some(cid_sel.as_str())
                                            {
                                                None
                                            } else {
                                                Some(cid_sel.clone())
                                            };
                                            store::set_subscription_channel_filter(next);
                                        })
                                        .child(channel_avatar(name.clone(), avatar, 28.0))
                                        .child(
                                            text(name)
                                                .number_of_lines(1)
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || theme().foreground),
                                        ),
                                )
                                .child(
                                    button()
                                        .accessibility_label("Open channel page")
                                        .min_w(move || {
                                            px(if is_desktop_layout() {
                                                32.0
                                            } else {
                                                MOBILE_MIN_TOUCH_TARGET
                                            })
                                        })
                                        .min_h(move || {
                                            px(if is_desktop_layout() {
                                                32.0
                                            } else {
                                                MOBILE_MIN_TOUCH_TARGET
                                            })
                                        })
                                        .items_center()
                                        .justify_center()
                                        .rounded_full()
                                        .hover(|s| s.bg(pill_glass_hover))
                                        .focus_visible(|s| {
                                            s.outline(px(2.0)).outline_color(move || theme().ring)
                                        })
                                        .on_press(move || store::open_channel(cid_open.clone()))
                                        .child(icon(IconKind::ChevronRight, 14.0, move || {
                                            theme().muted_foreground
                                        })),
                                )
                        }))
                        .into_element()
                }))
                // Chronological subscriptions uploads grid
                .child(dynamic(|| {
                    let feed = store::video_subscriptions_feed();
                    if feed.is_empty() {
                        return view()
                            .p_6()
                            .gap_2p5()
                            .items_center()
                            .rounded(radius_card)
                            .bg(video_surface_card)
                            .border_1()
                            .border_color(glass_hairline)
                            .child(icon(IconKind::Tv, 28.0, move || theme().muted_foreground))
                            .child(
                                text("No uploads in your Subscriptions feed yet")
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || theme().foreground),
                            )
                            .child(
                                text("Subscribe to channels on Watch or Channel pages, or import a NewPipe JSON / OPML file.")
                                    .text_xs()
                                    .text_color(move || theme().muted_foreground),
                            )
                            .into_element();
                    }
                    let cols = video_grid_columns().max(1);
                    let mut rows: Vec<Vec<resonance_contract::VideoSummary>> = Vec::new();
                    let mut current: Vec<resonance_contract::VideoSummary> = Vec::new();
                    for item in feed {
                        current.push(item);
                        if current.len() == cols {
                            rows.push(current);
                            current = Vec::new();
                        }
                    }
                    if !current.is_empty() {
                        rows.push(current);
                    }
                    view()
                        .gap_5()
                        .children(rows.into_iter().map(move |row| {
                            let missing = cols.saturating_sub(row.len());
                            view()
                                .flex_row()
                                .items_start()
                                .gap_4()
                                .children(row.into_iter().map(video_card))
                                .children((0..missing).map(|_| view().flex_1().min_w(px(0.0))))
                        }))
                        .into_element()
                })),
        )
}
