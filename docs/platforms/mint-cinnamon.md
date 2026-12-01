# Linux Mint 22.3 Cinnamon (X11)

Tested 2026-11-27 in a VM booted from `linuxmint-22.3-cinnamon-64bit.iso` (live session), with
Cinnamon 6.6.4 on X11 (Muffin), glibc 2.39 (Ubuntu 24.04 base) and fonts-noto-color-emoji 2.047.

## Result

| Part | Works | How |
|---|---|---|
| Install | yes | bundle (needs glibc 2.35+, Mint has 2.39) |
| Clipboard history | yes | X11 XFixes |
| Shortcut | yes | klistrad grabs Super+V on the root window |
| Popup gets focus | yes, after a fix | klistrad activates it as a pager would |
| Paste into the app | yes, after the udev step | uinput, 76 ms |
| Popup at the pointer | yes | klistrad moves it (X11 has no KWin script) |
| Terminal paste key | yes | active window from `_NET_ACTIVE_WINDOW`, Ctrl+Shift+V in the terminal |
| Tray icon and menu | yes | Cinnamon's tray (XApp StatusIcon / SNI) |
| Emoji tab | yes | Noto Color Emoji is CBDT on Ubuntu-based systems |

## Focus on Cinnamon

Muffin has focus stealing prevention. A window that a background process opens (klistrad starts the
popup) is mapped but does not get focus, and an app asking for focus itself is refused. The popup
saw a short focus change while the shortcut's key grab ended, took that as "focus moved away" and
closed at once, so Super+V seemed to do nothing.

Two fixes:

- klistrad, on X11, waits for the popup's window and sends `_NET_ACTIVE_WINDOW` with source 2 (the
  way a taskbar asks), plus `_NET_WM_STATE` skip taskbar, skip pager and above. It also moves the
  window next to the pointer when "Open at the mouse pointer" is on.
- The popup closes on focus loss only after 150 ms without focus, and not in the first 300 ms.

Without the first fix the popup also had a taskbar button on Cinnamon.

## Shortcut

klistrad grabs Super+V itself (`hotkey SUPER+V grabbed` in the log), with and without Num Lock and
Caps Lock. Cinnamon does not use Super+V. If another program holds it, klistrad falls back to
Ctrl+Alt+V. A Cinnamon custom shortcut for `klistra toggle` is not needed, and adding one for the
same key while klistrad runs makes the two block each other.

## Permissions

No udev rule for `/dev/uinput` by default: `sudo …/install.sh --permissions`, then
`systemctl --user restart klistra.service`. Mint's live user has password-less sudo.

## Onboarding on Cinnamon

1. Plugins.
2. Shortcut: "The shortcut is active: SUPER+V".
3. Permissions: the sudo line until uinput is writable; "Clipboard: X11".
4. Done.

## Fixed while testing

- Popup closed again right after opening (focus stealing prevention plus the key grab's focus change).
- Popup had a taskbar button and opened in the top left corner instead of at the pointer.
- Terminals got Ctrl+V; klistrad now reads the active window's class on X11.
