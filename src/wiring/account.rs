//! Account page callback wiring and worker helper.
use crate::api::Api;
use crate::model::apply::Request;
use crate::model::google::{logout_request, pause_request};
use crate::pages::folders::FoldersState;
use crate::wiring::poll::apply;
use crate::{model, pages, AccountRootDone, MainWindow};
use crate::model::status::Snap;
use slint::ComponentHandle;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::mpsc::Sender;
use std::sync::Arc;

/// Runs an account request in a worker thread; busy flag on while it runs, error text into the notice.
fn account_action(ui: &MainWindow, api: &Arc<Api>, req: Request, clear_notice: bool) {
    ui.set_account_busy(true);
    let (api, ui_w) = (api.clone(), ui.as_weak());
    std::thread::spawn(move || {
        let result = api.post_json(&req.path, &req.body);
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = ui_w.upgrade() else { return };
            ui.set_account_busy(false);
            match result {
                Err(e) => ui.set_account_notice(e.into()),
                Ok(_) if clear_notice => ui.set_account_notice("".into()),
                Ok(_) => {}
            }
        });
    });
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn connect(
    ui: &MainWindow,
    api: &Arc<Api>,
    eff_sel: &Rc<Cell<i64>>,
    artx: &Sender<AccountRootDone>,
    folders: &Rc<RefCell<FoldersState>>,
    acct_root_busy: &Rc<Cell<bool>>,
    selected: &Rc<Cell<i64>>,
    last: &Rc<RefCell<Snap>>,
    shown_acc: &Rc<Cell<i64>>,
) {
    {
        let (api, ui_w, eff_sel, artx, folders, acct_root_busy) = (api.clone(), ui.as_weak(), eff_sel.clone(), artx.clone(), folders.clone(), acct_root_busy.clone());
        ui.on_account_save_root(move |v| {
            let Some(ui) = ui_w.upgrade() else { return };
            let acc = eff_sel.get();
            if ui.get_account_busy() || acc == 0 { return; }
            let folders_busy = { let st = folders.borrow(); st.busy || st.root_busy };
            if pages::fs::root_ops_blocked(acct_root_busy.get(), folders_busy) {
                ui.set_account_notice("Подождите: на странице «Папки» идёт операция.".into());
                return;
            }
            let p = match pages::folders::valid_root(v.as_str()) {
                Ok(p) => p,
                Err(e) => {
                    ui.set_account_notice(e.into());
                    ui.set_account_root_result("".into());
                    return;
                }
            };
            let req = pages::folders::root_request(acc, &p);
            let (old_root, links) = (ui.get_account_root().to_string(), ui.get_account_links() as i64);
            ui.set_account_busy(true);
            acct_root_busy.set(true);
            ui.set_account_notice("".into());
            ui.set_account_root_result("".into());
            let (api, artx) = (api.clone(), artx.clone());
            std::thread::spawn(move || {
                let res = api.post_json(&req.path, &req.body);
                let files_off = res.as_ref().map_or(false, model::tree::parse_root_files_off);
                let _ = artx.send((acc, p, old_root, links, files_off, res.map(|_| ())));
            });
        });
    }
    {
        let ui_w = ui.as_weak();
        ui.on_account_pick_root(move || {
            if let Some(ui) = ui_w.upgrade() {
                if !ui.get_account_busy() { ui.invoke_folders_pick_local(pages::fs::ACCOUNT_ROOT_TARGET.into()); }
            }
        });
    }
    {
        let shown_acc = shown_acc.clone();
        let (ui_w, selected, last, eff_sel) = (ui.as_weak(), selected.clone(), last.clone(), eff_sel.clone());
        ui.on_select_account(move |i| {
            let ui = ui_w.unwrap();
            if let Some(a) = last.borrow().accounts.get(i as usize) {
                selected.set(a.0);
            }
            eff_sel.set(apply(&ui, &last.borrow(), selected.get(), &shown_acc));
        });
    }
    {
        // "folder is gone" question: the buttons name their link (key), the list may have moved since the poll
        let (api, ui_w, selected, last, eff_sel, shown_acc) = (api.clone(), ui.as_weak(), selected.clone(), last.clone(), eff_sel.clone(), shown_acc.clone());
        ui.on_alert_missing(move |key, op| {
            let Some(ui) = ui_w.upgrade() else { return };
            let Some((acc, link)) = model::missing::parse_key(key.as_str()) else { return };
            let Some(req) = model::missing::request(op.as_str(), acc, &link) else { return };
            ui.set_alerts_open(false);
            // optimistic: the question goes away now; a failed request brings it back with the error (next poll shows it again)
            // the exact question the window shows now (kind and generation); gone from the snapshot: nothing to answer
            let Some(q) = model::missing::find(&last.borrow(), acc, &link) else { return };
            model::missing::mark_answered(&q);
            eff_sel.set(apply(&ui, &last.borrow(), selected.get(), &shown_acc));
            let (api, ui_w) = (api.clone(), ui_w.clone());
            std::thread::spawn(move || {
                let result = api.post_json(&req.path, &req.body);
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = ui_w.upgrade() else { return };
                    if let Err(e) = result {
                        model::missing::unmark_answered(&q);
                        ui.set_action_kind(2);
                        ui.set_action_error(e.into());
                    }
                });
            });
        });
    }
    {
        let (api, ui_w, eff_sel) = (api.clone(), ui.as_weak(), eff_sel.clone());
        ui.on_account_toggle_pause(move || {
            let Some(ui) = ui_w.upgrade() else { return };
            let req = pause_request(eff_sel.get(), !ui.get_account_paused());
            account_action(&ui, &api, req, false);
        });
    }
    {
        let (api, ui_w, eff_sel) = (api.clone(), ui.as_weak(), eff_sel.clone());
        ui.on_account_logout(move || {
            let Some(ui) = ui_w.upgrade() else { return };
            account_action(&ui, &api, logout_request(eff_sel.get()), true);
        });
    }
}
