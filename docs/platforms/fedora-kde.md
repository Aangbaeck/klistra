# Fedora 45 KDE Plasma (Wayland)

Tested 2026-11-27 in a VM booted from `Fedora-KDE-Desktop-Live-45-1.4.x86_64.iso` (live session),
with Plasma and KWin 6.8.1, xdg-desktop-portal 1.22.1, xdg-desktop-portal-kde 6.8.1, systemd 262
and glibc 2.44. The development machine runs Plasma on Ubuntu 26.04, so this is the newer KWin.

## Result

| Part | Works | How |
|---|---|---|
| Install | yes | bundle, `packaging/install.sh` |
| Clipboard history | yes | `ext-data-control-v1` |
| Shortcut | yes, after confirming | GlobalShortcuts portal, Plasma's dialog |
| Paste into the app | yes | uinput, 76 ms; no permission step needed (see below) |
| KWin script | yes | popup at the pointer, kept on screen, no close animation |
| Tray icon and menu | yes | StatusNotifierItem; icon follows the panel color |
| Blur | only with the blur effect on | klistrad asks KWin; without it the window stays 92% opaque |
| Emoji tab | yes | COLRv1 font, drawn by klistra (see [fedora-sway.md](fedora-sway.md#emoji)) |

## Shortcut: Klipper has Meta+V

Plasma's own clipboard tool, Klipper, uses Meta+V ("Show Clipboard Items at Mouse Position").
When klistrad asks for Meta+V, Plasma shows **Global Shortcuts Requested: klistra wants to register
the following shortcut** with a warning triangle. To give the key to klistra:

1. Click the key button (Meta+V) in that dialog and press Meta+V again.
2. Plasma asks **Found Conflict … Do you want to reassign it?** Choose Continue.
3. OK.

`klistra status` then shows `hotkey: Meta+V`. Pressing Cancel leaves Meta+V with Klipper; the
shortcut can be changed later under System Settings → Keyboard → Shortcuts → klistra.

Klipper keeps running and keeps its own history and tray icon. To avoid two histories, turn
Klipper off: right click its tray icon → Configure Clipboard…, or remove the Clipboard widget from
the system tray.

## Permissions

Fedora's KDE Connect package ships `40-kdeconnect-uinput.rules`, which gives the logged in user
`/dev/uinput` (udev `uaccess`). klistra can paste right after the install, without
`install.sh --permissions`. That step needs sudo, and the Fedora live user has no password-less
sudo, so it is good that it is not needed. Any distribution with KDE Connect installed behaves the
same way.

## Blur

Plasma blurs behind the window only while KWin's blur effect is loaded. With software rendering
(this VM, some remote sessions) or with the effect turned off, it is not, and a translucent window
shows sharp text from behind. klistrad asks KWin (`org.kde.kwin.Effects.isEffectLoaded("blur")`)
and reports it in its status; the popup and the settings then stay at least 92% opaque.

## Tray icon

The symbolic icon uses Plasma's color scheme class, so it is light on a dark panel and dark on a
light one. An icon cached by an older install stays until Plasma's icon cache is cleared; the
installer removes `~/.cache/icon-cache.kcache` for that reason.

## Onboarding on KDE

1. Plugins.
2. Shortcut: explains Klipper's Meta+V and links to the shortcut settings.
3. Permissions: "Pasting works" right away when KDE Connect's rule is there. Clipboard line:
   "Wayland data control, works without extra permissions".
4. Done.

## Fixed while testing

- Tray icon was nearly invisible on the dark panel (fixed dark color).
- The window counted on blur whenever the desktop was KDE; now it asks KWin whether blur is on.
- `klistra status | head` crashed on the closed pipe.
