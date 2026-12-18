# Памятка разработчика (culumbus-desktop)

Окно `culumbus-ui` на Slint и пакеты deb/rpm. Демон и CLI живут в `culumbus-cli`; окно говорит с демоном только по unix-сокету, крейт демона не подключаем.

- `src/main.rs` (окно, обработчики), `src/api.rs` (клиент сокета), `src/single.rs` (один экземпляр окна, flock), `src/model/` (данные и преобразования), `src/pages/` (состояние страниц).
- `ui/` (Slint: `main.slint`, `pages/*.slint`, `theme.slint`); `build.rs` компилирует `ui/main.slint`.
- Сборка и тесты оффлайн: `cargo build --offline`, `cargo test --offline` (202 тестов).
- Пакеты: `packaging/build-packages.sh <версия> x86_64 <демон> <каталог> target/release/culumbus-ui`.
- Снимок окна на временном демоне: собрать демон в `culumbus-cli`, запустить его с `HOME=$S/home XDG_RUNTIME_DIR=/tmp/gds CULUMBUS_DIR=$S/home/.config/culumbus` (короткий путь сокета), `culumbus daemon`; затем окно: `WAYLAND_DISPLAY=/run/user/1000/wayland-0 CULUMBUS_PAGE=status CULUMBUS_SNAPSHOT=x.ppm CULUMBUS_SNAPSHOT_DELAY=4 target/debug/culumbus-ui`; `magick x.ppm x.png`. Остановка демона только `culumbus stop` с теми же переменными.
- Отладочные переменные (`CULUMBUS_SNAPSHOT`, `CULUMBUS_SNAPSHOT_DELAY`, `CULUMBUS_PAGE`, `CULUMBUS_RELOGIN`, `CULUMBUS_LOGIN_EDIT`, `CULUMBUS_WIN_H`, `CULUMBUS_FILE_LIMIT`, `CULUMBUS_CHECK`, `CULUMBUS_APPLY`, `CULUMBUS_PICK`, `CULUMBUS_PICK_CHOOSE`, `CULUMBUS_OPEN`, `CULUMBUS_REPORT_NOTE`, `CULUMBUS_REPORT_SAVE`) читаются только через `debug_env()` в `src/debug.rs` и работают только при `CULUMBUS_DEBUG=1` (ровно «1»). Служебные (`CULUMBUS_DIR`, `CULUMBUS_UI_SOCK`, `XDG_RUNTIME_DIR`, `HOME`) от отладки не зависят.
- Тесты не меняют окружение: без `std::env::set_var` (в многопоточном тесте это гонка).
- Не использовать `pkill` и `killall`: на машине может работать настоящая служба.
- Тег `v*` ставится только по решению владельца: тег запускает сборку релиза (`.github/workflows/release.yml`).
- Версия в `Cargo.toml` должна совпадать с тегом (проверяет workflow).
- Язык: документы на русском, комментарии в коде на английском.
