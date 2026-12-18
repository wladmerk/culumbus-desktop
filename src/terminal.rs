//! Opens a terminal emulator that runs `culumbus update` (the daemon-side updater asks for sudo there).
//! Nothing user-controlled goes into the command line: the script below is a constant.
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Fixed shell script: close the terminal on success, wait for Enter on failure.
pub const UPDATE_SCRIPT: &str = "culumbus update && exit 0; echo; echo \"Update failed.\"; printf 'Press Enter to close... '; read -r _";

/// Message shown when no terminal emulator is installed.
pub const NO_TERMINAL: &str = "Не найден терминал; выполните в терминале: culumbus update";

/// Emulators in the order they are tried, with the flag that precedes the command (same table as Dictate).
pub const TERMINALS: [(&str, &[&str]); 10] = [
    ("ptyxis", &["--"]),
    ("gnome-terminal", &["--"]),
    ("kgx", &["--"]),
    ("konsole", &["-e"]),
    ("xfce4-terminal", &["-x"]),
    ("ghostty", &["-e"]),
    ("alacritty", &["-e"]),
    ("kitty", &["--"]),
    ("xterm", &["-e"]),
    ("x-terminal-emulator", &["-e"]),
];

/// Arguments (without the program name) that make terminal `name` run `sh -c <script>`; `None` for an unknown name.
pub fn terminal_command(name: &str, script: &str) -> Option<Vec<String>> {
    let (_, flags) = TERMINALS.iter().find(|(n, _)| *n == name)?;
    let mut v: Vec<String> = flags.iter().map(|s| s.to_string()).collect();
    v.extend(["sh".to_string(), "-c".to_string(), script.to_string()]);
    Some(v)
}

/// First emulator of `TERMINALS` found in `path_var` (a PATH-style string): its name and full path.
pub fn find_terminal(path_var: &str) -> Option<(&'static str, PathBuf)> {
    TERMINALS.iter().find_map(|(name, _)| {
        path_var.split(':').filter(|d| !d.is_empty()).map(|d| Path::new(d).join(name)).find(|p| is_exec(p)).map(|p| (*name, p))
    })
}

fn is_exec(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    p.metadata().map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0).unwrap_or(false)
}

/// Starts the updater in a terminal, detached from the window. The error text is ready to show.
pub fn launch_update() -> Result<(), String> {
    let path = std::env::var("PATH").unwrap_or_default();
    let Some((name, exe)) = find_terminal(&path) else { return Err(NO_TERMINAL.into()) };
    let args = terminal_command(name, UPDATE_SCRIPT).ok_or_else(|| NO_TERMINAL.to_string())?;
    let mut cmd = Command::new(exe);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // AppImage-style variables would break the terminal's own libraries
    for k in ["LD_LIBRARY_PATH", "LD_PRELOAD", "APPDIR", "APPIMAGE", "ARGV0", "OWD"] {
        cmd.env_remove(k);
    }
    // SAFETY: setsid is async-signal-safe; it only detaches the child from our session.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut child = cmd.spawn().map_err(|e| format!("Не удалось открыть терминал {name}: {e}"))?;
    // reap the launcher in the background so it never stays a zombie
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_terminal_gets_its_flag_then_sh_c_script() {
        let want: [(&str, &str); 10] = [
            ("ptyxis", "--"), ("gnome-terminal", "--"), ("kgx", "--"), ("konsole", "-e"), ("xfce4-terminal", "-x"),
            ("ghostty", "-e"), ("alacritty", "-e"), ("kitty", "--"), ("xterm", "-e"), ("x-terminal-emulator", "-e"),
        ];
        for (name, flag) in want {
            let c = terminal_command(name, "S").unwrap();
            assert_eq!(c, vec![flag.to_string(), "sh".into(), "-c".into(), "S".into()], "{name}");
        }
        assert_eq!(TERMINALS.len(), want.len());
        assert!(terminal_command("nope", "S").is_none());
    }

    #[test]
    fn script_is_constant_and_runs_update() {
        assert!(UPDATE_SCRIPT.starts_with("culumbus update && exit 0;"));
        assert!(!UPDATE_SCRIPT.contains("http"));
    }

    #[test]
    fn finds_first_terminal_in_order_and_none_when_absent() {
        use std::os::unix::fs::PermissionsExt;
        let d = std::env::temp_dir().join(format!("culumbus-term-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let path = d.to_str().unwrap().to_string();
        assert!(find_terminal(&path).is_none());
        for n in ["xterm", "konsole"] {
            let f = d.join(n);
            std::fs::write(&f, "#!/bin/sh\n").unwrap();
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let (name, p) = find_terminal(&path).unwrap();
        assert_eq!(name, "konsole");
        assert_eq!(p, d.join("konsole"));
        // a non-executable file does not count
        std::fs::set_permissions(d.join("konsole"), std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(find_terminal(&path).unwrap().0, "xterm");
        let _ = std::fs::remove_dir_all(&d);
    }
}
