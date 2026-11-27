# klipp on different desktops

Tested 2026-11-27 in VMs (QEMU/KVM, live ISOs, software rendering) with the portable bundle from
`packaging/bundle.sh`. One page per system; this page is the overview and what onboarding should
say where.

| | [Ubuntu 26.04 GNOME](ubuntu-gnome.md) | [Fedora 45 KDE](fedora-kde.md) | [Fedora 45 Sway](fedora-sway.md) | [Mint 22.3 Cinnamon](mint-cinnamon.md) | Dev machine (Ubuntu 26.04, Plasma) |
|---|---|---|---|---|---|
| Session | Wayland | Wayland | Wayland (wlroots) | X11 | Wayland |
| Clipboard | XWayland | ext-data-control | ext-data-control | XFixes | ext-data-control |
| Shortcut | portal, free Super+V first | portal, take Meta+V from Klipper | Sway config (onboarding writes it) | X11 grab | portal |
| Paste (uinput) | after udev step | works at once (KDE Connect rule) | after udev step | after udev step | works |
| Terminal paste key | no active window info | KWin script | swaymsg | `_NET_ACTIVE_WINDOW` | KWin script |
| Popup position | centered (GNOME decides) | at pointer | centered, floating | at pointer | at pointer |
| Blur | none, window 92% opaque | when KWin's blur effect is on | none | none | yes |
| Tray | yes (Ubuntu's AppIndicator) | yes | yes (waybar) | yes | yes |
| Emoji tab | yes | **no** (COLRv1 font) | **no** (COLRv1 font) | yes | yes |

## What onboarding does per desktop

- **GNOME**: if `toggle-message-tray` still has Super+V, the Free Super+V button (leaves the
  notification list on Super+M and restarts klippd). Mentions the one-time "Add Keyboard
  Shortcuts" dialog.
- **KDE**: explains Klipper's Meta+V and where to remove it; Plasma's own dialog can also take the
  key over ("re-enter it here").
- **Sway / Hyprland**: Add Super+V to Sway (writes `~/.config/sway/config.d/60-klipp.conf` with
  the binding and a floating rule); Hyprland: shows the `bind =` line and binds it for the session.
  The portal text and the shortcut field are hidden.
- **X11**: nothing to do; the shortcut is grabbed directly.
- **Everywhere**: the permissions step shows whether pasting works and how the clipboard is read.

## Open

- **Emoji on Fedora** (and other systems that ship Noto Color Emoji only as COLRv1): the text
  renderer cannot draw COLRv1. Either bundle a COLRv0/CBDT emoji font as a fallback, or render
  COLRv1 (skrifa's color painter).
- **Terminal paste key on GNOME (Wayland)**: klippd does not know the active window there, so
  terminals get Ctrl+V. GNOME offers no way short of a Shell extension.
- **Hyprland** is handled in code but was not run in a VM.

## How the tests were run

`~/VMs/klipp-test/` (outside the repo): `vm.py` starts a live ISO under QEMU and drives it through
QMP (keys, clicks, screenshots); `server.py` serves the bundle to the VM and relays shell commands
to a small agent started in the VM's terminal, so commands and their output go as text instead of
typed keystrokes.
