//! Listen together Screen matching `ytm-rs` (`05_listen_together_1.png`):
//! - Bold `Listen together` heading + friendly sync explanation
//! - `Start a jam` translucent glass card: `Your name` row + hairline divider + `Host a jam` row with white `Start` pill
//! - `Join a jam` translucent glass card: uppercase `ABC234` code input + white `Join` pill
//! - Plus optional `Radio Mix` quick action and full active-room controls when hosting/joined
//!
//! Zero raw color literals — 100% semantic `theme.json` & `src/ui/tokens` tokens.

use std::sync::Arc;

use nsh_base::{button, input, theme};
use nsh_core::prelude::*;
use resonance_contract::{QueuePermission, RoomRole};
use resonance_core::rooms::RoomStateSnapshot;

use crate::ui::controls::{
    confirm_destructive, glass_pill_button, hero_pill_button, mark_pointer_interaction,
    secondary_button, set_text_input_focused, ui_press_ms, ui_press_scale,
};
use crate::ui::icons::{IconKind, icon};
use crate::ui::tokens::{
    MOBILE_MIN_TOUCH_TARGET, PROSE_MAX_WIDTH, color_destructive_foreground, frosted_settings_card,
    glass_hairline, is_desktop_layout, pill_glass_hover, pill_glass_surface, radius_card,
    radius_pill,
};

#[derive(Clone)]
pub struct ListenTogetherCallbacks {
    pub on_create_room: Arc<dyn Fn(String, String)>,
    pub on_join_room: Arc<dyn Fn(String, String, String)>,
    pub on_leave_room: Arc<dyn Fn()>,
    pub on_start_local_radio: Arc<dyn Fn()>,
    pub on_vote_skip: Arc<dyn Fn()>,
    pub on_send_reaction: Arc<dyn Fn(String)>,
    pub on_kick_participant: Arc<dyn Fn(String)>,
    pub on_transfer_host: Arc<dyn Fn(String)>,
    pub on_copy_invite: Arc<dyn Fn(String)>,
    pub on_suggest_current_track: Arc<dyn Fn()>,
    pub on_remove_queue_track: Arc<dyn Fn(usize)>,
    pub on_move_queue_track: Arc<dyn Fn(usize, usize)>,
    pub on_set_queue_permission: Arc<dyn Fn(QueuePermission)>,
}

impl Default for ListenTogetherCallbacks {
    fn default() -> Self {
        Self {
            on_create_room: Arc::new(|_, _| {}),
            on_join_room: Arc::new(|_, _, _| {}),
            on_leave_room: Arc::new(|| {}),
            on_start_local_radio: Arc::new(|| {}),
            on_vote_skip: Arc::new(|| {}),
            on_send_reaction: Arc::new(|_| {}),
            on_kick_participant: Arc::new(|_| {}),
            on_transfer_host: Arc::new(|_| {}),
            on_copy_invite: Arc::new(|_| {}),
            on_suggest_current_track: Arc::new(|| {}),
            on_remove_queue_track: Arc::new(|_| {}),
            on_move_queue_track: Arc::new(|_, _| {}),
            on_set_queue_permission: Arc::new(|_| {}),
        }
    }
}

pub fn listen_together_screen(
    room_snapshot: Signal<Option<RoomStateSnapshot>>,
    local_track_warning: Signal<Option<String>>,
    cb: ListenTogetherCallbacks,
) -> impl IntoElement {
    let default_relay = std::env::var("RAAG_ROOM_RELAY_URL")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "https://relay.raag.audio".to_owned());
    let relay_url_draft = signal(default_relay);
    let display_name_draft = signal(String::from("Listener"));
    let join_code_draft = signal(String::new());
    let show_relay_field = signal(false);
    let reaction_pops = [
        animated_value(1.0),
        animated_value(1.0),
        animated_value(1.0),
        animated_value(1.0),
    ];
    let desktop = is_desktop_layout();

    let cb_create = Arc::clone(&cb.on_create_room);
    let cb_join = Arc::clone(&cb.on_join_room);
    let cb_leave = Arc::clone(&cb.on_leave_room);
    let cb_radio = Arc::clone(&cb.on_start_local_radio);
    let cb_vote_skip = Arc::clone(&cb.on_vote_skip);
    let cb_reaction = Arc::clone(&cb.on_send_reaction);
    let cb_kick = Arc::clone(&cb.on_kick_participant);
    let cb_transfer = Arc::clone(&cb.on_transfer_host);
    let cb_copy = Arc::clone(&cb.on_copy_invite);
    let cb_suggest = Arc::clone(&cb.on_suggest_current_track);
    let cb_remove_q = Arc::clone(&cb.on_remove_queue_track);
    let cb_move_q = Arc::clone(&cb.on_move_queue_track);
    let cb_set_perm = Arc::clone(&cb.on_set_queue_permission);

    scroll()
        .flex_1()
        .min_h(px(0.0))
        .pb_safe_area()
        .child(
            view()
                .test_id("listen-together-screen")
                .w_full()
                .max_w(px(760.0))
                .p_4()
                .when(desktop, |v| v.px_8().py_6())
                .gap_6()
                // Header matching 05_listen_together_1.png
                .child(
                    view()
                        .gap_1p5()
                        .child(
                            text("Listen together")
                                .when(desktop, |t| t.text_3xl())
                                .when(!desktop, |t| t.text_2xl())
                                .font_weight(FontWeight::BOLD)
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            text("Start a jam and friends hear what you play at the same moment. Everyone listens in sync on their own device, and anyone can queue songs.")
                                .max_w(px(PROSE_MAX_WIDTH))
                                .text_sm()
                                .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(dynamic(move || {
                    if let Some(snap) = room_snapshot.get() {
                        let cb_l_inner = Arc::clone(&cb_leave);
                        let cb_vs_inner = Arc::clone(&cb_vote_skip);
                        let cb_rx_inner = Arc::clone(&cb_reaction);
                        let cb_k_inner = Arc::clone(&cb_kick);
                        let cb_tr_inner = Arc::clone(&cb_transfer);
                        let cb_cp_inner = Arc::clone(&cb_copy);
                        let cb_suggest_inner = Arc::clone(&cb_suggest);
                        let cb_remove_q_inner = Arc::clone(&cb_remove_q);
                        let cb_move_q_inner = Arc::clone(&cb_move_q);
                        let cb_set_perm_inner = Arc::clone(&cb_set_perm);
                        let room_code_copy = snap.room_code.clone();
                        let is_host = snap.role == RoomRole::Host;
                        let current_perm = snap.queue_permission;
                        let can_edit_queue =
                            is_host || current_perm == QueuePermission::GuestsCanAdd;
                        let role_label = match snap.role {
                            RoomRole::Host => "Host",
                            RoomRole::Guest => "Guest",
                        };
                        let perm_label = match current_perm {
                            QueuePermission::GuestsCanAdd => "Queue: Guests can edit",
                            QueuePermission::HostOnly => "Queue: Host only",
                        };
                        let next_perm = match current_perm {
                            QueuePermission::GuestsCanAdd => QueuePermission::HostOnly,
                            QueuePermission::HostOnly => QueuePermission::GuestsCanAdd,
                        };
                        let track_label = snap
                            .playback
                            .current_track
                            .as_ref()
                            .map(|t| format!("{} — {}", t.title, t.artist))
                            .unwrap_or_else(|| "No track playing".to_owned());
                        let warning = local_track_warning.get();

                        view()
                            .p_5()
                            .gap_4()
                            .rounded(radius_card)
                            .bg(frosted_settings_card)
                            .border_1()
                            .border_color(glass_hairline)
                            .child(
                                view()
                                    .flex_row()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        view()
                                            .gap_1()
                                            .child(
                                                text(format!("Jam {}", snap.room_code))
                                                    .text_xl()
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(move || theme().foreground),
                                            )
                                            .child(
                                                text(format!("{role_label} • In sync"))
                                                    .text_xs()
                                                    .text_color(move || theme().muted_foreground),
                                            ),
                                    )
                                    .child(
                                        view()
                                            .flex_row()
                                            .flex_wrap()
                                            .gap_2()
                                            .when(is_host, |row| {
                                                let cb_perm = Arc::clone(&cb_set_perm_inner);
                                                row.child(glass_pill_button(
                                                    perm_label,
                                                    None,
                                                    move || cb_perm(next_perm),
                                                ))
                                            })
                                            .child(glass_pill_button("Copy invite", None, move || {
                                                cb_cp_inner(room_code_copy.clone())
                                            }))
                                            .child(glass_pill_button("Leave jam", None, move || {
                                                cb_l_inner()
                                            })),
                                    ),
                            )
                            .when_some(warning, |v, msg| {
                                v.child(
                                    view()
                                        .p_3()
                                        .rounded(radius_card)
                                        .bg(move || theme().destructive)
                                        .child(
                                            text(msg)
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(color_destructive_foreground),
                                        ),
                                )
                            })
                            .child(
                                view()
                                    .p_3()
                                    .gap_3()
                                    .rounded(radius_card)
                                    .bg(pill_glass_surface)
                                    .child(
                                        text(format!("Now syncing: {track_label}"))
                                            .text_sm()
                                            .text_color(move || theme().foreground),
                                    )
                                    .child(
                                        view()
                                            .flex_row()
                                            .flex_wrap()
                                            .items_center()
                                            .gap_2()
                                            .child(secondary_button("Vote Skip", move || {
                                                cb_vs_inner()
                                            }))
                                            .children(
                                                [
                                                    ("🔥", "Send fire reaction"),
                                                    ("❤️", "Send heart reaction"),
                                                    ("🎧", "Send headphones reaction"),
                                                    ("✨", "Send sparkle reaction"),
                                                ]
                                                .into_iter()
                                                .enumerate()
                                                .map(|(idx, (emoji, a11y))| {
                                                    let cb_e = Arc::clone(&cb_rx_inner);
                                                    let label = emoji.to_owned();
                                                    let pop_scale = reaction_pops[idx];
                                                    button()
                                                        .accessibility_label(a11y)
                                                        .min_w(px(MOBILE_MIN_TOUCH_TARGET))
                                                        .min_h(px(MOBILE_MIN_TOUCH_TARGET))
                                                        .px_3()
                                                        .items_center()
                                                        .justify_center()
                                                        .rounded(radius_pill)
                                                        .bg(pill_glass_surface)
                                                        .border_1()
                                                        .border_color(glass_hairline)
                                                        .transition()
                                                        .duration(ui_press_ms)
                                                        .ease_out()
                                                        .hover(|s| s.bg(pill_glass_hover))
                                                        .active(|s| {
                                                            s.scale(ui_press_scale).opacity(0.84)
                                                        })
                                                        .focus_visible(|s| {
                                                            s.outline(px(2.0)).outline_color(
                                                                move || theme().ring,
                                                            )
                                                        })
                                                        .on_press_down(mark_pointer_interaction)
                                                        .on_press(move || {
                                                            if !crate::store::reduced_motion() {
                                                                pop_scale.set(1.22);
                                                                pop_scale.spring(
                                                                    1.0,
                                                                    Spring::default(),
                                                                );
                                                            }
                                                            cb_e(label.clone());
                                                        })
                                                        .child(
                                                            view().bind_scale(&pop_scale).child(
                                                                text(emoji).text_sm().text_color(
                                                                    move || theme().foreground,
                                                                ),
                                                            ),
                                                        )
                                                }),
                                            ),
                                    ),
                            )
                            .when(!snap.playback.queue.is_empty() || can_edit_queue, |v| {
                                let queue_len = snap.playback.queue.len();
                                let cb_add = Arc::clone(&cb_suggest_inner);
                                v.child(
                                    view()
                                        .gap_2()
                                        .child(
                                            view()
                                                .flex_row()
                                                .flex_wrap()
                                                .items_center()
                                                .justify_between()
                                                .gap_2()
                                                .child(
                                                    text(format!("Up Next ({queue_len})"))
                                                        .text_sm()
                                                        .tabular_nums()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(move || theme().foreground),
                                                )
                                                .when(can_edit_queue, |row| {
                                                    row.child(secondary_button(
                                                        "+ Add current track",
                                                        move || cb_add(),
                                                    ))
                                                }),
                                        )
                                        .when(snap.playback.queue.is_empty(), |box_v| {
                                            box_v.child(
                                                text("Queue is empty — add the current track or suggest songs together.")
                                                    .text_xs()
                                                    .text_color(move || theme().muted_foreground),
                                            )
                                        })
                                        .children(snap.playback.queue.iter().enumerate().map(
                                            |(idx, q)| {
                                                let cb_up = Arc::clone(&cb_move_q_inner);
                                                let cb_down = Arc::clone(&cb_move_q_inner);
                                                let cb_rm = Arc::clone(&cb_remove_q_inner);
                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap_2()
                                                    .px_3()
                                                    .py_1p5()
                                                    .rounded(radius_card)
                                                    .bg(pill_glass_surface)
                                                    .child(
                                                        text(format!(
                                                            "{}. {} — {}",
                                                            idx + 1,
                                                            q.title,
                                                            q.artist
                                                        ))
                                                        .flex_1()
                                                        .min_w(px(0.0))
                                                        .number_of_lines(1)
                                                        .text_xs()
                                                        .tabular_nums()
                                                        .text_color(move || theme().foreground),
                                                    )
                                                    .when(can_edit_queue, |row| {
                                                        row.child(
                                                            view()
                                                                .flex_row()
                                                                .items_center()
                                                                .flex_shrink_0()
                                                                .when(idx > 0, |acts| {
                                                                    acts.child(
                                                                        room_queue_icon_button(
                                                                            IconKind::ArrowUp,
                                                                            "Move track up in jam queue",
                                                                            move || theme().foreground,
                                                                            move || {
                                                                                cb_up(idx, idx - 1)
                                                                            },
                                                                        ),
                                                                    )
                                                                })
                                                                .when(idx + 1 < queue_len, |acts| {
                                                                    acts.child(
                                                                        room_queue_icon_button(
                                                                            IconKind::ArrowDown,
                                                                            "Move track down in jam queue",
                                                                            move || theme().foreground,
                                                                            move || {
                                                                                cb_down(
                                                                                    idx,
                                                                                    idx + 1,
                                                                                )
                                                                            },
                                                                        ),
                                                                    )
                                                                })
                                                                .child(room_queue_icon_button(
                                                                    IconKind::Close,
                                                                    "Remove track from jam queue",
                                                                    move || theme().destructive,
                                                                    move || cb_rm(idx),
                                                                )),
                                                        )
                                                    })
                                            },
                                        )),
                                )
                            })
                            .child(
                                view()
                                    .gap_2()
                                    .child(
                                        text(format!(
                                            "Participants ({})",
                                            snap.participants.len()
                                        ))
                                        .text_sm()
                                        .tabular_nums()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || theme().foreground),
                                    )
                                    .children(snap.participants.iter().map(|p| {
                                        let badge = match p.role {
                                            RoomRole::Host => "Host",
                                            RoomRole::Guest => "Guest",
                                        };
                                        let peer_id = p.peer_id.clone();
                                        let peer_id_kick = p.peer_id.clone();
                                        let display_name_tr = p.display_name.clone();
                                        let display_name_kick = p.display_name.clone();
                                        let can_manage = is_host && p.role == RoomRole::Guest;
                                        let cb_tr_p = Arc::clone(&cb_tr_inner);
                                        let cb_k_p = Arc::clone(&cb_k_inner);
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
                                            .py_1()
                                            .child(
                                                text(format!("{} ({badge})", p.display_name))
                                                    .text_sm()
                                                    .text_color(move || theme().foreground),
                                            )
                                            .when(can_manage, |row| {
                                                row.child(
                                                    view()
                                                        .flex_row()
                                                        .gap_2()
                                                        .child(secondary_button(
                                                            "Make Host",
                                                            move || {
                                                                let cb = Arc::clone(&cb_tr_p);
                                                                let id = peer_id.clone();
                                                                let name = display_name_tr.clone();
                                                                confirm_destructive(
                                                                    "Transfer host control?",
                                                                    format!(
                                                                        "Make {name} the jam host? You will become a guest."
                                                                    ),
                                                                    "Transfer Host",
                                                                    move || cb(id),
                                                                );
                                                            },
                                                        ))
                                                        .child(secondary_button(
                                                            "Kick",
                                                            move || {
                                                                let cb = Arc::clone(&cb_k_p);
                                                                let id = peer_id_kick.clone();
                                                                let name =
                                                                    display_name_kick.clone();
                                                                confirm_destructive(
                                                                    "Remove participant?",
                                                                    format!(
                                                                        "Remove {name} from this Listen together jam?"
                                                                    ),
                                                                    "Remove",
                                                                    move || cb(id),
                                                                );
                                                            },
                                                        )),
                                                )
                                            })
                                    })),
                            )
                            .into_element()
                    } else {
                        let cb_c_inner = Arc::clone(&cb_create);
                        let cb_j_inner = Arc::clone(&cb_join);
                        let cb_r_inner = Arc::clone(&cb_radio);

                        view()
                            .gap_6()
                            // Section 1: Start a jam (matches 05_listen_together_1.png)
                            .child(
                                view()
                                    .gap_3()
                                    .child(
                                        text("Start a jam")
                                            .text_base()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(move || theme().foreground),
                                    )
                                    .child(
                                        view()
                                            .p_5()
                                            .gap_4()
                                            .rounded(radius_card)
                                            .bg(frosted_settings_card)
                                            .border_1()
                                            .border_color(glass_hairline)
                                            // Row 1: Your name
                                            .child(
                                                view()
                                                    .when(desktop, |v| {
                                                        v.flex_row()
                                                            .items_center()
                                                            .justify_between()
                                                            .gap_4()
                                                    })
                                                    .when(!desktop, |v| v.gap_2p5())
                                                    .child(
                                                        view()
                                                            .flex_1()
                                                            .min_w(px(0.0))
                                                            .gap_0p5()
                                                            .child(
                                                                text("Your name")
                                                                    .text_sm()
                                                                    .font_weight(
                                                                        FontWeight::SEMIBOLD,
                                                                    )
                                                                    .text_color(move || {
                                                                        theme().foreground
                                                                    }),
                                                            )
                                                            .child(
                                                                text("What others in the jam see.")
                                                                    .text_xs()
                                                                    .text_color(move || {
                                                                        theme().muted_foreground
                                                                    }),
                                                            ),
                                                    )
                                                    .child(
                                                        input()
                                                            .test_id("room-display-name-input")
                                                            .value(move || display_name_draft.get())
                                                            .on_change(move |v: &str| {
                                                                display_name_draft
                                                                    .set(v.to_owned())
                                                            })
                                                            .on_focus(|| {
                                                                set_text_input_focused(true)
                                                            })
                                                            .on_blur(|| {
                                                                set_text_input_focused(false)
                                                            })
                                                            .placeholder("Your name")
                                                            .placeholder_color(|| {
                                                                color(theme().muted_foreground)
                                                            })
                                                            .caret_color(|| color(theme().primary))
                                                            .when(desktop, |i| i.w(px(210.0)))
                                                            .when(!desktop, |i| i.w_full())
                                                            .min_h(px(if desktop {
                                                                38.0
                                                            } else {
                                                                MOBILE_MIN_TOUCH_TARGET
                                                            }))
                                                            .px_3p5()
                                                            .text_sm()
                                                            .text_color(move || theme().foreground)
                                                            .bg(pill_glass_surface)
                                                            .rounded(move || theme().radius)
                                                            .border_1()
                                                            .border_color(move || theme().input)
                                                            .focus(|s| {
                                                                s.border_color(move || theme().ring)
                                                            }),
                                                    ),
                                            )
                                            // Hairline divider
                                            .child(view().w_full().h(px(1.0)).bg(glass_hairline))
                                            // Row 2: Host a jam + Start pill
                                            .child(
                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap_4()
                                                    .child(
                                                        view()
                                                            .flex_1()
                                                            .min_w(px(0.0))
                                                            .gap_0p5()
                                                            .child(
                                                                text("Host a jam")
                                                                    .text_sm()
                                                                    .font_weight(
                                                                        FontWeight::SEMIBOLD,
                                                                    )
                                                                    .text_color(move || {
                                                                        theme().foreground
                                                                    }),
                                                            )
                                                            .child(
                                                                text("You get a code and a link to share. You control playback.")
                                                                    .text_xs()
                                                                    .text_color(move || {
                                                                        theme().muted_foreground
                                                                    }),
                                                            ),
                                                    )
                                                    .child(hero_pill_button(
                                                        "Start",
                                                        Some(IconKind::ListenTogether),
                                                        move || {
                                                            cb_c_inner(
                                                                relay_url_draft.get(),
                                                                display_name_draft.get(),
                                                            );
                                                        },
                                                    )),
                                            )
                                            // Optional collapsible Relay server URL
                                            .child(when(
                                                move || show_relay_field.get(),
                                                move || {
                                                    view()
                                                        .pt_2()
                                                        .border_t_1()
                                                        .border_color(glass_hairline)
                                                        .gap_1p5()
                                                        .child(
                                                            text("Relay server URL")
                                                                .text_xs()
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(move || {
                                                                    theme().muted_foreground
                                                                }),
                                                        )
                                                        .child(
                                                            input()
                                                                .test_id("room-relay-url-input")
                                                                .value(move || {
                                                                    relay_url_draft.get()
                                                                })
                                                                .on_change(move |v: &str| {
                                                                    relay_url_draft
                                                                        .set(v.to_owned())
                                                                })
                                                                .on_focus(|| {
                                                                    set_text_input_focused(true)
                                                                })
                                                                .on_blur(|| {
                                                                    set_text_input_focused(false)
                                                                })
                                                                .placeholder(
                                                                    "https://relay.raag.audio",
                                                                )
                                                                .placeholder_color(|| {
                                                                    color(
                                                                        theme().muted_foreground,
                                                                    )
                                                                })
                                                                .caret_color(|| {
                                                                    color(theme().primary)
                                                                })
                                                                .w_full()
                                                                .min_h(px(MOBILE_MIN_TOUCH_TARGET))
                                                                .px_3()
                                                                .text_xs()
                                                                .text_color(move || {
                                                                    theme().foreground
                                                                })
                                                                .bg(pill_glass_surface)
                                                                .rounded(move || theme().radius)
                                                                .border_1()
                                                                .border_color(move || theme().input)
                                                                .focus(|s| {
                                                                    s.border_color(move || {
                                                                        theme().ring
                                                                    })
                                                                }),
                                                        )
                                                },
                                            )),
                                    ),
                            )
                            // Section 2: Join a jam (matches 05_listen_together_1.png)
                            .child(
                                view()
                                    .gap_3()
                                    .child(
                                        text("Join a jam")
                                            .text_base()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(move || theme().foreground),
                                    )
                                    .child(
                                        view()
                                            .p_5()
                                            .gap_3()
                                            .rounded(radius_card)
                                            .bg(frosted_settings_card)
                                            .border_1()
                                            .border_color(glass_hairline)
                                            .child(
                                                text("Type the code from the host, or open the link they shared.")
                                                    .text_xs()
                                                    .text_color(move || theme().muted_foreground),
                                            )
                                            .child(
                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap_3()
                                                    .child(
                                                        input()
                                                            .test_id("room-join-code-input")
                                                            .value(move || join_code_draft.get())
                                                            .on_change(move |v: &str| {
                                                                join_code_draft
                                                                    .set(v.to_uppercase())
                                                            })
                                                            .on_focus(|| {
                                                                set_text_input_focused(true)
                                                            })
                                                            .on_blur(|| {
                                                                set_text_input_focused(false)
                                                            })
                                                            .placeholder("ABC234")
                                                            .placeholder_color(|| {
                                                                color(theme().muted_foreground)
                                                            })
                                                            .caret_color(|| color(theme().primary))
                                                            .flex_1()
                                                            .min_w(px(0.0))
                                                            .min_h(px(if desktop {
                                                                40.0
                                                            } else {
                                                                MOBILE_MIN_TOUCH_TARGET
                                                            }))
                                                            .px_3p5()
                                                            .text_sm()
                                                            .text_color(move || theme().foreground)
                                                            .bg(pill_glass_surface)
                                                            .rounded(move || theme().radius)
                                                            .border_1()
                                                            .border_color(move || theme().input)
                                                            .focus(|s| {
                                                                s.border_color(move || theme().ring)
                                                            }),
                                                    )
                                                    .child(hero_pill_button("Join", None, move || {
                                                        cb_j_inner(
                                                            relay_url_draft.get(),
                                                            join_code_draft.get(),
                                                            display_name_draft.get(),
                                                        );
                                                    })),
                                            ),
                                    ),
                            )
                            // Subtle footer utility row: Instant Radio Mix + Relay config toggle
                            .child(
                                view()
                                    .flex_row()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .gap_3()
                                    .child(glass_pill_button(
                                        "Start Radio Mix",
                                        Some(IconKind::Radio),
                                        move || cb_r_inner(),
                                    ))
                                    .child(glass_pill_button(
                                        move || {
                                            if show_relay_field.get() {
                                                SharedString::from("Hide relay server")
                                            } else {
                                                SharedString::from("Custom relay server")
                                            }
                                        },
                                        None,
                                        move || {
                                            show_relay_field
                                                .set(!show_relay_field.get_untracked());
                                        },
                                    )),
                            )
                            .into_element()
                    }
                })),
        )
}

fn room_queue_icon_button(
    kind: IconKind,
    a11y_label: &'static str,
    color_fn: impl Fn() -> AdaptiveColor + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .accessibility_label(a11y_label)
        .w(px(MOBILE_MIN_TOUCH_TARGET))
        .h(px(MOBILE_MIN_TOUCH_TARGET))
        .items_center()
        .justify_center()
        .rounded_full()
        .hover(|s| s.bg(pill_glass_hover))
        .active(|s| s.opacity(0.72))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .on_press(on_press)
        .child(icon(kind, 15.0, color_fn))
}
