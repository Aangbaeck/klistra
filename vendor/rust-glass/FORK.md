# klipp fork of rust-glass 0.2.0

Upstream: https://github.com/MasterKPG/rust-glass (contributions are not open, so this is a vendored fork).

Changes, all marked `(klipp fork)` in the source:

- `Options` gained `decorations`, `always_on_top`, `resizable`, `app_id` and `position`, passed to winit.
- `app::Waker` and `Context::waker`: wake an idle window from another thread through the winit
  event loop proxy (`UserEvent::Wake`). The proxy's event type is now `app::UserEvent`, which wraps
  the AccessKit events.
- `HostCmd`s issued in frames that no window event started (for example after a wake) are handled in
  `about_to_wait`, so `HostCmd::Close` works from a woken frame.
- `Context::tab_moves_focus`: when false, Tab and Shift+Tab are left in the input for the app.
- `TextStyle::emoji()` and `TextEngine::emoji`: shape with a color emoji font first (Noto Color Emoji, Twemoji, ...).
