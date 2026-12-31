//! Settings and ignore-rules callback wiring and worker helpers.
use crate::api::Api;
use crate::model::apply::Request;
use crate::model::ignore;
use crate::model::settings::{conflict_value, copies_days_value};
use crate::pages::settings::{lang_code, SettingsState};
use crate::MainWindow;
use serde_json::Value;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc::Sender;
use std::sync::Arc;

/// Messages from settings worker threads to the UI thread.
pub(crate) enum SettingsMsg {
    Loaded { settings: Result<Value, String>, autostart: Result<Value, String>, ignore: Result<Value, String> },
    /// Answer of an ignore-rule change plus the fresh list; `clear` empties the new-rule field on success.
    IgnoreDone { result: Result<Value, String>, list: Result<Value, String>, clear: Option<String> },
    Checked { path: String, result: Result<Value, String> },
    Saved { key: String, value: String, result: Result<Value, String> },
}

/// Shows the settings state; `with_poll` also resets the interval field (not while the user types in it).
pub(crate) fn refresh_settings(ui: &MainWindow, st: &SettingsState, with_poll: bool) {
    ui.set_s_conflict(st.conflict_idx());
    ui.set_s_copies_days(st.copies_days_idx());
    if with_poll {
        ui.set_s_poll(st.settings.poll_interval.clone().into());
    }
    ui.set_s_lang(st.lang_idx());
    ui.set_s_tray(st.tray_on());
    ui.set_s_autostart(st.autostart);
    ui.set_s_update_check(st.update_check_on());
    ui.set_s_notice(st.notice.clone().into());
    ui.set_ign_defaults_on(st.ignore.defaults_on);
    ui.set_ign_defaults_n(st.ignore.defaults.len() as i32);
    ui.set_ign_busy(st.ign_busy);
    ui.set_ign_error(st.ign_error.clone().into());
    ui.set_ign_check(st.ign_check.clone().into());
    let same = {
        let m = ui.get_ign_rules();
        m.row_count() == st.ignore.rules.len() && st.ignore.rules.iter().enumerate().all(|(i, r)| m.row_data(i).is_some_and(|x| x.as_str() == r))
    };
    if !same {
        let rows: Vec<SharedString> = st.ignore.rules.iter().map(|r| r.as_str().into()).collect();
        ui.set_ign_rules(ModelRc::new(VecModel::from(rows)));
    }
}

/// Sends one ignore-rule change, then reloads the list, all in one worker thread.
fn spawn_ignore(ui: &MainWindow, api: &Arc<Api>, tx: &Sender<SettingsMsg>, st: &Rc<RefCell<SettingsState>>, req: Result<Request, String>, clear: Option<String>) {
    if st.borrow().ign_busy {
        return;
    }
    match req {
        Err(e) => st.borrow_mut().ign_error = e,
        Ok(req) => {
            {
                let mut s = st.borrow_mut();
                s.ign_busy = true;
                s.ign_error.clear();
            }
            let (api, tx) = (api.clone(), tx.clone());
            std::thread::spawn(move || {
                let result = api.post_json(&req.path, &req.body);
                let list = api.get("/api/ignore");
                let _ = tx.send(SettingsMsg::IgnoreDone { result, list, clear });
            });
        }
    }
    refresh_settings(ui, &st.borrow(), false);
}

/// Loads settings and autostart in one worker thread.
pub(crate) fn spawn_settings_load(api: &Arc<Api>, tx: &Sender<SettingsMsg>) {
    let (api, tx) = (api.clone(), tx.clone());
    std::thread::spawn(move || {
        let _ = tx.send(SettingsMsg::Loaded { settings: api.get("/api/settings"), autostart: api.get("/api/autostart"), ignore: api.get("/api/ignore") });
    });
}

/// Validates and sends one setting; a validation error is shown at once, the daemon answer comes through `tx`.
fn save_setting(ui: &MainWindow, api: &Arc<Api>, tx: &Sender<SettingsMsg>, st: &Rc<RefCell<SettingsState>>, key: &str, value: &str, req: Result<Request, String>) {
    match req {
        Err(e) => {
            st.borrow_mut().failed(&e);
            refresh_settings(ui, &st.borrow(), false);
        }
        Ok(req) => {
            let (api, tx, key, value) = (api.clone(), tx.clone(), key.to_string(), value.to_string());
            std::thread::spawn(move || {
                let result = api.post_json(&req.path, &req.body);
                let _ = tx.send(SettingsMsg::Saved { key, value, result });
            });
        }
    }
}

/// Connects settings and ignore-rules callbacks on the main window.
pub(crate) fn connect(
    ui: &MainWindow,
    api: &Arc<Api>,
    settings: &Rc<RefCell<SettingsState>>,
    stx: &Sender<SettingsMsg>,
) {
    {
        let (api, ui_w, st, stx) = (api.clone(), ui.as_weak(), settings.clone(), stx.clone());
        ui.on_settings_set_conflict(move |i| {
            let Some(ui) = ui_w.upgrade() else { return };
            let v = conflict_value(i);
            let req = st.borrow().set_request("conflict", v);
            save_setting(&ui, &api, &stx, &st, "conflict", v, req);
        });
    }
    {
        let (api, ui_w, st, stx) = (api.clone(), ui.as_weak(), settings.clone(), stx.clone());
        ui.on_settings_set_copies_days(move |i| {
            let Some(ui) = ui_w.upgrade() else { return };
            let v = copies_days_value(i);
            let req = st.borrow().set_request("copies-keep-days", v);
            save_setting(&ui, &api, &stx, &st, "copies-keep-days", v, req);
        });
    }
    {
        let (api, ui_w, st, stx) = (api.clone(), ui.as_weak(), settings.clone(), stx.clone());
        ui.on_settings_set_poll(move |text| {
            let Some(ui) = ui_w.upgrade() else { return };
            let v = text.trim().to_string();
            let req = st.borrow().set_request("poll-interval", &v);
            save_setting(&ui, &api, &stx, &st, "poll-interval", &v, req);
        });
    }
    {
        let (api, ui_w, st, stx) = (api.clone(), ui.as_weak(), settings.clone(), stx.clone());
        ui.on_settings_set_lang(move |i| {
            let Some(ui) = ui_w.upgrade() else { return };
            let v = lang_code(i);
            let req = st.borrow().set_request("lang", v);
            save_setting(&ui, &api, &stx, &st, "lang", v, req);
        });
    }
    {
        let (api, ui_w, st, stx) = (api.clone(), ui.as_weak(), settings.clone(), stx.clone());
        ui.on_settings_set_tray(move |on| {
            let Some(ui) = ui_w.upgrade() else { return };
            let v = if on { "on" } else { "off" };
            let req = st.borrow().set_request("tray", v);
            save_setting(&ui, &api, &stx, &st, "tray", v, req);
        });
    }
    {
        let (api, ui_w, st, stx) = (api.clone(), ui.as_weak(), settings.clone(), stx.clone());
        ui.on_settings_set_update_check(move |on| {
            let Some(ui) = ui_w.upgrade() else { return };
            let v = if on { "on" } else { "off" };
            let req = st.borrow().set_request("update-check", v);
            save_setting(&ui, &api, &stx, &st, "update-check", v, req);
        });
    }
    {
        let (api, ui_w, st, stx) = (api.clone(), ui.as_weak(), settings.clone(), stx.clone());
        ui.on_settings_set_autostart(move |on| {
            let Some(ui) = ui_w.upgrade() else { return };
            let v = if on { "on" } else { "off" };
            save_setting(&ui, &api, &stx, &st, "autostart", v, Ok(SettingsState::autostart_request(on)));
        });
    }
    {
        let (api, ui_w, st, stx) = (api.clone(), ui.as_weak(), settings.clone(), stx.clone());
        ui.on_ignore_add(move |t| {
            let Some(ui) = ui_w.upgrade() else { return };
            spawn_ignore(&ui, &api, &stx, &st, ignore::add_request(&t), Some(t.trim().to_string()));
        });
    }
    {
        let (api, ui_w, st, stx) = (api.clone(), ui.as_weak(), settings.clone(), stx.clone());
        ui.on_ignore_remove(move |t| {
            let Some(ui) = ui_w.upgrade() else { return };
            spawn_ignore(&ui, &api, &stx, &st, Ok(ignore::remove_request(&t)), None);
        });
    }
    {
        let (api, ui_w, st, stx) = (api.clone(), ui.as_weak(), settings.clone(), stx.clone());
        ui.on_ignore_defaults(move |on| {
            let Some(ui) = ui_w.upgrade() else { return };
            spawn_ignore(&ui, &api, &stx, &st, Ok(ignore::defaults_request(on)), None);
        });
    }
    {
        let (api, ui_w, st, stx) = (api.clone(), ui.as_weak(), settings.clone(), stx.clone());
        ui.on_ignore_check(move |t| {
            let Some(ui) = ui_w.upgrade() else { return };
            let Some(q) = ignore::check_query(&t) else {
                st.borrow_mut().ign_check = "Введите путь".into();
                refresh_settings(&ui, &st.borrow(), false);
                return;
            };
            let (api, tx, path) = (api.clone(), stx.clone(), t.trim().to_string());
            std::thread::spawn(move || {
                let _ = tx.send(SettingsMsg::Checked { path, result: api.get(&q) });
            });
        });
    }
}
