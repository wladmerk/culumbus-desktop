//! Slint window for Culumbus: a thin client of the daemon's JSON API over its local unix socket.
//! Env: CULUMBUS_UI_SOCK (socket path; default $XDG_RUNTIME_DIR/culumbus-ui.sock, else the config dir), CULUMBUS_DIR (config dir).
use api::Api;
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
/// Result of an apply run: (account, done labels, error labels).
/// (account, request label, result) of a root-files / account-folder request.
/// (account, token of the request, label, requested value, files_off flag of the answer, result)
type RootDone = (i64, u64, String, String, bool, Result<(), String>);
/// Answer of a folder save from the Account page: (account, requested folder, folder before, links of the account, files_off flag, result).
type AccountRootDone = (i64, String, String, i64, bool, Result<(), String>);
/// (account, done labels, failed messages, file paths whose pick was applied)
type Applied = (i64, Vec<String>, Vec<String>, Vec<String>);

slint::include_modules!();

fn main() {
    let Instance::Run(listener) = wiring::startup::claim_instance() else { return };
    let api = Arc::new(Api::new());
    let action_ticks = Arc::new(AtomicU32::new(0)); // auto-hide countdown of an ok banner
    let ui = MainWindow::new().expect("window");
    // Window id for Wayland/X11, matches StartupWMClass=culumbus-ui in the desktop entry. Slint accepts it only once its
    // context exists (i.e. after the first window is created) and before the window is shown: calling it earlier fails silently
    // and the dock shows "unknown application".
    if let Err(e) = slint::set_xdg_app_id("culumbus-ui") {
        eprintln!("culumbus-ui: cannot set the window id: {e}");
    }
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
    fn picker_rows_have_one_icon_column() {
        let ui = page_ui("folders", 1000.0);
        let names = ["A", "Очень длинное имя папки которое точно не помещается в строку диалога выбора", "Видео"];
        let rows: Vec<DirRow> = names.iter().map(|n| DirRow { name: (*n).into(), path: format!("/h/{n}").into() }).collect();
        ui.set_picker_dirs(ModelRc::new(VecModel::from(rows)));
        ui.set_picker_open(true);
        slint::platform::update_timers_and_animations();
        let icons: Vec<_> = ElementHandle::find_by_element_type_name(&ui, "FolderOutline").collect();
        assert_eq!(icons.len(), names.len(), "one outline icon per picker row");
        let (x0, w0, h0) = (icons[0].absolute_position().x, icons[0].size().width, icons[0].size().height);
        assert_eq!((w0, h0), (16.0, 13.0));
        // same column and size in every row; rows keep a constant pitch whatever the name length
        let pitch = icons[1].absolute_position().y - icons[0].absolute_position().y;
        for (i, ic) in icons.iter().enumerate() {
            assert_eq!(ic.absolute_position().x, x0, "icon x differs in row {i}");
            assert_eq!(ic.size(), icons[0].size());
            if i > 0 { assert_eq!(ic.absolute_position().y - icons[i - 1].absolute_position().y, pitch, "row pitch differs at {i}"); }
        }
    }

    // ---- layout stability: a warning, note or result must never move the neighbouring elements ----

    /// Geometry of the listed elements: `Page::id` plus a mask of the fields to compare (x, y, w, h).
    fn geometry(ui: &MainWindow, spec: &[(&str, &str)]) -> Vec<String> {
        slint::platform::update_timers_and_animations();
        spec.iter()
            .map(|(id, mask)| {
                let found: Vec<_> = ElementHandle::find_by_element_id(ui, id).collect();
                assert_eq!(found.len(), 1, "{id} must exist exactly once");
                let (p, s) = (found[0].absolute_position(), found[0].size());
                let f = |c: char, v: f32| if mask.contains(c) { format!("{c}={v:.1} ") } else { String::new() };
                format!("{id}: {}{}{}{}", f('x', p.x), f('y', p.y), f('w', s.width), f('h', s.height))
            })
            .collect()
    }

    /// Puts the page into its calm state, measures, switches every warning on, measures again: the two must be identical.
    fn assert_stable(ui: &MainWindow, what: &str, spec: &[(&str, &str)], calm: &dyn Fn(&MainWindow), loud: &dyn Fn(&MainWindow)) {
        calm(ui);
        let before = geometry(ui, spec);
        loud(ui);
        let after = geometry(ui, spec);
        calm(ui);
        let again = geometry(ui, spec);
        assert_eq!(before, after, "{what}: switching the warnings on moved something");
        assert_eq!(before, again, "{what}: switching the warnings off moved something");
    }

    fn page_ui(page: &str, width: f32) -> MainWindow {
        page_ui_h(page, width, 640.0)
    }

    fn page_ui_h(page: &str, width: f32, height: f32) -> MainWindow {
        thread_local!(static INIT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
        if !INIT.with(|i| i.replace(true)) {
            i_slint_backend_testing::init_no_event_loop();
        }
        let ui = MainWindow::new().unwrap();
        ui.window().set_size(slint::LogicalSize::new(width, height));
        ui.set_page(page.into());
        ui.set_connected(true);
        ui.show().unwrap();
        ui
    }

    fn no_alerts() -> ModelRc<AlertRow> {
        ModelRc::new(VecModel::from(Vec::<AlertRow>::new()))
    }

    /// Every kind of alert at once (the loudest state the indicator can be in).
    fn all_alerts() -> ModelRc<AlertRow> {
        let row = |kind: i32, text: &str, action: &str| AlertRow { kind, text: text.into(), detail: "Подробности в одну-две строки".into(), action: action.into(), acc: 0, key: "".into(), op1: "".into(), op2: "".into(), action2: "".into() };
        ModelRc::new(VecModel::from(vec![
            row(1, "Нужен вход: user@example.com", "Войти заново"),
            row(2, "Защита остановила 3 связи", "Разрешить удаления…"),
            row(3, "2 файла ждут вашего решения", "Открыть журнал"),
            row(4, "Ошибки последнего прохода: 1 связь", "Показать ошибки"),
            // a folder is gone: two buttons of its own in the same fixed-height row
            AlertRow { kind: 5, text: "Папки «Gemini Gems» нет на компьютере.".into(), detail: "Возможно, диск отключён или папку удалили. Если это внешний диск, сначала подключите его. «Убрать из списка» не трогает файлы.".into(), action: "Скачать заново".into(), acc: 0, key: "1|Gemini Gems".into(), op1: "restore".into(), op2: "remove".into(), action2: "Убрать из списка".into() },
        ]))
    }

    #[test]
    fn progress_does_not_move_anything() {
        // the bottom bar slot is reserved: a running pass (known or unknown total) moves neither the bar items nor the page blocks
        for width in [1000.0, 560.0] {
            for page in ["status", "folders", "journal"] {
                let ui = page_ui(page, width);
                let spec: Vec<(&str, &str)> = [("MainWindow::progress-box", "xywh"), ("MainWindow::version-label", "xywh")]
                    .into_iter()
                    .chain(if page == "status" { vec![("StatusPage::title", "xyh"), ("StatusPage::tiles", "xywh"), ("StatusPage::list-card", "xywh")] } else { vec![] })
                    .collect();
                for known in [true, false] {
                    assert_stable(
                        &ui,
                        &format!("progress {page} @{width} known={known}"),
                        &spec,
                        &|u| {
                            u.set_progress_text("".into());
                            u.set_progress_short("".into());
                            u.set_progress_frac(-1.0);
                        },
                        &|u| {
                            u.set_progress_text(if known { "Синхронизация: 158 из 272" } else { "Сканирование…" }.into());
                            u.set_progress_short(if known { "158/272" } else { "…" }.into());
                            u.set_progress_frac(if known { 0.58 } else { -1.0 });
                        },
                    );
                }
            }
        }
    }

    #[test]
    fn indicator_slot_does_not_depend_on_the_alerts() {
        // the strip, the indicator slot and everything under the strip stay put whether there are no alerts, one, or all of them with the list open
        for width in [1000.0, 560.0] {
            let ui = page_ui("status", width);
            assert_stable(
                &ui,
                &format!("strip @{width}"),
                &[("AccountStrip::indicator", "xywh"), ("StatusPage::title", "xyh"), ("StatusPage::tiles", "xywh")],
                &|u| {
                    u.set_alerts(no_alerts());
                    u.set_alerts_open(false);
                },
                &|u| {
                    u.set_alerts(all_alerts());
                    u.set_alerts_open(true);
                },
            );
            ui.set_alerts(ModelRc::new(VecModel::from(vec![AlertRow { kind: 0, text: "Нет связи с демоном".into(), detail: "".into(), action: "".into(), acc: -1, key: "".into(), op1: "".into(), op2: "".into(), action2: "".into() }])));
            let one = geometry(&ui, &[("AccountStrip::indicator", "xywh")]);
            ui.set_alerts(all_alerts());
            assert_eq!(one, geometry(&ui, &[("AccountStrip::indicator", "xywh")]), "@{width}: the slot changed with the number of alerts");
        }
    }

    #[test]
    fn a_link_that_needs_a_decision_keeps_its_row() {
        // "Нужно решение" replaces the status text of the row: same row height, nothing under it moves
        let row = |status: &str, kind: i32| LinkRow { name: "Gemini Gems".into(), path: "/home/u/Drive/Gemini Gems".into(), status: status.into(), kind };
        for width in [1000.0, 560.0] {
            let ui = page_ui("status", width);
            assert_stable(
                &ui,
                &format!("link row @{width}"),
                &[("StatusPage::title", "xyh"), ("StatusPage::tiles", "xywh"), ("StatusPage::list-card", "xywh")],
                &|u| u.set_links(ModelRc::new(VecModel::from(vec![row("Готово", 0), row("Готово", 0)]))),
                &|u| u.set_links(ModelRc::new(VecModel::from(vec![row("Нужно решение", 1), row("Ошибка: local folder is missing: /home/u/Drive/Gemini Gems", 2)]))),
            );
        }
    }

    #[test]
    fn status_warnings_do_not_move_the_page() {
        for width in [1000.0, 700.0] {
            let ui = page_ui("status", width);
            assert_stable(
                &ui,
                &format!("status @{width}"),
                &[("StatusPage::title", "xyh"), ("StatusPage::tiles", "xywh"), ("StatusPage::list-card", "xywh")],
                &|u| {
                    u.set_alerts(no_alerts());
                    u.set_alerts_open(false);
                    u.set_paused(false);
                    u.set_action_kind(1);
                    u.set_action_error("".into());
                    u.set_st_symlinks("".into());
                },
                &|u| {
                    u.set_alerts(all_alerts());
                    u.set_alerts_open(true);
                    u.set_paused(true);
                    u.set_action_kind(0);
                    u.set_action_error("Синхронизация запущена".into());
                    u.set_st_symlinks("Пропущено: 4 символьные ссылки".into());
                },
            );
        }
    }

    #[test]
    fn journal_warnings_do_not_move_the_page() {
        for width in [1000.0, 700.0] {
            let ui = page_ui("journal", width);
            assert_stable(
                &ui,
                &format!("journal @{width}"),
                &[("JournalPage::title", "xyh"), ("JournalPage::list-card", "xywh")],
                &|u| {
                    u.set_journal_conflict_note("".into());
                    u.set_journal_conflicts(ModelRc::new(VecModel::from(Vec::<ConflictRow>::new())));
                    u.set_journal_copies(ModelRc::new(VecModel::from(Vec::<CopyRow>::new())));
                    u.set_journal_has_more(false);
                    u.set_journal_has_new(false);
                    u.set_journal_problems(false);
                    u.set_alerts(no_alerts());
                    u.set_alerts_open(false);
                },
                &|u| {
                    u.set_journal_conflict_note("Готово: выбрана версия из облака".into());
                    u.set_journal_conflicts(ModelRc::new(VecModel::from(vec![
                        ConflictRow { path: "a/Plan.xlsx".into(), info: "x".into() },
                        ConflictRow { path: "b/Notes.md".into(), info: "y".into() },
                    ])));
                    u.set_journal_copies(ModelRc::new(VecModel::from(vec![CopyRow { key: "k".into(), when: "1".into(), path: "r".into(), side: "облако".into(), size: "1".into(), restorable: true }])));
                    u.set_journal_has_more(true);
                    u.set_journal_has_new(true);
                    u.set_journal_problems(true);
                    u.set_alerts(all_alerts());
                    u.set_alerts_open(true);
                },
            );
        }
    }

    /// Clicks the centre of the first small button in the header row of the saved-copies block.
    fn click_copies_header_button(ui: &MainWindow) {
        use slint::platform::{PointerEventButton, WindowEvent};
        let card = ElementHandle::find_by_element_id(ui, "JournalPage::copies-card").next().expect("copies card");
        let top = card.absolute_position().y;
        let btn = ElementHandle::find_by_element_type_name(ui, "Btn")
            .filter(|b| (b.absolute_position().y - top).abs() < T_ROW)
            .min_by(|a, b| a.absolute_position().x.total_cmp(&b.absolute_position().x))
            .expect("header button");
        let (p, s) = (btn.absolute_position(), btn.size());
        let pos = slint::LogicalPosition::new(p.x + s.width / 2.0, p.y + s.height / 2.0);
        ui.window().dispatch_event(WindowEvent::PointerMoved { position: pos });
        ui.window().dispatch_event(WindowEvent::PointerPressed { position: pos, button: PointerEventButton::Left });
        ui.window().dispatch_event(WindowEvent::PointerReleased { position: pos, button: PointerEventButton::Left });
        slint::platform::update_timers_and_animations();
    }
    const T_ROW: f32 = 40.0;

    #[test]
    fn clear_copies_confirmation_does_not_move_anything() {
        for width in [1000.0, 700.0, 560.0] {
            let ui = page_ui("journal", width);
            ui.set_journal_rows(ModelRc::new(VecModel::from(vec![EventRow { text: "Событие".into(), ..Default::default() }])));
            ui.set_journal_copies(ModelRc::new(VecModel::from(vec![
                CopyRow { key: "k1".into(), when: "1".into(), path: "a/b.txt".into(), side: "облако".into(), size: "1".into(), restorable: true },
                CopyRow { key: "k2".into(), when: "1".into(), path: "c.txt".into(), side: "компьютер".into(), size: "2".into(), restorable: true },
            ])));
            let spec = [("JournalPage::title", "xywh"), ("JournalPage::list-card", "xywh"), ("JournalPage::copies-card", "xywh"), ("JournalPage::copies-box", "xywh")];
            let before = geometry(&ui, &spec);
            let clicks = std::rc::Rc::new(std::cell::Cell::new(0));
            let c = clicks.clone();
            ui.on_journal_clear_copies(move || c.set(c.get() + 1));
            // first click: the confirmation replaces the button, nothing may move
            click_copies_header_button(&ui);
            let ask = geometry(&ui, &spec);
            assert_eq!(before, ask, "journal @{width}: the confirmation moved something");
            assert_eq!(clicks.get(), 0, "the first click must only ask");
            // the confirmation now shows "Да" and "Отмена": the rightmost is "Отмена", the one before it is "Да"
            let card = ElementHandle::find_by_element_id(&ui, "JournalPage::copies-card").next().unwrap();
            let top = card.absolute_position().y;
            let mut btns: Vec<_> = ElementHandle::find_by_element_type_name(&ui, "Btn").filter(|b| (b.absolute_position().y - top).abs() < T_ROW).collect();
            btns.sort_by(|a, b| a.absolute_position().x.total_cmp(&b.absolute_position().x));
            assert_eq!(btns.len(), 2, "the confirmation has two buttons");
            // "Отмена": back to the first state, same geometry
            {
                use slint::platform::{PointerEventButton, WindowEvent};
                let (p, s) = (btns[1].absolute_position(), btns[1].size());
                let pos = slint::LogicalPosition::new(p.x + s.width / 2.0, p.y + s.height / 2.0);
                ui.window().dispatch_event(WindowEvent::PointerMoved { position: pos });
                ui.window().dispatch_event(WindowEvent::PointerPressed { position: pos, button: PointerEventButton::Left });
                ui.window().dispatch_event(WindowEvent::PointerReleased { position: pos, button: PointerEventButton::Left });
            }
            assert_eq!(before, geometry(&ui, &spec), "journal @{width}: cancel moved something");
            assert_eq!(clicks.get(), 0);
            // ask again and press "Да": the callback fires once and the geometry is still the same
            click_copies_header_button(&ui);
            let mut btns: Vec<_> = ElementHandle::find_by_element_type_name(&ui, "Btn").filter(|b| (b.absolute_position().y - top).abs() < T_ROW).collect();
            btns.sort_by(|a, b| a.absolute_position().x.total_cmp(&b.absolute_position().x));
            {
                use slint::platform::{PointerEventButton, WindowEvent};
                let (p, s) = (btns[0].absolute_position(), btns[0].size());
                let pos = slint::LogicalPosition::new(p.x + s.width / 2.0, p.y + s.height / 2.0);
                ui.window().dispatch_event(WindowEvent::PointerMoved { position: pos });
                ui.window().dispatch_event(WindowEvent::PointerPressed { position: pos, button: PointerEventButton::Left });
                ui.window().dispatch_event(WindowEvent::PointerReleased { position: pos, button: PointerEventButton::Left });
            }
            assert_eq!(clicks.get(), 1, "\"Да\" must fire clear-copies once");
            assert_eq!(before, geometry(&ui, &spec), "journal @{width}: after the clear request something moved");
        }
    }

    #[test]
    fn settings_copies_card_is_always_there() {
        let ui = page_ui_h("settings", 1000.0, 1800.0);
        for i in 0..4 {
            ui.set_s_copies_days(i);
            slint::platform::update_timers_and_animations();
        }
        assert_eq!(ElementHandle::find_by_element_id(&ui, "SettingsPage::copies-card").count(), 1, "the card exists whatever the daemon said");
    }

    #[test]
    fn account_warnings_do_not_move_the_page() {
        let ui = page_ui("account", 1000.0);
        ui.set_account_mail("a@example.org".into());
        assert_stable(
            &ui,
            "account",
            &[
                ("AccountPage::title", "xyh"),
                ("AccountPage::mail-text", "xyh"),
                ("AccountPage::status-card", "xywh"),
                ("AccountPage::root-card", "xywh"),
                ("AccountPage::pause-card", "xywh"),
            ],
            &|u| {
                u.set_account_notice("".into());
                u.set_account_root_result("".into());
                u.set_account_signed_in(true);
                u.set_account_paused(false);
            },
            &|u| {
                u.set_account_notice("Аккаунт на паузе, синхронизация остановлена".into());
                u.set_account_root_result("Папка сохранена: /home/u/Drive".into());
                u.set_account_signed_in(false);
                u.set_account_paused(true);
            },
        );
    }

    #[test]
    fn settings_warnings_do_not_move_the_page() {
        // tall window: the cards at the bottom are outside a 640px viewport
        let ui = page_ui_h("settings", 1000.0, 1800.0);
        assert_stable(
            &ui,
            "settings",
            &[
                ("SettingsPage::title", "xyh"),
                ("SettingsPage::copies-card", "xywh"),
                ("SettingsPage::update-card", "xywh"),
                ("SettingsPage::ignore-card", "xywh"),
                ("SettingsPage::help-row", "xyh"),
            ],
            &|u| {
                u.set_s_notice("".into());
                u.set_update_version("".into());
                u.set_update_line("".into());
                u.set_ign_error("".into());
                u.set_ign_check("".into());
            },
            &|u| {
                u.set_s_notice("Не удалось сохранить настройку".into());
                u.set_update_version("0.3.7".into());
                u.set_update_line("Доступна версия 0.3.7".into());
                u.set_ign_error("Правило не принято".into());
                u.set_ign_check("Путь игнорируется правилом *.log".into());
            },
        );
    }

    #[test]
    fn folders_warnings_do_not_move_the_page() {
        for width in [1000.0, 700.0] {
            let ui = page_ui("folders", width);
            // the root-files card has its own reserved slot: the account-folder card next to it keeps x, y, width and height
            assert_stable(
                &ui,
                &format!("folders @{width}"),
                &[("FoldersPage::title", "xyh"), ("FoldersPage::root-row", "xywh"), ("FoldersPage::rootcl", "xywh"), ("FoldersPage::list-card", "xywh")],
                &|u| {
                    u.set_folders_rf_visible(false);
                    u.set_folders_notice("".into());
                },
                &|u| {
                    u.set_folders_rf_visible(true);
                    u.set_folders_rf_text("Файлов: 4".into());
                    u.set_folders_notice("Не удалось загрузить папки".into());
                    u.set_folders_notice_retry(true);
                },
            );
        }
    }

    #[test]
    fn folders_changes_panel_only_changes_the_list_height() {
        // The "Изменения" panel appears at the bottom after the user ticks a folder: the list gives way, nothing above it moves.
        let ui = page_ui("folders", 1000.0);
        let spec = [("FoldersPage::title", "xyh"), ("FoldersPage::root-row", "xyh"), ("FoldersPage::list-card", "xyw")];
        let calm = geometry(&ui, &spec);
        ui.set_folders_changes(ModelRc::new(VecModel::from(vec![ChangeRow { text: "Скачать: a".into(), kind: 0, path: "a".into(), can_pick: false, local: "".into(), local_short: "".into() }])));
        ui.set_folders_result("Готово".into());
        ui.set_folders_download("1 МБ".into());
        ui.set_folders_space_note("Мало места".into());
        ui.set_folders_space_kind(1);
        assert_eq!(calm, geometry(&ui, &spec), "the changes panel moved something above itself");
    }

    #[test]
    fn folders_file_pick_lines_appear_without_moving_anything_above() {
        // Only file picks are pending: the "Изменения" panel shows up with one line per folder and direction.
        for width in [1000.0, 560.0] {
            let ui = page_ui("folders", width);
            let spec = [("FoldersPage::title", "xywh"), ("FoldersPage::root-row", "xywh"), ("FoldersPage::list-card", "xyw")];
            let calm = geometry(&ui, &spec);
            let line = |kind: i32, text: &str| ChangeRow { text: text.into(), kind, path: "".into(), can_pick: false, local: "".into(), local_short: "".into() };
            ui.set_folders_changes(ModelRc::new(VecModel::from(vec![
                line(0, "Скачивать 7 файлов из «07_Library»"),
                line(1, "Не скачивать 2 файла из «Очень длинное название папки, которое не помещается в строку панели изменений»"),
            ])));
            ui.set_folders_download("42 МБ".into());
            assert_eq!(calm, geometry(&ui, &spec), "file pick lines moved something above the panel @{width}");
        }
    }

    #[test]
    fn changes_panel_notes_do_not_move_its_buttons() {
        // inside the "Изменения" panel: download size, space warning, missing account folder and the apply result share fixed slots
        let ui = page_ui("folders", 1000.0);
        ui.set_folders_changes(ModelRc::new(VecModel::from(vec![ChangeRow { text: "Скачать: a".into(), kind: 0, path: "a".into(), can_pick: false, local: "".into(), local_short: "".into() }])));
        assert_stable(
            &ui,
            "changes panel",
            &[("FoldersPage::changes-title", "xywh"), ("FoldersPage::msg-slot", "xywh"), ("FoldersPage::apply-row", "xywh"), ("FoldersPage::list-card", "xywh")],
            &|u| {
                u.set_folders_download("".into());
                u.set_folders_space_note("".into());
                u.set_folders_space_kind(0);
                u.set_folders_needs_root(false);
                u.set_folders_result("".into());
            },
            &|u| {
                u.set_folders_download("1,2 ГБ".into());
                u.set_folders_space_note("Не хватит места: свободного места меньше, чем нужно для загрузки.".into());
                u.set_folders_space_kind(2);
                u.set_folders_needs_root(true);
                u.set_folders_result("Выполнено: 2. Ошибки: Папка A: сеть пропала; Папка B: нет доступа".into());
            },
        );
        // each message alone
        for (note, root, result) in [("Большая загрузка", false, ""), ("", true, ""), ("", false, "Готово: 3 действия")] {
            ui.set_folders_space_note(note.into());
            ui.set_folders_needs_root(root);
            ui.set_folders_result(result.into());
            let g = geometry(&ui, &[("FoldersPage::msg-slot", "xywh"), ("FoldersPage::apply-row", "xywh")]);
            ui.set_folders_space_note("".into());
            ui.set_folders_needs_root(false);
            ui.set_folders_result("".into());
            assert_eq!(g, geometry(&ui, &[("FoldersPage::msg-slot", "xywh"), ("FoldersPage::apply-row", "xywh")]));
        }
    }

    #[test]
    fn login_notes_do_not_move_the_page() {
        for width in [1000.0, 700.0] {
            let ui = page_ui("login", width);
            ui.set_no_account(true);
            ui.set_lg_has_client(false);
            assert_stable(
                &ui,
                &format!("login @{width}"),
                &[("LoginPage::title", "xyh"), ("LoginPage::keys-error", "xywh"), ("LoginPage::step-slot", "xywh"), ("LoginPage::manual-box", "xywh")],
                &|u| {
                    u.set_lg_error("".into());
                    u.set_lg_step("".into());
                    u.set_lg_notice("".into());
                },
                &|u| {
                    u.set_lg_error("expected value at line 1 column 1".into());
                    u.set_lg_step("Откройте страницу входа и разрешите доступ в браузере, затем вернитесь в окно: вход завершится сам".into());
                    u.set_lg_notice("Сначала сохраните ключи".into());
                },
            );
        }
    }

    #[test]
    fn journal_rows_are_not_covered_by_the_overlays() {
        // conflicts on top, "newer events" / "more" / saved copies at the bottom: the event list lives between them
        for width in [1000.0, 700.0] {
            let ui = page_ui("journal", width);
            let rows: Vec<EventRow> = (0..30).map(|i| EventRow { text: format!("e{i}").into(), who: "w".into(), detail: "d".into(), ago: "1 мин".into(), level: 0, guard: false, link: "".into(), account: 0 }).collect();
            ui.set_journal_rows(ModelRc::new(VecModel::from(rows)));
            ui.set_journal_conflicts(ModelRc::new(VecModel::from(vec![
                ConflictRow { path: "a/Plan.xlsx".into(), info: "x".into() },
                ConflictRow { path: "b/Notes.md".into(), info: "y".into() },
                ConflictRow { path: "c/Doc.md".into(), info: "z".into() },
            ])));
            ui.set_journal_copies(ModelRc::new(VecModel::from(vec![
                CopyRow { key: "k1".into(), when: "1".into(), path: "r".into(), side: "облако".into(), size: "1".into(), restorable: true },
                CopyRow { key: "k2".into(), when: "1".into(), path: "n".into(), side: "облако".into(), size: "0".into(), restorable: false },
            ])));
            ui.set_journal_has_more(true);
            ui.set_journal_has_new(true);
            slint::platform::update_timers_and_animations();
            let one = |id: &str| {
                let f: Vec<_> = ElementHandle::find_by_element_id(&ui, id).collect();
                assert_eq!(f.len(), 1, "{id}");
                (f[0].absolute_position(), f[0].size())
            };
            let (card, _) = one("JournalPage::list-card");
            let (top_p, top_s) = one("JournalPage::conflicts-top");
            let (bot_p, _) = one("JournalPage::bottom-box");
            let (list_p, list_s) = one("JournalPage::rows-list");
            assert!(top_s.height > 40.0, "@{width}: the conflicts overlay has no height");
            assert!(list_p.y >= top_p.y + top_s.height - 0.5, "@{width}: the first row is under the conflicts overlay: list {list_p:?} overlay {top_p:?} {top_s:?}");
            assert!(list_p.y + list_s.height <= bot_p.y + 0.5, "@{width}: the last row is under the bottom overlay: list {list_p:?} {list_s:?} bottom {bot_p:?}");
            assert!(bot_p.y >= card.y, "@{width}: the bottom overlay sticks out of the card");
            // the card itself keeps its size whatever the overlays do
            let before = geometry(&ui, &[("JournalPage::list-card", "xywh")]);
            ui.set_journal_conflicts(ModelRc::new(VecModel::from(Vec::<ConflictRow>::new())));
            ui.set_journal_copies(ModelRc::new(VecModel::from(Vec::<CopyRow>::new())));
            ui.set_journal_has_more(false);
            ui.set_journal_has_new(false);
            assert_eq!(before, geometry(&ui, &[("JournalPage::list-card", "xywh")]), "@{width}");
        }
    }

    #[test]
    fn account_row_stops_before_the_indicator_slot() {
        for width in [1000.0, 560.0] {
            let ui = page_ui("status", width);
            let accs: Vec<Acc> = (0..14).map(|i| Acc { ini: "A".into(), color: slint::Color::from_rgb_u8(80, 80, 200), mail: format!("a{i}@x.test").into(), kind: 0, selected: i == 0 }).collect();
            ui.set_accounts(ModelRc::new(VecModel::from(accs)));
            slint::platform::update_timers_and_animations();
            let one = |id: &str| {
                let f: Vec<_> = ElementHandle::find_by_element_id(&ui, id).collect();
                assert_eq!(f.len(), 1, "{id}");
                (f[0].absolute_position(), f[0].size())
            };
            let (row_p, row_s) = one("AccountStrip::acc-row");
            let (ind_p, _) = one("AccountStrip::indicator");
            assert!(row_p.x + row_s.width <= ind_p.x, "@{width}: the account row reaches under the indicator slot");
            assert!(row_s.width > 100.0, "@{width}: the account row has no room: {row_s:?}");
        }
    }

    #[test]
    fn long_alert_list_stays_above_the_bottom_bar_and_scrolls() {
        for height in [640.0, 400.0] {
            let ui = page_ui_h("status", 1000.0, height);
            let many: Vec<AlertRow> = (0..12).map(|i| AlertRow { kind: 4, text: format!("Ошибки последнего прохода: {i}").into(), detail: "Аккаунт".into(), action: "Показать ошибки".into(), acc: 0, key: "".into(), op1: "".into(), op2: "".into(), action2: "".into() }).collect();
            ui.set_alerts(ModelRc::new(VecModel::from(many)));
            ui.set_alerts_open(true);
            slint::platform::update_timers_and_animations();
            let f: Vec<_> = ElementHandle::find_by_element_id(&ui, "MainWindow::alerts-panel").collect();
            assert_eq!(f.len(), 1);
            let (p, s) = (f[0].absolute_position(), f[0].size());
            // the bottom bar is 40px + 1px line
            assert!(p.y + s.height <= height - 41.0, "@{height}: the list covers the bottom bar: {p:?} {s:?}");
            assert!(s.height >= 96.0, "@{height}: the list has no room");
            // few alerts: the panel keeps its natural height
            ui.set_alerts(all_alerts());
            slint::platform::update_timers_and_animations();
            let s2 = ElementHandle::find_by_element_id(&ui, "MainWindow::alerts-panel").next().unwrap().size();
            assert!(s2.height > 200.0 && s2.height <= s.height.max(400.0), "@{height}: {s2:?}");
        }
    }

    #[test]
    fn density_tokens_follow_the_thin_theme() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = MainWindow::new().unwrap();
        let t = ui.global::<T>();
        // Dictate-like density: 12px body, 28px buttons and fields, 26px small buttons, 24px chips, 36px list rows
        assert_eq!((t.get_fs_base(), t.get_fs_title(), t.get_fs_small()), (12.0, 18.0, 12.0));
        assert_eq!((t.get_h_button(), t.get_h_button_small(), t.get_h_field()), (28.0, 26.0, 28.0));
        assert_eq!((t.get_h_chip(), t.get_h_row(), t.get_avatar()), (24.0, 36.0, 32.0));
        assert_eq!((t.get_r_button(), t.get_r_field(), t.get_r_card(), t.get_r_window()), (8.0, 8.0, 12.0, 14.0));
        // only the three Inter weights that are embedded
        assert_eq!((t.get_fw_regular(), t.get_fw_medium(), t.get_fw_semibold()), (400, 400, 600));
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
