//! The attention indicator: every current problem of the daemon, in order of priority (pure, unit-tested).
use crate::model::plural::plural_ru;
use crate::model::status::Snap;

/// What a click on an alert does (the window maps the kind to its action).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlertKind {
    /// No connection to the daemon.
    NoConnection = 0,
    /// An account has to sign in again.
    SignIn = 1,
    /// The mass-deletion guard stopped links.
    Guard = 2,
    /// Conflicts wait for a decision.
    Conflicts = 3,
    /// The last pass ended with errors.
    Errors = 4,
    /// A folder of a link is gone: the user decides (buttons act on that link only).
    Missing = 5,
}

/// One line of the indicator list.
#[derive(Clone, Debug, PartialEq)]
pub struct Alert {
    pub kind: AlertKind,
    pub text: String,
    /// Second line of the list (how to fix it); empty when there is none.
    pub detail: String,
    /// Label of the action button; empty when the alert has no action.
    pub action: String,
    /// Index in the strip of the account the action concerns (`SignIn`, `Errors`), else -1; the action selects it first.
    pub account: i32,
    /// `Missing` only: identity of the link (`model::missing::key`), the buttons carry it; empty for the other kinds.
    pub key: String,
    /// `Missing` only: operation ("restore" | "remove") of the first and of the second button; empty otherwise.
    pub op1: String,
    pub op2: String,
    /// Label of the second button (`Missing` only); empty when there is none.
    pub action2: String,
}

fn alert(kind: AlertKind, text: String, detail: &str, action: &str, account: i32) -> Alert {
    Alert { kind, text, detail: detail.to_string(), action: action.to_string(), account, key: String::new(), op1: String::new(), op2: String::new(), action2: String::new() }
}

/// The question of one link whose folder is gone, with its own buttons (see `model::missing::texts`).
fn missing_alert(m: &crate::model::missing::MissingLink, account: i32) -> Alert {
    let (text, detail, btns) = crate::model::missing::texts(m);
    let mut a = alert(AlertKind::Missing, text, &detail, btns[0].0, account);
    a.key = crate::model::missing::key(m.account, &m.link);
    a.op1 = btns[0].1.to_string();
    if let Some((label, op)) = btns.get(1) {
        a.action2 = label.to_string();
        a.op2 = op.to_string();
    }
    a
}

/// Current alerts, most important first: no connection, sign-in, guard, folder gone, conflicts, errors of the last pass.
/// A lost connection hides the rest (the data is stale); an unanswered request inside the grace period shows nothing.
pub fn alerts(s: &Snap) -> Vec<Alert> {
    if !s.connected {
        return if s.conn_down {
            vec![alert(AlertKind::NoConnection, "Нет связи с демоном".into(), "Запустите службу: systemctl --user start culumbus", "", -1)]
        } else {
            Vec::new()
        };
    }
    let mut v = Vec::new();
    for (i, a) in s.accounts.iter().enumerate().filter(|(_, a)| a.3 == 2) {
        v.push(alert(AlertKind::SignIn, format!("Нужен вход: {}", a.2), "Доступ к аккаунту закрыт, синхронизация остановлена", "Войти заново", i as i32));
    }
    let n = s.guards.len() as i64;
    if n > 0 {
        let w = plural_ru(n, "связь", "связи", "связей");
        v.push(alert(AlertKind::Guard, format!("Защита остановила {n} {w}"), "Проверьте папки и разрешите удаления", "Разрешить удаления…", -1));
    }
    // one question per link, each with its own buttons; accounts that are signed out already show "sign in"
    for m in &s.missing {
        let idx = s.accounts.iter().position(|a| a.0 == m.account);
        if idx.map_or(false, |i| s.accounts[i].3 != 2) {
            v.push(missing_alert(m, idx.map_or(-1, |i| i as i32)));
        }
    }
    if s.pending_conflicts > 0 {
        let n = s.pending_conflicts;
        let w = plural_ru(n, "файл ждёт", "файла ждут", "файлов ждут");
        v.push(alert(AlertKind::Conflicts, format!("{n} {w} вашего решения"), "Файл изменён и здесь, и в облаке", "Открыть журнал", -1));
    }
    // One alert per account with failed links, so the action can open the journal of that account.
    // Errors about the login of a signed-out account are left out: that account has its own "sign in" alert.
    let several = s.accounts.len() > 1;
    for (i, a) in s.accounts.iter().enumerate() {
        let signed_out = s.acc_info.iter().any(|x| x.id == a.0 && !x.signed_in);
        let bad = s.link_errors.iter().filter(|e| e.account == a.0 && !(e.auth && signed_out)).count() as i64;
        if bad > 0 {
            let w = plural_ru(bad, "связь", "связи", "связей");
            let detail = if several { format!("Аккаунт {}", a.2) } else { "Журнал покажет, что пошло не так".to_string() };
            v.push(alert(AlertKind::Errors, format!("Ошибки последнего прохода: {bad} {w}"), &detail, "Показать ошибки", i as i32));
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::allow::GuardLink;
    use crate::model::status::{AccInfo, LinkError};

    fn calm() -> Snap {
        Snap { connected: true, accounts: vec![(1, "A".into(), "a@x.test".into(), 0)], acc_info: vec![AccInfo { id: 1, signed_in: true, ..Default::default() }], ..Default::default() }
    }

    fn err(account: i64, link: &str, auth: bool) -> LinkError {
        LinkError { account, link: link.into(), auth }
    }

    fn kinds(s: &Snap) -> Vec<AlertKind> {
        alerts(s).iter().map(|a| a.kind).collect()
    }

    fn guard(n: usize) -> Vec<GuardLink> {
        (0..n).map(|i| GuardLink { account: 1, link: format!("/L{i}"), signed_in: true, ..Default::default() }).collect()
    }

    #[test]
    fn nothing_when_all_is_fine() {
        assert!(alerts(&calm()).is_empty());
    }

    #[test]
    fn no_connection_after_the_grace_period_only() {
        let mut s = Snap::default();
        assert!(alerts(&s).is_empty(), "inside the grace period nothing is shown");
        s.conn_down = true;
        let a = alerts(&s);
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].kind, AlertKind::NoConnection);
        assert!(a[0].detail.contains("systemctl") && a[0].action.is_empty());
    }

    #[test]
    fn sign_in_names_the_account_and_its_place_in_the_strip() {
        let mut s = calm();
        s.accounts.push((2, "B".into(), "b@x.test".into(), 2));
        s.acc_info.push(AccInfo { id: 2, signed_in: false, ..Default::default() });
        let a = alerts(&s);
        assert_eq!(a.len(), 1);
        assert_eq!((a[0].kind, a[0].account), (AlertKind::SignIn, 1));
        assert!(a[0].text.contains("b@x.test") && a[0].action == "Войти заново");
    }

    #[test]
    fn guard_counts_links_with_the_right_plural() {
        let mut s = calm();
        for (n, word) in [(1, "связь"), (2, "связи"), (5, "связей"), (21, "связь")] {
            s.guards = guard(n);
            let a = alerts(&s);
            assert_eq!(a[0].text, format!("Защита остановила {n} {word}"));
        }
    }

    #[test]
    fn conflicts_and_errors_are_counted() {
        let mut s = calm();
        s.pending_conflicts = 3;
        s.link_errors.push(err(1, "/A", false));
        s.link_errors.push(err(1, "/B", false));
        let a = alerts(&s);
        assert_eq!(a.iter().map(|x| x.kind).collect::<Vec<_>>(), vec![AlertKind::Conflicts, AlertKind::Errors]);
        assert_eq!(a[0].text, "3 файла ждут вашего решения");
        assert_eq!(a[1].text, "Ошибки последнего прохода: 2 связи");
        s.pending_conflicts = 1;
        assert_eq!(alerts(&s)[0].text, "1 файл ждёт вашего решения");
    }

    #[test]
    fn one_error_link_reads_in_the_singular() {
        let mut s = calm();
        s.link_errors.push(err(1, "/A", false));
        assert_eq!(alerts(&s)[0].text, "Ошибки последнего прохода: 1 связь");
    }

    #[test]
    fn links_of_a_signed_out_account_do_not_repeat_the_sign_in() {
        let mut s = calm();
        s.accounts[0].3 = 2;
        s.acc_info[0].signed_in = false;
        s.link_errors.push(err(1, "/A", true));
        assert_eq!(kinds(&s), vec![AlertKind::SignIn]);
    }

    #[test]
    fn other_errors_of_a_signed_out_account_stay() {
        let mut s = calm();
        s.accounts[0].3 = 2;
        s.acc_info[0].signed_in = false;
        s.link_errors.push(err(1, "/A", true));
        s.link_errors.push(err(1, "/B", false));
        let a = alerts(&s);
        assert_eq!(a.iter().map(|x| x.kind).collect::<Vec<_>>(), vec![AlertKind::SignIn, AlertKind::Errors]);
        assert_eq!(a[1].text, "Ошибки последнего прохода: 1 связь");
    }

    #[test]
    fn errors_are_listed_per_account_and_select_that_account() {
        let mut s = calm();
        s.accounts.push((2, "B".into(), "b@x.test".into(), 0));
        s.acc_info.push(AccInfo { id: 2, signed_in: true, ..Default::default() });
        s.link_errors.push(err(2, "/A", false));
        s.link_errors.push(err(2, "/B", false));
        let a = alerts(&s);
        assert_eq!(a.len(), 1, "the calm account has no alert");
        assert_eq!((a[0].kind, a[0].account), (AlertKind::Errors, 1));
        assert_eq!(a[0].text, "Ошибки последнего прохода: 2 связи");
        assert!(a[0].detail.contains("b@x.test"));
        s.link_errors.push(err(1, "/C", false));
        assert_eq!(alerts(&s).iter().map(|x| x.account).collect::<Vec<_>>(), vec![0, 1]);
    }

    #[test]
    fn a_guard_stop_with_report_errors_still_alerts_both() {
        // parse_status keeps the errors of a report that also carries a guard
        let st = serde_json::json!({
            "accounts": [{"id": 1, "email": "a@x.test", "signed_in": true}],
            "links_list": [{"account": 1, "drive_path": "/A"}],
            "guards": [{"link": "/A", "account": 1, "dels": 9}],
            "last_pass": {"result": {"reports": [{"link": "/A", "account": 1, "guard": "too many", "errors": ["x: boom"]}]}}
        });
        let s = crate::model::status::parse_status(&st);
        assert_eq!(kinds(&s), vec![AlertKind::Guard, AlertKind::Errors]);
    }

    #[test]
    fn order_follows_priority() {
        let mut s = calm();
        s.accounts[0].3 = 2;
        s.acc_info[0].signed_in = false;
        s.guards = guard(2);
        s.pending_conflicts = 1;
        s.accounts.push((2, "B".into(), "b@x.test".into(), 0));
        s.acc_info.push(AccInfo { id: 2, signed_in: true, ..Default::default() });
        s.link_errors.push(err(2, "/A", false));
        assert_eq!(kinds(&s), vec![AlertKind::SignIn, AlertKind::Guard, AlertKind::Conflicts, AlertKind::Errors]);
    }

    #[test]
    fn no_connection_hides_everything_else() {
        let mut s = calm();
        s.guards = guard(1);
        s.pending_conflicts = 2;
        s.connected = false;
        s.conn_down = true;
        assert_eq!(kinds(&s), vec![AlertKind::NoConnection]);
    }

    #[test]
    fn a_missing_folder_asks_with_its_own_buttons() {
        use crate::model::missing::MissingLink;
        let mut s = calm();
        s.guards = guard(1);
        s.pending_conflicts = 1;
        s.missing = vec![
            MissingLink { account: 1, link: "Gems".into(), kind: "local".into(), ts: 1 },
            MissingLink { account: 1, link: "Old".into(), kind: "both".into(), ts: 1 },
        ];
        let a = alerts(&s);
        assert_eq!(a.iter().map(|x| x.kind).collect::<Vec<_>>(), vec![AlertKind::Guard, AlertKind::Missing, AlertKind::Missing, AlertKind::Conflicts]);
        let (g, o) = (&a[1], &a[2]);
        assert_eq!((g.action.as_str(), g.action2.as_str(), g.op1.as_str(), g.op2.as_str()), ("Скачать заново", "Убрать из списка", "restore", "remove"));
        assert_eq!(g.key, "1|Gems");
        assert_eq!((o.action.as_str(), o.action2.as_str(), o.op1.as_str()), ("Убрать из списка", "", "remove"));
        assert_eq!(o.key, "1|Old", "the buttons name their own link");
        assert!(a[0].key.is_empty() && a[3].op1.is_empty());
    }

    #[test]
    fn no_missing_question_while_disconnected_or_signed_out() {
        use crate::model::missing::MissingLink;
        let mut s = calm();
        s.missing = vec![MissingLink { account: 1, link: "Gems".into(), kind: "both".into(), ts: 1 }];
        s.accounts[0].3 = 2;
        s.acc_info[0].signed_in = false;
        assert_eq!(kinds(&s), vec![AlertKind::SignIn], "the sign-in alert comes first and alone");
        s.accounts[0].3 = 0;
        s.connected = false;
        s.conn_down = true;
        assert_eq!(kinds(&s), vec![AlertKind::NoConnection]);
    }
}
