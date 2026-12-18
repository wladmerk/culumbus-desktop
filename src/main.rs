//! Slint window for Culumbus: a thin client of the daemon's JSON API over its local unix socket.
//! Env: CULUMBUS_UI_SOCK (socket path; default $XDG_RUNTIME_DIR/culumbus-ui.sock, else the config dir), CULUMBUS_DIR (config dir).
use api::Api;
use slint::{Color, ComponentHandle, ModelRc, SharedString, VecModel};
use pages::folders::{result_text, FoldersState};
use pages::fs::PickerState;
use pages::journal::{JournalState, LogMode};
use pages::settings::{ignore_error_text, SettingsState};
use model::google::{already_added_message, failure_notice, is_success, new_account, is_current, parse_attempt, parse_google};
use model::conflicts::parse_conflicts;
use model::report::ReportState;
use serde_json::Value;
use std::{cell::{Cell, RefCell}, rc::Rc, sync::{mpsc::channel, Arc}, time::Duration};

mod api;
mod model;
mod pages;
mod single;
mod wiring;

use wiring::report::{now_ms, refresh_report, ReportMsg};

use wiring::journal::{refresh_journal, spawn_conflicts, spawn_log, ConfMsg, LogLoaded};
use wiring::settings::{refresh_settings, spawn_settings_load, SettingsMsg};

use wiring::login::{refresh_login, LoginMsg, LoginUi};
use wiring::folders::{refresh_folders, spawn_files, spawn_load};
use wiring::picker::refresh_picker;
use model::status::{fmt_size, snapshot, Snap};
use std::sync::atomic::{AtomicU32, Ordering};
use model::tree::Children;

type Loaded = (i64, String, Result<Children, String>);
/// Files of a folder: (account, generation, folder, files).
type FilesLoaded = (i64, u64, String, Result<Vec<model::files::FileRow>, String>);
/// Answer of a file pick request: (account, folder, select-all?, on, result).
type FileDone = (i64, u64, String, bool, bool, Result<Value, String>);
/// Result of an apply run: (account, done labels, error labels).
/// (account, request label, result) of a root-files / account-folder request.
/// (account, token of the request, label, requested value, files_off flag of the answer, result)
type RootDone = (i64, u64, String, String, bool, Result<(), String>);
/// Answer of a folder save from the Account page: (account, requested folder, folder before, links of the account, files_off flag, result).
type AccountRootDone = (i64, String, String, i64, bool, Result<(), String>);
type Applied = (i64, Vec<String>, Vec<String>);



slint::include_modules!();

const COLORS: [u32; 6] = [0x4B50D6, 0xC2571A, 0x17794F, 0x8A3FB5, 0x1B7FA8, 0xB5334F];

fn mail_of(s: &Snap, id: i64) -> String {
    s.accounts.iter().find(|a| a.0 == id).map(|a| a.2.clone()).unwrap_or_default()
}


/// Shows the snapshot and returns the account that is really selected.
fn apply(ui: &MainWindow, s: &Snap, selected: i64, shown_acc: &Cell<i64>) -> i64 {
    let sel = if s.accounts.iter().any(|a| a.0 == selected) { selected } else { s.accounts.first().map_or(0, |a| a.0) };
    let accs: Vec<Acc> = s
        .accounts
        .iter()
        .enumerate()
        .map(|(i, a)| Acc { ini: a.1.clone().into(), color: Color::from_rgb_u8((COLORS[i % 6] >> 16) as u8, (COLORS[i % 6] >> 8) as u8, COLORS[i % 6] as u8), mail: a.2.clone().into(), kind: a.3, selected: a.0 == sel })
        .collect();
    let rows: Vec<LinkRow> = s.links.iter().filter(|l| l.0 == sel).map(|l| LinkRow { name: l.1.clone().into(), path: l.2.clone().into(), status: l.3.clone().into(), kind: l.4 }).collect();
    let mail = s.accounts.iter().find(|a| a.0 == sel).map(|a| a.2.clone()).unwrap_or_default();
    ui.set_accounts(ModelRc::new(VecModel::from(accs)));
    ui.set_links(ModelRc::new(VecModel::from(rows)));
    ui.set_heading(SharedString::from("Папки"));
    ui.set_subtitle(SharedString::from(mail));
    ui.set_version(SharedString::from(format!("culumbus {}", s.version)));
    ui.set_paused(s.paused);
    let bad = s.accounts.iter().find(|a| a.0 == sel).map_or(false, |a| a.3 == 2);
    let info = s.acc_info.iter().find(|i| i.id == sel);
    // The folder field follows the daemon only when the account or its saved folder changed,
    // so the 1-second poll never overwrites text the user is typing.
    let new_root = info.map(|i| i.root.clone()).unwrap_or_default();
    let real = s.connected && !s.accounts.is_empty();
    let edit = pages::fs::account_root_update(shown_acc.get(), real, if real { sel } else { 0 }, ui.get_account_root().as_str(), &new_root);
    if edit.real {
        shown_acc.set(sel);
        ui.set_account_mail(SharedString::from(mail_of(s, sel)));
        if edit.follow {
            ui.set_account_root_edit(SharedString::from(new_root.clone()));
        }
        if edit.reset {
            ui.set_account_root_result("".into());
            ui.set_account_notice("".into());
        }
        ui.set_account_root(SharedString::from(new_root));
    }
    ui.set_account_links(info.map_or(0, |i| i.links as i32));
    ui.set_account_signed_in(info.map_or(true, |i| i.signed_in));
    ui.set_account_paused(info.map_or(false, |i| i.paused));
    ui.set_account_problem(SharedString::from(if bad { "Нужно войти в этот аккаунт заново" } else { "" }));
    ui.set_connected(s.connected);
    // guard banner: from the last pass of every account; gone as soon as the guard no longer trips
    model::allow::set_guards(s.guards.clone());
    ui.set_guard_text(SharedString::from(model::allow::guard_chip_text(s.guards.len())));
    // the open dialog keeps showing its own snapshot; it is only told whether the daemon's list moved on
    let (lines, stale) = model::allow::with_dialog(|d| (d.lines(), d.stale(&s.guards)));
    ui.set_ad_list(SharedString::from(lines));
    ui.set_ad_stale(stale);
    ui.set_no_account(model::status::no_accounts(s));
    ui.set_conn_banner(SharedString::from(model::status::conn_banner(s.connected)));
    // Status tiles: totals over all links, not per account
    ui.set_st_links(SharedString::from(s.totals.links.to_string()));
    ui.set_st_items(SharedString::from(s.totals.items.to_string()));
    ui.set_st_size(SharedString::from(fmt_size(s.totals.size)));
    ui.set_st_free(SharedString::from(s.totals.disk_free.map(fmt_size).unwrap_or_else(|| "—".to_string())));
    ui.set_st_symlinks(SharedString::from(model::status::symlinks_note(s.symlinks)));
    sel
}


/// Debug-only environment variable: the value is returned only when `CULUMBUS_DEBUG` is exactly "1".
/// `get` reads the environment (injected so tests do not touch the process environment).
fn debug_env_with(get: impl Fn(&str) -> Option<String>, name: &str) -> Option<String> {
    if get("CULUMBUS_DEBUG").as_deref() == Some("1") {
        get(name)
    } else {
        None
    }
}

fn debug_env(name: &str) -> Option<String> {
    debug_env_with(|n| std::env::var(n).ok(), name)
}

fn main() {
    // Window id for Wayland/X11, matches StartupWMClass=culumbus-ui in the desktop entry.
    let _ = slint::set_xdg_app_id("culumbus-ui");
    // Single instance (off for snapshots so checks do not disturb a running window).
    let mut listener = None;
    if debug_env("CULUMBUS_SNAPSHOT").is_none() {
        match single::claim(&single::default_socket_path()) {
            Ok(single::Role::Second) => {
                eprintln!("culumbus-ui: already running, raised the open window");
                return;
            }
            Ok(single::Role::First(l)) => listener = Some(l),
            Err(e) => eprintln!("culumbus-ui: single-instance guard unavailable: {e}"),
        }
    }
    let api = Arc::new(Api::new());
    let action_ticks = Arc::new(AtomicU32::new(0)); // auto-hide countdown of an ok banner
    let ui = MainWindow::new().expect("window");
    if let Some(l) = listener {
        let ui_w = ui.as_weak();
        // Best effort: on Wayland a client cannot force its window to the front.
        single::serve(l, move || {
            let ui_w = ui_w.clone();
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = ui_w.upgrade() {
                    ui.window().set_minimized(false);
                    let _ = ui.show();
                }
            })
            .ok();
        });
    }
    // debug only: CULUMBUS_RELOGIN=1 opens the login page in "sign in again" mode (for snapshots)
    if debug_env("CULUMBUS_RELOGIN").as_deref() == Some("1") {
        ui.set_lg_relogin(true);
    }
    // CULUMBUS_PAGE=status|folders|journal|settings: open that page at start (only for checking the look with snapshots)
    if let Some(page) = debug_env("CULUMBUS_PAGE") {
        ui.set_page(SharedString::from(page));
    }
    // Snapshot helpers, debug only: CULUMBUS_WIN_H=<px> sets the window height (to see the bottom of long pages),
    // CULUMBUS_FILE_LIMIT=<n> replaces the "show N files" threshold (to see the "Показать ещё файлы" line with few files).
    if let Some(h) = debug_env("CULUMBUS_WIN_H").and_then(|v| v.parse::<f32>().ok()).filter(|h| *h >= 380.0 && *h <= 4000.0) {
        ui.window().set_size(slint::LogicalSize::new(1000.0, h));
    }
    // debug only: CULUMBUS_WIN_W=<px> sets the window width (to check the narrowest layout, 560), CULUMBUS_ACTION=<text> shows that result message
    if let Some(w) = debug_env("CULUMBUS_WIN_W").and_then(|v| v.parse::<f32>().ok()).filter(|w| *w >= 560.0 && *w <= 4000.0) {
        let h = debug_env("CULUMBUS_WIN_H").and_then(|v| v.parse::<f32>().ok()).filter(|h| *h >= 380.0 && *h <= 4000.0).unwrap_or(640.0);
        ui.window().set_size(slint::LogicalSize::new(w, h));
    }
    if let Some(t) = debug_env("CULUMBUS_ACTION") {
        ui.set_action_kind(0);
        ui.set_action_error(t.into());
    }
    // debug only: open the replace-keys form at start (for snapshots)
    if debug_env("CULUMBUS_LOGIN_EDIT").as_deref() == Some("1") {
        ui.set_lg_editing(true);
    }
    let selected = Rc::new(Cell::new(0i64));
    let last = Rc::new(RefCell::new(Snap::default()));
    // account actually shown after the last apply (selected may point to a vanished account)
    let eff_sel = Rc::new(Cell::new(0i64));
    // last real account id shown on the Account page (for the folder field), and the Account-page root save in flight
    let shown_acc = Rc::new(Cell::new(0i64));
    let acct_root_busy = Rc::new(Cell::new(false));
    let folders = Rc::new(RefCell::new(FoldersState::default()));
    folders.borrow_mut().tree.default_limit = debug_env("CULUMBUS_FILE_LIMIT").and_then(|v| v.parse::<usize>().ok()).filter(|n| *n > 0);
    let tree_model = Rc::new(VecModel::<TreeRow>::default());
    ui.set_tree_rows(ModelRc::from(tree_model.clone()));
    let changes_model = Rc::new(VecModel::<ChangeRow>::default());
    ui.set_folders_changes(ModelRc::from(changes_model.clone()));
    let result = Rc::new(RefCell::new(String::new()));
    let journal = Rc::new(RefCell::new(JournalState::default()));
    let journal_model = Rc::new(VecModel::<EventRow>::default());
    ui.set_journal_rows(ModelRc::from(journal_model.clone()));
    let conflicts_model = Rc::new(VecModel::<ConflictRow>::default());
    ui.set_journal_conflicts(ModelRc::from(conflicts_model.clone()));
    let copies_model = Rc::new(VecModel::<CopyRow>::default());
    ui.set_journal_copies(ModelRc::from(copies_model.clone()));
    let (jtx, jrx) = channel::<LogLoaded>();
    let (ctx, crx) = channel::<ConfMsg>();
    wiring::journal::connect(&ui, &api, &journal, &journal_model, &conflicts_model, &copies_model, &jtx, &ctx);
    let settings = Rc::new(RefCell::new(SettingsState::default()));
    let (stx, srx) = channel::<SettingsMsg>();
    wiring::settings::connect(&ui, &api, &settings, &stx);
    let login = Rc::new(RefCell::new(LoginUi::default()));
    let (gtx, grx) = channel::<LoginMsg>();
    wiring::login::connect(&ui, api.clone(), login.clone(), gtx.clone(), last.clone(), eff_sel.clone());
    let report = Rc::new(RefCell::new(ReportState::default()));
    let (rptx, rprx) = channel::<ReportMsg>();
    wiring::report::connect(&ui, &api, &report, &rptx);
    let (atx, arx) = channel::<Applied>();
    let (rtx, rrx) = channel::<RootDone>();
    // Account page: save the account's folder on this computer (same validation and request as the Folders page).
    let (artx, arrx) = channel::<AccountRootDone>();
    wiring::account::connect(&ui, &api, &eff_sel, &artx, &folders, &acct_root_busy, &selected, &last, &shown_acc);
    let (ltx, lrx) = std::sync::mpsc::channel::<Loaded>();
    let (ftx, frx) = channel::<FilesLoaded>();
    let (dtx, drx) = channel::<FileDone>();

    wiring::folders::connect(&ui, &api, &folders, &tree_model, &changes_model, &result, &acct_root_busy, &eff_sel, &ltx, &ftx, &dtx, &atx, &rtx);

    pages::actions::connect(&ui, &api, &action_ticks);

    // poll the daemon once a second in a worker thread, hand snapshots to the UI thread
    let (tx, rx) = std::sync::mpsc::channel::<Snap>();
    {
        let api = api.clone();
        std::thread::spawn(move || {
            // when the daemon does not answer, the window starts its user service itself (model::service)
            let mut unit: Option<bool> = None; // checked once, the first time the daemon is missing
            let mut last_try: Option<std::time::Instant> = None;
            let mut tries = 0u32;
            loop {
                let snap = snapshot(&api);
                let connected = snap.connected;
                if tx.send(snap).is_err() {
                    break;
                }
                if !connected && unit.is_none() {
                    unit = Some(model::service::unit_exists());
                }
                let now = std::time::Instant::now();
                if model::service::should_try_start(connected, unit == Some(true), last_try, tries, now) {
                    last_try = Some(now);
                    tries += 1;
                    // its own thread: systemctl must not hold up the snapshots
                    std::thread::spawn(|| {
                        model::service::start_unit();
                    });
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        });
    }
    // debug hooks for checking the window without a mouse; not documented for users
    // Local folder picker dialog (opened by folders-pick-local for a Drive path)
    let picker = Rc::new(RefCell::new(PickerState::default()));
    let dirs_model = Rc::new(VecModel::<DirRow>::default());
    ui.set_picker_dirs(ModelRc::from(dirs_model.clone()));
    let (ptx, prx) = channel::<(u64, Result<Value, String>)>();
    let _pick_timer = wiring::picker::connect(&ui, &api, &picker, &dirs_model, &ptx, prx, &folders, &tree_model, &changes_model, &result);
    // CULUMBUS_CHECK=path1,path2: tick these tree paths once the root is loaded; CULUMBUS_APPLY=1: then press Apply
    // These hooks press buttons and change ticks by themselves, so they work only with CULUMBUS_DEBUG=1.
    let debug_checks: Vec<String> = debug_env("CULUMBUS_CHECK").map(|v| v.split(',').filter(|p| !p.is_empty()).map(String::from).collect()).unwrap_or_default();
    let debug_apply = debug_env("CULUMBUS_APPLY").is_some();
    let (debug_allow, debug_allow_done) = (debug_env("CULUMBUS_ALLOW").is_some(), Cell::new(false));
    // CULUMBUS_PICK=<drive path>: after the ticks open the folder dialog for it; CULUMBUS_PICK_CHOOSE=<abs path>: after its first listing choose that folder (then APPLY runs)
    // CULUMBUS_OPEN=path1,path2: expand these folders (and their parents) once the root is loaded
    let debug_open: Vec<String> = debug_env("CULUMBUS_OPEN").map(|v| v.split(',').filter(|p| !p.is_empty()).map(String::from).collect()).unwrap_or_default();
    let debug_open_todo = Cell::new(!debug_open.is_empty());
    // CULUMBUS_PICK=@root opens the dialog for the account root folder
    let debug_pick = debug_env("CULUMBUS_PICK").filter(|p| !p.is_empty()).map(|p| if p == "@root" { pages::fs::ROOT_TARGET.to_string() } else { p });
    let debug_choose = debug_env("CULUMBUS_PICK_CHOOSE").filter(|p| !p.is_empty());
    let (dbg_picker, dbg_dirs) = (picker.clone(), dirs_model.clone());
    let debug_done = Cell::new(0u8);
    let timer = slint::Timer::default();
    {
        let (ui_w, selected, last, eff_sel) = (ui.as_weak(), selected.clone(), last.clone(), eff_sel.clone());
        let (api, folders, tree_model) = (api.clone(), folders.clone(), tree_model.clone());
        let (changes_model, result) = (changes_model.clone(), result.clone());
        let (journal, journal_model, jtx) = (journal.clone(), journal_model.clone(), jtx.clone());
        let (conflicts_model, copies_model, ctx) = (conflicts_model.clone(), copies_model.clone(), ctx.clone());
        let (shown_acc, acct_root_busy) = (shown_acc.clone(), acct_root_busy.clone());
        let action_ticks = action_ticks.clone();
        let mut ticks = 0u32;
        let mut poll_ticks = 0u32;
        let (settings, stx) = (settings.clone(), stx.clone());
        let (login, gtx) = (login.clone(), gtx.clone());
        let (report, rptx) = (report.clone(), rptx.clone());
        let mut r_open = false;
        let dbg_note = debug_env("CULUMBUS_REPORT_NOTE");
        let dbg_save = debug_env("CULUMBUS_REPORT_SAVE").is_some();
        let (mut dbg_note_todo, mut dbg_save_todo) = (dbg_note.is_some(), dbg_save);
        let (mut g_ticks, mut g_inflight) = (0u32, false);
        let (mut s_ticks, mut s_inflight) = (0u32, false);
        let mut s_last: Option<std::time::Instant> = None; // last settings load start; failed loads retry no more than every 5 s
        timer.start(slint::TimerMode::Repeated, Duration::from_millis(250), move || {
            let mut newest = None;
            while let Ok(s) = rx.try_recv() {
                newest = Some(s);
            }
            let Some(ui) = ui_w.upgrade() else { return };
            // auto-hide of an ok banner; a closed banner resets the countdown
            if ui.get_action_error().is_empty() {
                action_ticks.store(0, Ordering::Relaxed);
            } else {
                let n = action_ticks.load(Ordering::Relaxed);
                if n > 0 {
                    action_ticks.store(n - 1, Ordering::Relaxed);
                    if n == 1 {
                        ui.set_action_error("".into());
                    }
                }
            }
            if let Some(s) = newest {
                eff_sel.set(apply(&ui, &s, selected.get(), &shown_acc));
                *last.borrow_mut() = s;
            }
            // account changed (or first snapshot): restart the tree and load its root
            let sel = eff_sel.get();
            if sel == 0 && folders.borrow().account != 0 {
                // the last account is gone: drop its tree and errors, send no requests for account 0
                folders.borrow_mut().clear();
                result.replace(String::new());
                refresh_folders(&ui, &folders.borrow(), &tree_model, &changes_model, &result.borrow());
            }
            if sel != 0 && folders.borrow().account != sel {
                folders.borrow_mut().reset(sel);
                result.replace(String::new());
                refresh_folders(&ui, &folders.borrow(), &tree_model, &changes_model, &result.borrow());
                spawn_load(&api, &ltx, sel, String::new());
            }
            // first Drive listing still running: ask for the root again every 3 s until it is done
            if folders.borrow_mut().poll_due(ui.get_page() == "folders", &mut poll_ticks) {
                spawn_load(&api, &ltx, sel, String::new());
            }
            while let Ok((acc, path, res)) = lrx.try_recv() {
                if acc == folders.borrow().account {
                    if let Some(e) = folders.borrow_mut().apply_loaded(&path, res) {
                        result.replace(e);
                    }
                    if path.is_empty() && debug_open_todo.get() && folders.borrow().tree.kids.contains_key("") {
                        debug_open_todo.set(false);
                        for p in &debug_open {
                            let mut cur = String::new();
                            for part in p.split('/') {
                                if !cur.is_empty() { cur.push('/'); }
                                cur.push_str(part);
                                folders.borrow_mut().tree.open.insert(cur.clone());
                            }
                        }
                    }
                    refresh_folders(&ui, &folders.borrow(), &tree_model, &changes_model, &result.borrow());
                    let gen = folders.borrow().gen;
                    if folders.borrow().tree.kids.contains_key(&path) {
                        if folders.borrow_mut().want_files(&path) {
                            spawn_files(&api, &ftx, acc, gen, path.clone());
                        }
                        // opened by CULUMBUS_OPEN: load the open sub-folders that are still unknown
                        if !debug_open.is_empty() {
                            let todo: Vec<String> = { let st = folders.borrow(); st.tree.kids[&path].iter().filter(|k| st.tree.open.contains(*k) && st.tree.needs_load(k) && !st.tree.kids_err.contains_key(*k)).cloned().collect() };
                            for k in todo { spawn_load(&api, &ltx, acc, k); }
                        }
                    }
                }
            }
            while let Ok((acc, gen, path, res)) = frx.try_recv() {
                let step = folders.borrow_mut().finish_files(gen, &path);
                if acc != folders.borrow().account { continue; }
                match step {
                    pages::folders::FilesStep::Stale => {}
                    pages::folders::FilesStep::Reload => spawn_files(&api, &ftx, acc, gen, path),
                    pages::folders::FilesStep::Apply => {
                        {
                            let mut st = folders.borrow_mut();
                            match res { Ok(f) => st.tree.apply_files(&path, f), Err(e) => st.files_failed(&path, &e) }
                            st.release_pick(&path);
                        }
                        refresh_folders(&ui, &folders.borrow(), &tree_model, &changes_model, &result.borrow());
                    }
                }
            }
            while let Ok((acc, gen, folder, all, on, res)) = drx.try_recv() {
                if acc == folders.borrow().account && gen == folders.borrow().gen {
                    result.replace(pages::folders::files_result_text(all, on, &res));
                    // busy stays on until the folder's files are reloaded (no clicks on a stale tick)
                    let start = {
                        let mut st = folders.borrow_mut();
                        st.awaiting = Some(folder.clone());
                        st.reload_files(&folder)
                    };
                    if start { spawn_files(&api, &ftx, acc, gen, folder.clone()); }
                    // parent listing refreshes the folder's state / chip
                    spawn_load(&api, &ltx, acc, model::pending::parent_of(&folder).to_string());
                    refresh_folders(&ui, &folders.borrow(), &tree_model, &changes_model, &result.borrow());
                }
            }
            while let Ok((acc, done, bad)) = arx.try_recv() {
                if acc == folders.borrow().account {
                    result.replace(result_text(&done, &bad));
                    let paths = folders.borrow_mut().refresh_all();
                    refresh_folders(&ui, &folders.borrow(), &tree_model, &changes_model, &result.borrow());
                    for p in paths {
                        spawn_load(&api, &ltx, acc, p);
                    }
                }
            }
            while let Ok((acc, token, label, value, files_off, res)) = rrx.try_recv() {
                // the token ties the answer to its own request (account switches and repeats make older ones stale)
                let same = acc == folders.borrow().account;
                if same && folders.borrow_mut().finish_root(token) {
                    result.replace(pages::folders::root_result_text(&label, ui.get_account_links() as i64, &folders.borrow().root, &value, files_off, &res));
                    if files_off && res.is_ok() {
                        if let Some(r) = folders.borrow_mut().root_files.as_mut() { r.enabled = false; }
                    }
                    refresh_folders(&ui, &folders.borrow(), &tree_model, &changes_model, &result.borrow());
                    // reload even on Err: the daemon may have done it after our timeout
                    spawn_load(&api, &ltx, acc, String::new());
                }
            }
            // Account page folder: the busy flag is always cleared; the text is shown only if the same account is still selected
            while let Ok((acc, requested, old_root, links, files_off, res)) = arrx.try_recv() {
                ui.set_account_busy(false);
                acct_root_busy.set(false);
                if acc == folders.borrow().account && files_off && res.is_ok() {
                    // the daemon switched "Файлы из корня" off: the Folders page must show that
                    if let Some(r) = folders.borrow_mut().root_files.as_mut() { r.enabled = false; }
                    refresh_folders(&ui, &folders.borrow(), &tree_model, &changes_model, &result.borrow());
                }
                // reload the root node (even on Err: the daemon may have finished after our timeout)
                if acc == folders.borrow().account { spawn_load(&api, &ltx, acc, String::new()); }
                if acc != eff_sel.get() { continue; } // another account is selected now: stale text
                let text = pages::folders::root_result_text("root", links, &old_root, &requested, files_off, &res);
                match res {
                    Err(_) => ui.set_account_notice(text.into()),
                    Ok(()) => {
                        ui.set_account_notice("".into());
                        ui.set_account_root_result(text.into());
                    }
                }
            }
            // journal: load on first open / account change, then reload the first page every 10 s while open
            if ui.get_page() == "journal" && sel != 0 {
                ticks += 1;
                if journal.borrow().account != sel {
                    journal.borrow_mut().reset(sel);
                    refresh_journal(&ui, &journal.borrow(), &journal_model, &conflicts_model, &copies_model);
                    spawn_log(&api, &jtx, sel, journal.borrow().gen, journal.borrow().log_query(None), LogMode::Replace);
                    spawn_conflicts(&api, &ctx);
                    ticks = 0;
                } else if ticks >= 40 {
                    ticks = 0;
                    spawn_log(&api, &jtx, sel, journal.borrow().gen, journal.borrow().log_query(None), LogMode::Auto);
                    spawn_conflicts(&api, &ctx);
                }
            } else {
                ticks = 0;
            }
            if journal.borrow_mut().tick_note() {
                refresh_journal(&ui, &journal.borrow(), &journal_model, &conflicts_model, &copies_model);
            }
            while let Ok((acc, gen, mode, res)) = jrx.try_recv() {
                if journal.borrow_mut().apply_reply(acc, gen, mode, res) {
                    refresh_journal(&ui, &journal.borrow(), &journal_model, &conflicts_model, &copies_model);
                }
            }
            while let Ok(msg) = crx.try_recv() {
                match msg {
                    ConfMsg::Conflicts(Ok(v)) => journal.borrow_mut().apply_conflicts(parse_conflicts(&v)),
                    ConfMsg::Conflicts(Err(e)) | ConfMsg::Note(e) => journal.borrow_mut().set_note(&e),
                }
                refresh_journal(&ui, &journal.borrow(), &journal_model, &conflicts_model, &copies_model);
            }
            // settings: load on first open, then every 10 s while open (the interval field is only reset by load/save)
            if ui.get_page() == "settings" {
                s_ticks += 1;
                let retry_ok = s_last.map_or(true, |t| t.elapsed() >= Duration::from_secs(5));
                if !s_inflight && ((!settings.borrow().loaded && retry_ok) || s_ticks >= 40) {
                    s_ticks = 0;
                    s_last = Some(std::time::Instant::now());
                    s_inflight = true;
                    spawn_settings_load(&api, &stx);
                }
            } else {
                s_ticks = 0;
            }
            while let Ok(msg) = srx.try_recv() {
                match msg {
                    SettingsMsg::IgnoreDone { result, list, clear } => {
                        let mut st = settings.borrow_mut();
                        st.ign_busy = false;
                        st.ign_check.clear();
                        st.apply_ignore(list);
                        match result {
                            Ok(_) => {
                                if clear.as_deref().is_some_and(|r| ui.get_ign_new().trim() == r) {
                                    ui.set_ign_new("".into());
                                }
                            }
                            Err(e) => st.ign_error = ignore_error_text(&e),
                        }
                        refresh_settings(&ui, &st, false);
                    }
                    SettingsMsg::Checked { path, result } => {
                        settings.borrow_mut().apply_check(&path, result);
                        refresh_settings(&ui, &settings.borrow(), false);
                    }
                    SettingsMsg::Loaded { settings: res, autostart, ignore } => {
                        s_inflight = false;
                        let first = !settings.borrow().loaded;
                        match res {
                            Ok(v) => settings.borrow_mut().apply_loaded(&v),
                            Err(e) => settings.borrow_mut().failed(&format!("Не удалось загрузить настройки: {e}")),
                        }
                        if let Ok(v) = autostart {
                            settings.borrow_mut().apply_autostart(&v);
                        }
                        if !settings.borrow().ign_busy {
                            settings.borrow_mut().apply_ignore(ignore);
                        }
                        refresh_settings(&ui, &settings.borrow(), first);
                    }
                    SettingsMsg::Saved { key, value, result } => {
                        let with_poll = key == "poll-interval";
                        match result {
                            Ok(v) if key == "autostart" => {
                                let mut st = settings.borrow_mut();
                                st.apply_autostart(&v);
                                if v.get("enabled").is_none() {
                                    st.autostart = value == "on";
                                }
                                st.notice.clear();
                            }
                            Ok(_) => settings.borrow_mut().saved(&key, &value),
                            Err(e) => settings.borrow_mut().failed(&e),
                        }
                        refresh_settings(&ui, &settings.borrow(), with_poll);
                    }
                }
            }
            // login: load on first open, then every 2 s while open to notice a finished sign-in
            if ui.get_page() == "login" {
                g_ticks += 1;
                if !g_inflight && (!login.borrow().loaded || g_ticks >= 8) {
                    g_ticks = 0;
                    g_inflight = true;
                    let (api, gtx) = (api.clone(), gtx.clone());
                    std::thread::spawn(move || {
                        let _ = gtx.send(LoginMsg::Info(api.get("/api/google")));
                    });
                }
            } else {
                g_ticks = 0;
                // left the login page: the add-mode watch ends, a later account added elsewhere must not switch the window
                login.borrow_mut().watch_known = None;
            }
            while let Ok(msg) = grx.try_recv() {
                match msg {
                    LoginMsg::Info(res) => {
                        g_inflight = false;
                        let mut st = login.borrow_mut();
                        st.loaded = true;
                        match res {
                            Ok(v) => {
                                let info = parse_google(&v);
                                if info.signed_in && !st.info.signed_in && !st.step.is_empty() {
                                    st.step = "Готово: вход выполнен".into();
                                }
                                // only the result of the attempt this window started (a poll from before the button press is stale)
                                if let Some(r) = info.result.clone().filter(|r| is_current(r, st.attempt)).filter(|_| !st.step.is_empty() || st.watch_known.is_some()) {
                                    if let Some(msg) = failure_notice(&r) {
                                        // the sign-in ended without an account: say why, and do not wait for a result any more
                                        st.notice = msg;
                                        st.step.clear();
                                        st.watch_known = None;
                                    } else if !is_success(&r) {
                                        // neither an account nor an error: not an answer to show
                                    } else if r.already_added && st.watch_known.is_some() {
                                        // add mode came back with an account we already have: not a success
                                        st.notice = already_added_message(&r.email);
                                        st.step.clear();
                                        st.watch_known = None;
                                    } else if st.watch_known.is_none() {
                                        st.step = "Готово: вход выполнен".into(); // relogin / first sign-in
                                    }
                                }
                                st.info = info;
                            }
                            Err(e) => st.notice = format!("Не удалось загрузить состояние входа: {e}"),
                        }
                        drop(st);
                        refresh_login(&ui, &login.borrow());
                    }
                    LoginMsg::Done { what, result } => {
                        {
                            let mut st = login.borrow_mut();
                            st.busy = false;
                            match (what, result) {
                                (_, Err(e)) => {
                                // a failed start must not leave the add-mode watch behind
                                if what == "start" {
                                    st.watch_known = None;
                                }
                                st.notice = e
                            }
                                ("client", Ok(_)) => {
                                    st.notice.clear();
                                    st.saved_tick += 1; // closes the replace-keys form
                                }
                                ("start", Ok(v)) => {
                                    st.attempt = parse_attempt(&v).ok();
                                    st.step = "Откройте страницу входа в браузере и разрешите доступ".into();
                                }
                                ("finish", Ok(_)) => st.step = "Проверяю вход…".into(),
                                _ => {}
                            }
                            // reload the state right away (also after errors: the daemon may have changed it)
                            st.loaded = false;
                        }
                        refresh_login(&ui, &login.borrow());
                    }
                }
            }
            // add mode: a new account in the snapshot means the sign-in worked: select it and open its folders
            let added = {
                let st = login.borrow();
                st.watch_known.as_ref().and_then(|k| new_account(k, &last.borrow().accounts.iter().map(|a| a.0).collect::<Vec<_>>()))
            };
            if let Some(id) = added {
                {
                    let mut st = login.borrow_mut();
                    st.watch_known = None;
                    st.step.clear();
                    st.notice.clear();
                }
                selected.set(id);
                eff_sel.set(apply(&ui, &last.borrow(), id, &shown_acc));
                ui.set_page("folders".into());
                refresh_login(&ui, &login.borrow());
            }
            // report: a fresh build on every open and after every change of the inputs (one at a time; the tick is the debounce)
            if ui.get_page() == "report" {
                if !r_open {
                    r_open = true;
                    report.borrow_mut().touch_open();
                    refresh_report(&ui, &report.borrow());
                }
                if dbg_note_todo {
                    dbg_note_todo = false;
                    if let Some(n) = &dbg_note {
                        ui.set_rp_note(n.as_str().into());
                        report.borrow_mut().set_note(n, now_ms());
                    }
                }
                if report.borrow().build_due(now_ms()) {
                    let (gen, req) = report.borrow_mut().begin_build();
                    refresh_report(&ui, &report.borrow());
                    let (api, rptx) = (api.clone(), rptx.clone());
                    std::thread::spawn(move || {
                        let _ = rptx.send(ReportMsg::Built(gen, api.post_json_slow(&req.path, &req.body)));
                    });
                }
                if dbg_save_todo && report.borrow().ready() {
                    dbg_save_todo = false;
                    ui.invoke_report_save();
                }
            } else {
                r_open = false;
            }
            while let Ok(msg) = rprx.try_recv() {
                match msg {
                    ReportMsg::Built(gen, res) => report.borrow_mut().apply_built(gen, res),
                    ReportMsg::Done { what, result } => report.borrow_mut().apply_action(what, result),
                }
                refresh_report(&ui, &report.borrow());
            }
            // CULUMBUS_ALLOW=1 (debug): open the "allow deletions" dialog once, as soon as the daemon reports stops
            if debug_allow && !debug_allow_done.get() && !model::allow::guards().is_empty() {
                debug_allow_done.set(true);
                ui.invoke_allow_deletes_open();
            }
            // debug hooks (see above): run the same callbacks once, after the root has loaded
            if debug_done.get() == 0 && (!debug_checks.is_empty() || debug_pick.is_some()) && !folders.borrow().rows().is_empty() {
                debug_done.set(1);
                for p in &debug_checks {
                    ui.invoke_folders_toggle_check(p.as_str().into());
                }
                if let Some(p) = &debug_pick {
                    ui.invoke_folders_pick_local(p.as_str().into());
                } else if debug_apply {
                    ui.invoke_folders_apply();
                }
            }
            if debug_done.get() == 1 && debug_pick.is_some() {
                let ready = { let st = dbg_picker.borrow(); st.open && !st.busy && !st.listing.path.is_empty() };
                if ready {
                    debug_done.set(2);
                    if let Some(c) = &debug_choose {
                        let target = dbg_picker.borrow().target.clone();
                        dbg_picker.borrow_mut().close();
                        refresh_picker(&ui, &dbg_picker.borrow(), &dbg_dirs);
                        if target == pages::fs::ACCOUNT_ROOT_TARGET {
                            ui.set_account_root_edit(c.as_str().into());
                            ui.invoke_account_save_root(c.as_str().into());
                        } else if target == pages::fs::ROOT_TARGET {
                            ui.set_folders_root_edit(c.as_str().into());
                            ui.invoke_folders_save_root(c.as_str().into());
                        } else {
                            folders.borrow_mut().pending.set_local(&target, c);
                            refresh_folders(&ui, &folders.borrow(), &tree_model, &changes_model, &result.borrow());
                            if debug_apply { ui.invoke_folders_apply(); }
                        }
                    }
                }
            }
        });
    }
    // CULUMBUS_SNAPSHOT=/path/x.ppm: save a picture of the window after CULUMBUS_SNAPSHOT_DELAY seconds (default 2) and quit (for checking the layout without a screen grab)
    let snap_timer = slint::Timer::default();
    if let Some(path) = debug_env("CULUMBUS_SNAPSHOT") {
        let ui_w = ui.as_weak();
        let delay = debug_env("CULUMBUS_SNAPSHOT_DELAY").and_then(|v| v.parse::<f64>().ok()).filter(|s| *s >= 0.0).unwrap_or(2.0);
        snap_timer.start(slint::TimerMode::SingleShot, Duration::from_secs_f64(delay), move || {
            if let Some(ui) = ui_w.upgrade() {
                if let Ok(buf) = ui.window().take_snapshot() {
                    let mut out = format!("P6\n{} {}\n255\n", buf.width(), buf.height()).into_bytes();
                    for px in buf.as_slice() {
                        out.extend_from_slice(&[px.r, px.g, px.b]);
                    }
                    let _ = std::fs::write(&path, out);
                }
            }
            let _ = slint::quit_event_loop();
        });
    }
    ui.run().expect("run");
}

#[cfg(test)]
mod layout_tests {
    use super::*;
    use i_slint_backend_testing::ElementHandle;

    #[test]
    fn journal_blocks_have_height() {
        // Element lookup needs debug info (enabled in build.rs).
        i_slint_backend_testing::init_no_event_loop();
        let ui = MainWindow::new().unwrap();
        ui.set_page("journal".into());
        ui.set_journal_conflicts(ModelRc::new(VecModel::from(vec![ConflictRow { path: "a/Plan.xlsx".into(), info: "x".into() }])));
        ui.set_journal_copies(ModelRc::new(VecModel::from(vec![
            CopyRow { key: "k1".into(), when: "1".into(), path: "r".into(), side: "компьютер".into(), size: "1".into(), restorable: true },
            CopyRow { key: "k2".into(), when: "1".into(), path: "n".into(), side: "облако".into(), size: "0".into(), restorable: false },
        ])));
        // the size of the real window in the snapshots (1000x640)
        ui.window().set_size(slint::LogicalSize::new(1000.0, 640.0));
        ui.show().unwrap();
        for id in ["JournalPage::conflicts-box", "JournalPage::copies-box"] {
            let found: Vec<_> = ElementHandle::find_by_element_id(&ui, id).collect();
            assert_eq!(found.len(), 1, "{id} must exist when its model is non-empty");
            let (pos, size) = (found[0].absolute_position(), found[0].size());
            assert!(size.height > 40.0, "{id} has no height: {size:?}");
            assert!(pos.y + size.height <= 640.0, "{id} is pushed out of the window: {pos:?} {size:?}");
        }
    }

    #[test]
    fn account_and_settings_pages_build() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = MainWindow::new().unwrap();
        ui.window().set_size(slint::LogicalSize::new(1000.0, 640.0));
        ui.set_page("settings".into());
        ui.show().unwrap();
        // the folder moved to the Account page: Settings has no such card any more
        assert_eq!(ElementHandle::find_by_element_id(&ui, "AccountPage::root-card").count(), 0);
        ui.set_page("account".into());
        ui.set_account_mail("a@example.org".into());
        ui.set_account_root("/home/u/Drive".into());
        ui.set_account_root_edit("/home/u/Drive".into());
        ui.set_account_root_result("Готово".into());
        slint::platform::update_timers_and_animations();
        let found: Vec<_> = ElementHandle::find_by_element_id(&ui, "AccountPage::root-card").collect();
        assert_eq!(found.len(), 1, "folder card must exist on the Account page");
        let (pos, size) = (found[0].absolute_position(), found[0].size());
        assert!(size.height > 60.0, "folder card has no height: {size:?}");
        assert!(pos.x + size.width <= 1000.0 && pos.y + size.height <= 640.0, "folder card is outside the window: {pos:?} {size:?}");
    }

    #[test]
    fn action_banner_kinds_build() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = MainWindow::new().unwrap();
        ui.window().set_size(slint::LogicalSize::new(1000.0, 640.0));
        for kind in [0, 1, 2] {
            ui.set_action_kind(kind);
            ui.set_action_error("Проверка запущена".into());
            ui.show().unwrap();
        }
    }

    #[test]
    fn esc_closes_the_folder_dialog() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = MainWindow::new().unwrap();
        ui.window().set_size(slint::LogicalSize::new(1000.0, 640.0));
        let cancelled = Rc::new(std::cell::Cell::new(0));
        let c = cancelled.clone();
        ui.on_picker_cancel(move || c.set(c.get() + 1));
        ui.show().unwrap();
        ui.set_picker_open(true);
        slint::platform::update_timers_and_animations();
        let esc: slint::SharedString = slint::platform::Key::Escape.into();
        ui.window().dispatch_event(slint::platform::WindowEvent::KeyPressed { text: esc.clone() });
        ui.window().dispatch_event(slint::platform::WindowEvent::KeyReleased { text: esc });
        assert_eq!(cancelled.get(), 1, "Esc must act as Cancel");
    }
}

#[cfg(test)]
mod debug_env_tests {
    use super::debug_env_with;

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |n| pairs.iter().find(|(k, _)| *k == n).map(|(_, v)| v.to_string())
    }

    #[test]
    fn value_only_with_debug_one() {
        let on = [("CULUMBUS_DEBUG", "1"), ("CULUMBUS_PAGE", "status")];
        assert_eq!(debug_env_with(env(&on), "CULUMBUS_PAGE").as_deref(), Some("status"));
        assert_eq!(debug_env_with(env(&on), "CULUMBUS_SNAPSHOT"), None);
    }

    #[test]
    fn none_without_exact_debug_one() {
        for dbg in [None, Some("0"), Some(""), Some("true"), Some("11")] {
            let mut pairs = vec![("CULUMBUS_SNAPSHOT", "/tmp/x.ppm")];
            if let Some(d) = dbg {
                pairs.push(("CULUMBUS_DEBUG", d));
            }
            assert_eq!(debug_env_with(env(&pairs), "CULUMBUS_SNAPSHOT"), None, "debug={dbg:?}");
        }
    }
}
