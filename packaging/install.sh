#!/bin/sh
# Installs klipp for the current user.
#
#   ./packaging/install.sh                 build (release) and install to ~/.local
#   sudo ./packaging/install.sh --permissions   install the udev rule for /dev/uinput
#   ./packaging/install.sh --uninstall     remove what the install added
set -e
ROOT=$(cd "$(dirname "$0")/.." && pwd)
BIN="$HOME/.local/bin"
SHARE="$HOME/.local/share"

if [ "$1" = "--permissions" ]; then
    if [ "$(id -u)" != 0 ]; then
        echo "Run this step with sudo." >&2
        exit 1
    fi
    install -m 644 "$ROOT/packaging/70-klipp-uinput.rules" /etc/udev/rules.d/70-klipp-uinput.rules
    modprobe uinput 2>/dev/null || true
    echo uinput > /etc/modules-load.d/klipp-uinput.conf
    udevadm control --reload-rules
    udevadm trigger --name-match=uinput 2>/dev/null || udevadm trigger
    echo "Done. /dev/uinput is now writable for the logged in user (log out and in if klipp still says 'copy only')."
    exit 0
fi

if [ "$1" = "--uninstall" ]; then
    systemctl --user disable --now klipp.service 2>/dev/null || true
    rm -f "$BIN/klipp" "$BIN/klippd" "$HOME/.config/systemd/user/klipp.service" \
          "$SHARE/applications/se.klipp.Klipp.desktop" \
          "$SHARE/icons/hicolor/scalable/apps/se.klipp.Klipp.svg" "$SHARE/icons/hicolor/symbolic/apps/se.klipp.Klipp-symbolic.svg"
    rm -rf "$SHARE/klipp/assets"
    echo "Removed. History and settings are kept in ~/.local/share/klipp and ~/.config/klipp."
    exit 0
fi

cd "$ROOT"
cargo build --release
install -Dm755 target/release/klipp "$BIN/klipp"
install -Dm755 target/release/klippd "$BIN/klippd"
mkdir -p "$SHARE/klipp/assets/emoji/kw"
cp assets/emoji/kw/*.tsv "$SHARE/klipp/assets/emoji/kw/"
install -Dm644 packaging/se.klipp.Klipp.desktop "$SHARE/applications/se.klipp.Klipp.desktop"
install -Dm644 packaging/icons/se.klipp.Klipp.svg "$SHARE/icons/hicolor/scalable/apps/se.klipp.Klipp.svg"
install -Dm644 packaging/icons/se.klipp.Klipp-symbolic.svg "$SHARE/icons/hicolor/symbolic/apps/se.klipp.Klipp-symbolic.svg"
gtk-update-icon-cache -q "$SHARE/icons/hicolor" 2>/dev/null || true
install -Dm644 packaging/klipp.service "$HOME/.config/systemd/user/klipp.service"
systemctl --user daemon-reload
systemctl --user enable --now klipp.service
systemctl --user restart klipp.service
echo
echo "klipp is installed and klippd is running."
if [ ! -w /dev/uinput ]; then
    echo "To paste for you it needs /dev/uinput:  sudo $0 --permissions"
fi
echo "Open it with the shortcut, or run: klipp"
