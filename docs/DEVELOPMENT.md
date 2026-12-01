# klistra for developers

klistra is written in Rust. The popup is drawn with a fork of
[rust-glass](https://github.com/MasterKPG/rust-glass), a Liquid Glass style GUI toolkit.

## How it is built

Two processes keep what always runs small:

| Process | Runs | Does |
| --- | --- | --- |
| `klistrad` | always | Watches the clipboard, filters secrets, stores the history, listens for the shortcut, pastes. No window, no GPU. Idles at about 8 MB RSS and 0 % CPU. |
| `klistra` | on demand | The popup, the settings window and the setup guide. Also the command line for the daemon. |

```
crates/klistra-core   history store, secret filter, formats, rules, templates, config, IPC protocol
crates/klistrad       Wayland (ext/wlr data control) and X11 watchers, uinput paste, portal shortcut, KWin script, tray
crates/klistra        the popup: one plugin per tab, format picker, settings, setup guide, translations
vendor/rust-glass     fork of rust-glass 0.2.0, see vendor/rust-glass/FORK.md
assets/emoji          emoji list and CLDR keywords in 22 languages (tools/gen_emoji.py)
packaging             install script, systemd user unit, desktop file, udev rule
tools                 emoji data generator, README image builder
```

The two processes talk over a Unix socket, `$XDG_RUNTIME_DIR/klistra.sock`, with JSON messages
(`crates/klistra-core/src/ipc.rs`).

## Performance modes

| Mode | Opens in | How |
| --- | --- | --- |
| Fast (default) | about 30 ms | The popup stays loaded in the background (GPU device, fonts, thumbnails); only its window is hidden between uses. The daemon preloads it at login. Costs memory while hidden, mostly the GPU driver (about 150 MB on NVIDIA). |
| Balanced | about 230 ms | Started on each use and gone afterwards. Quick animations. |
| Pretty | about 230 ms | Like Balanced, with the full liquid animations and a short opening animation. |

Animation speed is a separate slider. Most of a cold start is creating the Vulkan device (about
160 ms). KWin's own window-open animation comes on top in every mode and is set under System
Settings → Animations.

## The window

Rounded corners and a translucent body; on KDE Plasma the desktop behind it is blurred (KWin blur
behind, limited to the rounded shape). On Plasma a KWin rule keeps the popup out of the taskbar and
task switcher, and a KWin script places it at the pointer and returns focus to the app you came
from. Seven themes (Aurora, Fjord, Ember, Moss, Dusk, Lagoon, Graphite), each light and dark.

## Storage and search

Every clip is written to an SQLite database with an FTS5 (trigram) index; images are PNG files next
to it in `~/.local/share/klistra`. Only the newest clips (10 by default, a setting) are kept whole
in the daemon's memory, and the popup gets previews. Measured on a desktop: a search takes about
2 ms at 100 000 clips, listing the newest 500 takes 0.6 ms. Run the benchmark with
`cargo test --release -p klistra-core --features store -- --ignored bench`.

Text in images (OCR) runs Tesseract in the background at low priority, with all chosen languages
at once (`-l eng+swe`). The setup guide and the settings install missing language data through
the distribution's package manager (pkexec).

## Secrets

A clip is a secret when:

1. a password manager marks it (`x-kde-passwordManagerHint`, `org.nspasteboard.ConcealedType`,
   `ExcludeClipboardContentFromMonitorProcessing`),
2. it was copied in one of the secret apps (password managers are found and added on the first run),
3. its text matches a pattern for keys and tokens or is a single random-looking token, or
4. it is an image whose text, read by OCR, does.

Every secret is handled the same way: never written to the database, kept in memory for the time
set under Privacy with a lock in the history, then gone. New built in patterns reach existing
configs; a deleted one stays deleted.

## Shortcut

On Wayland klistrad registers `SUPER+V` through the XDG GlobalShortcuts portal; the desktop asks to
confirm it once. KDE's Klipper also uses Meta+V, so its binding has to go first (the guide links to
the right settings page). Sway and Hyprland bind keys in their own config; the guide can add the
line. On X11 the key is grabbed directly, with `CTRL+ALT+V` as fallback. Binding the command
`klistra toggle` to any key always works.

## Configuration

Everything is in `~/.config/klistra/config.toml`, and every option can be changed in the settings
window (`klistra settings`, the gear in the popup or Ctrl+,). Each tab of the popup is a plugin with
its own settings page.

## Command line

```
klistra                 open the popup
klistra toggle          open or close it through the daemon
klistra settings        the settings window
klistra setup           the setup guide
klistra pause | resume  stop or start saving
klistra status          backend, shortcut, paste and OCR state
klistra list [N]        the newest N clips
klistra clear           clear the history (favorites are kept)
klistra reload | quit   for the daemon
```

## Install

```sh
./packaging/install.sh                    # release build, installs to ~/.local, starts the user service
sudo ./packaging/install.sh --permissions # once: lets klistrad type the paste key via /dev/uinput
./packaging/install.sh --uninstall        # removes it again; history and settings are kept
```

## Releases

`cargo deb -p klistra` (after `cargo build --release`) makes the .deb; its contents are listed under
`[package.metadata.deb]` in `crates/klistra/Cargo.toml`, and its install scripts are in
`packaging/deb`. The package puts the udev rule for `/dev/uinput` in place and enables the user
service for every login, so nothing has to be run by hand.

To release, raise `version` in the root `Cargo.toml`, commit, and push a tag:

```sh
git tag v0.2.0 && git push origin v0.2.0
```

`.github/workflows/release.yml` then tests and builds on Ubuntu 22.04 (the oldest glibc we
support), attaches the .deb to a GitHub release, and adds it to the apt repository on the
`gh-pages` branch, served at https://aangbaeck.github.io/klistra. The repository is signed with the
key in the `APT_GPG_PRIVATE_KEY` secret; its public half is published as `klistra.gpg`.

## Working on it

```sh
cargo test --workspace
cargo run -p klistrad                      # daemon in the foreground
cargo run -p klistra                       # popup
cargo run -p klistra -- --capture shots    # render every page to PNG without a window or daemon
```

`--capture` takes `KLISTRA_CAPTURE_ONLY=name` to render only some shots, `KLISTRA_LANG=sv` for
Swedish and `KLISTRA_PPP=1` for 1× scale. The README images come from those renders:

```sh
cargo run --release -p klistra -- --capture /tmp/shots
python3 tools/readme_images.py /tmp/shots docs/images
```

Translations live in `crates/klistra/src/i18n`, one table per part of the app with the English text
as the key. Platform specific code stays in klistrad, so macOS and Windows backends can be added
later. Test notes for other distributions are in [docs/platforms](platforms/README.md).
