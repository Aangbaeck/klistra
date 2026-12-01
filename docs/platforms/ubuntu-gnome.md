# Ubuntu 26.04 with GNOME (Wayland)

Tested 2026-11-27 in a VM booted from `ubuntu-26.04.1-desktop-amd64.iso` (live session),
with GNOME Shell 50.1, Mutter 50.1, xdg-desktop-portal 1.21.1 and xdg-desktop-portal-gnome 50.0.
Bundle from `packaging/bundle.sh` (built on Debian 12, glibc 2.35 or newer needed).

## Result

| Part | Works | How |
|---|---|---|
| Install | yes | `packaging/install.sh` from the bundle, no Rust needed |
| Clipboard history | yes | through XWayland (`backend: xwayland`), see below |
| Shortcut | yes, after one change | GlobalShortcuts portal; GNOME asks once in a dialog |
| Paste into the app | yes | uinput, 76 ms from Enter to paste |
| Tray icon and menu | yes | Ubuntu ships the AppIndicator extension enabled |
| Popup look | yes | no blur, so the window stays at least 92% opaque |
| App icon in the dock | yes | `StartupWMClass=klistra` in the desktop file |

## What is different on GNOME

**No clipboard protocol for managers.** Mutter offers neither `ext-data-control-v1` nor
`wlr-data-control`. klistrad notices this and watches the clipboard through XWayland instead:
Mutter mirrors every Wayland copy to the X11 clipboard, so XFixes sees it, and a clip klistra
puts on the X11 clipboard reaches Wayland apps the same way. Needs `DISPLAY` in the user
session, which GNOME sets (XWayland starts on demand).

**Super+V is taken.** GNOME opens the notification list with Super+V (and Super+M). The portal
still reports the shortcut as bound, but GNOME's own binding wins. Onboarding detects this
(`gsettings get org.gnome.shell.keybindings toggle-message-tray`) and offers **Free Super+V**,
which leaves the notification list on Super+M and restarts klistrad so it binds Super+V again.
By hand:

    gsettings set org.gnome.shell.keybindings toggle-message-tray "['<Super>m']"
    systemctl --user restart klistra.service

**The portal needs to know the app.** GNOME's GlobalShortcuts portal refuses callers without an
app ID. klistrad registers `se.klistra.Klistra` through `org.freedesktop.host.portal.Registry`, and the
portal then looks for `se.klistra.Klistra.desktop`. GLib drops a desktop file whose `Exec` is not on
the session's `PATH`, and that `PATH` has no `~/.local/bin`, so the installer writes the full path
into `Exec`. Without it: `Could not register app ID: App info not found` and `An app id is required`.

On first start GNOME shows **Add Keyboard Shortcuts: Open the clipboard history, Super+V** with
Add and Cancel. After Add it can be changed under Settings → Apps → klistra.

**uinput.** `sudo …/install.sh --permissions` grants access at once (udev `uaccess`), but a
klistrad started before that keeps "copy only" until it restarts:
`systemctl --user restart klistra.service`. No new login needed.

**Window behaviour.** GNOME does not let a Wayland window keep itself above others or choose
its position: the popup opens centered, not at the pointer, and clicking another window sends it
behind (close on focus loss hides it then). A window started from a background process does not
get focus; opened with the shortcut it does.

## Tray

Ubuntu enables `ubuntu-appindicators@ubuntu.com`, so the StatusNotifierItem shows in the top bar
with Open klistra, Settings…, Setup guide and Quit klistra. Plain GNOME (Fedora Workstation, Debian)
has no tray: install the extension "AppIndicator and KStatusNotifierItem Support", or use the
shortcut and `klistra` from the app grid.

## Onboarding on GNOME, in order

1. Plugins.
2. Shortcut: if Super+V is still GNOME's, the Free Super+V button. Otherwise a note that GNOME
   asks once to confirm.
3. Permissions: "Pasting works" when uinput is writable. Clipboard line says "through XWayland".
4. Done.

## Fixed while testing

- XWayland fallback when the compositor has no data control protocol (was: no history at all).
- `Exec` with the full path in the installed desktop file (was: no shortcut).
- `StartupWMClass=klistra` (was: a gear icon in the dock).
- Window at least 92% opaque where there is no blur (was: text behind it readable through it).
- "Restart klistrad" restarts the systemd service (was: a stray daemon outside systemd, service inactive).
- The shortcut reads "Super+V" (was: "Press <Super>v").
