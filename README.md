# Culumbus Desktop

Окно для Culumbus: синхронизация папок Google Drive с локальными папками. Окно написано на Slint. Само окно ничего не синхронизирует: оно показывает состояние и настраивает демон `culumbus` через его локальный сокет.

Демон и консольная программа `culumbus` живут в репозитории [culumbus-cli](https://github.com/wladmerk/culumbus-cli). Пакеты этого репозитория содержат и демон, и окно.

Шрифт окна Inter встроен в программу (лицензия SIL OFL 1.1, текст в `ui/fonts/OFL.txt` и в пакетах как `/usr/share/doc/culumbus/OFL-Inter.txt`).

## Установка

Готовые пакеты лежат в разделе Releases. Пакет `culumbus` ставит демон, консольную программу, пользовательскую службу и окно `culumbus-ui`.

Debian и Ubuntu:

```sh
sudo apt install ./culumbus_*.deb
```

Fedora:

```sh
sudo dnf install ./culumbus-*.rpm
```

После установки служба `culumbus` включается сама: стартует при следующем входе в систему или командой `systemctl --user start culumbus`. Окно запускается из меню приложений или командой `culumbus-ui`.

## Сборка

Нужен Rust (stable) и системные библиотеки:

```sh
sudo apt install libfontconfig1-dev libfreetype-dev libxkbcommon-dev pkg-config cmake
cargo build --release
```

Для пакетов нужен готовый бинарник демона из `culumbus-cli`. Скрипт `packaging/build-packages.sh` собирает deb и rpm:

```sh
packaging/build-packages.sh 0.3.7 x86_64 <бинарник culumbus> <каталог вывода> target/release/culumbus-ui
```

## Связь с демоном

Окно говорит с демоном по unix-сокету, HTTP-порта нет. Путь к сокету:

- переменная `CULUMBUS_UI_SOCK`, если задана;
- иначе `$XDG_RUNTIME_DIR/culumbus-ui.sock`;
- иначе `culumbus-ui.sock` в каталоге настроек демона (`CULUMBUS_DIR` или `~/.config/culumbus`).

Вход в Google выполняет демон; окно лишь передаёт ему команду через сокет.

## Лицензия

Окно: GPL-3.0-only (см. `LICENSE`, лицензия Slint). Демон и консольная программа: GPL-3.0-or-later, см. репозиторий culumbus-cli.
