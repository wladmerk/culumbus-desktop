//! Links whose folder is gone ("both", "local" or "cloud"): the daemon asks, the user answers with a button.
//! Pure parsing, texts and the "answered" memory; the window only shows and sends (unit-tested).
use crate::model::apply::Request;
use crate::model::status::Snap;
use serde_json::{json, Value};
use std::sync::Mutex;

/// One link the daemon waits on (`missing` list of `/api/status`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MissingLink {
    pub account: i64,
    /// Drive path of the link.
    pub link: String,
    /// "both" | "local" | "cloud"
    pub kind: String,
    /// Generation of the question (`ts` of the daemon): a new one is a new question even for the same link and kind.
    pub ts: i64,
}

/// Longest folder name shown inside a sentence (the alert rows are one fixed line, a long name must not cut the sentence).
const NAME_MAX: usize = 18;

/// Reads the `missing` list; entries without account or link, or of an unknown kind, are skipped.
pub fn parse_missing(st: &Value) -> Vec<MissingLink> {
    st["missing"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|m| {
                    let kind = m["missing"].as_str().filter(|k| ["both", "local", "cloud"].contains(k))?;
                    Some(MissingLink { account: m["account"].as_i64()?, link: m["link"].as_str()?.to_string(), kind: kind.to_string(), ts: m["ts"].as_i64().unwrap_or(0) })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The folder name for a sentence: the last part of the Drive path, shortened with "…" when long.
pub fn short_name(link: &str) -> String {
    let n = link.rsplit('/').find(|s| !s.is_empty()).unwrap_or(link);
    if n.chars().count() > NAME_MAX {
        format!("{}…", n.chars().take(NAME_MAX - 1).collect::<String>())
    } else {
        n.to_string()
    }
}

/// Title, detail and buttons of the alert: `(text, detail, [(label, op)])`; `op` is "restore" or "remove".
/// "Remove" only drops the link, files in both places stay; the detail says so.
pub fn texts(m: &MissingLink) -> (String, String, Vec<(&'static str, &'static str)>) {
    let n = short_name(&m.link);
    match m.kind.as_str() {
        "both" => (
            format!("Папка «{n}» удалена"),
            "Её нет ни на компьютере, ни в Google Drive, синхронизировать нечего. Файлы не трогаются.".into(),
            vec![("Убрать из списка", "remove")],
        ),
        "local" => (
            format!("Папки «{n}» нет на компьютере"),
            "Возможно, диск отключён или папку удалили. Если это внешний диск, сначала подключите его. «Убрать из списка» не трогает файлы.".into(),
            vec![("Скачать заново", "restore"), ("Убрать из списка", "remove")],
        ),
        _ => (
            format!("Папки «{n}» больше нет в Google Drive"),
            "Файлы на компьютере остаются. Убирается только связь, файлы не трогаются.".into(),
            vec![("Убрать из списка", "remove")],
        ),
    }
}

/// Stable identity of an alert row for the callback ("account|drive path"); the list may change between the poll and the click.
pub fn key(account: i64, link: &str) -> String {
    format!("{account}|{link}")
}

pub fn parse_key(k: &str) -> Option<(i64, String)> {
    let (a, l) = k.split_once('|')?;
    Some((a.parse().ok()?, l.to_string())).filter(|(_, l): &(i64, String)| !l.is_empty())
}

/// The request for a button: `restore` = `/api/links/restore`, `remove` = `/api/links/remove` (the daemon touches no files in both).
pub fn request(op: &str, account: i64, link: &str) -> Option<Request> {
    // the root-files link ("/") is not a removable link: "remove" switches root files off (no files are touched)
    if op == "remove" && link == "/" {
        return Some(Request { path: "/api/rootfiles".into(), body: json!({ "enabled": false, "account": account }), label: "missing-rootfiles-off".into() });
    }
    let path = match op {
        "restore" => "/api/links/restore",
        "remove" => "/api/links/remove",
        _ => return None,
    };
    Some(Request { path: path.into(), body: json!({ "drive_path": link, "account": account }), label: format!("missing-{op}") })
}

/// Questions answered in this window whose answer the daemon's status has not caught up with yet:
/// (account, link, kind, generation) of the exact question that was answered.
static ANSWERED: Mutex<Vec<(i64, String, String, i64)>> = Mutex::new(Vec::new());

/// Remembers the answer to this very question (kind and generation as the window showed them).
pub fn mark_answered(m: &MissingLink) {
    let mut a = ANSWERED.lock().unwrap_or_else(|e| e.into_inner());
    if !a.iter().any(|(x, l, k, t)| *x == m.account && *l == m.link && *k == m.kind && *t == m.ts) {
        a.push((m.account, m.link.clone(), m.kind.clone(), m.ts));
    }
}

/// The request failed: the question is shown again.
pub fn unmark_answered(m: &MissingLink) {
    ANSWERED.lock().unwrap_or_else(|e| e.into_inner()).retain(|(x, l, k, t)| !(*x == m.account && *l == m.link && *k == m.kind && *t == m.ts));
}

/// The question as the last snapshot shows it (the click only knows the key).
pub fn find(s: &Snap, account: i64, link: &str) -> Option<MissingLink> {
    s.missing.iter().find(|m| m.account == account && m.link == link).cloned()
}

/// The snapshot without the questions already answered, so the alert and the row go away at once (not at the next pass).
/// An answer hides only the same kind and generation; another kind or a newer `ts` is a new question and shows again.
/// An entry is forgotten once the daemon no longer lists that question.
pub fn hide_answered(s: &Snap) -> Snap {
    let mut a = ANSWERED.lock().unwrap_or_else(|e| e.into_inner());
    hide_with(s, &mut a)
}

fn hide_with(s: &Snap, answered: &mut Vec<(i64, String, String, i64)>) -> Snap {
    answered.retain(|(acc, l, k, t)| s.missing.iter().any(|m| m.account == *acc && &m.link == l && &m.kind == k && m.ts == *t));
    if answered.is_empty() {
        return s.clone();
    }
    let hidden = |m: &MissingLink| answered.iter().any(|(acc, l, k, t)| *acc == m.account && *l == m.link && *k == m.kind && *t == m.ts);
    let mut out = s.clone();
    let gone: Vec<(i64, String)> = s.missing.iter().filter(|m| hidden(m)).map(|m| (m.account, m.link.clone())).collect();
    out.missing.retain(|m| !hidden(m));
    for l in out.links.iter_mut().filter(|l| gone.iter().any(|(acc, p)| *acc == l.0 && *p == l.1)) {
        l.3 = "Ждёт прохода".into();
        l.4 = 3;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(kind: &str) -> MissingLink {
        MissingLink { account: 1, link: "Gemini Gems".into(), kind: kind.into(), ts: 10 }
    }

    #[test]
    fn parses_the_list_and_skips_junk() {
        let st = json!({"missing": [
            {"link": "A", "account": 1, "missing": "both", "ts": 5},
            {"link": "B", "account": 2, "missing": "local"},
            {"link": "C", "account": 1, "missing": "weird"},
            {"account": 1, "missing": "cloud"},
        ]});
        let v = parse_missing(&st);
        assert_eq!(v.iter().map(|x| (x.account, x.link.as_str(), x.kind.as_str())).collect::<Vec<_>>(), vec![(1, "A", "both"), (2, "B", "local")]);
        assert!(parse_missing(&json!({})).is_empty(), "an older daemon has no list");
    }

    #[test]
    fn each_case_has_its_question_and_buttons() {
        let (t, d, b) = texts(&m("both"));
        assert_eq!(t, "Папка «Gemini Gems» удалена");
        assert!(d.contains("ни на компьютере, ни в Google Drive") && d.contains("синхронизировать нечего") && d.contains("не трогаются"));
        assert_eq!(b, vec![("Убрать из списка", "remove")]);
        let (t, d, b) = texts(&m("local"));
        assert_eq!(t, "Папки «Gemini Gems» нет на компьютере");
        assert!(d.contains("диск отключён") && d.contains("внешний диск, сначала подключите его"));
        assert_eq!(b, vec![("Скачать заново", "restore"), ("Убрать из списка", "remove")]);
        let (t, _, b) = texts(&m("cloud"));
        assert_eq!(t, "Папки «Gemini Gems» больше нет в Google Drive");
        assert_eq!(b, vec![("Убрать из списка", "remove")], "re-uploading is not offered yet");
    }

    #[test]
    fn long_and_nested_names_are_shortened() {
        assert_eq!(short_name("Work/Reports"), "Reports");
        let n = short_name("A very long folder name indeed, really");
        assert_eq!(n.chars().count(), 18);
        assert!(n.ends_with('…'));
        assert_eq!(short_name("Короткая"), "Короткая");
    }

    #[test]
    fn key_round_trips_even_with_a_bar_in_the_path() {
        assert_eq!(parse_key(&key(3, "a|b")), Some((3, "a|b".to_string())));
        assert_eq!(parse_key("x|y"), None);
        assert_eq!(parse_key("3|"), None);
        assert_eq!(parse_key("nobar"), None);
    }

    #[test]
    fn requests_go_to_the_two_daemon_calls_only() {
        let r = request("remove", 2, "Gems").unwrap();
        assert_eq!((r.path.as_str(), r.body["drive_path"].as_str(), r.body["account"].as_i64()), ("/api/links/remove", Some("Gems"), Some(2)));
        assert_eq!(request("restore", 2, "Gems").unwrap().path, "/api/links/restore");
        assert!(request("delete", 2, "Gems").is_none());
    }

    #[test]
    fn answered_questions_vanish_at_once_and_are_forgotten_when_the_daemon_catches_up() {
        let mut s = Snap::default();
        s.missing = vec![m("both"), MissingLink { account: 1, link: "Other".into(), kind: "local".into(), ts: 10 }];
        s.links = vec![(1, "Gemini Gems".into(), "/x".into(), "Нужно решение".into(), 1), (1, "Other".into(), "/y".into(), "Нужно решение".into(), 1)];
        let mut answered = vec![(1, "Gemini Gems".to_string(), "both".to_string(), 10)];
        let out = hide_with(&s, &mut answered);
        assert_eq!(out.missing.len(), 1);
        assert_eq!(out.missing[0].link, "Other");
        assert_eq!((out.links[0].3.as_str(), out.links[0].4), ("Ждёт прохода", 3));
        assert_eq!(out.links[1].3, "Нужно решение", "the other row is untouched");
        s.missing.remove(0);
        let _ = hide_with(&s, &mut answered);
        assert!(answered.is_empty());
        s.missing.push(m("both"));
        assert_eq!(hide_with(&s, &mut answered).missing.len(), 2);
    }

    #[test]
    fn a_new_generation_or_kind_of_the_same_link_is_a_new_question() {
        let mut s = Snap::default();
        s.missing = vec![m("local")];
        let mut answered = vec![(1, "Gemini Gems".to_string(), "local".to_string(), 10)];
        assert!(hide_with(&s, &mut answered).missing.is_empty(), "the answered question stays hidden");
        // restore sent, no empty snapshot came, the same key now with a new ts: visible again
        s.missing[0].ts = 11;
        assert_eq!(hide_with(&s, &mut answered).missing.len(), 1);
        assert!(answered.is_empty());
        // another kind under the same key and ts
        let mut answered = vec![(1, "Gemini Gems".to_string(), "local".to_string(), 11)];
        s.missing[0].kind = "both".into();
        assert_eq!(hide_with(&s, &mut answered).missing.len(), 1);
    }

    #[test]
    fn removing_the_root_files_link_switches_root_files_off() {
        let r = request("remove", 2, "/").unwrap();
        assert_eq!((r.path.as_str(), r.body["enabled"].as_bool(), r.body["account"].as_i64()), ("/api/rootfiles", Some(false), Some(2)));
        assert_eq!(request("restore", 2, "/").unwrap().path, "/api/links/restore");
        assert_eq!(request("remove", 2, "Docs").unwrap().path, "/api/links/remove");
    }
}
