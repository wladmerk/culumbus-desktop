//! Global daemon actions (pause/resume and sync now) and the result banner helper.
use crate::api::Api;
use crate::model::allow::{confirm_word_ok, guards, with_dialog, Sent, Snapshot};
use crate::model::status::{action_ok_ticks, action_result, sync_result};
use crate::MainWindow;
use slint::ComponentHandle;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

/// Puts the result of a fire-and-forget request into the banner (kind 0 ok, 1 warning, 2 error).
/// An empty text clears it; only a success message gets an auto-hide countdown.
pub(crate) fn show_action_result(ui_w: slint::Weak<MainWindow>, ticks: Arc<AtomicU32>, text: String, kind: i32) {
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(ui) = ui_w.upgrade() {
            ui.set_action_kind(kind);
            ticks.store(action_ok_ticks(&text, kind), Ordering::Relaxed);
            ui.set_action_error(text.into());
        }
    });
}

/// Connects global pause/resume and sync-now callbacks on the main window.
pub fn connect(ui: &MainWindow, api: &Arc<Api>, action_ticks: &Arc<AtomicU32>) {
    {
        let (api, ui_w, action_ticks) = (api.clone(), ui.as_weak(), action_ticks.clone());
        ui.on_toggle_pause(move || {
            let paused = ui_w.unwrap().get_paused();
            let (api, ui_w, action_ticks) = (api.clone(), ui_w.clone(), action_ticks.clone());
            std::thread::spawn(move || {
                let r = api.post(if paused { "/api/resume" } else { "/api/pause" });
                let (text, kind) = action_result(r);
                show_action_result(ui_w, action_ticks, text, kind);
            });
        });
    }
    {
        let (ui_w, action_ticks) = (ui.as_weak(), action_ticks.clone());
        ui.on_update_now(move || {
            // the terminal opens in its own process; a missing terminal is reported in the banner
            if let Err(e) = crate::terminal::launch_update() {
                show_action_result(ui_w.clone(), action_ticks.clone(), e, 2);
            }
        });
    }
    {
        let (api, ui_w, action_ticks) = (api.clone(), ui.as_weak(), action_ticks.clone());
        ui.on_sync_now(move || {
            let (api, ui_w, action_ticks) = (api.clone(), ui_w.clone(), action_ticks.clone());
            std::thread::spawn(move || {
                let r = api.post("/api/sync");
                let (text, kind) = sync_result(r);
                show_action_result(ui_w, action_ticks, text, kind);
            });
        });
    }
    {
        // opening the dialog freezes the list: only these links are shown and sent
        let ui_w = ui.as_weak();
        ui.on_allow_deletes_open(move || {
            let Some(ui) = ui_w.upgrade() else { return };
            let lines = with_dialog(|d| {
                *d = Snapshot::open(&guards());
                d.lines()
            });
            ui.set_ad_list(lines.into());
            ui.set_ad_stale(false);
            ui.set_ad_input("".into());
            ui.set_ad_error("".into());
            ui.set_ad_open(true);
        });
    }
    {
        let (api, ui_w, action_ticks) = (api.clone(), ui.as_weak(), action_ticks.clone());
        ui.on_allow_deletes_confirm(move || {
            // the button is inert until the word matches; checked again here so a stray call never deletes
            let Some(ui) = ui_w.upgrade() else { return };
            if !confirm_word_ok(&ui.get_ad_input()) { return; }
            ui.set_ad_error("".into());
            // one request per link of the snapshot; never a request that could lift the guard for other links or accounts
            let bodies = with_dialog(|d| if d.stale(&guards()) { Err("Список изменился, закройте и откройте диалог заново".to_string()) } else { d.bodies() });
            let bodies = match bodies {
                Ok(b) if !b.is_empty() => b,
                Ok(_) => {
                    let t = with_dialog(|d| if d.items.iter().any(|(_, s)| *s == Sent::Paused) { d.result().0 } else { "Нет связей для отправки".to_string() });
                    ui.set_ad_error(t.into());
                    return;
                }
                Err(e) => { ui.set_ad_error(e.into()); return; }
            };
            ui.set_ad_busy(true);
            let (api, ui_w, action_ticks) = (api.clone(), ui_w.clone(), action_ticks.clone());
            std::thread::spawn(move || {
                for (i, b) in &bodies {
                    let r = api.post_json("/api/sync", b).map(|_| ());
                    with_dialog(|d| d.record(*i, r));
                }
                let ((text, kind), lines) = with_dialog(|d| (d.result(), d.lines()));
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = ui_w.upgrade() else { return };
                    ui.set_ad_busy(false);
                    ui.set_ad_list(lines.into());
                    if kind == 0 {
                        ui.set_ad_open(false);
                        ui.set_ad_input("".into());
                        show_action_result(ui.as_weak(), action_ticks, text, kind);
                    } else {
                        ui.set_ad_error(text.into());
                    }
                });
            });
        });
    }
    ui.on_ad_word_ok(|t| confirm_word_ok(&t));
}
