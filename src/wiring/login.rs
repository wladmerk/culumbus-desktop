use crate::{api::Api, model::{apply::Request, google::{client_request, finish_request, open_url_request, page_mode, parse_attempt, parse_start, start_request, GoogleInfo, PageMode}, status::Snap}, MainWindow};
use slint::ComponentHandle;
use serde_json::{json, Value};
use std::{cell::{Cell, RefCell}, rc::Rc, sync::{mpsc::Sender, Arc}};

/// Login page state shown in the window.
#[derive(Default)]
pub(crate) struct LoginUi {
    pub(crate) info: GoogleInfo, pub(crate) notice: String, pub(crate) step: String, pub(crate) busy: bool, pub(crate) loaded: bool, pub(crate) saved_tick: i32,
    /// Add mode, sign-in started: ids of the accounts that existed then (a new id in a later snapshot = success).
    pub(crate) watch_known: Option<Vec<i64>>,
    /// Number of the sign-in attempt this window started (from the start answer); only its result is accepted.
    pub(crate) attempt: Option<u64>,
}

/// Messages from login worker threads to the UI thread.
pub(crate) enum LoginMsg {
    Info(Result<Value, String>),
    Done { what: &'static str, result: Result<Value, String> },
}

pub(crate) fn refresh_login(ui: &MainWindow, st: &LoginUi) {
    ui.set_lg_has_client(st.info.client);
    ui.set_lg_builtin(st.info.builtin_only());
    ui.set_lg_hint(st.info.client_hint.clone().into());
    ui.set_lg_error(st.info.client_error.clone().into());
    ui.set_lg_signed(st.info.signed_in);
    ui.set_lg_email(st.info.email.clone().into());
    ui.set_lg_redirect(st.info.redirect.clone().into());
    ui.set_lg_notice(st.notice.clone().into());
    ui.set_lg_step(st.step.clone().into());
    ui.set_lg_busy(st.busy);
    ui.set_lg_keys_saved(st.saved_tick);
}

/// Runs one POST in a worker thread and reports it as `Done { what }`.
fn spawn_login_post(api: &Arc<Api>, tx: &Sender<LoginMsg>, what: &'static str, req: Request) {
    let (api, tx) = (api.clone(), tx.clone());
    std::thread::spawn(move || {
        let result = api.post_json(&req.path, &req.body);
        let _ = tx.send(LoginMsg::Done { what, result });
    });
}

pub(crate) fn connect(ui: &MainWindow, api: Arc<Api>, login: Rc<RefCell<LoginUi>>, gtx: Sender<LoginMsg>, last: Rc<RefCell<Snap>>, eff_sel: Rc<Cell<i64>>) {
    {
        let (api, ui_w, st, gtx) = (api.clone(), ui.as_weak(), login.clone(), gtx.clone());
        ui.on_login_save_client(move |id, secret| {
            let Some(ui) = ui_w.upgrade() else { return };
            match client_request(id.as_str(), secret.as_str()) {
                Err(e) => st.borrow_mut().notice = e,
                Ok(req) => {
                    st.borrow_mut().busy = true;
                    spawn_login_post(&api, &gtx, "client", req);
                }
            }
            refresh_login(&ui, &st.borrow());
        });
    }
    {
        let (api, ui_w, st, gtx, last, eff_sel) = (api.clone(), ui.as_weak(), login.clone(), gtx.clone(), last.clone(), eff_sel.clone());
        ui.on_login_start(move || {
            let Some(ui) = ui_w.upgrade() else { return };
            let mode = page_mode(ui.get_no_account(), ui.get_lg_relogin());
            let relogin = (mode == PageMode::Relogin).then(|| eff_sel.get());
            {
                // a new attempt forgets the previous one: its watch and its attempt number no longer count
                let mut s = st.borrow_mut();
                s.watch_known = None;
                s.attempt = None;
            }
            if !st.borrow().info.client {
                st.borrow_mut().notice = "Сначала сохраните ключи".into();
            } else {
                {
                    let mut s = st.borrow_mut();
                    s.busy = true;
                    s.notice.clear();
                    // add mode: remember the accounts that exist now; a new one later means this sign-in worked.
                    // Set only now, after the keys check; if the start request fails, Done clears it again.
                    if mode == PageMode::Add {
                        s.watch_known = Some(last.borrow().accounts.iter().map(|a| a.0).collect());
                    }
                }
                let (api, gtx) = (api.clone(), gtx.clone());
                std::thread::spawn(move || {
                    let req = start_request(relogin);
                    // start the flow, then ask the daemon to open the address in the desktop browser;
                    // the answer carries the attempt number, which Done stores
                    let result = api.post_json(&req.path, &req.body).and_then(|v| {
                        let url = parse_start(&v)?;
                        let attempt = parse_attempt(&v)?;
                        let o = open_url_request(&url);
                        api.post_json(&o.path, &o.body)?;
                        Ok(json!({ "attempt": attempt }))
                    });
                    let _ = gtx.send(LoginMsg::Done { what: "start", result });
                });
            }
            refresh_login(&ui, &st.borrow());
        });
    }
    {
        let (api, ui_w, st, gtx) = (api.clone(), ui.as_weak(), login.clone(), gtx.clone());
        ui.on_login_finish(move |addr| {
            let Some(ui) = ui_w.upgrade() else { return };
            if st.borrow().busy { return; }
            match finish_request(addr.as_str()) {
                Err(e) => st.borrow_mut().notice = e,
                Ok(req) => {
                    {
                        let mut s = st.borrow_mut();
                        s.busy = true;
                        s.notice.clear();
                    }
                    spawn_login_post(&api, &gtx, "finish", req);
                }
            }
            refresh_login(&ui, &st.borrow());
        });
    }
}
