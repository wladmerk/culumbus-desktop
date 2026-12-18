//! "Allow deletions" confirmation: the word check and the request for the mass-deletion guard.
use crate::model::status::sync_result;
use serde_json::{json, Value};

/// The word the user must type before deletions are allowed.
const CONFIRM_WORD: &str = "да";

/// True when the typed text is the confirmation word (case and edge spaces ignored).
pub fn confirm_word_ok(typed: &str) -> bool {
    typed.trim().to_lowercase() == CONFIRM_WORD
}

/// Body of `POST /api/sync` that lifts the guard for one link of one account. Never "all links": an empty link
/// or a missing account is an error (the daemon would otherwise pick links of every account).
/// `max`: the number of deletions the user saw; the daemon stops the link again if more are planned.
/// `None` (the number is unknown): no limit is sent.
pub fn allow_body(link: &str, account: i64, max: Option<i64>) -> Result<Value, String> {
    let link = link.trim();
    if link.is_empty() || account <= 0 {
        return Err("Не удалось определить связь этого события. Закройте окно и выполните в терминале: culumbus sync --allow-deletes".to_string());
    }
    let mut b = json!({"path": link, "account": account, "allow_deletes": true});
    if let Some(n) = max.filter(|n| *n >= 0) {
        b["allow_max_deletes"] = json!(n);
    }
    Ok(b)
}

/// A link the guard stopped, as the daemon reports it in `/api/status` `guards`.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct GuardLink {
    pub account: i64,
    pub link: String,
    /// E-mail of the account (empty when unknown).
    pub mail: String,
    /// Number of planned deletions, when the daemon knows it.
    pub count: Option<i64>,
    /// The account of this link is paused: a request would be accepted but the pass skipped.
    pub paused: bool,
    /// The account has a login; without it the daemon cannot sync the link.
    pub signed_in: bool,
}

/// Russian plural form: 1 / 2-4 / 5+ (11-14 take the last form).
pub fn plural<'a>(n: i64, one: &'a str, few: &'a str, many: &'a str) -> &'a str {
    let (m10, m100) = (n.abs() % 10, n.abs() % 100);
    if (11..=14).contains(&m100) { many } else if m10 == 1 { one } else if (2..=4).contains(&m10) { few } else { many }
}

/// Text of the header marker: "Защита: N" (N links stopped by the guard), empty when none.
pub fn guard_chip_text(n: usize) -> String {
    if n == 0 { String::new() } else { format!("Защита: {n}") }
}

fn line_head(g: &GuardLink, multi: bool) -> String {
    let name = if g.link == "/" { "Файлы корня Drive" } else { g.link.as_str() };
    let mut l = format!("• {name}");
    if multi && !g.mail.is_empty() {
        l += &format!(" ({})", g.mail);
    }
    if let Some(n) = g.count {
        l += &format!(": {n} {}", plural(n, "удаление", "удаления", "удалений"));
    } else {
        l += ": число неизвестно";
    }
    l
}

/// What happened to one link of the dialog.
#[derive(Clone, Debug, PartialEq)]
pub enum Sent {
    Waiting,
    Queued,
    Failed(String),
    /// Not sent: the account is paused.
    Paused,
    /// Not sent: the account is not signed in.
    SignedOut,
}

/// The list the user saw when the dialog opened. Only these links are ever sent; later changes of the
/// daemon's list do not alter it (they only mark it stale).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub items: Vec<(GuardLink, Sent)>,
}

/// What the user saw of a link: identity, number of deletions and pause state.
fn stale_key(g: &GuardLink) -> (i64, &str, Option<i64>, bool, bool) {
    (g.account, g.link.as_str(), g.count, g.paused, g.signed_in)
}

fn key(g: &GuardLink) -> (i64, &str) {
    (g.account, g.link.as_str())
}

impl Snapshot {
    pub fn open(current: &[GuardLink]) -> Snapshot {
        Snapshot { items: current.iter().cloned().map(|g| { let st = if !g.signed_in { Sent::SignedOut } else if g.paused { Sent::Paused } else { Sent::Waiting }; (g, st) }).collect() }
    }

    /// Dialog list: one line per link, with the result once a request was made.
    pub fn lines(&self) -> String {
        let multi = self.items.iter().any(|(g, _)| g.account != self.items[0].0.account);
        self.items
            .iter()
            .map(|(g, s)| {
                let tail = match s {
                    Sent::Waiting => String::new(),
                    Sent::Queued => " — поставлена в очередь".to_string(),
                    Sent::Failed(e) => format!(" — ошибка: {e}"),
                    Sent::Paused => " — аккаунт на паузе, сначала снимите паузу".to_string(),
                    Sent::SignedOut => " — аккаунт не выполнил вход".to_string(),
                };
                line_head(g, multi) + &tail
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// True when the daemon's stops (not counting links already queued from here) differ from the not yet queued ones
    /// shown: another set of links, another number of deletions, or another pause state.
    pub fn stale(&self, current: &[GuardLink]) -> bool {
        let queued: Vec<_> = self.items.iter().filter(|(_, s)| *s == Sent::Queued).map(|(g, _)| key(g)).collect();
        let mut shown: Vec<_> = self.items.iter().filter(|(_, s)| *s != Sent::Queued).map(|(g, _)| stale_key(g)).collect();
        let mut now: Vec<_> = current.iter().filter(|g| !queued.contains(&key(g))).map(stale_key).collect();
        shown.sort();
        now.sort();
        shown != now
    }

    /// Requests for the links not queued yet: (index, body). An invalid link is an error and nothing is sent.
    pub fn bodies(&self) -> Result<Vec<(usize, Value)>, String> {
        self.items.iter().enumerate().filter(|(_, (_, s))| !matches!(s, Sent::Queued | Sent::Paused | Sent::SignedOut)).map(|(i, (g, _))| allow_body(&g.link, g.account, g.count).map(|b| (i, b))).collect()
    }

    pub fn record(&mut self, i: usize, r: Result<(), String>) {
        if let Some(it) = self.items.get_mut(i) {
            it.1 = match r {
                Ok(()) => Sent::Queued,
                Err(e) => Failed(e),
            };
        }
    }

    /// (queued, total)
    pub fn counts(&self) -> (usize, usize) {
        (self.items.iter().filter(|(_, s)| *s == Sent::Queued).count(), self.items.len())
    }

    /// Banner text and kind after a round of requests. All queued: success. Otherwise a warning/error that stays in the dialog.
    pub fn result(&self) -> (String, i32) {
        let (n, m) = self.counts();
        let first_err = self.items.iter().find_map(|(_, s)| if let Sent::Failed(e) = s { Some(e.clone()) } else { None });
        let held = self.items.iter().filter(|(_, s)| matches!(s, Sent::Paused | Sent::SignedOut)).count();
        match first_err {
            Some(e) => {
                let (t, k) = sync_result(Err(e));
                (format!("Поставлено в очередь {n} из {m}. {t}"), k)
            }
            None if held > 0 => (format!("Поставлено в очередь {n} из {m}; не отправлено: {held} (пауза или нет входа, см. список)"), 1),
            None => (format!("Поставлено в очередь {n} из {m}; результат прохода смотрите в Журнале"), 0),
        }
    }
}
use Sent::Failed;

static DIALOG: std::sync::Mutex<Snapshot> = std::sync::Mutex::new(Snapshot { items: Vec::new() });
static GUARDS: std::sync::Mutex<Vec<GuardLink>> = std::sync::Mutex::new(Vec::new());

/// Remembers the stops the daemon reports (set on every snapshot of the window).
pub fn set_guards(g: Vec<GuardLink>) {
    if let Ok(mut x) = GUARDS.lock() {
        *x = g;
    }
}

pub fn guards() -> Vec<GuardLink> {
    GUARDS.lock().map(|x| x.clone()).unwrap_or_default()
}

/// Runs `f` on the dialog snapshot.
pub fn with_dialog<T>(f: impl FnOnce(&mut Snapshot) -> T) -> T {
    f(&mut DIALOG.lock().unwrap_or_else(|e| e.into_inner()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_check_ignores_case_and_edge_spaces() {
        assert!(confirm_word_ok("да") && confirm_word_ok("  Да ") && confirm_word_ok("ДА\n"));
        assert!(!confirm_word_ok("") && !confirm_word_ok("д") && !confirm_word_ok("нет") && !confirm_word_ok("да да") && !confirm_word_ok("yes"));
    }

    #[test]
    fn body_names_link_and_account() {
        assert_eq!(allow_body(" /Docs ", 2, Some(12)).unwrap(), json!({"path": "/Docs", "account": 2, "allow_deletes": true, "allow_max_deletes": 12}));
        assert_eq!(allow_body("/", 1, None).unwrap(), json!({"path": "/", "account": 1, "allow_deletes": true}), "unknown number: no limit sent");
    }

    #[test]
    fn body_never_means_all_links() {
        assert!(allow_body("  ", 1, None).is_err());
        assert!(allow_body("", 1, None).is_err());
        assert!(allow_body("/Docs", 0, None).is_err());
        assert!(allow_body("/Docs", -1, None).is_err());
    }

    #[test]
    fn chip_text() {
        assert_eq!(guard_chip_text(0), "");
        assert_eq!(guard_chip_text(2), "Защита: 2");
    }

    fn g(acc: i64, l: &str, c: Option<i64>) -> GuardLink {
        GuardLink { account: acc, link: l.into(), mail: format!("a{acc}@x.test"), count: c, paused: false, signed_in: true }
    }

    #[test]
    fn lines_show_names_counts_and_results() {
        let mut s = Snapshot::open(&[g(1, "/Docs", Some(12)), g(1, "/", Some(1)), g(1, "/B", None)]);
        assert_eq!(s.lines(), "• /Docs: 12 удалений\n• Файлы корня Drive: 1 удаление\n• /B: число неизвестно");
        s.record(0, Ok(()));
        s.record(2, Err("boom".into()));
        assert_eq!(s.lines(), "• /Docs: 12 удалений — поставлена в очередь\n• Файлы корня Drive: 1 удаление\n• /B: число неизвестно — ошибка: boom");
        let m = Snapshot::open(&[g(1, "/Docs", Some(3)), g(2, "/Docs", Some(7))]);
        assert_eq!(m.lines(), "• /Docs (a1@x.test): 3 удаления\n• /Docs (a2@x.test): 7 удалений");
    }

    #[test]
    fn snapshot_is_what_gets_sent_and_goes_stale() {
        let mut s = Snapshot::open(&[g(1, "/A", None), g(2, "/B", None)]);
        assert!(!s.stale(&[g(2, "/B", None), g(1, "/A", None)]), "order does not matter");
        assert!(s.stale(&[g(1, "/A", None)]), "a stop disappeared");
        assert!(s.stale(&[g(1, "/A", None), g(2, "/B", None), g(1, "/C", None)]), "a new stop appeared: never sent");
        let b = s.bodies().unwrap();
        assert_eq!(b.len(), 2);
        assert_eq!(b[1].1, json!({"path": "/B", "account": 2, "allow_deletes": true}), "no number, no limit");
        // queued ones are not sent again and do not make the list stale while the daemon still shows them
        s.record(0, Ok(()));
        s.record(1, Err("x".into()));
        assert_eq!(s.bodies().unwrap().iter().map(|x| x.0).collect::<Vec<_>>(), vec![1]);
        assert!(!s.stale(&[g(1, "/A", None), g(2, "/B", None)]));
        assert!(!s.stale(&[g(2, "/B", None)]), "the queued one finished");
    }

    #[test]
    fn changed_count_makes_the_list_stale() {
        let s = Snapshot::open(&[g(1, "/A", Some(12))]);
        assert!(!s.stale(&[g(1, "/A", Some(12))]));
        assert!(s.stale(&[g(1, "/A", Some(40))]), "more deletions than the user saw");
        assert!(s.stale(&[g(1, "/A", None)]));
    }

    #[test]
    fn paused_account_is_marked_and_not_sent() {
        let mut p = g(2, "/B", Some(3));
        p.paused = true;
        let mut s = Snapshot::open(&[g(1, "/A", None), p.clone()]);
        assert!(s.lines().ends_with("• /B (a2@x.test): 3 удаления — аккаунт на паузе, сначала снимите паузу") || s.lines().contains("/B: 3 удаления — аккаунт на паузе"), "{}", s.lines());
        let b = s.bodies().unwrap();
        assert_eq!(b.len(), 1);
        assert_eq!(b[0].1["path"], "/A");
        s.record(0, Ok(()));
        let (t, k) = s.result();
        assert_eq!(k, 1);
        assert!(t.starts_with("Поставлено в очередь 1 из 2;") && t.contains("пауза"), "{t}");
        assert!(!s.lines().contains("/B: 3 удаления — поставлена"), "never called queued");
        // the pause state changing while the dialog is open makes it stale
        let mut unpaused = p.clone();
        unpaused.paused = false;
        assert!(s.stale(&[g(1, "/A", None), unpaused]));
    }

    #[test]
    fn each_request_carries_the_confirmed_number() {
        let s = Snapshot::open(&[g(1, "/A", Some(12)), g(1, "/B", Some(0)), g(1, "/C", None)]);
        let b = s.bodies().unwrap();
        assert_eq!(b[0].1["allow_max_deletes"], 12);
        assert_eq!(b[1].1["allow_max_deletes"], 0);
        assert!(b[2].1.get("allow_max_deletes").is_none());
    }

    #[test]
    fn signed_out_account_is_marked_and_not_sent() {
        let mut o = g(2, "/B", Some(3));
        o.signed_in = false;
        let mut s = Snapshot::open(&[g(1, "/A", Some(1)), o]);
        assert!(s.lines().contains("— аккаунт не выполнил вход"), "{}", s.lines());
        assert_eq!(s.bodies().unwrap().len(), 1);
        s.record(0, Ok(()));
        let (t, k) = s.result();
        assert_eq!(k, 1);
        assert!(t.starts_with("Поставлено в очередь 1 из 2;") && t.contains("нет входа"), "{t}");
    }

    #[test]
    fn invalid_link_blocks_the_whole_send() {
        assert!(Snapshot::open(&[g(1, "/A", None), g(0, "/B", None)]).bodies().is_err());
        assert!(Snapshot::open(&[g(1, "  ", None)]).bodies().is_err());
    }

    #[test]
    fn result_is_honest() {
        let mut s = Snapshot::open(&[g(1, "/A", None), g(1, "/B", None)]);
        s.record(0, Ok(()));
        s.record(1, Ok(()));
        assert_eq!(s.result(), ("Поставлено в очередь 2 из 2; результат прохода смотрите в Журнале".to_string(), 0));
        s.record(1, Err("synchronization is paused".into()));
        let (t, k) = s.result();
        assert!(t.starts_with("Поставлено в очередь 1 из 2. ") && t.contains("на паузе"), "{t}");
        assert_eq!(k, 1);
        s.record(1, Err("boom".into()));
        assert_eq!(s.result().1, 2);
        assert_eq!(s.counts(), (1, 2));
    }
}
