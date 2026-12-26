//! The main 250 ms poll timer: takes the daemon snapshots and the answers of worker threads from the channels
//! and shows them in the window. One function per kind of message; the order inside one tick matters.
use crate::api::Api;
use crate::debug::Hooks;
use crate::model::conflicts::parse_conflicts;
use crate::model::google::{already_added_message, failure_notice, is_current, is_success, new_account, parse_attempt, parse_google};
use crate::model::status::{fmt_size, Snap};
use crate::pages::folders::{result_text, FoldersState};
use crate::pages::fs::PickerState;
use crate::pages::journal::{JournalState, LogMode};
use crate::pages::settings::{ignore_error_text, SettingsState};
use crate::model::report::ReportState;
use crate::wiring::folders::{refresh_folders, spawn_files, spawn_load};
use crate::wiring::journal::{refresh_journal, spawn_conflicts, spawn_log, ConfMsg, LogLoaded};
use crate::wiring::login::{refresh_login, LoginMsg, LoginUi};
use crate::wiring::picker::refresh_picker;
use crate::wiring::report::{now_ms, refresh_report, ReportMsg};
use crate::wiring::settings::{refresh_settings, spawn_settings_load, SettingsMsg};
use crate::{model, pages, Acc, AccountRootDone, AlertRow, Applied, ChangeRow, ConflictRow, CopyRow, DirRow, EventRow, FileDone, FilesLoaded, LinkRow, Loaded, MainWindow, RootDone, TreeRow};
use slint::{Color, ComponentHandle, ModelRc, SharedString, VecModel};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

const COLORS: [u32; 6] = [0x4B50D6, 0xC2571A, 0x17794F, 0x8A3FB5, 0x1B7FA8, 0xB5334F];

fn mail_of(s: &Snap, id: i64) -> String {
    s.accounts.iter().find(|a| a.0 == id).map(|a| a.2.clone()).unwrap_or_default()
}


/// Shows the snapshot and returns the account that is really selected.
pub(crate) fn apply(ui: &MainWindow, s: &Snap, selected: i64, shown_acc: &Cell<i64>) -> i64 {
    // questions the user has just answered disappear at once, not at the next pass
    let shown = model::missing::hide_answered(s);
    let s = &shown;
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
    ui.set_progress_text(SharedString::from(s.progress.text()));
    ui.set_progress_short(SharedString::from(s.progress.short()));
    ui.set_progress_frac(s.progress.fraction().unwrap_or(-1.0));
    ui.set_paused(s.paused);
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
    // an unanswered request is "not known yet", not "no connection", until the grace period is over
    ui.set_connected(s.connected || !s.conn_down);
    // guard banner: from the last pass of every account; gone as soon as the guard no longer trips
    model::allow::set_guards(s.guards.clone());
    // the open dialog keeps showing its own snapshot; it is only told whether the daemon's list moved on
    let (lines, stale) = model::allow::with_dialog(|d| (d.lines(), d.stale(&s.guards)));
    ui.set_ad_list(SharedString::from(lines));
    ui.set_ad_stale(stale);
    ui.set_update_version(SharedString::from(s.update_latest.as_str()));
    ui.set_update_line(SharedString::from(model::status::update_line(&s.update_latest, &s.update_current)));
    ui.set_no_account(model::status::no_accounts(s));
    // attention indicator: one list for everything that needs the user (guard, sign-in, conflicts, errors, no connection)
    let alerts: Vec<AlertRow> = model::attention::alerts(s).into_iter().map(|a| AlertRow { kind: a.kind as i32, text: a.text.into(), detail: a.detail.into(), action: a.action.into(), acc: a.account, key: a.key.into(), op1: a.op1.into(), op2: a.op2.into(), action2: a.action2.into() }).collect();
    ui.set_alerts_tall(alerts.iter().filter(|a| a.kind == 5).count() as i32);
    ui.set_alerts(ModelRc::new(VecModel::from(alerts)));
    // Status tiles: totals over all links, not per account
    ui.set_st_links(SharedString::from(s.totals.links.to_string()));
    ui.set_st_items(SharedString::from(s.totals.items.to_string()));
    ui.set_st_size(SharedString::from(fmt_size(s.totals.size)));
    ui.set_st_free(SharedString::from(s.totals.disk_free.map(fmt_size).unwrap_or_else(|| "—".to_string())));
    ui.set_st_symlinks(SharedString::from(model::status::symlinks_note(s.symlinks)));
    sel
}

/// Receiving ends of every channel the poll timer drains.
pub(crate) struct Receivers {
    pub snap: Receiver<Snap>,
    pub loaded: Receiver<Loaded>,
    pub files: Receiver<FilesLoaded>,
    pub file_done: Receiver<FileDone>,
    pub applied: Receiver<Applied>,
    pub root: Receiver<RootDone>,
    pub account_root: Receiver<AccountRootDone>,
    pub log: Receiver<LogLoaded>,
    pub conflicts: Receiver<ConfMsg>,
    pub settings: Receiver<SettingsMsg>,
    pub login: Receiver<LoginMsg>,
    pub report: Receiver<ReportMsg>,
}

/// Sending ends the timer itself needs to start worker threads.
pub(crate) struct Senders {
    pub loaded: Sender<Loaded>,
    pub files: Sender<FilesLoaded>,
    pub log: Sender<LogLoaded>,
    pub conflicts: Sender<ConfMsg>,
    pub settings: Sender<SettingsMsg>,
    pub login: Sender<LoginMsg>,
    pub report: Sender<ReportMsg>,
}

/// Window state shared with the callbacks.
pub(crate) struct Shared {
    pub api: Arc<Api>,
    pub selected: Rc<Cell<i64>>,
    pub last: Rc<RefCell<Snap>>,
    pub eff_sel: Rc<Cell<i64>>,
    pub shown_acc: Rc<Cell<i64>>,
    pub acct_root_busy: Rc<Cell<bool>>,
    pub action_ticks: Arc<AtomicU32>,
    pub folders: Rc<RefCell<FoldersState>>,
    pub tree_model: Rc<VecModel<TreeRow>>,
    pub changes_model: Rc<VecModel<ChangeRow>>,
    pub result: Rc<RefCell<String>>,
    pub journal: Rc<RefCell<JournalState>>,
    pub journal_model: Rc<VecModel<EventRow>>,
    pub conflicts_model: Rc<VecModel<ConflictRow>>,
    pub copies_model: Rc<VecModel<CopyRow>>,
    pub settings: Rc<RefCell<SettingsState>>,
    pub login: Rc<RefCell<LoginUi>>,
    pub report: Rc<RefCell<ReportState>>,
    pub picker: Rc<RefCell<PickerState>>,
    pub dirs_model: Rc<VecModel<DirRow>>,
}

/// State of the poll timer: shared window state, channels and the counters kept between ticks.
struct Poll {
    ui_w: slint::Weak<MainWindow>,
    s: Shared,
    rx: Receivers,
    tx: Senders,
    dbg: Hooks,
    ticks: u32,
    poll_ticks: u32,
    r_open: bool,
    g_ticks: u32,
    g_inflight: bool,
    s_ticks: u32,
    s_inflight: bool,
    /// last settings load start; failed loads retry no more than every 5 s
    s_last: Option<std::time::Instant>,
    conn: model::status::ConnTrack,
}

/// Starts the 250 ms poll timer. The returned timer must live until the event loop ends.
pub(crate) fn connect(ui: &MainWindow, shared: Shared, rx: Receivers, tx: Senders, dbg: Hooks) -> slint::Timer {
    let timer = slint::Timer::default();
    let mut poll = Poll { ui_w: ui.as_weak(), s: shared, rx, tx, dbg, ticks: 0, poll_ticks: 0, r_open: false, g_ticks: 0, g_inflight: false, s_ticks: 0, s_inflight: false, s_last: None, conn: model::status::ConnTrack::new(now_ms()) };
    timer.start(slint::TimerMode::Repeated, Duration::from_millis(250), move || poll.tick());
    timer
}

impl Poll {
    fn tick(&mut self) {
        let mut newest = None;
        while let Ok(s) = self.rx.snap.try_recv() {
            newest = Some(s);
        }
        let Some(ui) = self.ui_w.upgrade() else { return };
        self.auto_hide_banner(&ui);
        // The clock decides "no connection" on every tick, not the return of a request; a failed answer never wipes the data.
        let changed = self.conn.feed(&mut self.s.last.borrow_mut(), newest, now_ms());
        if changed {
            let s = self.s.last.borrow();
            self.s.eff_sel.set(apply(&ui, &s, self.s.selected.get(), &self.s.shown_acc));
        }
        let sel = self.s.eff_sel.get();
        self.follow_account(&ui, sel);
        self.drain_loaded(&ui);
        self.drain_files(&ui);
        self.drain_file_done(&ui);
        self.drain_applied(&ui);
        self.drain_root(&ui);
        self.drain_account_root(&ui);
        self.schedule_journal(&ui, sel);
        self.drain_log(&ui);
        self.drain_conflicts(&ui);
        self.schedule_settings(&ui);
        self.drain_settings(&ui);
        self.schedule_login(&ui);
        self.drain_login(&ui);
        self.follow_added_account(&ui);
        self.schedule_report(&ui);
        self.drain_report(&ui);
        self.debug_allow(&ui);
        self.debug_actions(&ui);
    }

    fn refresh_folders(&self, ui: &MainWindow) {
        let s = &self.s;
        refresh_folders(ui, &s.folders.borrow(), &s.tree_model, &s.changes_model, &s.result.borrow());
    }

    fn refresh_journal(&self, ui: &MainWindow) {
        let s = &self.s;
        refresh_journal(ui, &s.journal.borrow(), &s.journal_model, &s.conflicts_model, &s.copies_model);
    }

    /// Auto-hide of an ok banner; a closed banner resets the countdown.
    fn auto_hide_banner(&self, ui: &MainWindow) {
        let action_ticks = &self.s.action_ticks;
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
    }

    /// Account changed (or first snapshot): restart the tree and load its root.
    fn follow_account(&mut self, ui: &MainWindow, sel: i64) {
        let s = &self.s;
        if sel == 0 && s.folders.borrow().account != 0 {
            // the last account is gone: drop its tree and errors, send no requests for account 0
            s.folders.borrow_mut().clear();
            s.result.replace(String::new());
            self.refresh_folders(ui);
        }
        if sel != 0 && s.folders.borrow().account != sel {
            s.folders.borrow_mut().reset(sel);
            s.result.replace(String::new());
            self.refresh_folders(ui);
            spawn_load(&s.api, &self.tx.loaded, sel, String::new());
        }
        // first Drive listing still running: ask for the root again every 3 s until it is done
        if s.folders.borrow_mut().poll_due(ui.get_page() == "folders", &mut self.poll_ticks) {
            spawn_load(&s.api, &self.tx.loaded, sel, String::new());
        }
    }

    /// Listing of a Drive folder.
    fn drain_loaded(&mut self, ui: &MainWindow) {
        let s = &self.s;
        while let Ok((acc, path, res)) = self.rx.loaded.try_recv() {
            if acc == s.folders.borrow().account {
                if let Some(e) = s.folders.borrow_mut().apply_loaded(&path, res) {
                    s.result.replace(e);
                }
                if path.is_empty() && self.dbg.open_todo.get() && s.folders.borrow().tree.kids.contains_key("") {
                    self.dbg.open_todo.set(false);
                    for p in &self.dbg.open {
                        let mut cur = String::new();
                        for part in p.split('/') {
                            if !cur.is_empty() { cur.push('/'); }
                            cur.push_str(part);
                            s.folders.borrow_mut().tree.open.insert(cur.clone());
                        }
                    }
                }
                self.refresh_folders(ui);
                let gen = s.folders.borrow().gen;
                if s.folders.borrow().tree.kids.contains_key(&path) {
                    if s.folders.borrow_mut().want_files(&path) {
                        spawn_files(&s.api, &self.tx.files, acc, gen, path.clone());
                    }
                    // opened by CULUMBUS_OPEN: load the open sub-folders that are still unknown
                    if !self.dbg.open.is_empty() {
                        let todo: Vec<String> = { let st = s.folders.borrow(); st.tree.kids[&path].iter().filter(|k| st.tree.open.contains(*k) && st.tree.needs_load(k) && !st.tree.kids_err.contains_key(*k)).cloned().collect() };
                        for k in todo { spawn_load(&s.api, &self.tx.loaded, acc, k); }
                    }
                }
            }
        }
    }

    /// Files of a folder.
    fn drain_files(&mut self, ui: &MainWindow) {
        let s = &self.s;
        while let Ok((acc, gen, path, res)) = self.rx.files.try_recv() {
            let step = s.folders.borrow_mut().finish_files(gen, &path);
            if acc != s.folders.borrow().account { continue; }
            match step {
                pages::folders::FilesStep::Stale => {}
                pages::folders::FilesStep::Reload => spawn_files(&s.api, &self.tx.files, acc, gen, path),
                pages::folders::FilesStep::Apply => {
                    {
                        let mut st = s.folders.borrow_mut();
                        match res { Ok(f) => st.tree.apply_files(&path, f), Err(e) => st.files_failed(&path, &e) }
                        st.release_pick(&path);
                    }
                    self.refresh_folders(ui);
                }
            }
        }
    }

    /// Answer of a file pick request.
    fn drain_file_done(&mut self, ui: &MainWindow) {
        let s = &self.s;
        while let Ok((acc, gen, folder, all, on, res)) = self.rx.file_done.try_recv() {
            if acc == s.folders.borrow().account && gen == s.folders.borrow().gen {
                s.result.replace(pages::folders::files_result_text(all, on, &res));
                // busy stays on until the folder's files are reloaded (no clicks on a stale tick)
                let start = {
                    let mut st = s.folders.borrow_mut();
                    st.awaiting = Some(folder.clone());
                    st.reload_files(&folder)
                };
                if start { spawn_files(&s.api, &self.tx.files, acc, gen, folder.clone()); }
                // parent listing refreshes the folder's state / chip
                spawn_load(&s.api, &self.tx.loaded, acc, model::pending::parent_of(&folder).to_string());
                self.refresh_folders(ui);
            }
        }
    }

    /// Result of an apply run.
    fn drain_applied(&mut self, ui: &MainWindow) {
        let s = &self.s;
        while let Ok((acc, done, bad)) = self.rx.applied.try_recv() {
            if acc == s.folders.borrow().account {
                s.result.replace(result_text(&done, &bad));
                let paths = s.folders.borrow_mut().refresh_all();
                self.refresh_folders(ui);
                for p in paths {
                    spawn_load(&s.api, &self.tx.loaded, acc, p);
                }
            }
        }
    }

    /// Answer of a root-files / account-folder request from the Folders page.
    fn drain_root(&mut self, ui: &MainWindow) {
        let s = &self.s;
        while let Ok((acc, token, label, value, files_off, res)) = self.rx.root.try_recv() {
            // the token ties the answer to its own request (account switches and repeats make older ones stale)
            let same = acc == s.folders.borrow().account;
            if same && s.folders.borrow_mut().finish_root(token) {
                s.result.replace(pages::folders::root_result_text(&label, ui.get_account_links() as i64, &s.folders.borrow().root, &value, files_off, &res));
                if files_off && res.is_ok() {
                    if let Some(r) = s.folders.borrow_mut().root_files.as_mut() { r.enabled = false; }
                }
                self.refresh_folders(ui);
                // reload even on Err: the daemon may have done it after our timeout
                spawn_load(&s.api, &self.tx.loaded, acc, String::new());
            }
        }
    }

    /// Account page folder: the busy flag is always cleared; the text is shown only if the same account is still selected.
    fn drain_account_root(&mut self, ui: &MainWindow) {
        let s = &self.s;
        while let Ok((acc, requested, old_root, links, files_off, res)) = self.rx.account_root.try_recv() {
            ui.set_account_busy(false);
            s.acct_root_busy.set(false);
            if acc == s.folders.borrow().account && files_off && res.is_ok() {
                // the daemon switched "Файлы из корня" off: the Folders page must show that
                if let Some(r) = s.folders.borrow_mut().root_files.as_mut() { r.enabled = false; }
                self.refresh_folders(ui);
            }
            // reload the root node (even on Err: the daemon may have finished after our timeout)
            if acc == s.folders.borrow().account { spawn_load(&s.api, &self.tx.loaded, acc, String::new()); }
            if acc != s.eff_sel.get() { continue; } // another account is selected now: stale text
            let text = pages::folders::root_result_text("root", links, &old_root, &requested, files_off, &res);
            match res {
                Err(_) => ui.set_account_notice(text.into()),
                Ok(()) => {
                    ui.set_account_notice("".into());
                    ui.set_account_root_result(text.into());
                }
            }
        }
    }

    /// Journal: load on first open / account change, then reload the first page every 10 s while open.
    fn schedule_journal(&mut self, ui: &MainWindow, sel: i64) {
        let s = &self.s;
        if ui.get_page() == "journal" && sel != 0 {
            self.ticks += 1;
            if s.journal.borrow().account != sel {
                s.journal.borrow_mut().reset(sel);
                self.refresh_journal(ui);
                spawn_log(&s.api, &self.tx.log, sel, s.journal.borrow().gen, s.journal.borrow().log_query(None), LogMode::Replace);
                spawn_conflicts(&s.api, &self.tx.conflicts);
                self.ticks = 0;
            } else if self.ticks >= 40 {
                self.ticks = 0;
                spawn_log(&s.api, &self.tx.log, sel, s.journal.borrow().gen, s.journal.borrow().log_query(None), LogMode::Auto);
                spawn_conflicts(&s.api, &self.tx.conflicts);
            }
        } else {
            self.ticks = 0;
        }
        if s.journal.borrow_mut().tick_note() {
            self.refresh_journal(ui);
        }
    }

    /// Journal log pages.
    fn drain_log(&mut self, ui: &MainWindow) {
        while let Ok((acc, gen, mode, res)) = self.rx.log.try_recv() {
            if self.s.journal.borrow_mut().apply_reply(acc, gen, mode, res) {
                self.refresh_journal(ui);
            }
        }
    }

    /// Conflicts of the journal.
    fn drain_conflicts(&mut self, ui: &MainWindow) {
        while let Ok(msg) = self.rx.conflicts.try_recv() {
            match msg {
                ConfMsg::Conflicts(Ok(v)) => self.s.journal.borrow_mut().apply_conflicts(parse_conflicts(&v)),
                ConfMsg::Conflicts(Err(e)) | ConfMsg::Note(e) => self.s.journal.borrow_mut().set_note(&e),
            }
            self.refresh_journal(ui);
        }
    }

    /// Settings: load on first open, then every 10 s while open (the interval field is only reset by load/save).
    fn schedule_settings(&mut self, ui: &MainWindow) {
        let s = &self.s;
        if ui.get_page() == "settings" {
            self.s_ticks += 1;
            let retry_ok = self.s_last.map_or(true, |t| t.elapsed() >= Duration::from_secs(5));
            if !self.s_inflight && ((!s.settings.borrow().loaded && retry_ok) || self.s_ticks >= 40) {
                self.s_ticks = 0;
                self.s_last = Some(std::time::Instant::now());
                self.s_inflight = true;
                spawn_settings_load(&s.api, &self.tx.settings);
            }
        } else {
            self.s_ticks = 0;
        }
    }

    fn drain_settings(&mut self, ui: &MainWindow) {
        let settings = &self.s.settings;
        while let Ok(msg) = self.rx.settings.try_recv() {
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
                    refresh_settings(ui, &st, false);
                }
                SettingsMsg::Checked { path, result } => {
                    settings.borrow_mut().apply_check(&path, result);
                    refresh_settings(ui, &settings.borrow(), false);
                }
                SettingsMsg::Loaded { settings: res, autostart, ignore } => {
                    self.s_inflight = false;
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
                    refresh_settings(ui, &settings.borrow(), first);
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
                    refresh_settings(ui, &settings.borrow(), with_poll);
                }
            }
        }
    }

    /// Login: load on first open, then every 2 s while open to notice a finished sign-in.
    fn schedule_login(&mut self, ui: &MainWindow) {
        let s = &self.s;
        if ui.get_page() == "login" {
            self.g_ticks += 1;
            if !self.g_inflight && (!s.login.borrow().loaded || self.g_ticks >= 8) {
                self.g_ticks = 0;
                self.g_inflight = true;
                let (api, gtx) = (s.api.clone(), self.tx.login.clone());
                std::thread::spawn(move || {
                    let _ = gtx.send(LoginMsg::Info(api.get("/api/google")));
                });
            }
        } else {
            self.g_ticks = 0;
            // left the login page: the add-mode watch ends, a later account added elsewhere must not switch the window
            s.login.borrow_mut().watch_known = None;
        }
    }

    fn drain_login(&mut self, ui: &MainWindow) {
        let login = &self.s.login;
        while let Ok(msg) = self.rx.login.try_recv() {
            match msg {
                LoginMsg::Info(res) => {
                    self.g_inflight = false;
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
                    refresh_login(ui, &login.borrow());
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
                    refresh_login(ui, &login.borrow());
                }
            }
        }
    }

    /// Add mode: a new account in the snapshot means the sign-in worked: select it and open its folders.
    fn follow_added_account(&mut self, ui: &MainWindow) {
        let s = &self.s;
        let added = {
            let st = s.login.borrow();
            st.watch_known.as_ref().and_then(|k| new_account(k, &s.last.borrow().accounts.iter().map(|a| a.0).collect::<Vec<_>>()))
        };
        if let Some(id) = added {
            {
                let mut st = s.login.borrow_mut();
                st.watch_known = None;
                st.step.clear();
                st.notice.clear();
            }
            s.selected.set(id);
            s.eff_sel.set(apply(ui, &s.last.borrow(), id, &s.shown_acc));
            ui.set_page("folders".into());
            refresh_login(ui, &s.login.borrow());
        }
    }

    /// Report: a fresh build on every open and after every change of the inputs (one at a time; the tick is the debounce).
    fn schedule_report(&mut self, ui: &MainWindow) {
        let s = &self.s;
        if ui.get_page() == "report" {
            if !self.r_open {
                self.r_open = true;
                s.report.borrow_mut().touch_open();
                refresh_report(ui, &s.report.borrow());
            }
            if self.dbg.note_todo {
                self.dbg.note_todo = false;
                if let Some(n) = &self.dbg.note {
                    ui.set_rp_note(n.as_str().into());
                    s.report.borrow_mut().set_note(n, now_ms());
                }
            }
            if s.report.borrow().build_due(now_ms()) {
                let (gen, req) = s.report.borrow_mut().begin_build();
                refresh_report(ui, &s.report.borrow());
                let (api, rptx) = (s.api.clone(), self.tx.report.clone());
                std::thread::spawn(move || {
                    let _ = rptx.send(ReportMsg::Built(gen, api.post_json_slow(&req.path, &req.body)));
                });
            }
            if self.dbg.save_todo && s.report.borrow().ready() {
                self.dbg.save_todo = false;
                ui.invoke_report_save();
            }
        } else {
            self.r_open = false;
        }
    }

    fn drain_report(&mut self, ui: &MainWindow) {
        let report = &self.s.report;
        while let Ok(msg) = self.rx.report.try_recv() {
            match msg {
                ReportMsg::Built(gen, res) => report.borrow_mut().apply_built(gen, res),
                ReportMsg::Done { what, result } => report.borrow_mut().apply_action(what, result),
            }
            refresh_report(ui, &report.borrow());
        }
    }

    /// CULUMBUS_ALLOW=1 (debug): open the "allow deletions" dialog once, as soon as the daemon reports stops.
    fn debug_allow(&self, ui: &MainWindow) {
        let dbg = &self.dbg;
        if dbg.allow && !dbg.allow_done.get() && !model::allow::guards().is_empty() {
            dbg.allow_done.set(true);
            ui.invoke_allow_deletes_open();
        }
    }

    /// Debug hooks: run the same callbacks once, after the root has loaded.
    fn debug_actions(&self, ui: &MainWindow) {
        let (s, dbg) = (&self.s, &self.dbg);
        if dbg.done.get() == 0 && (!dbg.checks.is_empty() || dbg.pick.is_some()) && !s.folders.borrow().rows().is_empty() {
            dbg.done.set(1);
            for p in &dbg.checks {
                ui.invoke_folders_toggle_check(p.as_str().into());
            }
            if let Some(p) = &dbg.pick {
                ui.invoke_folders_pick_local(p.as_str().into());
            } else if dbg.apply {
                ui.invoke_folders_apply();
            }
        }
        if dbg.done.get() == 1 && dbg.pick.is_some() {
            let ready = { let st = s.picker.borrow(); st.open && !st.busy && !st.listing.path.is_empty() };
            if ready {
                dbg.done.set(2);
                if let Some(c) = &dbg.choose {
                    let target = s.picker.borrow().target.clone();
                    s.picker.borrow_mut().close();
                    refresh_picker(ui, &s.picker.borrow(), &s.dirs_model);
                    if target == pages::fs::ACCOUNT_ROOT_TARGET {
                        ui.set_account_root_edit(c.as_str().into());
                        ui.invoke_account_save_root(c.as_str().into());
                    } else if target == pages::fs::ROOT_TARGET {
                        ui.set_folders_root_edit(c.as_str().into());
                        ui.invoke_folders_save_root(c.as_str().into());
                    } else {
                        s.folders.borrow_mut().pending.set_local(&target, c);
                        self.refresh_folders(ui);
                        if dbg.apply { ui.invoke_folders_apply(); }
                    }
                }
            }
        }
    }
}
