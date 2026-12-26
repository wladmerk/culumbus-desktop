//! Parsing of the daemon's `/api/status` answer into the view snapshot (pure, unit-tested).
use crate::api::Api;
use serde_json::Value;

#[derive(Clone, Default)]
pub struct Totals {
    pub links: i64,
    pub items: i64,
    pub size: i64,
    pub disk_free: Option<i64>,
}

/// Per-account details from `/api/status`, for the account header and the Folders page.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct AccInfo {
    pub id: i64,
    pub root: String,
    pub links: i64,
    pub paused: bool,
    pub signed_in: bool,
}

/// Sync progress from `/api/status.progress` (a pass in flight); not a warning, never part of the attention list.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Progress {
    pub active: bool,
    /// `listing`, `scanning`, `applying` (or empty).
    pub phase: String,
    /// Drive path of the link being processed; empty for the Drive listing stage.
    pub link: String,
    pub done: i64,
    pub total: i64,
}

impl Progress {
    /// Long text for the bottom bar; empty when no pass is running.
    pub fn text(&self) -> String {
        if !self.active {
            return String::new();
        }
        if self.total > 0 {
            return format!("Синхронизация: {} из {}", self.done.clamp(0, self.total), self.total);
        }
        match self.phase.as_str() {
            "scanning" => "Сканирование…".into(),
            "listing" => "Чтение Drive…".into(),
            _ => "Синхронизация…".into(),
        }
    }

    /// Short text for a narrow window ("158/272"); empty when no pass is running.
    pub fn short(&self) -> String {
        if !self.active {
            return String::new();
        }
        if self.total > 0 {
            format!("{}/{}", self.done.clamp(0, self.total), self.total)
        } else {
            "…".into()
        }
    }

    /// Share done (0..1, clamped); `None` when unknown (no total yet) or no pass is running.
    pub fn fraction(&self) -> Option<f32> {
        if !self.active || self.total <= 0 {
            return None;
        }
        Some((self.done.max(0) as f32 / self.total as f32).clamp(0.0, 1.0))
    }
}

/// Reads the `progress` object; a missing or malformed field means "no pass running".
pub fn parse_progress(p: &Value) -> Progress {
    Progress {
        active: p["active"].as_bool().unwrap_or(false),
        phase: p["phase"].as_str().unwrap_or("").to_string(),
        link: p["link"].as_str().unwrap_or("").to_string(),
        done: p["done"].as_i64().unwrap_or(0).max(0),
        total: p["total"].as_i64().unwrap_or(0).max(0),
    }
}

/// A link whose last pass failed (feeds the attention indicator).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LinkError {
    pub account: i64,
    pub link: String,
    /// The error is about the login (revoked or foreign token): the "sign in" alert already covers it.
    pub auth: bool,
}

/// Does a daemon error text mean "sign in again"? Same markers as the daemon's own `auth::is_reauth_error`.
pub fn is_auth_error(e: &str) -> bool {
    ["invalid_grant", "invalid_client", "unauthorized_client"].iter().any(|k| e.contains(k))
}

#[derive(Clone, Default)]
pub struct Snap {
    pub progress: Progress,
    pub accounts: Vec<(i64, String, String, i32)>, // id, initial, email, kind
    pub acc_info: Vec<AccInfo>,
    pub links: Vec<(i64, String, String, String, i32)>, // account, name, path, status, kind
    /// Links whose last pass ended with an error, even when the status line shows something stronger (a guard stop).
    pub link_errors: Vec<LinkError>,
    pub paused: bool,
    pub version: String,
    pub connected: bool,
    /// True once the daemon has stayed silent for `CONN_GRACE_MS` in a row (set by the poll timer via `ConnTrack`).
    /// Until then a failed snapshot means "not known yet": no banner, no "no connection" texts.
    pub conn_down: bool,
    pub totals: Totals,
    /// Links (all accounts) the mass-deletion guard stopped in the last pass.
    pub guards: Vec<crate::model::allow::GuardLink>,
    /// Paths replaced by symlinks and left alone, summed over the reports of the last pass.
    pub symlinks: i64,
    /// Conflicts waiting for the user's decision (`pending_conflicts` of `/api/status`).
    pub pending_conflicts: i64,
    /// Links waiting for the user's answer because their folder is gone (`missing` of `/api/status`).
    pub missing: Vec<crate::model::missing::MissingLink>,
    /// Version offered by GitHub when the daemon reports a newer one; empty when there is no update.
    pub update_latest: String,
    /// Version the daemon itself runs, from `update.current`; empty when unknown.
    pub update_current: String,
}

/// Formats a byte count with binary units (B, KB, MB, GB, TB); negative counts count as zero.
pub fn fmt_size(bytes: i64) -> String {
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let n = bytes.max(0);
    if n < 1024 {
        return format!("{n} B");
    }
    let (mut v, mut i) = (n as f64, 0);
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    format!("{v:.1} {}", U[i])
}

/// Builds the snapshot from an already-fetched `/api/status` JSON value.
pub fn parse_status(st: &Value) -> Snap {
    let t = &st["totals"];
    let totals = Totals {
        links: t["links"].as_i64().unwrap_or(0),
        items: t["items"].as_i64().unwrap_or(0),
        size: t["size"].as_i64().unwrap_or(0),
        disk_free: t["disk_free"].as_i64(),
    };
    let mut s = Snap { connected: true, version: st["version"].as_str().unwrap_or("").to_string(), paused: st["paused"].as_bool().unwrap_or(false), totals, ..Default::default() };
    // The stops come from the daemon's own list of current stops, not from the last pass or the links list.
    for g in st["guards"].as_array().cloned().unwrap_or_default() {
        let (Some(account), Some(link)) = (g["account"].as_i64(), g["link"].as_str()) else { continue };
        let acc = st["accounts"].as_array().and_then(|a| a.iter().find(|x| x["id"].as_i64() == Some(account)));
        let mail = acc.and_then(|x| x["email"].as_str()).unwrap_or("").to_string();
        let paused = acc.map_or(false, |x| x["paused"].as_bool().unwrap_or(false));
        // unknown account data: treat as not signed in (never send blindly)
        let signed_in = acc.map_or(false, |x| x["signed_in"].as_bool().unwrap_or(false) && x["state"].as_str() != Some("needs_reauth"));
        s.guards.push(crate::model::allow::GuardLink { account, link: link.to_string(), mail, count: g["dels"].as_i64(), paused, signed_in });
    }
    s.missing = crate::model::missing::parse_missing(st);
    s.progress = parse_progress(&st["progress"]);
    s.pending_conflicts = st["pending_conflicts"].as_i64().unwrap_or(0).max(0);
    s.update_latest = parse_update(&st["update"]);
    s.update_current = st["update"]["current"].as_str().unwrap_or("").trim().to_string();
    let reports = st["last_pass"]["result"]["reports"].as_array().cloned().unwrap_or_default();
    s.symlinks = reports.iter().map(|r| r["symlinks"].as_i64().unwrap_or(0).max(0)).sum();
    for a in st["accounts"].as_array().cloned().unwrap_or_default() {
        let mail = a["email"].as_str().unwrap_or("?").to_string();
        let ini = mail.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "?".into());
        let signed = a["signed_in"].as_bool().unwrap_or(false);
        s.accounts.push((a["id"].as_i64().unwrap_or(0), ini, mail, if signed { 0 } else { 2 }));
        s.acc_info.push(AccInfo {
            id: a["id"].as_i64().unwrap_or(0),
            root: a["root"].as_str().unwrap_or("").to_string(),
            links: a["links"].as_i64().unwrap_or(0),
            paused: a["paused"].as_bool().unwrap_or(false),
            signed_in: signed,
        });
    }
    for l in st["links_list"].as_array().cloned().unwrap_or_default() {
        let path = l["drive_path"].as_str().unwrap_or("").to_string();
        let acc = l["account"].as_i64().unwrap_or(0);
        // A report without `account` (older daemon) matches by path alone.
        let rep = reports.iter().find(|r| r["link"] == path.as_str() && r["account"].as_i64().map_or(true, |a| a == acc));
        // the report's own errors count even when the status line shows the guard stop instead
        let failed = rep.and_then(|r| r["error"].as_str().map(|e| is_auth_error(e)).or_else(|| r["errors"].as_array().filter(|e| !e.is_empty()).map(|e| e.iter().any(|x| x.as_str().map_or(false, is_auth_error)))));
        if let Some(auth) = failed {
            s.link_errors.push(LinkError { account: acc, link: path.clone(), auth });
        }
        let running = s.progress.active && !s.progress.link.is_empty() && s.progress.link == path;
        let (status, kind) = match rep {
            _ if running => ("Синхронизация".to_string(), 4),
            // a short note instead of a long red text; the question itself is in the attention list
            _ if s.missing.iter().any(|m| m.account == acc && m.link == path) => ("Нужно решение".to_string(), 1),
            // a stale report of a link already answered: not an error, the next pass replaces it
            Some(r) if r["missing"].is_string() => ("Ждёт прохода".to_string(), 3),
            Some(r) if r["error"].is_string() => (format!("Ошибка: {}", r["error"].as_str().unwrap_or("")), 2),
            Some(r) if r["guard"].is_string() => ("Остановлено защитой".to_string(), 1),
            Some(r) if r["errors"].as_array().map_or(false, |e| !e.is_empty()) => ("Есть ошибки".to_string(), 2),
            Some(_) => ("Готово".to_string(), 0),
            None => ("Ждёт прохода".to_string(), 3),
        };
        s.links.push((acc, path.clone(), l["local_dir"].as_str().unwrap_or("").to_string(), status, kind));
    }
    s
}

/// Version of an available update from the daemon's `update` object; empty for null, absent or `available: false`.
pub fn parse_update(u: &Value) -> String {
    if u["available"].as_bool() != Some(true) {
        return String::new();
    }
    u["latest"].as_str().unwrap_or("").trim().to_string()
}

/// Status line of the "Обновления" card: the offered version, else a quiet "no news" note.
pub fn update_line(latest: &str, current: &str) -> String {
    if !latest.is_empty() {
        format!("Доступна версия {latest}")
    } else if !current.is_empty() {
        format!("Установлена версия {current}. Новых версий нет.")
    } else {
        "Новых версий нет.".to_string()
    }
}

/// Quiet note about paths replaced by symlinks; empty when there are none.
pub fn symlinks_note(n: i64) -> String {
    if n <= 0 {
        return String::new();
    }
    let w = crate::model::plural::plural_ru(n, "симлинк", "симлинка", "симлинков");
    format!("Пропущено: {n} {w} (не трогаем)")
}

/// How long the daemon may stay silent (from the window start or from the last answer) before "no connection" is shown.
pub const CONN_GRACE_MS: u64 = 3000;

/// Keeps the snapshot the window shows and decides, by the wall clock, when the connection counts as lost.
/// A failed request never replaces good data: the last good snapshot stays until the daemon answers again.
/// Time is a parameter (milliseconds on any steady clock) so it is testable.
pub struct ConnTrack {
    last_ok: u64,
    down: bool,
    applied: bool,
}

impl ConnTrack {
    /// The window has just opened: the first attempt counts from `now_ms`.
    pub fn new(now_ms: u64) -> Self {
        ConnTrack { last_ok: now_ms, down: false, applied: false }
    }

    /// Called on every timer tick with the newest snapshot that arrived (if any).
    /// Updates `shown` (the snapshot the window displays) and returns true when it must be shown again.
    /// Silence of `CONN_GRACE_MS` since the last good answer marks the connection as lost, whether or not a request is still pending.
    pub fn feed(&mut self, shown: &mut Snap, fresh: Option<Snap>, now_ms: u64) -> bool {
        let mut changed = !self.applied;
        self.applied = true;
        if let Some(s) = fresh.filter(|s| s.connected) {
            self.last_ok = now_ms;
            *shown = s;
            changed = true;
        }
        let down = now_ms.saturating_sub(self.last_ok) >= CONN_GRACE_MS;
        if down != self.down {
            self.down = down;
            changed = true;
        }
        if changed {
            shown.conn_down = down;
            if down {
                // the data stays on screen, only live things (progress) are cleared
                shown.connected = false;
                shown.progress = Progress::default();
            }
        }
        changed
    }
}

/// True when the daemon answered and no Google account is signed in: pages that need an account show a hint instead.
/// An unreachable daemon is not "no accounts" (it has its own banner).
pub fn no_accounts(s: &Snap) -> bool {
    s.connected && s.accounts.is_empty()
}

/// Fetches `/api/status`; an unreachable daemon gives `connected: false`.
pub fn snapshot(api: &Api) -> Snap {
    match api.get("/api/status") {
        Ok(v) => parse_status(&v),
        Err(_) => Snap::default(),
    }
}

/// Ticks of the 250 ms timer (~5 s) a success message stays in the banner.
pub const ACTION_OK_TICKS: u32 = 20;

/// Banner text and kind (0 ok, 1 warning, 2 error) of a fire-and-forget request; success shows nothing.
pub fn action_result(r: Result<(), String>) -> (String, i32) {
    match r {
        Ok(()) => (String::new(), 0),
        Err(e) => (e, 2),
    }
}

/// Banner text and kind of "Synchronize now": success, paused daemon (warning) or an error.
pub fn sync_result(r: Result<(), String>) -> (String, i32) {
    match r {
        Ok(()) => ("Проверка запущена".to_string(), 0),
        Err(e) if e.trim().eq_ignore_ascii_case("synchronization is paused") => ("Синхронизация на паузе. Нажмите «Возобновить».".to_string(), 1),
        Err(e) if e.trim().is_empty() => ("Не удалось запустить синхронизацию".to_string(), 2),
        Err(e) => (format!("Не удалось запустить синхронизацию: {e}"), 2),
    }
}

/// Only a non-empty success message hides itself; warnings and errors stay until closed.
pub fn action_ok_ticks(text: &str, kind: i32) -> u32 {
    if kind == 0 && !text.is_empty() { ACTION_OK_TICKS } else { 0 }
}

#[cfg(test)]
mod tests {

    fn prog(v: serde_json::Value) -> Progress {
        parse_progress(&v)
    }

    #[test]
    fn progress_texts() {
        let p = prog(serde_json::json!({"active": true, "phase": "applying", "done": 158, "total": 272}));
        assert_eq!(p.text(), "Синхронизация: 158 из 272");
        assert_eq!(p.short(), "158/272");
        assert!((p.fraction().unwrap() - 158.0 / 272.0).abs() < 1e-6);
        let p = prog(serde_json::json!({"active": true, "phase": "scanning", "done": 0, "total": 0}));
        assert_eq!((p.text().as_str(), p.short().as_str(), p.fraction()), ("Сканирование…", "…", None));
        assert_eq!(prog(serde_json::json!({"active": true, "phase": "listing"})).text(), "Чтение Drive…");
        assert_eq!(prog(serde_json::json!({"active": true, "phase": "applying"})).text(), "Синхронизация…");
        assert_eq!(prog(serde_json::json!({"active": true})).text(), "Синхронизация…");
    }

    #[test]
    fn progress_idle_missing_and_odd_values() {
        for v in [serde_json::json!(null), serde_json::json!({}), serde_json::json!({"active": false, "done": 5, "total": 9}), serde_json::json!({"active": "yes"})] {
            let p = prog(v);
            assert_eq!((p.text(), p.short(), p.fraction()), (String::new(), String::new(), None));
        }
        // done > total is clamped; negatives count as zero
        let p = prog(serde_json::json!({"active": true, "done": 300, "total": 272}));
        assert_eq!((p.text().as_str(), p.fraction()), ("Синхронизация: 272 из 272", Some(1.0)));
        let p = prog(serde_json::json!({"active": true, "done": -4, "total": -2}));
        assert_eq!((p.text().as_str(), p.fraction()), ("Синхронизация…", None));
        let p = prog(serde_json::json!({"active": true, "done": -4, "total": 10}));
        assert_eq!((p.text().as_str(), p.fraction()), ("Синхронизация: 0 из 10", Some(0.0)));
    }

    #[test]
    fn running_link_shows_sync_pill() {
        let st = serde_json::json!({
            "accounts": [{"id": 1, "email": "a@b", "signed_in": true}],
            "links_list": [
                {"account": 1, "drive_path": "/A", "local_dir": "/a"},
                {"account": 1, "drive_path": "/B", "local_dir": "/b"}],
            "last_pass": {"result": {"reports": [{"link": "/A", "account": 1}]}},
            "progress": {"active": true, "phase": "applying", "link": "/A", "done": 1, "total": 2}});
        let s = parse_status(&st);
        assert_eq!((s.links[0].3.as_str(), s.links[0].4), ("Синхронизация", 4));
        assert_eq!(s.links[1].3, "Ждёт прохода");
        // not active, or empty link (Drive listing stage): rows stay as before
        for pr in [serde_json::json!({"active": false, "link": "/A"}), serde_json::json!({"active": true, "phase": "listing", "link": ""})] {
            let mut v = st.clone();
            v["progress"] = pr;
            assert_eq!(parse_status(&v).links[0].3, "Готово");
        }
    }
    #[test]
    fn parses_update_field() {
        use super::parse_update;
        use serde_json::json;
        let full = json!({"current":"0.3.6~dev14","latest":"0.3.7","available":true,"asset":"culumbus-0.3.7-1.x86_64.rpm","checked_at":1766000000});
        assert_eq!(parse_update(&full), "0.3.7");
        assert_eq!(parse_update(&json!({"latest":"0.3.7","available":false})), "");
        assert_eq!(parse_update(&json!({"latest":"0.3.7"})), "");
        assert_eq!(parse_update(&json!(null)), "");
        assert_eq!(parse_update(&json!({"available":true})), "");
        assert_eq!(super::parse_status(&json!({"update": full})).update_latest, "0.3.7");
        assert_eq!(super::parse_status(&json!({"version":"1"})).update_latest, "");
        assert_eq!(super::parse_status(&json!({"update": null})).update_latest, "");
        assert_eq!(super::parse_status(&json!({"update": full})).update_current, "0.3.6~dev14");
        assert_eq!(super::parse_status(&json!({"update": null})).update_current, "");
        assert_eq!(super::parse_status(&json!({"version":"1"})).update_current, "");
    }

    #[test]
    fn update_line_variants() {
        use super::update_line;
        assert_eq!(update_line("0.3.7", "0.3.6"), "Доступна версия 0.3.7");
        assert_eq!(update_line("", "0.3.6"), "Установлена версия 0.3.6. Новых версий нет.");
        assert_eq!(update_line("", ""), "Новых версий нет.");
    }

    use super::*;
    use serde_json::json;

    #[test]
    fn action_banner_results() {
        assert_eq!(sync_result(Ok(())), ("Проверка запущена".to_string(), 0));
        assert_eq!(sync_result(Err("synchronization is paused".into())), ("Синхронизация на паузе. Нажмите «Возобновить».".to_string(), 1));
        assert_eq!(sync_result(Err("daemon is not running (/run/x.sock)".into())), ("Не удалось запустить синхронизацию: daemon is not running (/run/x.sock)".to_string(), 2));
        assert_eq!(sync_result(Err("daemon is not running (/tmp/paused/culumbus-ui.sock)".into())), ("Не удалось запустить синхронизацию: daemon is not running (/tmp/paused/culumbus-ui.sock)".to_string(), 2));
        assert_eq!(sync_result(Err("  ".into())), ("Не удалось запустить синхронизацию".to_string(), 2));
        assert_eq!(action_result(Ok(())), (String::new(), 0));
        assert_eq!(action_result(Err("boom".into())), ("boom".to_string(), 2));
        assert_eq!(action_ok_ticks("ok", 0), ACTION_OK_TICKS);
        assert_eq!(action_ok_ticks("w", 1), 0);
        assert_eq!(action_ok_ticks("e", 2), 0);
        assert_eq!(action_ok_ticks("", 0), 0);
    }

    #[test]
    fn empty_state_follows_accounts_list() {
        let mut s = Snap { connected: true, ..Default::default() };
        assert!(no_accounts(&s));
        s.accounts.push((1, "A".into(), "a@x.test".into(), 0));
        assert!(!no_accounts(&s)); // an account appeared: the normal pages come back
        s.accounts.clear();
        s.connected = false;
        assert!(!no_accounts(&s)); // no daemon is a different state
        assert!(!no_accounts(&Snap::default()));
    }

    fn good(n: &str) -> Snap {
        Snap { connected: true, version: n.into(), accounts: vec![(1, "A".into(), "a@x.test".into(), 0)], ..Default::default() }
    }

    #[test]
    fn connection_is_unknown_for_three_seconds_by_the_clock() {
        let mut t = ConnTrack::new(1000);
        let mut shown = Snap::default();
        assert!(t.feed(&mut shown, Some(Snap::default()), 1000)); // first show
        assert!(!shown.conn_down);
        assert!(!t.feed(&mut shown, None, 3999)); // no answer at all (request still hanging): still inside the grace period
        assert!(t.feed(&mut shown, None, 4000)); // 3 s after the start, a pending request does not matter
        assert!(shown.conn_down && !shown.connected);
        assert!(!t.feed(&mut shown, None, 9000)); // nothing new to show
    }

    #[test]
    fn failed_requests_keep_the_last_good_data() {
        let mut t = ConnTrack::new(0);
        let mut shown = Snap::default();
        t.feed(&mut shown, Some(good("1")), 100);
        assert_eq!(shown.accounts.len(), 1);
        // failed snapshots inside the grace period change nothing
        assert!(!t.feed(&mut shown, Some(Snap::default()), 1100));
        assert!(shown.connected && !shown.conn_down && shown.version == "1");
        // after the grace period the data stays, only the connection flags change
        assert!(t.feed(&mut shown, Some(Snap::default()), 3100));
        assert!(shown.conn_down && !shown.connected && shown.accounts.len() == 1 && shown.version == "1");
        // an answer clears it at once and a new run of failures starts its own grace period
        assert!(t.feed(&mut shown, Some(good("2")), 9500));
        assert!(!shown.conn_down && shown.connected && shown.version == "2");
        assert!(!t.feed(&mut shown, None, 12_499));
        assert!(t.feed(&mut shown, None, 12_500));
    }

    #[test]
    fn slow_first_answer_never_shows_the_banner() {
        let mut t = ConnTrack::new(0);
        let mut shown = Snap::default();
        assert!(t.feed(&mut shown, None, 0));
        t.feed(&mut shown, Some(good("1")), 2100); // the daemon answered after 2 s
        assert!(!shown.conn_down && shown.connected);
    }

    #[test]
    fn report_errors_survive_a_guard_stop() {
        let st = json!({
            "accounts": [{"id": 1, "email": "a@x.test", "signed_in": true}],
            "links_list": [{"account": 1, "drive_path": "/A"}, {"account": 1, "drive_path": "/B"}, {"account": 1, "drive_path": "/C"}],
            "last_pass": {"result": {"reports": [
                {"link": "/A", "account": 1, "guard": "too many", "errors": ["x: boom"]},
                {"link": "/B", "account": 1, "error": "400: {\"error\": \"invalid_grant\"}"},
                {"link": "/C", "account": 1}
            ]}}
        });
        let s = parse_status(&st);
        assert_eq!(s.links[0].3, "Остановлено защитой");
        assert_eq!(s.link_errors, vec![LinkError { account: 1, link: "/A".into(), auth: false }, LinkError { account: 1, link: "/B".into(), auth: true }]);
    }

    #[test]
    fn parses_accounts_links_and_statuses() {
        let st = json!({
            "version": "0.3.5",
            "paused": true,
            "accounts": [
                {"id": 1, "email": "a@x.test", "signed_in": true, "paused": true},
                {"id": 2, "email": "b@x.test", "signed_in": false}
            ],
            "links_list": [
                {"account": 1, "drive_path": "/A", "local_dir": "/home/u/A"},
                {"account": 1, "drive_path": "/B", "local_dir": "/home/u/B"},
                {"account": 2, "drive_path": "/C", "local_dir": "/home/u/C"}
            ],
            "guards": [{"link": "/B", "account": 1, "detail": "9 deletions planned", "dels": 9}, {"link": "/", "account": 2}, {"link": "/x"}],
            "last_pass": {"result": {"reports": [
                {"link": "/A", "error": "boom"},
                {"link": "/B", "guard": "too many deletions"}
            ]}}
        });
        let s = parse_status(&st);
        assert!(s.connected);
        assert!(s.paused);
        assert_eq!(s.version, "0.3.5");
        assert_eq!(s.accounts.len(), 2);
        assert_eq!(s.accounts[0].1, "A");
        assert_eq!(s.accounts[1].3, 2, "account that is not signed in");
        assert_eq!(s.links.len(), 3);
        assert_eq!(s.links[0].3, "Ошибка: boom");
        assert_eq!(s.links[0].4, 2);
        assert_eq!(s.links[1].3, "Остановлено защитой");
        assert_eq!(s.links[1].4, 1);
        assert_eq!(s.links[2].3, "Ждёт прохода");
        assert_eq!(s.links[2].4, 3);
        assert_eq!(s.links[2].2, "/home/u/C");
        assert_eq!(s.guards.len(), 2, "an entry without a numeric account is skipped");
        assert_eq!((s.guards[0].account, s.guards[0].link.as_str(), s.guards[0].count, s.guards[0].mail.as_str()), (1, "/B", Some(9), "a@x.test"));
        assert!(s.guards[0].paused && !s.guards[1].paused, "pause comes from the account");
        assert!(s.guards[0].signed_in && !s.guards[1].signed_in, "b@x.test is not signed in");
        assert_eq!((s.guards[1].account, s.guards[1].link.as_str(), s.guards[1].count), (2, "/", None));
        assert!(parse_status(&json!({"last_pass": {"result": {"reports": [{"link": "/B", "guard": "x"}]}}})).guards.is_empty(), "last_pass alone makes no banner");
    }

    #[test]
    fn empty_answer_is_connected_with_no_rows() {
        let s = parse_status(&json!({}));
        assert!(s.connected);
        assert!(s.accounts.is_empty() && s.links.is_empty());
        assert!(!s.paused);
    }

    #[test]
    fn parses_account_info() {
        let st = json!({"accounts": [
            {"id": 1, "email": "a@x.test", "root": "/home/u/GoogleDrive", "links": 3, "paused": true, "signed_in": true},
            {"id": 2, "email": "b@x.test"}
        ]});
        let s = parse_status(&st);
        assert_eq!(s.acc_info, vec![
            AccInfo { id: 1, root: "/home/u/GoogleDrive".into(), links: 3, paused: true, signed_in: true },
            AccInfo { id: 2, root: String::new(), links: 0, paused: false, signed_in: false },
        ]);
    }

    #[test]
    fn formats_sizes_with_binary_units() {
        assert_eq!(fmt_size(0), "0 B");
        assert_eq!(fmt_size(1023), "1023 B");
        assert_eq!(fmt_size(1536), "1.5 KB");
        assert_eq!(fmt_size(3 * 1024 * 1024), "3.0 MB");
        assert_eq!(fmt_size(5 * 1024 * 1024 * 1024), "5.0 GB");
        assert_eq!(fmt_size(-5), "0 B");
    }

    #[test]
    fn parses_totals() {
        let st = json!({"totals": {"links": 3, "items": 120, "size": 2048, "disk_free": 1048576}});
        let s = parse_status(&st);
        assert_eq!(s.totals.links, 3);
        assert_eq!(s.totals.items, 120);
        assert_eq!(s.totals.size, 2048);
        assert_eq!(s.totals.disk_free, Some(1048576));

        let s = parse_status(&json!({}));
        assert_eq!(s.totals.links, 0);
        assert_eq!(s.totals.items, 0);
        assert_eq!(s.totals.size, 0);
        assert_eq!(s.totals.disk_free, None);
    }

    #[test]
    fn report_matches_link_by_account_too() {
        let st = json!({
            "accounts": [{"id": 1, "email": "a@x.test"}, {"id": 2, "email": "b@x.test"}],
            "links_list": [
                {"account": 1, "drive_path": "/Docs", "local_dir": "/a"},
                {"account": 2, "drive_path": "/Docs", "local_dir": "/b"}
            ],
            "last_pass": {"result": {"reports": [{"link": "/Docs", "account": 2, "error": "boom"}]}}
        });
        let s = parse_status(&st);
        assert_eq!(s.links[0].3, "Ждёт прохода");
        assert_eq!(s.links[1].3, "Ошибка: boom");

        // A report without `account` (older daemon) still matches by path only.
        let st = json!({
            "links_list": [{"account": 1, "drive_path": "/Docs", "local_dir": "/a"}],
            "last_pass": {"result": {"reports": [{"link": "/Docs", "error": "old"}]}}
        });
        assert_eq!(parse_status(&st).links[0].3, "Ошибка: old");
    }

    #[test]
    fn parses_symlinks_sum_and_missing_field() {
        assert_eq!(parse_status(&json!({"last_pass": {"result": {"reports": [{"link": "/a"}]}}})).symlinks, 0);
        assert_eq!(parse_status(&json!({})).symlinks, 0);
        let st = json!({"last_pass": {"result": {"reports": [{"symlinks": 2}, {"link": "/b"}, {"symlinks": 1}]}}});
        assert_eq!(parse_status(&st).symlinks, 3);
    }

    #[test]
    fn symlinks_note_declension() {
        assert_eq!(symlinks_note(0), "");
        assert!(symlinks_note(1).starts_with("Пропущено: 1 симлинк "));
        assert!(symlinks_note(2).starts_with("Пропущено: 2 симлинка "));
        assert!(symlinks_note(5).starts_with("Пропущено: 5 симлинков "));
        assert!(symlinks_note(11).starts_with("Пропущено: 11 симлинков "));
        assert!(symlinks_note(21).starts_with("Пропущено: 21 симлинк "));
    }
}
