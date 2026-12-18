//! Report page callback wiring and helpers.
use crate::api::Api;
use crate::model::apply::Request;
use crate::model::report::ReportState;
use crate::MainWindow;
use serde_json::Value;
use slint::ComponentHandle;
use std::{cell::RefCell, rc::Rc, sync::{mpsc::Sender, Arc}};

/// Messages from report worker threads to the UI thread.
pub(crate) enum ReportMsg {
    Built(u64, Result<Value, String>),
    Done { what: &'static str, result: Result<Value, String> },
}

/// Milliseconds on a process-wide monotonic clock (debounce of the report form).
pub(crate) fn now_ms() -> u64 {
    static T0: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    T0.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64
}

pub(crate) fn refresh_report(ui: &MainWindow, st: &ReportState) {
    ui.set_rp_loading(st.loading);
    ui.set_rp_error(st.error.clone().into());
    ui.set_rp_preview(st.preview().into());
    ui.set_rp_ready(st.ready());
    ui.set_rp_hide_names(st.hide_names);
    ui.set_rp_busy(st.busy);
    ui.set_rp_result(st.result.clone().into());
    ui.set_rp_action_error(st.action_error.clone().into());
}

/// Runs one report request (save or open) in a worker thread.
fn spawn_report_action(api: &Arc<Api>, tx: &Sender<ReportMsg>, what: &'static str, req: Request) {
    let (api, tx) = (api.clone(), tx.clone());
    std::thread::spawn(move || {
        let _ = tx.send(ReportMsg::Done { what, result: api.post_json(&req.path, &req.body) });
    });
}

/// Connects report page callbacks on the main window.
pub(crate) fn connect(
    ui: &MainWindow,
    api: &Arc<Api>,
    report: &Rc<RefCell<ReportState>>,
    rptx: &Sender<ReportMsg>,
) {
    {
        let (ui_w, st) = (ui.as_weak(), report.clone());
        ui.on_report_note_edited(move |t| {
            let Some(ui) = ui_w.upgrade() else { return };
            st.borrow_mut().set_note(t.as_str(), now_ms());
            refresh_report(&ui, &st.borrow());
        });
    }
    {
        let (ui_w, st) = (ui.as_weak(), report.clone());
        ui.on_report_hide_names(move |on| {
            let Some(ui) = ui_w.upgrade() else { return };
            st.borrow_mut().set_hide_names(on, now_ms());
            refresh_report(&ui, &st.borrow());
        });
    }
    {
        let (ui_w, st) = (ui.as_weak(), report.clone());
        ui.on_report_retry(move || {
            let Some(ui) = ui_w.upgrade() else { return };
            st.borrow_mut().retry();
            refresh_report(&ui, &st.borrow());
        });
    }
    {
        let (api, ui_w, st, rptx) = (api.clone(), ui.as_weak(), report.clone(), rptx.clone());
        ui.on_report_save(move || {
            let Some(ui) = ui_w.upgrade() else { return };
            if st.borrow().busy { return; }
            let req = st.borrow().save_request();
            match req {
                Err(e) => st.borrow_mut().action_error = e,
                Ok(req) => {
                    {
                        let mut s = st.borrow_mut();
                        s.busy = true;
                        s.result.clear();
                        s.action_error.clear();
                    }
                    spawn_report_action(&api, &rptx, "save", req);
                }
            }
            refresh_report(&ui, &st.borrow());
        });
    }
    {
        let (api, ui_w, st, rptx) = (api.clone(), ui.as_weak(), report.clone(), rptx.clone());
        ui.on_report_open(move || {
            let Some(ui) = ui_w.upgrade() else { return };
            if st.borrow().busy { return; }
            let req = st.borrow().open_request();
            match req {
                Err(e) => st.borrow_mut().action_error = e,
                Ok(req) => {
                    {
                        let mut s = st.borrow_mut();
                        s.busy = true;
                        s.result.clear();
                        s.action_error.clear();
                    }
                    spawn_report_action(&api, &rptx, "open", req);
                }
            }
            refresh_report(&ui, &st.borrow());
        });
    }
}
