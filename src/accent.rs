//! System accent colour: read from the freedesktop portal (`org.freedesktop.appearance` `accent-color`) through `busctl`,
//! polled in a background thread, fitted for contrast per colour scheme and handed to the window (`T.accent-light/-dark`).
//! Without a portal answer, Cutefish OS is asked (`org.cutefish.Services.Appearance` `accentColor`, a palette index).
//! Without any answer the window keeps its built-in blue (see `ui/theme.slint`).
use crate::{debug, MainWindow, T};
use slint::{ComponentHandle, Weak};
use std::{
    io::Read,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// How often the portal is asked (a changed accent applies without a restart).
const POLL: Duration = Duration::from_secs(5);
/// A hung `busctl` is killed after this long.
const BUSCTL_TIMEOUT: Duration = Duration::from_secs(2);
/// Minimum contrast of the accent against the surfaces and the button text it is used with.
const MIN_CONTRAST: f64 = 3.0;

type Rgb = [u8; 3];

/// Parses `busctl ... Read ss org.freedesktop.appearance accent-color` output, e.g. `v v (ddd) 0.2 0.5 0.9`.
/// `None` for errors, a missing key, values outside 0..1, and a grey (neutral) accent, which means "no accent".
pub(crate) fn parse_portal_accent(out: &str) -> Option<Rgb> {
    let rest = out.split_once("(ddd)")?.1;
    let mut it = rest.split_whitespace();
    let mut c = [0f64; 3];
    for v in c.iter_mut() {
        *v = it.next()?.parse::<f64>().ok()?;
        if !v.is_finite() || !(0.0..=1.0).contains(v) {
            return None;
        }
    }
    if it.next().is_some() {
        return None;
    }
    // neutral grey: the user has not picked a colour
    if (c[0] - c[1]).abs() < 1e-3 && (c[1] - c[2]).abs() < 1e-3 {
        return None;
    }
    Some([(c[0] * 255.0).round() as u8, (c[1] * 255.0).round() as u8, (c[2] * 255.0).round() as u8])
}

/// `#RRGGBB` (debug override).
pub(crate) fn parse_hex(s: &str) -> Option<Rgb> {
    let h = s.trim().strip_prefix('#')?;
    if h.len() != 6 || !h.is_ascii() {
        return None;
    }
    let p = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    Some([p(0)?, p(2)?, p(4)?])
}

fn lin(c: u8) -> f64 {
    let c = c as f64 / 255.0;
    if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn luminance(c: Rgb) -> f64 {
    0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
}

/// WCAG contrast ratio of two colours.
pub(crate) fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// Surfaces an accent must stand out from: the button text colour and the page/card backgrounds of the scheme (match `ui/theme.slint`).
fn references(dark: bool) -> [Rgb; 3] {
    if dark { [[0x1C, 0x1C, 0x1E], [0x2C, 0x2C, 0x2E], [0x1C, 0x1C, 0x1E]] } else { [[0xFF, 0xFF, 0xFF], [0xF5, 0xF5, 0xF7], [0xFF, 0xFF, 0xFF]] }
}

/// Darkens (light scheme) or lightens (dark scheme) the accent in small steps until its contrast with the button text and the
/// surfaces is at least 3:1; a colour that already passes is returned unchanged.
pub(crate) fn fit(accent: Rgb, dark: bool) -> Rgb {
    let refs = references(dark);
    let ok = |c: Rgb| refs.iter().all(|r| contrast(c, *r) >= MIN_CONTRAST);
    let target: f64 = if dark { 255.0 } else { 0.0 };
    for step in 0..=25u32 {
        let t = step as f64 * 0.04;
        let c = accent.map(|v| (v as f64 + (target - v as f64) * t).round() as u8);
        if ok(c) {
            return c;
        }
    }
    [target as u8; 3]
}

/// Runs `busctl` with the given arguments; stdout on success, `None` on any failure or timeout.
fn run_busctl(args: &[&str]) -> Option<String> {
    let mut child = Command::new("busctl")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait().ok()? {
            Some(status) if status.success() => break,
            Some(_) => return None,
            None if start.elapsed() > BUSCTL_TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            None => std::thread::sleep(Duration::from_millis(50)),
        }
    }
    let mut out = String::new();
    child.stdout.take()?.read_to_string(&mut out).ok()?;
    Some(out)
}

/// Asks the portal for the accent; `None` on any failure or timeout.
fn read_portal() -> Option<Rgb> {
    let out = run_busctl(&[
        "--user", "call", "org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.Settings", "Read", "ss", "org.freedesktop.appearance", "accent-color",
    ])?;
    parse_portal_accent(&out)
}

/// Cutefish OS palette by `accentColor` index; the last entry (grey) means "no accent".
const CUTEFISH_PALETTE: [Rgb; 7] = [
    [26, 118, 255], [255, 92, 109], [53, 191, 86], [130, 102, 255], [202, 100, 172], [254, 160, 66], [79, 89, 107],
];

/// Parses `busctl --user get-property ... accentColor` output (`i 1`) into a palette colour.
/// `None` for garbage, an index outside 0..6, and the grey entry (index 6).
pub(crate) fn parse_cutefish_accent(out: &str) -> Option<Rgb> {
    let mut it = out.split_whitespace();
    if it.next()? != "i" {
        return None;
    }
    let idx: usize = it.next()?.parse().ok()?;
    if it.next().is_some() || idx >= CUTEFISH_PALETTE.len() - 1 {
        return None;
    }
    Some(CUTEFISH_PALETTE[idx])
}

/// Asks Cutefish's appearance service for the accent; `None` when it is absent or fails.
fn read_cutefish() -> Option<Rgb> {
    let out = run_busctl(&[
        "--user", "get-property", "org.cutefish.Services", "/org/cutefish/Services/Appearance",
        "org.cutefish.Services.Appearance", "accentColor",
    ])?;
    parse_cutefish_accent(&out)
}

/// Portal first, then Cutefish.
fn read_system_accent() -> Option<Rgb> {
    read_portal().or_else(read_cutefish)
}

fn apply(ui: &MainWindow, accent: Option<Rgb>) {
    let t = ui.global::<T>();
    let col = |c: Rgb| slint::Color::from_rgb_u8(c[0], c[1], c[2]);
    // without an accent the built-in blues of theme.slint apply
    let (light, dark) = match accent {
        Some(a) => (col(fit(a, false)), col(fit(a, true))),
        None => (col([0x0A, 0x64, 0xD6]), col([0x0A, 0x84, 0xFF])),
    };
    t.set_accent_light(light);
    t.set_accent_dark(dark);
}

/// Starts the accent poller. `CULUMBUS_ACCENT=#RRGGBB` (debug only) fixes the accent, `CULUMBUS_ACCENT=none` keeps the fallback;
/// both skip the portal.
pub(crate) fn spawn(ui: &MainWindow) {
    if let Some(v) = debug::debug_env("CULUMBUS_ACCENT") {
        apply(ui, parse_hex(&v));
        return;
    }
    let weak: Weak<MainWindow> = ui.as_weak();
    std::thread::spawn(move || {
        let mut last: Option<Option<Rgb>> = None;
        loop {
            let now = read_system_accent();
            if last != Some(now) {
                last = Some(now);
                if weak.upgrade_in_event_loop(move |ui| apply(&ui, now)).is_err() {
                    break; // the event loop has ended
                }
            }
            std::thread::sleep(POLL);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_answer() {
        assert_eq!(parse_portal_accent("v v (ddd) 0.207843 0.517647 0.894118\n"), Some([53, 132, 228]));
        // portals that answer without the inner variant
        assert_eq!(parse_portal_accent("v (ddd) 1 0 0"), Some([255, 0, 0]));
    }

    #[test]
    fn errors_and_missing_key() {
        assert_eq!(parse_portal_accent(""), None);
        assert_eq!(parse_portal_accent("Call failed: No such setting"), None);
        assert_eq!(parse_portal_accent("v v u 1"), None);
        assert_eq!(parse_portal_accent("v v (ddd) 0.2 0.5"), None);
        assert_eq!(parse_portal_accent("v v (ddd) a b c"), None);
        assert_eq!(parse_portal_accent("v v (ddd) 0.2 0.5 0.9 0.1"), None);
    }

    #[test]
    fn out_of_range_is_rejected() {
        assert_eq!(parse_portal_accent("v v (ddd) 1.5 0.5 0.5"), None);
        assert_eq!(parse_portal_accent("v v (ddd) -1 -1 -1"), None);
        assert_eq!(parse_portal_accent("v v (ddd) 0.2 NaN 0.5"), None);
    }

    #[test]
    fn neutral_grey_means_no_accent() {
        assert_eq!(parse_portal_accent("v v (ddd) 0.5 0.5 0.5"), None);
        assert_eq!(parse_portal_accent("v v (ddd) 0 0 0"), None);
    }

    #[test]
    fn cutefish_indices() {
        assert_eq!(parse_cutefish_accent("i 0\n"), Some([26, 118, 255]));
        assert_eq!(parse_cutefish_accent("i 1"), Some([255, 92, 109]));
        assert_eq!(parse_cutefish_accent("i 2"), Some([53, 191, 86]));
        assert_eq!(parse_cutefish_accent("i 3"), Some([130, 102, 255]));
        assert_eq!(parse_cutefish_accent("i 4"), Some([202, 100, 172]));
        assert_eq!(parse_cutefish_accent("i 5"), Some([254, 160, 66]));
        assert_eq!(parse_cutefish_accent("i 6"), None);
    }

    #[test]
    fn cutefish_garbage() {
        assert_eq!(parse_cutefish_accent(""), None);
        assert_eq!(parse_cutefish_accent("i -1"), None);
        assert_eq!(parse_cutefish_accent("i 7"), None);
        assert_eq!(parse_cutefish_accent("s \"x\""), None);
        assert_eq!(parse_cutefish_accent("i"), None);
        assert_eq!(parse_cutefish_accent("i 1 2"), None);
        assert_eq!(parse_cutefish_accent("Failed to get property"), None);
    }

    #[test]
    fn hex_parsing() {
        assert_eq!(parse_hex("#FF6A00"), Some([255, 106, 0]));
        assert_eq!(parse_hex(" #ff6a00 "), Some([255, 106, 0]));
        assert_eq!(parse_hex("FF6A00"), None);
        assert_eq!(parse_hex("#FFF"), None);
        assert_eq!(parse_hex("none"), None);
        assert_eq!(parse_hex("#GG0000"), None);
    }

    #[test]
    fn fit_reaches_contrast_in_both_schemes() {
        for acc in [[255, 106, 0], [255, 255, 0], [0, 0, 255], [53, 132, 228], [255, 255, 255], [10, 10, 10], [120, 0, 200], [0, 200, 120]] {
            for dark in [false, true] {
                let c = fit(acc, dark);
                for r in references(dark) {
                    assert!(contrast(c, r) >= MIN_CONTRAST - 1e-9, "accent {acc:?} dark={dark} -> {c:?} vs {r:?}: {}", contrast(c, r));
                }
            }
        }
    }

    #[test]
    fn fit_keeps_a_good_colour_and_moves_in_the_right_direction() {
        // already fine in the light scheme: unchanged
        assert_eq!(fit([10, 100, 214], false), [10, 100, 214]);
        // orange is too light for white button text: darkened, not lightened
        let o = fit([255, 106, 0], false);
        assert!(luminance(o) < luminance([255, 106, 0]));
        // dark blue is too dark on a dark window: lightened
        let b = fit([0, 0, 200], true);
        assert!(luminance(b) > luminance([0, 0, 200]));
    }
}
