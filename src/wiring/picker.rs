//! Local folder picker dialog callback wiring and worker helper.
use crate::api::Api;
use crate::pages::folders::FoldersState;
use crate::wiring::folders::refresh_folders;
use crate::pages::fs::{can_up, dir_rows, PickerState};
use crate::{model, pages, ChangeRow, DirRow, MainWindow, TreeRow};
use serde_json::Value;
use slint::{ComponentHandle, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

/// Shows the picker state in the dialog.
pub(crate) fn refresh_picker(ui: &MainWindow, st: &PickerState, dirs: &VecModel<DirRow>) {
    ui.set_picker_open(st.open);
    ui.set_picker_path(st.listing.path.clone().into());
    ui.set_picker_can_up(can_up(&st.listing));
    ui.set_picker_writable(st.can_write);
    ui.set_picker_busy(st.busy);
    ui.set_picker_error(st.message().into());
    dirs.set_vec(dir_rows(&st.listing).into_iter().map(|(name, path)| DirRow { name: name.into(), path: path.into() }).collect::<Vec<_>>());
}

/// Lists `path` (after creating `mkdir` = (parent, name) first, then listing the new folder) in a worker thread.
pub(crate) fn spawn_pick(api: &Arc<Api>, tx: &Sender<(u64, Result<Value, String>)>, seq: u64, path: String, mkdir: Option<(String, String)>) {
    let (api, tx) = (api.clone(), tx.clone());
    std::thread::spawn(move || {
        let path = match mkdir {
            None => path,
            Some((parent, name)) => match api.post_json("/api/fs/mkdir", &model::fs::mkdir_body(&parent, &name)) {
                Ok(v) => v["path"].as_str().unwrap_or(&parent).to_string(),
                Err(e) => { let _ = tx.send((seq, Err(e))); return; }
            },
        };
        let _ = tx.send((seq, api.get(&model::fs::fs_query(&path, false))));
    });
}

/// Registers the dialog callbacks; the returned timer drains the listing answers and must stay alive.
#[allow(clippy::too_many_arguments)]
pub(crate) fn connect(
    ui: &MainWindow,
    api: &Arc<Api>,
    picker: &Rc<RefCell<PickerState>>,
    dirs_model: &Rc<VecModel<DirRow>>,
    ptx: &Sender<(u64, Result<Value, String>)>,
    prx: Receiver<(u64, Result<Value, String>)>,
    folders: &Rc<RefCell<FoldersState>>,
    tree_model: &Rc<VecModel<TreeRow>>,
    changes_model: &Rc<VecModel<ChangeRow>>,
    result: &Rc<RefCell<String>>,
) -> slint::Timer {
    {
        let (api, ui_w, picker, dm, ptx, folders) = (api.clone(), ui.as_weak(), picker.clone(), dirs_model.clone(), ptx.clone(), folders.clone());
        ui.on_folders_pick_local(move |target| {
            let Some(ui) = ui_w.upgrade() else { return };
            let cur = if target.as_str() == pages::fs::ROOT_TARGET {
                pages::fs::root_pick_start(ui.get_folders_root_edit().as_str(), |p| std::path::Path::new(p).is_dir())
            } else if target.as_str() == pages::fs::ACCOUNT_ROOT_TARGET {
                pages::fs::root_pick_start(ui.get_account_root_edit().as_str(), |p| std::path::Path::new(p).is_dir())
            } else {
                folders.borrow().pending.changes.get(target.as_str()).filter(|c| c.mode == model::pending::Mode::Custom).map(|c| c.local.clone()).unwrap_or_default()
            };
            let seq = {
                let mut st = picker.borrow_mut();
                st.target = target.to_string();
                st.open = true;
                st.error.clear();
                st.listing = Default::default();
                st.begin()
            };
            refresh_picker(&ui, &picker.borrow(), &dm);
            spawn_pick(&api, &ptx, seq, cur, None);
        });
    }
    {
        let ui_w = ui.as_weak();
        ui.on_folders_pick_root(move || {
            if let Some(ui) = ui_w.upgrade() { ui.invoke_folders_pick_local(pages::fs::ROOT_TARGET.into()); }
        });
    }
    // open a folder / go up / go home: all are "list this path"
    let pick_list = {
        let (api, ui_w, picker, dm, ptx) = (api.clone(), ui.as_weak(), picker.clone(), dirs_model.clone(), ptx.clone());
        Rc::new(move |path: Option<String>| {
            let Some(ui) = ui_w.upgrade() else { return };
            let Some(path) = path else { return };
            let seq = picker.borrow_mut().begin();
            refresh_picker(&ui, &picker.borrow(), &dm);
            spawn_pick(&api, &ptx, seq, path, None);
        })
    };
    {
        let (f, picker) = (pick_list.clone(), picker.clone());
        ui.on_picker_open_dir(move |p| if picker.borrow().open { f(Some(p.to_string())) });
    }
    {
        let (f, picker) = (pick_list.clone(), picker.clone());
        ui.on_picker_up(move || { let up = picker.borrow().listing.parent.clone(); if picker.borrow().open { f(up) } });
    }
    {
        let (f, picker) = (pick_list.clone(), picker.clone());
        ui.on_picker_home(move || { let h = picker.borrow().home_target(); if picker.borrow().open { f(Some(h)) } });
    }
    {
        let (api, ui_w, picker, dm, ptx) = (api.clone(), ui.as_weak(), picker.clone(), dirs_model.clone(), ptx.clone());
        ui.on_picker_make_dir(move |name| {
            let Some(ui) = ui_w.upgrade() else { return };
            if !picker.borrow().open { return; }
            if !model::fs::valid_folder_name(name.as_str()) {
                picker.borrow_mut().error = "Имя папки: не пустое, без «/»".into();
                refresh_picker(&ui, &picker.borrow(), &dm);
                return;
            }
            let (seq, parent) = { let mut st = picker.borrow_mut(); st.error.clear(); let p = st.listing.path.clone(); (st.begin(), p) };
            refresh_picker(&ui, &picker.borrow(), &dm);
            spawn_pick(&api, &ptx, seq, String::new(), Some((parent, name.to_string())));
        });
    }
    {
        let (ui_w, picker, dm, folders, tree_model, changes_model, result) = (ui.as_weak(), picker.clone(), dirs_model.clone(), folders.clone(), tree_model.clone(), changes_model.clone(), result.clone());
        ui.on_picker_choose(move || {
            let Some(ui) = ui_w.upgrade() else { return };
            let (open, busy, writable, path, target) = { let st = picker.borrow(); (st.open, st.busy, st.can_write, st.listing.path.clone(), st.target.clone()) };
            if !open || busy || !writable || path.is_empty() { return; }
            picker.borrow_mut().close();
            refresh_picker(&ui, &picker.borrow(), &dm);
            if target == pages::fs::ROOT_TARGET {
                // same path as typing the folder and pressing "Сохранить": all validation is reused
                ui.set_folders_root_edit(path.clone().into());
                ui.invoke_folders_save_root(path.into());
                return;
            }
            if target == pages::fs::ACCOUNT_ROOT_TARGET {
                ui.set_account_root_edit(path.clone().into());
                ui.invoke_account_save_root(path.into());
                return;
            }
            folders.borrow_mut().pending.set_local(&target, &path);
            refresh_folders(&ui, &folders.borrow(), &tree_model, &changes_model, &result.borrow());
        });
    }
    {
        let (ui_w, picker, dm) = (ui.as_weak(), picker.clone(), dirs_model.clone());
        ui.on_picker_cancel(move || {
            let Some(ui) = ui_w.upgrade() else { return };
            picker.borrow_mut().close();
            refresh_picker(&ui, &picker.borrow(), &dm);
        });
    }
    let pick_timer = slint::Timer::default();
    {
        let (ui_w, picker, dm) = (ui.as_weak(), picker.clone(), dirs_model.clone());
        pick_timer.start(slint::TimerMode::Repeated, Duration::from_millis(100), move || {
            let Some(ui) = ui_w.upgrade() else { return };
            while let Ok((seq, res)) = prx.try_recv() {
                let mut st = picker.borrow_mut();
                if !st.open || seq != st.seq { continue; }
                st.busy = false;
                match res {
                    Ok(v) => st.set_listing(model::fs::parse_listing(&v), pages::fs::real_writable),
                    Err(e) => st.error = e,
                }
                drop(st);
                refresh_picker(&ui, &picker.borrow(), &dm);
            }
        });
    }
    pick_timer
}
