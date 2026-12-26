//! Debug-only environment hooks (all work only with `CULUMBUS_DEBUG=1`): window setup for snapshots,
//! the snapshot timer and the state of the button-pressing hooks used by the poll timer.
use crate::{pages, MainWindow, T};
use slint::{ComponentHandle, SharedString};
use std::{cell::Cell, time::Duration};

/// Debug-only environment variable: the value is returned only when `CULUMBUS_DEBUG` is exactly "1".
/// `get` reads the environment (injected so tests do not touch the process environment).
pub(crate) fn debug_env_with(get: impl Fn(&str) -> Option<String>, name: &str) -> Option<String> {
    if get("CULUMBUS_DEBUG").as_deref() == Some("1") {
        get(name)
    } else {
        None
    }
}

pub(crate) fn debug_env(name: &str) -> Option<String> {
    debug_env_with(|n| std::env::var(n).ok(), name)
}

/// Debug-only window setup read right after the window is created.
pub(crate) fn window_setup(ui: &MainWindow) {
    // CULUMBUS_SCHEME=dark|light forces the colour scheme (for snapshots without a portal); CULUMBUS_ACCENT is read in accent.rs
    match debug_env("CULUMBUS_SCHEME").as_deref() {
        Some("light") => ui.global::<T>().set_scheme_override(1),
        Some("dark") => ui.global::<T>().set_scheme_override(2),
        _ => {}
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
    // debug only: CULUMBUS_ALERTS_OPEN=1 opens the attention list (for snapshots)
    if debug_env("CULUMBUS_ALERTS_OPEN").as_deref() == Some("1") {
        ui.set_alerts_open(true);
    }
    // debug only: open the replace-keys form at start (for snapshots)
    if debug_env("CULUMBUS_LOGIN_EDIT").as_deref() == Some("1") {
        ui.set_lg_editing(true);
    }
}

/// State of the debug hooks run by the poll timer (button presses without a mouse; not documented for users).
pub(crate) struct Hooks {
    /// CULUMBUS_CHECK=path1,path2: tick these tree paths once the root is loaded
    pub checks: Vec<String>,
    /// CULUMBUS_APPLY=1: then press Apply
    pub apply: bool,
    /// CULUMBUS_ALLOW=1: open the "allow deletions" dialog once
    pub allow: bool,
    pub allow_done: Cell<bool>,
    /// CULUMBUS_OPEN=path1,path2: expand these folders (and their parents) once the root is loaded
    pub open: Vec<String>,
    pub open_todo: Cell<bool>,
    /// CULUMBUS_PICK=<drive path>: after the ticks open the folder dialog for it (`@root` = the account root folder)
    pub pick: Option<String>,
    /// CULUMBUS_PICK_CHOOSE=<abs path>: after its first listing choose that folder (then APPLY runs)
    pub choose: Option<String>,
    pub done: Cell<u8>,
    /// CULUMBUS_CHECK_FILES=path1,path2: tick these files once their folder's files are loaded
    pub check_files: Vec<String>,
    pub check_files_done: Cell<bool>,
    pub note: Option<String>,
    pub note_todo: bool,
    pub save_todo: bool,
}

impl Hooks {
    pub(crate) fn from_env() -> Self {
        let checks: Vec<String> = debug_env("CULUMBUS_CHECK").map(|v| v.split(',').filter(|p| !p.is_empty()).map(String::from).collect()).unwrap_or_default();
        let apply = debug_env("CULUMBUS_APPLY").is_some();
        let (allow, allow_done) = (debug_env("CULUMBUS_ALLOW").is_some(), Cell::new(false));
        let open: Vec<String> = debug_env("CULUMBUS_OPEN").map(|v| v.split(',').filter(|p| !p.is_empty()).map(String::from).collect()).unwrap_or_default();
        let open_todo = Cell::new(!open.is_empty());
        let pick = debug_env("CULUMBUS_PICK").filter(|p| !p.is_empty()).map(|p| if p == "@root" { pages::fs::ROOT_TARGET.to_string() } else { p });
        let choose = debug_env("CULUMBUS_PICK_CHOOSE").filter(|p| !p.is_empty());
        let check_files: Vec<String> = debug_env("CULUMBUS_CHECK_FILES").map(|v| v.split(',').filter(|p| !p.is_empty()).map(String::from).collect()).unwrap_or_default();
        let note = debug_env("CULUMBUS_REPORT_NOTE");
        let save = debug_env("CULUMBUS_REPORT_SAVE").is_some();
        let (note_todo, save_todo) = (note.is_some(), save);
        Hooks { checks, apply, allow, allow_done, open, open_todo, pick, choose, done: Cell::new(0u8), check_files, check_files_done: Cell::new(false), note, note_todo, save_todo }
    }
}

/// CULUMBUS_SNAPSHOT=/path/x.ppm: save a picture of the window after CULUMBUS_SNAPSHOT_DELAY seconds (default 2) and quit (for checking the layout without a screen grab).
/// The returned timer must live until the event loop ends.
pub(crate) fn snapshot_timer(ui: &MainWindow) -> slint::Timer {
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
    snap_timer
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
