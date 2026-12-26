//! Files of one Drive folder for the "Folders" page (`GET /api/tree?...&files=1`, see src/web/drive_tree.rs
//! `node_state`, and `api_file_select` / `api_files_select_all` in src/web/links.rs). Mirrors web/js/03-folders.js.

use super::apply::Request;
use super::fs::pct;
use super::tree::TreeState;
use super::tree::parse_node;
use serde_json::{json, Value};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FileRow {
    pub name: String, pub path: String, pub size: i64, pub checked: bool, pub disabled: bool,
    /// Node state (none | synced | excluded ...) and whether the file itself is the exclusion root.
    pub state: String, pub exclusion_root: bool,
}

/// Keeps `folder == false` elements. checked = state "synced" (web: `cb.checked = n.state === 'synced'`: the
/// folder's link covers it, or it is picked). disabled = excluded by a rule above the file (web: `excluded &&
/// !exclusion_root`), or a Drive-root file while "Файлы из корня" is off (state none, no '/': the daemon answers 400).
pub fn parse_files(v: &Value) -> Vec<FileRow> {
    let Some(a) = v["children"].as_array() else { return vec![] };
    a.iter().map(parse_node).filter(|n| !n.folder).map(|n| {
        let disabled = (n.state == "excluded" && !n.exclusion_root) || (n.state == "none" && !n.path.contains('/'));
        FileRow { checked: n.state == "synced", disabled, name: n.name, path: n.path, size: n.size,
            state: n.state, exclusion_root: n.exclusion_root }
    }).collect()
}

pub fn files_query(path: &str, account: i64) -> String {
    format!("/api/tree?path={}&files=1&account={account}", pct(path))
}

fn req(path: &str, body: Value, label: &str) -> Request {
    Request { path: path.into(), body, label: label.into() }
}

/// `POST /api/files/select` for one file.
pub fn select_request(account: i64, path: &str, on: bool) -> Request {
    req("/api/files/select", json!({ "drive_path": path, "on": on, "account": account }), "file-select")
}

/// `POST /api/files/select-all`: all files of a folder on, or every pick of it off.
pub fn select_all_request(account: i64, folder: &str, on: bool) -> Request {
    req("/api/files/select-all", json!({ "folder": folder, "on": on, "account": account }), "file-select-all")
}

/// Pending file picks: file path -> wanted state. An entry exists only while it differs from the daemon's state.
pub type FileChanges = std::collections::BTreeMap<String, bool>;

/// The loaded file `path` (found through its parent folder), if any.
pub fn server_file<'a>(tree: &'a TreeState, path: &str) -> Option<&'a FileRow> {
    tree.files.get(super::pending::parent_of(path))?.iter().find(|f| f.path == path)
}

/// Wanted state of a file: the pending one, else the daemon's.
pub fn wanted(changes: &FileChanges, f: &FileRow) -> bool {
    changes.get(&f.path).copied().unwrap_or(f.checked)
}

fn put(changes: &mut FileChanges, f: &FileRow, on: bool) {
    if on == f.checked { changes.remove(&f.path); } else { changes.insert(f.path.clone(), on); }
}

/// A click on one file: only records the wish. Unknown and disabled files are ignored.
pub fn set_file(changes: &mut FileChanges, tree: &TreeState, path: &str, on: bool) {
    let Some(f) = server_file(tree, path) else { return };
    if !f.disabled { put(changes, f, on); }
}

/// "Отметить все" / "Снять все" of a folder: every enabled file gets the wish `on`.
pub fn set_all(changes: &mut FileChanges, tree: &TreeState, folder: &str, on: bool) {
    for f in tree.files.get(folder).into_iter().flatten().filter(|f| !f.disabled) { put(changes, f, on); }
}

/// Number of files of `folder` that are picked after the pending changes.
pub fn picked_count(changes: &FileChanges, files: &[FileRow]) -> i64 {
    files.iter().filter(|f| wanted(changes, f)).count() as i64
}

/// Requests for the pending picks and the file paths each one settles. Per folder: one select-all request when
/// the changes are exactly what select-all would do, otherwise one request per file.
pub fn plan_file_requests(changes: &FileChanges, tree: &TreeState, account: i64) -> Vec<(Request, Vec<String>)> {
    let mut out = Vec::new();
    let folders: std::collections::BTreeSet<&str> = changes.keys().map(|p| super::pending::parent_of(p)).collect();
    for folder in folders {
        let files: &[FileRow] = tree.files.get(folder).map_or(&[], |v| v.as_slice());
        let mine: Vec<(&FileRow, bool)> = files.iter().filter_map(|f| changes.get(&f.path).map(|on| (f, *on))).collect();
        if mine.is_empty() { continue; }
        let paths: Vec<String> = mine.iter().map(|(f, _)| f.path.clone()).collect();
        let on = mine[0].1;
        let same = mine.iter().all(|(_, w)| *w == on);
        // what select-all of that direction would touch: enabled unpicked files (on) / picked files (off)
        let touched = files.iter().filter(|f| !f.disabled && f.checked != on).count();
        if mine.len() > 1 && same && mine.len() == touched {
            let mut r = select_all_request(account, folder, on);
            r.label = format!("файлы «{folder}»");
            out.push((r, paths));
        } else {
            for (f, w) in mine {
                let mut r = select_request(account, &f.path, w);
                r.label = f.path.clone();
                out.push((r, vec![f.path.clone()]));
            }
        }
    }
    out
}

/// Panel lines (one per folder and direction): "Скачивать 3 файла из «Docs»" (kind 0) / "Не скачивать …" (kind 1).
pub fn file_summary(changes: &FileChanges, tree: &TreeState) -> Vec<super::apply::SummaryLine> {
    use std::collections::BTreeMap;
    let mut groups: BTreeMap<(String, bool), i64> = BTreeMap::new();
    for (p, on) in changes { *groups.entry((super::pending::parent_of(p).to_string(), *on)).or_insert(0) += 1; }
    let mut out = Vec::new();
    for on in [true, false] {
        for ((folder, _), n) in groups.iter().filter(|((_, w), _)| *w == on) {
            let word = super::plural::plural_ru(*n, "файл", "файла", "файлов");
            let from = if folder.is_empty() { "из корня Drive".to_string() } else { format!("из «{}»", tree.nodes.get(folder).map_or(folder.as_str(), |nd| nd.path.as_str())) };
            let text = format!("{} {n} {word} {from}", if on { "Скачивать" } else { "Не скачивать" });
            out.push(super::apply::SummaryLine { kind: if on { 0 } else { 1 }, text, path: String::new(), local: String::new(), local_short: String::new(), can_pick: false });
        }
    }
    out
}

/// Bytes the pending picks add to the download (files being switched on).
pub fn file_bytes(changes: &FileChanges, tree: &TreeState) -> i64 {
    changes.iter().filter(|(_, on)| **on).filter_map(|(p, _)| server_file(tree, p)).fold(0i64, |a, f| a.saturating_add(f.size))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer() -> Value {
        json!({"ok": true, "path": "Docs", "children": [
            {"state": "none", "name": "Sub", "path": "Docs/Sub", "folder": true, "size": 5, "files": 1, "has_children": false, "has_files": true},
            {"state": "synced", "link": "Docs", "local": "/r/Docs/a.txt", "pick": true, "name": "a.txt", "path": "Docs/a.txt", "folder": false, "size": 10},
            {"state": "none", "name": "b.txt", "path": "Docs/b.txt", "folder": false, "size": 20},
            {"state": "excluded", "link": "Docs", "exclusion_root": true, "name": "c.txt", "path": "Docs/c.txt", "folder": false, "size": 30},
            {"state": "excluded", "link": "Docs", "exclusion_root": false, "name": "d.txt", "path": "Docs/X/d.txt", "folder": false, "size": 40}
        ]})
    }

    #[test]
    fn folders_are_dropped() {
        let f = parse_files(&answer());
        assert_eq!(f.len(), 4);
        assert!(f.iter().all(|r| r.path != "Docs/Sub"));
    }
    #[test]
    fn picked_and_unpicked() {
        let f = parse_files(&answer());
        assert_eq!(f[0], FileRow { name: "a.txt".into(), path: "Docs/a.txt".into(), size: 10, checked: true, disabled: false,
            state: "synced".into(), exclusion_root: false });
        assert!(!f[1].checked && !f[1].disabled);
    }
    #[test]
    fn excluded_files() {
        let f = parse_files(&answer());
        assert!(!f[2].checked && !f[2].disabled); // own exclusion: can be turned back on
        assert!(!f[3].checked && f[3].disabled); // excluded by a folder above
    }
    #[test]
    fn root_files() {
        let off = json!({"children": [{"state": "none", "name": "r.txt", "path": "r.txt", "folder": false, "size": 1}]});
        assert!(parse_files(&off)[0].disabled);
        let on = json!({"children": [{"state": "synced", "link": "", "name": "r.txt", "path": "r.txt", "folder": false, "size": 1}]});
        let r = &parse_files(&on)[0];
        assert!(r.checked && !r.disabled);
    }
    #[test]
    fn empty_answers() {
        assert!(parse_files(&json!({})).is_empty());
        assert!(parse_files(&json!({"children": []})).is_empty());
    }
    #[test]
    fn queries_and_bodies() {
        assert_eq!(files_query("My Docs/é", 2), "/api/tree?path=My%20Docs/%C3%A9&files=1&account=2");
        let r = select_request(1, "D/a.txt", true);
        assert_eq!((r.path.as_str(), r.label.as_str()), ("/api/files/select", "file-select"));
        assert_eq!(r.body, json!({"drive_path": "D/a.txt", "on": true, "account": 1}));
        let r = select_all_request(1, "D", false);
        assert_eq!((r.path.as_str(), r.label.as_str()), ("/api/files/select-all", "file-select-all"));
        assert_eq!(r.body, json!({"folder": "D", "on": false, "account": 1}));
    }

    fn tree_a(files: Vec<FileRow>) -> TreeState {
        let mut t = TreeState::default();
        t.apply_files("A", files);
        t
    }
    fn f(name: &str, checked: bool, size: i64) -> FileRow {
        FileRow { name: name.into(), path: format!("A/{name}"), size, checked, ..FileRow::default() }
    }

    #[test]
    fn plan_uses_select_all_only_when_it_means_the_same() {
        let t = tree_a(vec![f("a", false, 1), f("b", false, 2), f("c", true, 4)]);
        let mut ch = FileChanges::new();
        set_all(&mut ch, &t, "A", true);
        let plan = plan_file_requests(&ch, &t, 7);
        assert_eq!(plan.len(), 1);
        assert_eq!((plan[0].0.path.as_str(), plan[0].0.body.clone()), ("/api/files/select-all", json!({"folder": "A", "on": true, "account": 7})));
        assert_eq!(plan[0].1, vec!["A/a".to_string(), "A/b".to_string()]);
        // one file of two: single requests
        let mut ch = FileChanges::new();
        set_file(&mut ch, &t, "A/a", true);
        let plan = plan_file_requests(&ch, &t, 7);
        assert_eq!((plan.len(), plan[0].0.path.as_str(), plan[0].0.label.as_str()), (1, "/api/files/select", "A/a"));
        assert_eq!(plan[0].0.body, json!({"drive_path": "A/a", "on": true, "account": 7}));
        // mixed directions: single requests
        set_file(&mut ch, &t, "A/c", false);
        let plan = plan_file_requests(&ch, &t, 7);
        assert_eq!(plan.iter().map(|p| (p.0.path.as_str(), p.0.body["on"].clone())).collect::<Vec<_>>(),
            [("/api/files/select", json!(true)), ("/api/files/select", json!(false))]);
        // clear all
        let mut ch = FileChanges::new();
        set_all(&mut ch, &t, "A", false);
        assert_eq!(ch.len(), 1);
        let plan = plan_file_requests(&ch, &t, 7);
        assert_eq!((plan[0].0.path.as_str(), plan[0].1.clone()), ("/api/files/select", vec!["A/c".to_string()]));
    }

    #[test]
    fn plan_groups_folders_that_are_not_adjacent_in_path_order() {
        let mut t = tree_a(vec![f("a", false, 1), f("d", false, 1)]);
        t.apply_files("A/b", vec![FileRow { path: "A/b/c".into(), name: "c".into(), ..FileRow::default() }]);
        let mut ch = FileChanges::new();
        set_file(&mut ch, &t, "A/a", true);
        set_file(&mut ch, &t, "A/b/c", true);
        set_file(&mut ch, &t, "A/d", true);
        let plan = plan_file_requests(&ch, &t, 1);
        // folder A holds both of its files (a, d) -> one select-all; folder A/b one single file
        assert_eq!(plan.len(), 2);
        assert_eq!(plan.iter().map(|p| p.1.len()).sum::<usize>(), 3);
    }

    #[test]
    fn wishes_of_disabled_or_unknown_files_are_ignored() {
        let mut t = tree_a(vec![f("a", false, 1)]);
        t.files.get_mut("A").unwrap()[0].disabled = true;
        let mut ch = FileChanges::new();
        set_file(&mut ch, &t, "A/a", true);
        set_file(&mut ch, &t, "A/none", true);
        assert!(ch.is_empty());
    }

    #[test]
    fn summary_names_root_files_and_counts_bytes_of_additions_only() {
        let mut t = tree_a(vec![f("a", false, 100), f("b", true, 7)]);
        t.apply_files("", vec![FileRow { name: "r".into(), path: "r".into(), size: 5, ..FileRow::default() }]);
        let mut ch = FileChanges::new();
        set_file(&mut ch, &t, "A/a", true);
        set_file(&mut ch, &t, "A/b", false);
        set_file(&mut ch, &t, "r", true);
        let l = file_summary(&ch, &t);
        assert_eq!(l.iter().map(|x| x.text.as_str()).collect::<Vec<_>>(), ["Скачивать 1 файл из корня Drive", "Скачивать 1 файл из «A»", "Не скачивать 1 файл из «A»"]);
        assert_eq!(file_bytes(&ch, &t), 105);
    }
}
