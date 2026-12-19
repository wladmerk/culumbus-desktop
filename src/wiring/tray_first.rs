//! First start: switch the tray icon on once.
//! The daemon's `tray` setting is off by default, so a fresh install shows no icon. When the daemon reports
//! that the key was never set (`"set": false`), the window sends the same request as the Settings switch.
//! It is tried once per window run: after success `set` becomes true, and an explicit "off" stays set.
use crate::api::Api;
use crate::model::settings::{parse_settings, should_enable_tray};
use crate::pages::settings::SettingsState;
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;

/// What one attempt found.
#[derive(Debug, PartialEq)]
pub(crate) enum Attempt {
    /// The settings could not be read (daemon not up yet): try again later.
    Retry,
    /// Nothing to do (the user or an earlier run already chose).
    Done,
    /// The switch-on request was sent (successfully or not); never repeat it.
    Sent(Result<Value, String>),
}

/// Reads the settings once and, when the rule says so, sends `tray = on`.
pub(crate) fn attempt(api: &Api) -> Attempt {
    let Ok(v) = api.get("/api/settings") else { return Attempt::Retry };
    let settings = parse_settings(&v);
    if !should_enable_tray(&settings, false) {
        return Attempt::Done;
    }
    match SettingsState::default().set_request("tray", "on") {
        Ok(req) => Attempt::Sent(api.post_json(&req.path, &req.body)),
        Err(e) => Attempt::Sent(Err(e)),
    }
}

/// Runs `attempt` in a worker thread until the settings were read once (about 10 minutes at most).
pub(crate) fn spawn(api: &Arc<Api>) {
    let api = api.clone();
    std::thread::spawn(move || {
        for _ in 0..120 {
            match attempt(&api) {
                Attempt::Retry => std::thread::sleep(Duration::from_secs(5)),
                Attempt::Done => return,
                Attempt::Sent(r) => {
                    if let Err(e) = r {
                        eprintln!("culumbus-ui: could not switch the tray icon on: {e}");
                    }
                    return;
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::os::unix::net::UnixListener;
    use std::sync::{Arc, Mutex};

    /// Fake daemon: answers GET /api/settings with `set`, records every request line, answers POST with ok.
    fn fake(tag: &str, set: Option<bool>) -> (std::path::PathBuf, Arc<Mutex<Vec<String>>>) {
        let dir = std::env::temp_dir().join(format!("culumbus-ui-tray-first-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let sock = dir.join("ui.sock");
        let _ = std::fs::remove_file(&sock);
        let listener = UnixListener::bind(&sock).unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut s) = stream else { break };
                let mut buf = vec![0u8; 4096];
                let n = s.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                let line = req.lines().next().unwrap_or("").to_string();
                let body = if line.starts_with("GET /api/settings") {
                    match set {
                        Some(b) => format!(r#"{{"ok":true,"settings":{{"tray":{{"value":"off","set":{b}}}}}}}"#),
                        None => r#"{"ok":true,"settings":{"tray":{"value":"off"}}}"#.to_string(),
                    }
                } else {
                    r#"{"ok":true}"#.to_string()
                };
                log.lock().unwrap().push(if line.starts_with("POST") { req.clone() } else { line });
                let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes());
            }
        });
        (sock, seen)
    }

    fn posts(seen: &Arc<Mutex<Vec<String>>>) -> Vec<String> {
        seen.lock().unwrap().iter().filter(|r| r.starts_with("POST")).cloned().collect()
    }

    #[test]
    fn unset_tray_is_switched_on_once() {
        let (sock, seen) = fake("unset", Some(false));
        let api = Api::with_socket(sock);
        assert!(matches!(attempt(&api), Attempt::Sent(Ok(_))));
        let p = posts(&seen);
        assert_eq!(p.len(), 1);
        assert!(p[0].starts_with("POST /api/settings "));
        assert!(p[0].contains(r#""key":"tray""#) && p[0].contains(r#""value":"on""#), "{}", p[0]);
    }

    #[test]
    fn set_tray_is_left_alone() {
        let (sock, seen) = fake("set", Some(true));
        assert_eq!(attempt(&Api::with_socket(sock)), Attempt::Done);
        assert!(posts(&seen).is_empty());
    }

    #[test]
    fn old_daemon_without_field_gets_nothing() {
        let (sock, seen) = fake("old", None);
        assert_eq!(attempt(&Api::with_socket(sock)), Attempt::Done);
        assert!(posts(&seen).is_empty());
    }

    #[test]
    fn missing_daemon_means_retry() {
        let dir = std::env::temp_dir().join(format!("culumbus-ui-tray-first-none-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(attempt(&Api::with_socket(dir.join("nobody.sock"))), Attempt::Retry);
    }
}
