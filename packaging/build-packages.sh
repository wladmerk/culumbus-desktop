#!/usr/bin/env bash
# Собирает .deb и .rpm: демон culumbus (из репозитория culumbus-cli), его службу и окно culumbus-ui (Slint).
# Нужны dpkg-deb и rpmbuild.
#   packaging/build-packages.sh <версия> <архитектура: x86_64|aarch64> <бинарник демона> <каталог-вывода> <бинарник окна culumbus-ui>
# Пользовательская служба демона (/usr/lib/systemd/user/culumbus.service) включается глобально
# (systemctl --global enable) скриптами установки (deb: packaging/debian/postinst, rpm: %post): включена, но не стартует сама при установке; стартует при следующем входе
# пользователя в систему или сразу командой `systemctl --user start culumbus`.
# Встроенный OAuth-клиент Google (вход без своих ключей): бинарники для пакетов собирать с экспортированными
#   CULUMBUS_GOOGLE_CLIENT_ID и CULUMBUS_GOOGLE_CLIENT_SECRET (`cargo build --release`); значения в репозиторий не кладут.
#   Без них сборка обычная: пользователю нужны свои ключи (client.json). Этот скрипт только упаковывает готовые бинарники.
set -euo pipefail
ver="${1:?version}"; arch="${2:?x86_64|aarch64}"; bin="${3:?daemon binary}"; out="${4:?output dir}"; ui="${5:?window binary (culumbus-ui)}"
case "$arch" in
  x86_64) deb_arch=amd64 ;;
  aarch64) deb_arch=arm64 ;;
  *) echo "unknown architecture: $arch" >&2; exit 1 ;;
esac
ver="${ver#v}"
if [ "${CULUMBUS_GOOGLE_CLIENT_ID:+1}" != "${CULUMBUS_GOOGLE_CLIENT_SECRET:+1}" ]; then
  echo "warning: only one of CULUMBUS_GOOGLE_CLIENT_ID / CULUMBUS_GOOGLE_CLIENT_SECRET is set; a binary built in this environment has no built-in Google client" >&2
fi
here="$(cd "$(dirname "$0")/.." && pwd)"
mkdir -p "$out"; out="$(cd "$out" && pwd)"
work="$(mktemp -d)"; trap 'rm -rf "$work"' EXIT
[ -f "$bin" ] || { echo "no such daemon binary: $bin" >&2; exit 1; }
[ -f "$ui" ] || { echo "no such ui binary: $ui" >&2; exit 1; }
# The daemon compares its compiled-in version with GitHub releases (`culumbus update`): it must be built with
# CULUMBUS_BUILD_VERSION=<package version>, otherwise a 0.3.6~devN package would call itself 0.3.6.
grep -aqF -- "$ver" "$bin" || { echo "the daemon binary does not contain the version $ver: rebuild it with CULUMBUS_BUILD_VERSION=$ver" >&2; exit 1; }
# glibc floor: default 2.35, raised to what the daemon and the window binaries really need
glibc=2.35
for b in "$bin" "$ui"; do
  need="$(objdump -T "$b" | grep -o 'GLIBC_[0-9.]*' | sed 's/GLIBC_//' | sort -uV | tail -1 || true)"
  glibc="$(printf '%s\n%s\n' "$glibc" "${need:-2.35}" | sort -V | tail -1)"
done
# hicolor icon sizes (packaging/icons/<N>x<N>/culumbus-ui.png); no SVG: there is no vector source
icon_sizes="16 22 24 32 48 64 128 256 512"
for n in $icon_sizes; do
  [ -f "$here/packaging/icons/${n}x${n}/culumbus-ui.png" ] || { echo "missing icon: packaging/icons/${n}x${n}/culumbus-ui.png" >&2; exit 1; }
done
summary="Two-way sync of Google Drive folders with local folders"
desc="Culumbus keeps Google Drive folders and local folders in sync. It runs as a background daemon with a
command line client, a desktop window and an optional system tray icon."
homepage="https://github.com/wladmerk/culumbus-desktop"

# ---- deb ----
d="$work/deb"
install -Dm755 "$bin" "$d/usr/bin/culumbus"
install -Dm755 "$ui" "$d/usr/bin/culumbus-ui"
install -Dm644 "$here/README.md" "$d/usr/share/doc/culumbus/README.md"
# the window embeds the Inter font (SIL OFL 1.1): ship its licence text
install -Dm644 "$here/ui/fonts/OFL.txt" "$d/usr/share/doc/culumbus/OFL-Inter.txt"
install -Dm644 "$here/packaging/culumbus.service" "$d/usr/lib/systemd/user/culumbus.service"
install -Dm644 "$here/packaging/culumbus-ui.desktop" "$d/usr/share/applications/culumbus-ui.desktop"
for n in $icon_sizes; do
  install -Dm644 "$here/packaging/icons/${n}x${n}/culumbus-ui.png" "$d/usr/share/icons/hicolor/${n}x${n}/apps/culumbus-ui.png"
done
# winit loads these through dlopen, so ldd does not see them: list them explicitly
deb_deps="libc6 (>= $glibc), libfontconfig1, libfreetype6, libxkbcommon0, libwayland-client0 | libx11-6, libxcursor1, libxi6, libxrandr2, libxkbcommon-x11-0, libgl1, libegl1"
mkdir -p "$d/DEBIAN"
install -Dm755 "$here/packaging/debian/postinst" "$d/DEBIAN/postinst"
install -Dm755 "$here/packaging/debian/prerm" "$d/DEBIAN/prerm"
install -Dm755 "$here/packaging/debian/postrm" "$d/DEBIAN/postrm"
size="$(du -sk "$d/usr" | cut -f1)"
{
  echo "Package: culumbus"
  echo "Version: $ver"
  echo "Section: net"
  echo "Priority: optional"
  echo "Architecture: $deb_arch"
  echo "Depends: $deb_deps"
  echo "Replaces: culumbus-ui"
  echo "Conflicts: culumbus-ui"
  echo "Installed-Size: $size"
  echo "Maintainer: Wlad Merk <263447476+wladmerk@users.noreply.github.com>"
  echo "Homepage: $homepage"
  echo "Description: $summary"
  echo "$desc" | sed 's/^/ /; s/^ $/ ./'
} > "$d/DEBIAN/control"
dpkg-deb --root-owner-group --build "$d" "$out/culumbus_${ver}_${deb_arch}.deb" >/dev/null

# ---- rpm ----
r="$work/rpm"; mkdir -p "$r"/{BUILD,RPMS,SOURCES,SPECS,SRPMS}
cp "$bin" "$r/SOURCES/culumbus"
cp "$ui" "$r/SOURCES/culumbus-ui"
cp "$here/README.md" "$r/SOURCES/README.md"
cp "$here/ui/fonts/OFL.txt" "$r/SOURCES/OFL-Inter.txt"
cp "$here/packaging/culumbus.service" "$r/SOURCES/culumbus.service"
cp "$here/packaging/culumbus-ui.desktop" "$r/SOURCES/"
for n in $icon_sizes; do cp "$here/packaging/icons/${n}x${n}/culumbus-ui.png" "$r/SOURCES/culumbus-ui-${n}.png"; done
rpm_req="Requires:       glibc >= $glibc
Requires:       fontconfig
Requires:       freetype
Requires:       libxkbcommon
Requires:       libwayland-client
Requires:       libXcursor
Requires:       libXi
Requires:       libXrandr
Requires:       libxkbcommon-x11
Requires:       mesa-libGL
Requires:       mesa-libEGL
Obsoletes:      culumbus-ui"
rpm_icon_install=""; rpm_icon_files=""
for n in $icon_sizes; do
  rpm_icon_install="${rpm_icon_install}install -Dm644 %{_sourcedir}/culumbus-ui-${n}.png %{buildroot}%{_datadir}/icons/hicolor/${n}x${n}/apps/culumbus-ui.png
"
  rpm_icon_files="${rpm_icon_files}%{_datadir}/icons/hicolor/${n}x${n}/apps/culumbus-ui.png
"
done
cache_refresh='command -v gtk-update-icon-cache >/dev/null 2>&1 && gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor >/dev/null 2>&1 || :
command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database -q /usr/share/applications >/dev/null 2>&1 || :'
cat > "$r/SPECS/culumbus.spec" <<SPEC
Name:           culumbus
Version:        $ver
Release:        1
Summary:        $summary
License:        GPL-3.0-only
URL:            $homepage
AutoReqProv:    no
$rpm_req
%global debug_package %{nil}
%global __os_install_post %{nil}

%description
$desc

%install
install -Dm755 %{_sourcedir}/culumbus %{buildroot}%{_bindir}/culumbus
install -Dm755 %{_sourcedir}/culumbus-ui %{buildroot}%{_bindir}/culumbus-ui
install -Dm644 %{_sourcedir}/README.md %{buildroot}%{_docdir}/culumbus/README.md
install -Dm644 %{_sourcedir}/OFL-Inter.txt %{buildroot}%{_docdir}/culumbus/OFL-Inter.txt
install -Dm644 %{_sourcedir}/culumbus.service %{buildroot}/usr/lib/systemd/user/culumbus.service
install -Dm644 %{_sourcedir}/culumbus-ui.desktop %{buildroot}%{_datadir}/applications/culumbus-ui.desktop
$rpm_icon_install

%post
systemctl --global enable culumbus.service >/dev/null 2>&1 || :
$cache_refresh

%postun
$cache_refresh

%posttrans
# Runs at the very end of the transaction (after the old package was removed): try-restarts (only if running) the user
# service of every signed-in user, same as packaging/debian/postinst (keep the two in step).
if [ -d /run/systemd/system ] && command -v loginctl >/dev/null 2>&1; then
  loginctl --no-legend list-users 2>/dev/null | while read -r uid name _; do
    case "\$uid" in ''|*[!0-9]*) continue ;; esac
    [ "\$uid" -ge 1000 ] || continue
    systemctl --user --machine="\$name@.host" try-restart culumbus.service >/dev/null 2>&1 </dev/null || :
  done || :
fi
exit 0

%preun
if [ \$1 -eq 0 ]; then
  systemctl --global disable culumbus.service >/dev/null 2>&1 || :
fi

%files
%{_bindir}/culumbus
%{_bindir}/culumbus-ui
/usr/lib/systemd/user/culumbus.service
%{_datadir}/applications/culumbus-ui.desktop
$rpm_icon_files%doc %{_docdir}/culumbus/README.md
%doc %{_docdir}/culumbus/OFL-Inter.txt
SPEC
# the try-restart loop is written twice (deb postinst and rpm %posttrans): both must still have it
grep -q 'try-restart culumbus.service' "$here/packaging/debian/postinst" && grep -q 'try-restart culumbus.service' "$r/SPECS/culumbus.spec" \
  || { echo "restart loop missing from postinst or spec" >&2; exit 1; }
rpmbuild --quiet --target "$arch" --define "_topdir $r" -bb "$r/SPECS/culumbus.spec"
cp "$r/RPMS/$arch/culumbus-$ver-1.$arch.rpm" "$out/"
echo "built: $(ls "$out" | grep -E "culumbus[_-]$ver" | tr '\n' ' ')"
