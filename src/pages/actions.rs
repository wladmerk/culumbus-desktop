//! Global daemon actions (pause/resume and sync now) and the result banner helper.
use crate::api::Api;
use crate::model::allow::{allow_body, allow_result, confirm_word_ok};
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
        let (api, ui_w, action_ticks) = (api.clone(), ui.as_weak(), action_ticks.clone());
        ui.on_allow_deletes_confirm(move |link, account| {
            // the button is inert until the word matches; checked again here so a stray call never deletes
            let Some(ui) = ui_w.upgrade() else { return };
            if !confirm_word_ok(&ui.get_ad_input()) { return; }
            ui.set_ad_error("".into());
            // never send a request that could lift the guard for other links or accounts
            let body = match allow_body(&link, account as i64) {
                Ok(b) => b,
                Err(e) => { ui.set_ad_error(e.into()); return; }
            };
            ui.set_ad_busy(true);
            let (api, ui_w, action_ticks) = (api.clone(), ui_w.clone(), action_ticks.clone());
            std::thread::spawn(move || {
                let r = api.post_json("/api/sync", &body).map(|_| ());
                let (text, kind) = allow_result(r);
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = ui_w.upgrade() else { return };
                    ui.set_ad_busy(false);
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
