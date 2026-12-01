#!/bin/sh
# Installs klistra for the current user.
#
#   ./packaging/install.sh                 build (release) and install to ~/.local
#                                          (a bundle from bundle.sh has bin/ and installs that)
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
    install -m 644 "$ROOT/packaging/70-klistra-uinput.rules" /etc/udev/rules.d/70-klistra-uinput.rules
    modprobe uinput 2>/dev/null || true
    echo uinput > /etc/modules-load.d/klistra-uinput.conf
    udevadm control --reload-rules
    udevadm trigger --name-match=uinput 2>/dev/null || udevadm trigger
    echo "Done. /dev/uinput is now writable for the logged in user. Restart klistrad to use it: systemctl --user restart klistra.service"
    echo "(If klistra still says 'copy only', log out and in.)"
    exit 0
fi

if [ "$1" = "--uninstall" ]; then
    systemctl --user disable --now klistra.service 2>/dev/null || true
    rm -f "$BIN/klistra" "$BIN/klistrad" "$HOME/.config/systemd/user/klistra.service" \
          "$SHARE/applications/se.klistra.Klistra.desktop" \
          "$SHARE/icons/hicolor/scalable/apps/se.klistra.Klistra.svg" "$SHARE/icons/hicolor/symbolic/apps/se.klistra.Klistra-symbolic.svg"
    rm -rf "$SHARE/klistra/assets"
    echo "Removed. History and settings are kept in ~/.local/share/klistra and ~/.config/klistra."
    exit 0
fi

# The app was called klipp before: stop and remove that install, and move its
# settings, history and cache to the new folders (only when those are new).
if [ -e "$HOME/.config/systemd/user/klipp.service" ] || [ -e "$BIN/klippd" ]; then
    systemctl --user disable --now klipp.service 2>/dev/null || true
    rm -f "$BIN/klipp" "$BIN/klippd" "$HOME/.config/systemd/user/klipp.service" \
          "$SHARE/applications/se.klipp.Klipp.desktop" \
          "$SHARE/icons/hicolor/scalable/apps/se.klipp.Klipp.svg" "$SHARE/icons/hicolor/symbolic/apps/se.klipp.Klipp-symbolic.svg"
    echo "Removed the old klipp install."
fi
for pair in "$HOME/.config/klipp:$HOME/.config/klistra" "$SHARE/klipp:$SHARE/klistra" "$HOME/.cache/klipp:$HOME/.cache/klistra"; do
    old=${pair%%:*}; new=${pair#*:}
    if [ -d "$old" ] && [ ! -e "$new" ]; then
        mv "$old" "$new" && echo "Moved $old to $new"
    fi
done

cd "$ROOT"
if [ -x bin/klistra ] && [ -x bin/klistrad ]; then
    BUILT=bin
else
    cargo build --release
    BUILT=target/release
fi
install -Dm755 "$BUILT/klistra" "$BIN/klistra"
install -Dm755 "$BUILT/klistrad" "$BIN/klistrad"
mkdir -p "$SHARE/klistra/assets/emoji/kw"
cp assets/emoji/kw/*.tsv "$SHARE/klistra/assets/emoji/kw/"
# The full path: GNOME's portal looks the app up with the session's PATH,
# which often lacks ~/.local/bin, and then refuses the shortcut.
mkdir -p "$SHARE/applications"
sed "s|^Exec=klistra|Exec=$BIN/klistra|" packaging/se.klistra.Klistra.desktop > "$SHARE/applications/se.klistra.Klistra.desktop"
install -Dm644 packaging/icons/se.klistra.Klistra.svg "$SHARE/icons/hicolor/scalable/apps/se.klistra.Klistra.svg"
install -Dm644 packaging/icons/se.klistra.Klistra-symbolic.svg "$SHARE/icons/hicolor/symbolic/apps/se.klistra.Klistra-symbolic.svg"
gtk-update-icon-cache -q "$SHARE/icons/hicolor" 2>/dev/null || true
# Plasma keeps rendered icons in a cache; drop it so a changed icon shows.
rm -f "$HOME/.cache/icon-cache.kcache"
install -Dm644 packaging/klistra.service "$HOME/.config/systemd/user/klistra.service"
systemctl --user daemon-reload
systemctl --user enable --now klistra.service
systemctl --user restart klistra.service
echo
echo "klistra is installed and klistrad is running."
if [ ! -w /dev/uinput ]; then
    echo "To paste for you it needs /dev/uinput:  sudo $0 --permissions"
fi
echo "Open it with the shortcut, or run: klistra"
