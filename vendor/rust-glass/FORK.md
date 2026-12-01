# klistra fork of rust-glass 0.2.0

Upstream: https://github.com/MasterKPG/rust-glass (contributions are not open, so this is a vendored fork).

Changes, all marked `(klistra fork)` in the source:

- `Options` gained `decorations`, `always_on_top`, `resizable`, `app_id` and `position`, passed to winit.
- `app::Waker` and `Context::waker`: wake an idle window from another thread through the winit
  event loop proxy (`UserEvent::Wake`). The proxy's event type is now `app::UserEvent`, which wraps
  the AccessKit events.
- `HostCmd`s issued in frames that no window event started (for example after a wake) are handled in
  `about_to_wait`, so `HostCmd::Close` works from a woken frame.
- `Context::tab_moves_focus`: when false, Tab and Shift+Tab are left in the input for the app.
- `TextStyle::emoji()` and `TextEngine::emoji`: shape with a color emoji font first (Noto Color Emoji, Twemoji, ...).
- `Options::transparent` and `Options::blur_behind`: a transparent surface (premultiplied alpha) and, on KDE Plasma Wayland, KWin blur behind a rounded region (`kwin_blur.rs`). The scene texture is `Rgba16Float` instead of `Rgb10a2Unorm` so alpha survives to the present pass, which now writes the scene's alpha.
- `HostCmd::DragWindow` / `Context::drag_window()`: move an undecorated window with the pointer.
- Resident windows: `HostCmd::Hide` closes the window but parks the GPU device and renderer; `Waker::show()` reopens on them and calls the new `App::shown`. `Options::start_hidden` sets everything up without a window. Startup stages are logged under `rust_glass::startup`.
- `Theme::motion_speed` scales the frame time seen by every spring, so all animations speed up or slow down together.
- `HostCmd::Resize` (also applied to the next show; `App::shown` now runs before the window is created) and `HostCmd::DragResize` for undecorated windows.
- Emoji inside ordinary text are shaped with the color emoji font (`emoji_runs` in text.rs).
- `Icon::Smile` and `Icon::Reset`.
- Window chrome for undecorated windows: `Context::pointer_on_background()`, `Cursor::Move` and `Cursor::Resize(ResizeEdge)`, `HostCmd::DragResize(ResizeEdge)`; `Cursor::Grab` now shows the grab pointer.
- arboard is built with `wayland-data-control`, so Ctrl+V in text fields works on Wayland.
- `pointer_on_background()` is strict (nothing under the pointer); cards and toasts register a passive hit so they count as something. `ScrollArea::gutter(px)` keeps a lane for the vertical bar and `bar_track(top, bottom)` keeps its track clear of headers; the bar is 3 pt wide (6 pt while hovered).
- `Context::request_repaint_at(time)`: one frame at a later time without drawing until then; the text field caret uses it, so a focused field no longer redraws every frame (was about 8% CPU while idle). Frame requests can be traced with `RUST_LOG=rust_glass::repaint=trace`.
- `Context::window_corner`: modals and sheets dim only the rounded window shape of a transparent window.
- Teardown order: `Host::close_window` drops the KWin blur, surface and window before `el.exit()`; `hide` drops the blur first; `Blur` fields drop proxies before their queue and connection, and `Drop` destroys the region. Fixes a SIGSEGV in `wl_proxy_destroy` when a window closes.
- COLRv1 color glyphs (`src/colr.rs`): drawn with skrifa's color painter and tiny-skia (transforms, glyph and box clips, solid, linear, radial and sweep fills, layers with blend modes) into the color atlas, before swash, which draws COLRv1 glyphs empty. Fedora ships Noto Color Emoji only as COLRv1. Check by eye: `KLISTRA_COLR_FONT=… KLISTRA_COLR_OUT=sheet.png cargo test -p rust-glass --release colr_sheet -- --ignored`.
- `Modifiers::logo`: the Super key, for recording shortcuts.
- `Waker::show` on an open window brings it forward (one settings window).
- `HostCmd::Title`: change the window title, now and for the next open.
- `Icon::Pin`: a pushpin.
- Scroll bars in a gutter lane stay visible (quieter while idle) over a faint track.
- `widgets/dnd.rs`: rows of `reorder` take the full width, so a grip at the right edge picks them up.
- `Icon::Lock`: a padlock.
- `drag_source`: its hit area goes under the content's, so switches and buttons in a draggable row still work (`Context::sink_last_hit`); a press on them that moves on still starts the drag (`Context::active_among`). Test: `button_in_a_reorder_row_clicks`.
- `TextStyle::italic`.
- `menu_width(ctx, rows)`: width a menu needs for its longest label and shortcut (overlay.rs).
- `Context::hovered_id()`: the widget under the pointer, so a row can stay hovered while the pointer is on a button inside it (context.rs).
- `TextEngine::families()`, `set_sans(family)`, `default_sans()`: list installed fonts and switch the interface font at runtime (text.rs).
- `Theme::card_pad`: inner padding of cards and glass panels, for klistra's density setting (theme.rs, ui.rs).
- Text sharpness: glyph coverage is lifted (more for light text) in shape.wgsl, and glyphs are placed on whole pixels across as well as down (paint.rs).
