//! Starting the daemon's user service from the window when the daemon does not answer.
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The user service shipped by the package.
pub const UNIT: &str = "culumbus.service";
/// Pause between two attempts to start the service.
pub const RETRY_EVERY: Duration = Duration::from_secs(30);
/// Attempts per window run; after that the banner stays and the user starts the service by hand.
pub const MAX_TRIES: u32 = 5;
/// Longest wait for one `systemctl` call.
const CALL_LIMIT: Duration = Duration::from_secs(10);

/// Whether the window should try to start the service now.
/// Only while the daemon is unreachable, the unit exists, fewer than `MAX_TRIES` attempts were made
/// and the last attempt is at least `RETRY_EVERY` old.
pub fn should_try_start(connected: bool, unit_exists: bool, last_try: Option<Instant>, tries: u32, now: Instant) -> bool {
    if connected || !unit_exists || tries >= MAX_TRIES {
        return false;
    }
    match last_try {
        Some(t) => now.saturating_duration_since(t) >= RETRY_EVERY,
        None => true,
    }
}

/// Runs `systemctl --user <args>` quietly and returns whether it succeeded; killed after `CALL_LIMIT`.
fn run_user_systemctl(args: &[&str]) -> bool {
    let mut child = match Command::new("systemctl")
        .arg("--user")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(_) => return false,
    };
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) => {
                if started.elapsed() >= CALL_LIMIT {
                    let _ = child.kill();
                    let _ = child.wait();
                    return false;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(_) => return false,
        }
    }
}

/// True when the user manager knows the unit (`systemctl --user cat culumbus.service` succeeds).
pub fn unit_exists() -> bool {
    run_user_systemctl(&["cat", UNIT])
}

/// Starts the user service; returns whether systemctl reported success.
pub fn start_unit() -> bool {
    run_user_systemctl(&["start", UNIT])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connected_daemon_is_never_touched() {
        let now = Instant::now();
        assert!(!should_try_start(true, true, None, 0, now));
    }

    #[test]
    fn missing_unit_means_no_attempt() {
        let now = Instant::now();
        assert!(!should_try_start(false, false, None, 0, now));
    }

    #[test]
    fn first_attempt_is_allowed() {
        let now = Instant::now();
        assert!(should_try_start(false, true, None, 0, now));
    }

    #[test]
    fn recent_attempt_waits_for_the_pause() {
        let now = Instant::now();
        let recent = now - Duration::from_secs(10);
        assert!(!should_try_start(false, true, Some(recent), 1, now));
        let old = now - RETRY_EVERY;
        assert!(should_try_start(false, true, Some(old), 1, now));
    }

    #[test]
    fn attempt_limit_stops_the_window() {
        let now = Instant::now();
        let old = now - Duration::from_secs(3600);
        assert!(should_try_start(false, true, Some(old), MAX_TRIES - 1, now));
        assert!(!should_try_start(false, true, Some(old), MAX_TRIES, now));
    }
}
