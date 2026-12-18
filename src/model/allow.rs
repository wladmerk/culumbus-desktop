//! "Allow deletions" confirmation: the word check and the request for the mass-deletion guard.
use crate::model::status::sync_result;
use serde_json::{json, Value};

/// The word the user must type before deletions are allowed.
const CONFIRM_WORD: &str = "да";

/// True when the typed text is the confirmation word (case and edge spaces ignored).
pub fn confirm_word_ok(typed: &str) -> bool {
    typed.trim().to_lowercase() == CONFIRM_WORD
}

/// Body of `POST /api/sync` that lifts the guard. An empty link means all links.
pub fn allow_body(link: &str) -> Value {
    let link = link.trim();
    if link.is_empty() { json!({"allow_deletes": true}) } else { json!({"path": link, "allow_deletes": true}) }
}

/// Banner text and kind for the result; errors reuse the "synchronize now" wording (paused daemon is a warning).
pub fn allow_result(r: Result<(), String>) -> (String, i32) {
    match r {
        Ok(()) => ("Удаления разрешены, проверка запущена".to_string(), 0),
        Err(e) => sync_result(Err(e)),
    }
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
    fn body_with_and_without_link() {
        assert_eq!(allow_body("/Docs"), json!({"path": "/Docs", "allow_deletes": true}));
        assert_eq!(allow_body("  "), json!({"allow_deletes": true}));
    }

    #[test]
    fn results() {
        assert_eq!(allow_result(Ok(())).1, 0);
        assert_eq!(allow_result(Err("synchronization is paused".into())).1, 1);
        assert_eq!(allow_result(Err("boom".into())).1, 2);
    }
}
