//! Start-up of the window: single-instance guard, models and channels, the callbacks of every page,
//! the status poller thread and the poll timer.
use crate::api::Api;
use crate::debug::{debug_env, Hooks};
use crate::model::status::{snapshot, Snap};
use crate::pages::folders::FoldersState;
use crate::pages::fs::PickerState;
use crate::pages::journal::JournalState;
use crate::pages::settings::SettingsState;
use crate::model::report::ReportState;
use crate::wiring::journal::{ConfMsg, LogLoaded};
use crate::wiring::login::{LoginMsg, LoginUi};
use crate::wiring::poll::{Receivers, Senders, Shared};
use crate::wiring::report::ReportMsg;
use crate::wiring::settings::SettingsMsg;
use crate::{model, pages, single, wiring, AccountRootDone, Applied, ChangeRow, ConflictRow, CopyRow, DirRow, EventRow, FileDone, FilesLoaded, Loaded, MainWindow, RootDone, TreeRow};
use serde_json::Value;
use slint::{ComponentHandle, ModelRc, VecModel};
use std::os::unix::net::UnixListener;
use std::{cell::{Cell, RefCell}, rc::Rc, sync::{atomic::AtomicU32, mpsc::channel, Arc}, time::Duration};

/// Outcome of the single-instance check.
pub(crate) enum Instance {
    /// This process is the window; the listener (if any) takes "raise" requests of later starts.
    Run(Option<UnixListener>),
    /// Another window is running and was raised; this process must exit.
    Raised,
}

/// Single instance (off for snapshots so checks do not disturb a running window).
pub(crate) fn claim_instance() -> Instance {
    let mut listener = None;
    if debug_env("CULUMBUS_SNAPSHOT").is_none() {
        match single::claim(&single::default_socket_path()) {
            Ok(single::Role::Second) => {
                eprintln!("culumbus-ui: already running, raised the open window");
                return Instance::Raised;
            }
            Ok(single::Role::First(l)) => listener = Some(l),
            Err(e) => eprintln!("culumbus-ui: single-instance guard unavailable: {e}"),
        }
    }
    Instance::Run(listener)
}

/// Starts answering "raise" requests of later starts.
pub(crate) fn serve_raise(ui: &MainWindow, listener: Option<UnixListener>) {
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
}

/// Polls the daemon once a second in a worker thread and hands snapshots to the UI thread.
fn spawn_status_poller(api: &Arc<Api>) -> std::sync::mpsc::Receiver<Snap> {
    let (tx, rx) = std::sync::mpsc::channel::<Snap>();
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
    rx
}

/// Timers that must live until the event loop ends.
pub(crate) struct Timers {
    pub _picker: slint::Timer,
    pub _poll: slint::Timer,
}

/// Creates the models and channels, registers every page's callbacks and starts the poll timer.
pub(crate) fn wire(ui: &MainWindow, api: &Arc<Api>, action_ticks: &Arc<AtomicU32>) -> Timers {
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
    wiring::journal::connect(ui, api, &journal, &journal_model, &conflicts_model, &copies_model, &jtx, &ctx);
    let settings = Rc::new(RefCell::new(SettingsState::default()));
    let (stx, srx) = channel::<SettingsMsg>();
    wiring::settings::connect(ui, api, &settings, &stx);
    let login = Rc::new(RefCell::new(LoginUi::default()));
    let (gtx, grx) = channel::<LoginMsg>();
    wiring::login::connect(ui, api.clone(), login.clone(), gtx.clone(), last.clone(), eff_sel.clone());
    let report = Rc::new(RefCell::new(ReportState::default()));
    let (rptx, rprx) = channel::<ReportMsg>();
    wiring::report::connect(ui, api, &report, &rptx);
    let (atx, arx) = channel::<Applied>();
    let (rtx, rrx) = channel::<RootDone>();
    // Account page: save the account's folder on this computer (same validation and request as the Folders page).
    let (artx, arrx) = channel::<AccountRootDone>();
    wiring::account::connect(ui, api, &eff_sel, &artx, &folders, &acct_root_busy, &selected, &last, &shown_acc);
    let (ltx, lrx) = std::sync::mpsc::channel::<Loaded>();
    let (ftx, frx) = channel::<FilesLoaded>();
    let (dtx, drx) = channel::<FileDone>();

    wiring::folders::connect(ui, api, &folders, &tree_model, &changes_model, &result, &acct_root_busy, &eff_sel, &ltx, &ftx, &dtx, &atx, &rtx);

    pages::actions::connect(ui, api, action_ticks);

    // poll the daemon once a second in a worker thread, hand snapshots to the UI thread
    let rx = spawn_status_poller(api);
    // Local folder picker dialog (opened by folders-pick-local for a Drive path)
    let picker = Rc::new(RefCell::new(PickerState::default()));
    let dirs_model = Rc::new(VecModel::<DirRow>::default());
    ui.set_picker_dirs(ModelRc::from(dirs_model.clone()));
    let (ptx, prx) = channel::<(u64, Result<Value, String>)>();
    let pick_timer = wiring::picker::connect(ui, api, &picker, &dirs_model, &ptx, prx, &folders, &tree_model, &changes_model, &result);
    // debug hooks for checking the window without a mouse; not documented for users (CULUMBUS_DEBUG=1 only)
    let dbg = Hooks::from_env();
    let shared = Shared {
        api: api.clone(), selected, last, eff_sel, shown_acc, acct_root_busy, action_ticks: action_ticks.clone(),
        folders, tree_model, changes_model, result, journal, journal_model, conflicts_model, copies_model,
        settings, login, report, picker, dirs_model,
    };
    let receivers = Receivers { snap: rx, loaded: lrx, files: frx, file_done: drx, applied: arx, root: rrx, account_root: arrx, log: jrx, conflicts: crx, settings: srx, login: grx, report: rprx };
    let senders = Senders { loaded: ltx, files: ftx, log: jtx, conflicts: ctx, settings: stx, login: gtx, report: rptx };
    let poll = wiring::poll::connect(ui, shared, receivers, senders, dbg);
    Timers { _picker: pick_timer, _poll: poll }
}
