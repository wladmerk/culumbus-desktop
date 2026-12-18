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
pub fn allow_body(link: &str, account: i64) -> Result<Value, String> {
    let link = link.trim();
    if link.is_empty() || account <= 0 {
        return Err("Не удалось определить связь этого события. Закройте окно и выполните в терминале: culumbus sync --allow-deletes".to_string());
    }
    Ok(json!({"path": link, "account": account, "allow_deletes": true}))
}

/// Banner text and kind for the result; errors reuse the "synchronize now" wording (paused daemon is a warning).
pub fn allow_result(r: Result<(), String>) -> (String, i32) {
    match r {
        Ok(()) => ("Запрошена проверка с разрешением удалений; результат смотрите в Журнале".to_string(), 0),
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
    fn body_names_link_and_account() {
        assert_eq!(allow_body(" /Docs ", 2).unwrap(), json!({"path": "/Docs", "account": 2, "allow_deletes": true}));
        assert_eq!(allow_body("/", 1).unwrap(), json!({"path": "/", "account": 1, "allow_deletes": true}));
    }

    #[test]
    fn body_never_means_all_links() {
        assert!(allow_body("  ", 1).is_err());
        assert!(allow_body("", 1).is_err());
        assert!(allow_body("/Docs", 0).is_err());
        assert!(allow_body("/Docs", -1).is_err());
    }

    #[test]
    fn results() {
        let ok = allow_result(Ok(()));
        assert_eq!(ok.1, 0);
        assert!(ok.0.starts_with("Запрошена проверка") && !ok.0.contains("Удаления разрешены"));
        assert_eq!(allow_result(Err("synchronization is paused".into())).1, 1);
        assert_eq!(allow_result(Err("boom".into())).1, 2);
    }
}
