// Settings model: parses the daemon's `GET /api/settings` answer for the Slint window.
// Keys and limits mirror `KEYS` and `validate` in the root repository's src/config.rs.

use serde_json::Value;

/// Settings the window shows. Missing keys stay empty strings.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    pub conflict: String,
    /// Days the losing versions are kept: "5", "10", "20" or "30"; missing or garbage counts as "30".
    pub copies_keep_days: String,
    pub poll_interval: String,
    pub quiet_period: String,
    pub docs_format: String,
    pub root: String,
    pub ignore_defaults: String,
    pub tray: String,
    /// True only when the daemon says the `tray` key was never set explicitly (`"set": false`).
    /// An older daemon without the field counts as "set", so nothing is forced on it.
    pub tray_unset: bool,
    pub tray_style: String,
    /// "on"/"off"; empty (older daemon or unknown) counts as on.
    pub update_check: String,
    pub lang: String,
    /// There is no `theme` key in the daemon's KEYS; kept empty for the window.
    pub theme: String,
}

/// Reads `settings.<key>.value` as a string, or an empty string when absent.
fn value_of(v: &Value, key: &str) -> String {
    v.get("settings")
        .and_then(|s| s.get(key))
        .and_then(|e| e.get("value"))
        .and_then(|x| x.as_str().map(str::to_string).or_else(|| x.as_bool().map(|b| if b { "on" } else { "off" }.to_string())))
        .unwrap_or_default()
}

/// Reads `settings.<key>.set`; a missing field (older daemon) counts as set.
fn is_set(v: &Value, key: &str) -> bool {
    v.get("settings").and_then(|s| s.get(key)).and_then(|e| e.get("set")).and_then(Value::as_bool).unwrap_or(true)
}

/// First-run rule for the tray icon: switch it on once, only when the user never chose and we did not try yet.
pub fn should_enable_tray(s: &Settings, already_tried: bool) -> bool {
    !already_tried && s.tray_unset
}

/// Parses the JSON answer of `GET /api/settings`.
pub fn parse_settings(v: &Value) -> Settings {
    Settings {
        conflict: value_of(v, "conflict"),
        copies_keep_days: copies_days_normal(&value_of(v, "copies-keep-days")),
        poll_interval: value_of(v, "poll-interval"),
        quiet_period: value_of(v, "quiet-period"),
        docs_format: value_of(v, "docs-format"),
        root: value_of(v, "root"),
        ignore_defaults: value_of(v, "ignore-defaults"),
        tray: value_of(v, "tray"),
        tray_unset: !is_set(v, "tray"),
        tray_style: value_of(v, "tray-style"),
        update_check: value_of(v, "update-check"),
        lang: value_of(v, "lang"),
        theme: String::new(),
    }
}

/// Pairs of (value for the API, Russian label) for the conflict choice, in display order.
pub fn conflict_options() -> [(&'static str, &'static str); 3] {
    [
        ("cloud", "Побеждает облако"),
        ("local", "Побеждает компьютер"),
        ("ask", "Спрашивать меня"),
    ]
}

/// Index of a conflict value in `conflict_options`; unknown values give 0 (`cloud`).
pub fn conflict_index(value: &str) -> i32 {
    conflict_options().iter().position(|(v, _)| *v == value).unwrap_or(0) as i32
}

/// Conflict value for an index; out-of-range indexes give `cloud`.
pub fn conflict_value(index: i32) -> &'static str {
    let opts = conflict_options();
    usize::try_from(index).ok().and_then(|i| opts.get(i)).map(|(v, _)| *v).unwrap_or("cloud")
}

/// Retention choices in display order (days).
pub const COPIES_DAYS: [&str; 4] = ["5", "10", "20", "30"];

/// Valid retention value as is; anything else (missing, garbage) gives the default "30".
pub fn copies_days_normal(value: &str) -> String {
    if COPIES_DAYS.contains(&value) { value.to_string() } else { "30".to_string() }
}

/// Index of a retention value in `COPIES_DAYS`; unknown gives the last one (30 days).
pub fn copies_days_index(value: &str) -> i32 {
    COPIES_DAYS.iter().position(|v| *v == value).unwrap_or(COPIES_DAYS.len() - 1) as i32
}

/// Retention value for an index; out of range gives "30".
pub fn copies_days_value(index: i32) -> &'static str {
    usize::try_from(index).ok().and_then(|i| COPIES_DAYS.get(i)).copied().unwrap_or("30")
}

/// True when the value is a whole number of seconds the daemon accepts for `poll-interval` (5..=3600).
pub fn poll_ok(value: &str) -> bool {
    value.parse::<i64>().map(|n| (5..=3600).contains(&n)).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_three_keys() {
        let v = json!({"ok": true, "settings": {
            "conflict": {"value": "ask", "help": "x"},
            "poll-interval": {"value": "60", "help": "x"},
            "lang": {"value": "de", "help": "x"}
        }});
        let s = parse_settings(&v);
        assert_eq!(s.conflict, "ask");
        assert_eq!(s.poll_interval, "60");
        assert_eq!(s.lang, "de");
        assert_eq!(s.root, "");
        assert_eq!(s.theme, "");
    }

    #[test]
    fn tray_set_field_is_parsed() {
        let unset = json!({"settings": {"tray": {"value": "off", "set": false}}});
        let set = json!({"settings": {"tray": {"value": "off", "set": true}}});
        let old = json!({"settings": {"tray": {"value": "off"}}});
        assert!(parse_settings(&unset).tray_unset);
        assert!(!parse_settings(&set).tray_unset);
        assert!(!parse_settings(&old).tray_unset, "no field = old daemon = do nothing");
        assert!(!parse_settings(&json!({})).tray_unset);
        assert!(!parse_settings(&json!({"settings": {"tray": {"value": "off", "set": "no"}}})).tray_unset);
    }

    #[test]
    fn tray_first_run_decision() {
        let unset = Settings { tray_unset: true, ..Settings::default() };
        assert!(should_enable_tray(&unset, false));
        assert!(!should_enable_tray(&unset, true), "never twice");
        assert!(!should_enable_tray(&Settings::default(), false), "explicitly set: leave alone");
    }

    #[test]
    fn empty_answer_gives_empty_settings() {
        // only the retention has a default ("30") when the key is missing
        let empty = Settings { copies_keep_days: "30".into(), ..Settings::default() };
        assert_eq!(parse_settings(&json!({"ok": true})), empty);
        assert_eq!(parse_settings(&json!({})), empty);
    }

    #[test]
    fn conflict_index_round_trip_and_default() {
        for i in 0..3 {
            assert_eq!(conflict_index(conflict_value(i)), i);
        }
        assert_eq!(conflict_index("unknown"), 0);
        assert_eq!(conflict_value(-1), "cloud");
        assert_eq!(conflict_value(9), "cloud");
    }

    #[test]
    fn copies_days_parse_and_index() {
        assert_eq!(parse_settings(&json!({})).copies_keep_days, "30", "missing -> 30");
        assert_eq!(parse_settings(&json!({"settings": {"copies-keep-days": {"value": "x"}}})).copies_keep_days, "30");
        assert_eq!(parse_settings(&json!({"settings": {"copies-keep-days": {"value": "7"}}})).copies_keep_days, "30");
        assert_eq!(parse_settings(&json!({"settings": {"copies-keep-days": {"value": "10"}}})).copies_keep_days, "10");
        for i in 0..4 {
            assert_eq!(copies_days_index(copies_days_value(i)), i);
        }
        assert_eq!((copies_days_value(-1), copies_days_value(9), copies_days_index("zzz")), ("30", "30", 3));
    }

    #[test]
    fn poll_interval_limits() {
        assert!(poll_ok("30"));
        assert!(poll_ok("5"));
        assert!(poll_ok("3600"));
        assert!(!poll_ok("0"));
        assert!(!poll_ok("abc"));
        assert!(!poll_ok("999999"));
    }
}
