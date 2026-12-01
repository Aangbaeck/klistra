# klistra

A lean clipboard history for Linux in the spirit of Windows 11's Win+V, written in Rust with a
[rust-glass](https://github.com/MasterKPG/rust-glass) (Liquid Glass style) popup. The history is the
fixed core; favorites, templates, emoji and GIFs are plugins you turn on and off.

## How it is built

Two processes keep what always runs small:

| Process | Runs | Does |
| --- | --- | --- |
| `klistrad` | always | Watches the clipboard, filters secrets, stores the history, listens for the shortcut, pastes. No window, no GPU. Idles at about 8 MB RSS and 0 % CPU. |
| `klistra` | on demand | The popup. Started by the shortcut, pastes, then exits so the GPU memory is released. Also the command line for the daemon. |

```
crates/klistra-core   history store, secret filter, formats, rules, templates, config, IPC protocol
crates/klistrad       Wayland (ext/wlr data control) and X11 watchers, uinput paste, portal shortcut, KWin script
crates/klistra        the popup: one plugin per tab, format picker, settings, onboarding
vendor/rust-glass   fork of rust-glass 0.2.0, see vendor/rust-glass/FORK.md
assets/emoji        emoji list and CLDR keywords in 22 languages (tools/gen_emoji.py)
packaging           install script, systemd user unit, desktop file, udev rule
```

## Performance modes

| Mode | Opens in | How |
| --- | --- | --- |
| Fast | about 30 ms | The popup stays loaded in the background (GPU device, fonts, thumbnails); only its window is closed between uses. The daemon preloads it at login. Costs memory while hidden, mostly the GPU driver (about 150 MB on NVIDIA). |
| Balanced (default) | about 230 ms | Started on each use and gone afterwards. Quick animations. |
| Pretty | about 230 ms | Like Balanced, with the full liquid animations and a short opening animation. |

Animation speed is a separate slider. Most of a cold start is creating the Vulkan device (about 160 ms);
KWin's own window-open animation comes on top in every mode and is set under System Settings →
Animations.

## The window

Rounded corners and a translucent body; on KDE Plasma the desktop behind it is blurred (KWin blur
behind, limited to the rounded shape). Drag it by the handle at the top or by the bottom line. Glass,
corner radius and opacity are settings.

Seven themes, each in a light and a dark version (Settings → Appearance): Aurora, Fjord, Ember, Moss,
Dusk, Lagoon and Graphite. A theme paints the scene behind the glass, tints the rows and brings its
own accent, which can still be changed.

## Storage and search

Every clip is written to an SQLite database with an FTS5 (trigram) index; images are PNG files next
to it. Only the newest clips (10 by default, a setting) are kept whole in the daemon's memory, and the
popup gets previews. Measured on a desktop: a search takes about 2 ms at 100 000 clips, listing the
newest 500 takes 0.6 ms. Run the benchmark with
`cargo test --release -p klistra-core --features store -- --ignored bench`.

Text in images (OCR) is a setting: Tesseract reads copied images in the background, and the text
becomes searchable and can be pasted (right click an image row). Install more languages with
`sudo apt install tesseract-ocr-swe` and so on.

## Tray and settings

klistrad shows a tray icon (Open, Settings, Setup guide, Quit). On Plasma a KWin rule keeps the popup out
of the taskbar and task switcher. Settings open in their own window (`klistra settings`, the gear in the
popup or Ctrl+,): General, Appearance, Privacy, Shortcut & pasting and About, plus one page per plugin.

## Install

```sh
./packaging/install.sh                    # release build, installs to ~/.local, starts the user service
sudo ./packaging/install.sh --permissions # once: lets klistrad type the paste key via /dev/uinput
```

On first start the popup shows a short setup guide: plugins, shortcut, permissions.

### Shortcut

On Wayland klistrad registers `SUPER+V` through the XDG GlobalShortcuts portal; the desktop asks you to
confirm it once. KDE's Klipper also uses Meta+V, so remove its binding first (the guide links to
the right settings page). On X11 the key is grabbed directly, with `CTRL+ALT+V` as fallback.
Binding the command `klistra toggle` to any key always works.

## Use

| Key | Does |
| --- | --- |
| Enter | paste the selected item into the app you came from |
| Shift+Enter | choose a format (UPPERCASE, snake_case, JSON, your own regex rules, …) |
| Ctrl+Enter | copy only |
| Tab / Shift+Tab | next / previous tab |
| Ctrl+P | add to or remove from favorites |
| Shift+Del | delete |
| Ctrl+E | edit a text clip |
| `/` in search | search templates only |
| Ctrl+, | settings |
| Esc | clear the search, then close |

Command line: `klistra toggle | settings | setup | pause | resume | status | list [N] | clear | reload | quit`.

## Secrets stay out

A clip is a secret when:

1. a password manager marks it (`x-kde-passwordManagerHint`, `org.nspasteboard.ConcealedType`,
   `ExcludeClipboardContentFromMonitorProcessing`),
2. it was copied in one of the secret apps (password managers are found and added on the first run),
3. its text matches a pattern for keys and tokens (AWS, GitHub, Slack, OpenAI/Anthropic, JWT, private
   keys, URLs with passwords, …) or is a single random-looking token, or
4. it is an image whose text, read by OCR, does.

Every secret is handled the same way: it is never written to the database, it stays in memory for the
time set under Privacy (10 minutes by default, 0 for not at all) with a lock in the history, and then
it is gone. Images that are secrets are not kept. The pause button stops all saving.

## Settings

Everything in `~/.config/klistra/config.toml` can be changed in the popup's settings page. Each plugin
has its own section: emoji search languages and their order, skin tone and grid size; GIF provider
(Klipy, GIPHY or any Tenor-compatible URL), key, rating and paste mode; template list and prefix; and so on.

## Development

```sh
cargo test --workspace
cargo run -p klistrad                      # daemon in the foreground
cargo run -p klistra                       # popup
cargo run -p klistra -- --capture shots    # render every page to PNG without a window or daemon
```

Status: Linux only so far (Wayland and X11). The code keeps platform parts in klistrad so macOS and
Windows backends can be added later.
