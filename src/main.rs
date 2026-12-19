//! Slint window for Culumbus: a thin client of the daemon's JSON API over its local unix socket.
//! Env: CULUMBUS_UI_SOCK (socket path; default $XDG_RUNTIME_DIR/culumbus-ui.sock, else the config dir), CULUMBUS_DIR (config dir).
use api::Api;
use serde_json::Value;
use slint::ComponentHandle;
use std::sync::{atomic::AtomicU32, Arc};
use wiring::startup::Instance;
use model::tree::Children;

mod accent;
mod api;
mod debug;
mod model;
mod pages;
mod single;
mod terminal;
mod wiring;

type Loaded = (i64, String, Result<Children, String>);
/// Files of a folder: (account, generation, folder, files).
type FilesLoaded = (i64, u64, String, Result<Vec<model::files::FileRow>, String>);
/// Answer of a file pick request: (account, folder, select-all?, on, result).
type FileDone = (i64, u64, String, bool, bool, Result<Value, String>);
/// Result of an apply run: (account, done labels, error labels).
/// (account, request label, result) of a root-files / account-folder request.
/// (account, token of the request, label, requested value, files_off flag of the answer, result)
type RootDone = (i64, u64, String, String, bool, Result<(), String>);
/// Answer of a folder save from the Account page: (account, requested folder, folder before, links of the account, files_off flag, result).
type AccountRootDone = (i64, String, String, i64, bool, Result<(), String>);
type Applied = (i64, Vec<String>, Vec<String>);

slint::include_modules!();

fn main() {
    // Window id for Wayland/X11, matches StartupWMClass=culumbus-ui in the desktop entry.
    let _ = slint::set_xdg_app_id("culumbus-ui");
    let Instance::Run(listener) = wiring::startup::claim_instance() else { return };
    let api = Arc::new(Api::new());
    let action_ticks = Arc::new(AtomicU32::new(0)); // auto-hide countdown of an ok banner
    let ui = MainWindow::new().expect("window");
    wiring::startup::serve_raise(&ui, listener);
    debug::window_setup(&ui);
    accent::spawn(&ui);
    let _timers = wiring::startup::wire(&ui, &api, &action_ticks);
    let _snap_timer = debug::snapshot_timer(&ui);
    // Snapshot runs only look at the daemon: they must not change its settings.
    if debug::debug_env("CULUMBUS_SNAPSHOT").is_none() {
        wiring::tray_first::spawn(&api);
    }
    ui.run().expect("run");
}

#[cfg(test)]
mod layout_tests {
    use super::*;
    use i_slint_backend_testing::ElementHandle;
    use slint::{ModelRc, VecModel};
    use std::rc::Rc;

    #[test]
    fn journal_blocks_have_height() {
        // Element lookup needs debug info (enabled in build.rs).
        i_slint_backend_testing::init_no_event_loop();
        let ui = MainWindow::new().unwrap();
        ui.set_page("journal".into());
        ui.set_journal_conflicts(ModelRc::new(VecModel::from(vec![ConflictRow { path: "a/Plan.xlsx".into(), info: "x".into() }])));
        ui.set_journal_copies(ModelRc::new(VecModel::from(vec![
            CopyRow { key: "k1".into(), when: "1".into(), path: "r".into(), side: "компьютер".into(), size: "1".into(), restorable: true },
            CopyRow { key: "k2".into(), when: "1".into(), path: "n".into(), side: "облако".into(), size: "0".into(), restorable: false },
        ])));
        // the size of the real window in the snapshots (1000x640)
        ui.window().set_size(slint::LogicalSize::new(1000.0, 640.0));
        ui.show().unwrap();
        for id in ["JournalPage::conflicts-box", "JournalPage::copies-box"] {
            let found: Vec<_> = ElementHandle::find_by_element_id(&ui, id).collect();
            assert_eq!(found.len(), 1, "{id} must exist when its model is non-empty");
            let (pos, size) = (found[0].absolute_position(), found[0].size());
            assert!(size.height > 40.0, "{id} has no height: {size:?}");
            assert!(pos.y + size.height <= 640.0, "{id} is pushed out of the window: {pos:?} {size:?}");
        }
    }

    #[test]
    fn account_and_settings_pages_build() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = MainWindow::new().unwrap();
        ui.window().set_size(slint::LogicalSize::new(1000.0, 640.0));
        ui.set_page("settings".into());
        ui.show().unwrap();
        // the folder moved to the Account page: Settings has no such card any more
        assert_eq!(ElementHandle::find_by_element_id(&ui, "AccountPage::root-card").count(), 0);
        ui.set_page("account".into());
        ui.set_account_mail("a@example.org".into());
        ui.set_account_root("/home/u/Drive".into());
        ui.set_account_root_edit("/home/u/Drive".into());
        ui.set_account_root_result("Готово".into());
        slint::platform::update_timers_and_animations();
        let found: Vec<_> = ElementHandle::find_by_element_id(&ui, "AccountPage::root-card").collect();
        assert_eq!(found.len(), 1, "folder card must exist on the Account page");
        let (pos, size) = (found[0].absolute_position(), found[0].size());
        assert!(size.height > 60.0, "folder card has no height: {size:?}");
        assert!(pos.x + size.width <= 1000.0 && pos.y + size.height <= 640.0, "folder card is outside the window: {pos:?} {size:?}");
    }

    #[test]
    fn action_banner_kinds_build() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = MainWindow::new().unwrap();
        ui.window().set_size(slint::LogicalSize::new(1000.0, 640.0));
        for kind in [0, 1, 2] {
            ui.set_action_kind(kind);
            ui.set_action_error("Проверка запущена".into());
            ui.show().unwrap();
        }
    }

    #[test]
    fn density_tokens_follow_the_thin_theme() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = MainWindow::new().unwrap();
        let t = ui.global::<T>();
        // Dictate-like density: 13px body, 28px buttons and fields, 26px small buttons, 24px chips, 36px list rows
        assert_eq!((t.get_fs_base(), t.get_fs_title(), t.get_fs_small()), (13.0, 18.0, 12.0));
        assert_eq!((t.get_h_button(), t.get_h_button_small(), t.get_h_field()), (28.0, 26.0, 28.0));
        assert_eq!((t.get_h_chip(), t.get_h_row(), t.get_avatar()), (24.0, 36.0, 32.0));
        assert_eq!((t.get_r_button(), t.get_r_field(), t.get_r_card(), t.get_r_window()), (8.0, 8.0, 12.0, 14.0));
        // only the three Inter weights that are embedded
        assert_eq!((t.get_fw_regular(), t.get_fw_medium(), t.get_fw_semibold()), (400, 500, 600));
    }

    #[test]
    fn no_slint_file_uses_a_heavy_weight_or_a_raw_big_size() {
        // The theme owns the weights and sizes; a literal weight above 600 would bring the web-service look back.
        let mut files = vec![std::path::PathBuf::from("ui/main.slint")];
        for dir in ["ui", "ui/pages"] {
            for e in std::fs::read_dir(dir).unwrap() {
                let p = e.unwrap().path();
                if p.extension().map_or(false, |x| x == "slint") {
                    files.push(p);
                }
            }
        }
        for f in files {
            let text = std::fs::read_to_string(&f).unwrap();
            for (n, line) in text.lines().enumerate() {
                for w in ["700", "800", "900", "bold"] {
                    assert!(!line.contains(&format!("font-weight: {w}")), "{}:{}: heavy font weight {w}", f.display(), n + 1);
                }
                if let Some(i) = line.find("font-size: ") {
                    let v: String = line[i + 11..].chars().take_while(|c| c.is_ascii_digit()).collect();
                    if let Ok(px) = v.parse::<u32>() {
                        assert!(px <= 18, "{}:{}: font-size {px}px is larger than the page title", f.display(), n + 1);
                    }
                }
            }
        }
    }

    #[test]
    fn esc_closes_the_folder_dialog() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = MainWindow::new().unwrap();
        ui.window().set_size(slint::LogicalSize::new(1000.0, 640.0));
        let cancelled = Rc::new(std::cell::Cell::new(0));
        let c = cancelled.clone();
        ui.on_picker_cancel(move || c.set(c.get() + 1));
        ui.show().unwrap();
        ui.set_picker_open(true);
        slint::platform::update_timers_and_animations();
        let esc: slint::SharedString = slint::platform::Key::Escape.into();
        ui.window().dispatch_event(slint::platform::WindowEvent::KeyPressed { text: esc.clone() });
        ui.window().dispatch_event(slint::platform::WindowEvent::KeyReleased { text: esc });
        assert_eq!(cancelled.get(), 1, "Esc must act as Cancel");
    }
}
