//! Folders page callback wiring and worker helpers.
use crate::api::Api;
use crate::model::apply::{download_bytes, plan_requests, space_warning, summary, Request, SpaceWarning};
use crate::model::status::fmt_size;
use crate::pages::folders::{run_requests, FoldersState};
use crate::{model, pages, Applied, ChangeRow, FileDone, FilesLoaded, Loaded, MainWindow, RootDone, TreeRow};
use slint::{ComponentHandle, VecModel};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::mpsc::Sender;
use std::sync::Arc;

pub(crate) fn refresh_folders(ui: &MainWindow, st: &FoldersState, model: &VecModel<TreeRow>, changes: &VecModel<ChangeRow>, result: &str) {
    let rows: Vec<TreeRow> = st
        .rows()
        .into_iter()
        .map(|r| TreeRow { path: r.path.into(), name: r.name.into(), depth: r.depth, has_children: r.has_children, open: r.open, checked: r.checked, disabled: r.disabled, chip: r.chip.into(), chip_kind: r.chip_kind,
            kind: r.kind, size: if r.kind == 1 { fmt_size(r.size) } else { String::new() }.into(), files_total: r.files_total as i32, files_picked: r.files_picked as i32, show_actions: r.show_actions, more: r.more as i32 })
        .collect();
    model.set_vec(rows);
    let ops = st.ops();
    changes.set_vec(summary(&ops, &st.tree, &st.pending).into_iter().map(|l| ChangeRow { kind: l.kind, text: l.text.into(), path: l.path.into(), local: l.local.into(), local_short: l.local_short.into(), can_pick: l.can_pick }).collect::<Vec<_>>());
    let bytes = download_bytes(&ops, &st.tree);
    ui.set_folders_download(if bytes > 0 { fmt_size(bytes) } else { String::new() }.into());
    let (note, kind) = match space_warning(bytes, st.disk_free) {
        SpaceWarning::NotEnough => ("Не хватит места: свободного места меньше, чем нужно для загрузки.", 2),
        SpaceWarning::Big => ("Большая загрузка: первая загрузка займёт заметное время.", 1),
        SpaceWarning::None => ("", 0),
    };
    ui.set_folders_space_note(note.into());
    ui.set_folders_space_kind(kind);
    ui.set_folders_can_apply(st.can_apply());
    ui.set_folders_needs_root(st.needs_root());
    ui.set_folders_busy(st.busy);
    ui.set_folders_rbusy(st.root_busy);
    ui.set_folders_result(result.into());
    ui.set_folders_notice(st.notice.clone().into());
    ui.set_folders_notice_retry(st.notice_err);
    if ui.get_folders_root().as_str() != st.root {
        ui.set_folders_root_edit(st.root.clone().into());
    }
    ui.set_folders_root(st.root.clone().into());
    ui.set_folders_rf_visible(st.root_files_visible());
    if let Some(r) = &st.root_files {
        ui.set_folders_rf_text(pages::folders::root_files_label(r).into());
        ui.set_folders_rf_enabled(r.enabled);
    }
}

/// Loads the files of one folder in a worker thread.
pub(crate) fn spawn_files(api: &Arc<Api>, tx: &Sender<FilesLoaded>, account: i64, gen: u64, path: String) {
    let (api, tx) = (api.clone(), tx.clone());
    std::thread::spawn(move || {
        let res = pages::folders::load_files(&api, account, &path);
        let _ = tx.send((account, gen, path, res));
    });
}

/// Posts a file pick request (one file or select-all of `folder`) in a worker thread.
pub(crate) fn spawn_file_post(api: &Arc<Api>, tx: &Sender<FileDone>, account: i64, gen: u64, folder: String, all: bool, on: bool, req: Request) {
    let (api, tx) = (api.clone(), tx.clone());
    std::thread::spawn(move || {
        let res = api.post_json(&req.path, &req.body);
        let _ = tx.send((account, gen, folder, all, on, res));
    });
}

/// Loads one level of the drive tree in a worker thread; the result comes back through `tx`.
pub(crate) fn spawn_load(api: &Arc<Api>, tx: &Sender<Loaded>, account: i64, path: String) {
    let (api, tx) = (api.clone(), tx.clone());
    std::thread::spawn(move || {
        let res = pages::folders::load_kids(&api, account, &path);
        let _ = tx.send((account, path, res));
    });
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn connect(
    ui: &MainWindow,
    api: &Arc<Api>,
    folders: &Rc<RefCell<FoldersState>>,
    tree_model: &Rc<VecModel<TreeRow>>,
    changes_model: &Rc<VecModel<ChangeRow>>,
    result: &Rc<RefCell<String>>,
    acct_root_busy: &Rc<Cell<bool>>,
    eff_sel: &Rc<Cell<i64>>,
    ltx: &Sender<Loaded>,
    ftx: &Sender<FilesLoaded>,
    dtx: &Sender<FileDone>,
    atx: &Sender<Applied>,
    rtx: &Sender<RootDone>,
) {
    {
        let (api, ui_w, folders, tree_model, ltx, eff_sel, ftx) = (api.clone(), ui.as_weak(), folders.clone(), tree_model.clone(), ltx.clone(), eff_sel.clone(), ftx.clone());
        let (changes_model, result) = (changes_model.clone(), result.clone());
        ui.on_folders_toggle_open(move |path| {
            let Some(ui) = ui_w.upgrade() else { return };
            let load = folders.borrow_mut().on_toggle_open(path.as_str());
            refresh_folders(&ui, &folders.borrow(), &tree_model, &changes_model, &result.borrow());
            if let Some(p) = load {
                if eff_sel.get() != 0 { spawn_load(&api, &ltx, eff_sel.get(), p); }
            } else if folders.borrow_mut().want_files(path.as_str()) {
                spawn_files(&api, &ftx, eff_sel.get(), folders.borrow().gen, path.to_string());
            }
        });
    }
    {
        let (api, ui_w, folders, tree_model, dtx) = (api.clone(), ui.as_weak(), folders.clone(), tree_model.clone(), dtx.clone());
        let acct_root_busy = acct_root_busy.clone();
        let (changes_model, result) = (changes_model.clone(), result.clone());
        ui.on_folders_toggle_file(move |path, on| {
            let Some(ui) = ui_w.upgrade() else { return };
            let (account, gen, req) = {
                let mut st = folders.borrow_mut();
                if pages::fs::root_ops_blocked(acct_root_busy.get(), st.busy || st.root_busy) { return; }
                st.busy = true;
                (st.account, st.gen, model::files::select_request(st.account, path.as_str(), on))
            };
            result.replace(String::new());
            spawn_file_post(&api, &dtx, account, gen, model::pending::parent_of(path.as_str()).to_string(), false, on, req);
            refresh_folders(&ui, &folders.borrow(), &tree_model, &changes_model, &result.borrow());
        });
    }
    {
        let (api, ui_w, folders, tree_model, dtx) = (api.clone(), ui.as_weak(), folders.clone(), tree_model.clone(), dtx.clone());
        let acct_root_busy = acct_root_busy.clone();
        let (changes_model, result) = (changes_model.clone(), result.clone());
        ui.on_folders_select_all(move |folder, on| {
            let Some(ui) = ui_w.upgrade() else { return };
            let (account, gen, req) = {
                let mut st = folders.borrow_mut();
                if pages::fs::root_ops_blocked(acct_root_busy.get(), st.busy || st.root_busy) { return; }
                st.busy = true;
                (st.account, st.gen, model::files::select_all_request(st.account, folder.as_str(), on))
            };
            result.replace(String::new());
            spawn_file_post(&api, &dtx, account, gen, folder.to_string(), true, on, req);
            refresh_folders(&ui, &folders.borrow(), &tree_model, &changes_model, &result.borrow());
        });
    }
    {
        let (api, ui_w, folders, tree_model, ltx, ftx) = (api.clone(), ui.as_weak(), folders.clone(), tree_model.clone(), ltx.clone(), ftx.clone());
        let (changes_model, result) = (changes_model.clone(), result.clone());
        ui.on_folders_retry(move |path, files| {
            let Some(ui) = ui_w.upgrade() else { return };
            let (acc, gen) = (folders.borrow().account, folders.borrow().gen);
            if acc == 0 { return; }
            if files {
                if folders.borrow_mut().retry_files(path.as_str()) { spawn_files(&api, &ftx, acc, gen, path.to_string()); }
            } else if folders.borrow_mut().retry_kids(path.as_str()) {
                spawn_load(&api, &ltx, acc, path.to_string());
            }
            refresh_folders(&ui, &folders.borrow(), &tree_model, &changes_model, &result.borrow());
        });
    }
    {
        let (ui_w, folders, tree_model) = (ui.as_weak(), folders.clone(), tree_model.clone());
        let (changes_model, result) = (changes_model.clone(), result.clone());
        ui.on_folders_more_files(move |folder| {
            let Some(ui) = ui_w.upgrade() else { return };
            folders.borrow_mut().tree.show_more_files(folder.as_str());
            refresh_folders(&ui, &folders.borrow(), &tree_model, &changes_model, &result.borrow());
        });
    }
    {
        let (ui_w, folders, tree_model) = (ui.as_weak(), folders.clone(), tree_model.clone());
        let (changes_model, result) = (changes_model.clone(), result.clone());
        ui.on_folders_toggle_check(move |path| {
            let Some(ui) = ui_w.upgrade() else { return };
            folders.borrow_mut().on_toggle_check(path.as_str());
            refresh_folders(&ui, &folders.borrow(), &tree_model, &changes_model, &result.borrow());
        });
    }
    {
        let (api, ui_w, folders, tree_model, atx) = (api.clone(), ui.as_weak(), folders.clone(), tree_model.clone(), atx.clone());
        let acct_root_busy = acct_root_busy.clone();
        let (changes_model, result) = (changes_model.clone(), result.clone());
        ui.on_folders_apply(move || {
            let Some(ui) = ui_w.upgrade() else { return };
            {
                let st = folders.borrow();
                if pages::fs::root_ops_blocked(acct_root_busy.get(), st.busy || st.root_busy) || st.pending_count() == 0 { return; }
            }
            let planned = {
                let st = folders.borrow();
                plan_requests(&st.ops(), &st.pending, st.account).map(|r| (r, st.account))
            };
            match planned {
                Err(e) => result.replace(e),
                Ok((reqs, account)) => {
                    folders.borrow_mut().busy = true;
                    result.replace(String::new());
                    let (api, atx) = (api.clone(), atx.clone());
                    std::thread::spawn(move || {
                        let (done, bad) = run_requests(&reqs, |p, b| api.post_json(p, b));
                        let _ = atx.send((account, done, bad));
                    });
                    String::new()
                }
            };
            refresh_folders(&ui, &folders.borrow(), &tree_model, &changes_model, &result.borrow());
        });
    }
    {
        // Root-files switch and account folder: independent requests; they reload only the root node and keep pending changes.
        let (api, ui_w, folders, tree_model, rtx) = (api.clone(), ui.as_weak(), folders.clone(), tree_model.clone(), rtx.clone());
        let (changes_model, result) = (changes_model.clone(), result.clone());
        let send: Rc<dyn Fn(Request)> = {
            let (api, ui_w, folders, tree_model, rtx) = (api.clone(), ui_w.clone(), folders.clone(), tree_model.clone(), rtx.clone());
            let acct_root_busy = acct_root_busy.clone();
            let (changes_model, result) = (changes_model.clone(), result.clone());
            Rc::new(move |req: Request| {
                let Some(ui) = ui_w.upgrade() else { return };
                if pages::fs::root_ops_blocked(acct_root_busy.get(), folders.borrow().busy || folders.borrow().root_busy) { return; }
                let token = folders.borrow_mut().begin_root();
                result.replace(String::new());
                let (api, rtx, account) = (api.clone(), rtx.clone(), folders.borrow().account);
                std::thread::spawn(move || {
                    let res = api.post_json(&req.path, &req.body);
                    let files_off = res.as_ref().map_or(false, model::tree::parse_root_files_off);
                    let value = req.body["value"].as_str().unwrap_or("").to_string();
                    let _ = rtx.send((account, token, req.label, value, files_off, res.map(|_| ())));
                });
                refresh_folders(&ui, &folders.borrow(), &tree_model, &changes_model, &result.borrow());
            })
        };
        let s1 = send.clone();
        let f1 = folders.clone();
        ui.on_folders_toggle_root_files(move |on| {
            // end the shared borrow before `send` takes borrow_mut (a temporary in the argument would live through the call)
            let account = f1.borrow().account;
            s1(model::tree::root_files_request(account, on))
        });
        ui.on_folders_save_root(move |v| match pages::folders::valid_root(v.as_str()) {
            Ok(p) => {
                // the borrow must end before `send`, which takes borrow_mut
                let account = folders.borrow().account;
                send(pages::folders::root_request(account, &p))
            }
            Err(e) => {
                let Some(ui) = ui_w.upgrade() else { return };
                result.replace(e.to_string());
                refresh_folders(&ui, &folders.borrow(), &tree_model, &changes_model, &result.borrow());
            }
        });
        let _ = api;
    }
    {
        let (ui_w, folders, tree_model) = (ui.as_weak(), folders.clone(), tree_model.clone());
        let (changes_model, result) = (changes_model.clone(), result.clone());
        ui.on_folders_reset_local(move |path| {
            let Some(ui) = ui_w.upgrade() else { return };
            folders.borrow_mut().pending.clear_local(path.as_str());
            refresh_folders(&ui, &folders.borrow(), &tree_model, &changes_model, &result.borrow());
        });
    }
    {
        let (ui_w, folders, tree_model) = (ui.as_weak(), folders.clone(), tree_model.clone());
        let (changes_model, result) = (changes_model.clone(), result.clone());
        ui.on_folders_cancel(move || {
            let Some(ui) = ui_w.upgrade() else { return };
            folders.borrow_mut().cancel();
            refresh_folders(&ui, &folders.borrow(), &tree_model, &changes_model, &result.borrow());
        });
    }
}
