# Fedora 45 Sway spin (wlroots)

Tested 2026-11-27 in a VM booted from `Fedora-Sway-Live-45-1.4.x86_64.iso` (live session), with
Sway 1.12, waybar 0.15, xdg-desktop-portal 1.22.1 with the gtk and wlr backends, and foot as the
terminal. Stands in for other wlroots compositors; Hyprland gets the same treatment in klistra,
but was not run here.

## Result

| Part | Works | How |
|---|---|---|
| Install | yes | bundle, `packaging/install.sh` |
| Clipboard history | yes | `ext-data-control-v1` |
| Shortcut | yes, through Sway's config | onboarding writes `~/.config/sway/config.d/60-klistra.conf` |
| Paste into the app | yes, after the udev step | uinput, 77 ms; Ctrl+Shift+V in foot |
| Floating popup | yes | `for_window` rule in the same file |
| Source app of clips | yes | focused window from `swaymsg -t get_tree` |
| Tray icon and menu | yes | waybar's tray |
| Emoji tab | yes, after a fix | Fedora's emoji font is COLRv1; klistra draws it itself |

## Shortcut

Sway has no GlobalShortcuts portal (xdg-desktop-portal-wlr and -gtk do not implement it). klistrad
does not ask for one and reports `hotkey: set in Sway's config`. Onboarding offers
**Add Super+V to Sway**, which binds the key at once (`swaymsg bindsym …`) and writes:

    # Added by klistra: Super+V opens the clipboard history; its windows float.
    bindsym Mod4+v exec /home/USER/.local/bin/klistra toggle
    for_window [app_id="^klistra"] floating enable, border none

to `~/.config/sway/config.d/60-klistra.conf`. Fedora's `/etc/sway/config` includes that directory;
klistra checks the running config (`swaymsg -t get_config`) first. Where the config does not include
it (upstream's default config only includes `/etc/sway/config.d`), the binding lasts until Sway
restarts and onboarding shows the line to add to `~/.config/sway/config`.

Hyprland, by the same logic: onboarding shows
`bind = SUPER, V, exec, /home/USER/.local/bin/klistra toggle` for `~/.config/hypr/hyprland.conf` and
offers to bind it for the running session (`hyprctl keyword bind …`).

## Windows

Without the rule Sway tiles the popup like any window, with a title bar. With it the popup floats
in the middle of the screen without a border. No blur (Sway has none), so the window stays at least
92% opaque.

## Focused window

klistrad normally learns the active window from its KWin script. On Sway it asks
`swaymsg -t get_tree` (on Hyprland `hyprctl -j activewindow`) when it needs to know: to send
Ctrl+Shift+V to terminals such as foot, and to note which app a clip came from.

## Permissions

There is no udev rule for `/dev/uinput` (no KDE Connect), so pasting needs
`sudo …/install.sh --permissions` and then `systemctl --user restart klistra.service`. The live
user's sudo asks for a password (empty on the live image).

## Emoji

Fedora ships Noto Color Emoji only as a COLRv1 font (`Noto-COLRv1.ttf`, since Fedora 39). The text
renderer (cosmic-text with swash) draws CBDT bitmaps and COLRv0 layers but draws COLRv1 glyphs
empty, so the emoji tab and its label were blank. klistra's fork of rust-glass now draws COLRv1
glyphs itself (`vendor/rust-glass/src/colr.rs`, skrifa plus tiny-skia) into the same glyph atlas;
20 emoji at 96 px take about 10 ms, once per size. Checked against the bitmap font by eye and in
the emoji tab on this VM. Ubuntu's `fonts-noto-color-emoji` is CBDT and goes through swash as before.

## Onboarding on Sway

1. Plugins.
2. Shortcut: only the Sway section (the portal text, the shortcut field and "Restart klistrad" are
   hidden, since they do not apply).
3. Permissions: the sudo line while uinput is not writable.
4. Done.

## Fixed while testing

- No portal request and no "global shortcut" problem on Sway and Hyprland.
- Onboarding binds Super+V on Sway (and Hyprland for the session) and makes the popup float.
- Focused window through Sway's IPC or hyprctl: terminals get Ctrl+Shift+V, clips get a source.
- Emoji drawn from the COLRv1 font (was an empty tab).
