//! Window host: event loop, surface, clipboard, input method and the bridge
//! to screen readers. Draws only when something changes; an idle window uses
//! no CPU or GPU time.

use std::sync::Arc;
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::dpi::{LogicalPosition, LogicalSize, PhysicalSize};
use winit::event::{ElementState, Ime, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key as WKey, NamedKey};
use winit::window::{CursorIcon, Window, WindowId};

use crate::context::{Context, Cursor, HostCmd};
use crate::geom::{Rect, vec2};
use crate::gpu::{FrameStats, Gpu, Renderer};
use crate::input::{Event, Key, Modifiers};

/// Timings of recent frames, readable from the UI.
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameInfo {
    /// UI code and draw list building, milliseconds.
    pub ui_ms: f32,
    /// Encoding and submission, milliseconds.
    pub encode_ms: f32,
    pub gpu: FrameStats,
    /// Interval between frames while animating, milliseconds.
    pub interval_ms: f32,
}

pub trait App {
    /// Called once, before the first frame.
    fn setup(&mut self, _ctx: &mut Context) {}
    fn update(&mut self, ctx: &mut Context, info: &FrameInfo);
    /// A file was dropped on the window.
    fn file_dropped(&mut self, _ctx: &mut Context, _path: &std::path::Path) {}
    /// The window was opened again after `HostCmd::Hide`, before its first frame. (klistra fork)
    fn shown(&mut self, _ctx: &mut Context) {}
}

#[derive(Clone, Debug)]
pub struct Options {
    pub title: String,
    pub size: (f32, f32),
    pub min_size: (f32, f32),
    pub vsync: bool,
    /// Prefer the integrated adapter on machines with two.
    pub low_power: bool,
    /// Title bar and borders from the window manager. (klistra fork)
    pub decorations: bool,
    /// Keep the window above others. (klistra fork)
    pub always_on_top: bool,
    /// The user can resize the window. (klistra fork)
    pub resizable: bool,
    /// Application id on Wayland and WM_CLASS on X11, used by window rules. (klistra fork)
    pub app_id: Option<String>,
    /// Transparent window: pixels outside what the app draws show the desktop. (klistra fork)
    pub transparent: bool,
    /// On KDE Plasma (Wayland), blur the desktop behind the window inside a
    /// rounded rectangle with this corner radius in points. (klistra fork)
    pub blur_behind: Option<f32>,
    /// Start without a window: set up the GPU, renderer and fonts, call
    /// `App::setup`, and wait for `Waker::show`. (klistra fork)
    pub start_hidden: bool,
    /// Top left corner in logical points on the virtual desktop. `None` centers
    /// the window on its monitor. Wayland compositors ignore it. (klistra fork)
    pub position: Option<(f32, f32)>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            title: "rust-glass".into(),
            size: (1180.0, 780.0),
            min_size: (480.0, 360.0),
            vsync: true,
            low_power: true,
            decorations: true,
            always_on_top: false,
            resizable: true,
            app_id: None,
            transparent: false,
            blur_behind: None,
            start_hidden: false,
            position: None,
        }
    }
}

/// Run one frame of UI code, repeating it when sizes were guessed.
pub fn run_ui(
    ctx: &mut Context,
    app: &mut dyn App,
    info: &FrameInfo,
    size: crate::geom::Vec2,
    ppp: f32,
    time: f64,
    events: &[Event],
) {
    ctx.begin_frame(size, ppp, time, events);
    app.update(ctx, info);
    ctx.end_frame();
    let mut tries = 0;
    while ctx.wants_relayout() && tries < 3 {
        tries += 1;
        ctx.begin_frame(size, ppp, time, &[]);
        app.update(ctx, info);
        ctx.end_frame();
    }
    if ctx.wants_relayout() {
        ctx.request_repaint();
    }
}

/// Events sent to the event loop from outside. (klistra fork)
#[derive(Debug)]
pub enum UserEvent {
    Access(accesskit_winit::Event),
    Wake,
    Show,
}

impl From<accesskit_winit::Event> for UserEvent {
    fn from(e: accesskit_winit::Event) -> Self {
        UserEvent::Access(e)
    }
}

/// Wakes an idle window from any thread and makes it draw a frame. (klistra fork)
#[derive(Clone)]
pub struct Waker(EventLoopProxy<UserEvent>);

impl Waker {
    pub fn wake(&self) {
        let _ = self.0.send_event(UserEvent::Wake);
    }

    /// Opens the window again after `HostCmd::Hide`, or brings an open one
    /// forward.
    pub fn show(&self) {
        let _ = self.0.send_event(UserEvent::Show);
    }
}

impl std::fmt::Debug for Waker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Waker")
    }
}

struct Live {
    window: Arc<Window>,
    gpu: Gpu,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    renderer: Renderer,
    cursor: Cursor,
    access: accesskit_winit::Adapter,
    /// Caret rectangle given to the input method, `None` while no field has focus.
    ime: Option<Rect>,
    #[cfg(target_os = "linux")]
    _blur: Option<crate::kwin_blur::Blur>,
}

struct Host<A: App> {
    app: A,
    ctx: Context,
    options: Options,
    live: Option<Live>,
    proxy: EventLoopProxy<UserEvent>,
    events: Vec<Event>,
    start: Instant,
    last: Instant,
    info: FrameInfo,
    clipboard: Option<arboard::Clipboard>,
    redraw: bool,
    was_animating: bool,
    error: Option<String>,
    /// GPU device and renderer kept while the window is hidden. (klistra fork)
    parked: Option<(Gpu, Renderer, wgpu::TextureFormat)>,
    set_up: bool,
    /// Wake-up time of a frame asked for with `request_repaint_at`. (klistra fork)
    timed_frame: Option<Instant>,
}

/// Open a window and run `app` until it closes.
pub fn run(options: Options, app: impl App + 'static) -> Result<(), String> {
    let start = Instant::now();
    let el = EventLoop::<UserEvent>::with_user_event().build().map_err(|e| e.to_string())?;
    log::info!(target: "rust_glass::startup", "event loop {:.1} ms", start.elapsed().as_secs_f64() * 1000.0);
    let mut ctx = Context::new();
    log::info!(target: "rust_glass::startup", "fonts loaded {:.1} ms", start.elapsed().as_secs_f64() * 1000.0);
    ctx.waker = Some(Waker(el.create_proxy()));
    let mut host = Host {
        app,
        ctx,
        options,
        live: None,
        proxy: el.create_proxy(),
        events: Vec::new(),
        start,
        last: Instant::now(),
        info: FrameInfo::default(),
        clipboard: None,
        redraw: true,
        was_animating: false,
        error: None,
        parked: None,
        set_up: false,
        timed_frame: None,
    };
    el.run_app(&mut host).map_err(|e| e.to_string())?;
    match host.error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

impl<A: App> Host<A> {
    fn create(&mut self, el: &ActiveEventLoop) -> Result<Live, String> {
        let o = &self.options;
        let attrs = Window::default_attributes()
            .with_title(&o.title)
            .with_inner_size(LogicalSize::new(o.size.0, o.size.1))
            .with_min_inner_size(LogicalSize::new(o.min_size.0, o.min_size.1))
            // Shown after the first frame, so there is no flash.
            .with_visible(false)
            .with_decorations(o.decorations)
            .with_transparent(o.transparent)
            .with_resizable(o.resizable)
            .with_window_level(if o.always_on_top {
                winit::window::WindowLevel::AlwaysOnTop
            } else {
                winit::window::WindowLevel::Normal
            });
        #[cfg(all(unix, not(target_os = "macos")))]
        let attrs = match &o.app_id {
            Some(id) => {
                use winit::platform::wayland::WindowAttributesExtWayland;
                use winit::platform::x11::WindowAttributesExtX11;
                let attrs = WindowAttributesExtWayland::with_name(attrs, id.clone(), id.clone());
                WindowAttributesExtX11::with_name(attrs, id.clone(), id.clone())
            }
            None => attrs,
        };
        let attrs = match o.position {
            Some((x, y)) => attrs.with_position(LogicalPosition::new(x, y)),
            None => attrs,
        };
        let window = Arc::new(el.create_window(attrs).map_err(|e| e.to_string())?);
        log::info!(target: "rust_glass::startup", "window {:.1} ms", self.start.elapsed().as_secs_f64() * 1000.0);
        // Must exist before the window is shown.
        let access = accesskit_winit::Adapter::with_event_loop_proxy(el, &window, self.proxy.clone());
        if o.position.is_none() {
            fit_on_screen(&window);
        }
        let parked = self.parked.take();
        let (surface, gpu) = match parked.as_ref() {
            Some((gpu, _, _)) => (gpu.instance.create_surface(window.clone()).map_err(|e| e.to_string())?, None),
            None => {
                let instance = Gpu::instance();
                let surface = instance.create_surface(window.clone()).map_err(|e| e.to_string())?;
                let gpu = Gpu::new(instance, Some(&surface), o.low_power)?;
                (surface, Some(gpu))
            }
        };
        let (gpu, parked_renderer, parked_format) = match (gpu, parked) {
            (Some(g), _) => (g, None, None),
            (None, Some((g, r, f))) => (g, Some(r), Some(f)),
            (None, None) => unreachable!(),
        };
        let caps = surface.get_capabilities(&gpu.adapter);
        let format = parked_format.filter(|f| caps.formats.contains(f)).unwrap_or_else(|| caps
            .formats
            .iter()
            .copied()
            .find(|f| matches!(f, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm))
            .unwrap_or(caps.formats[0]));
        let size = window.inner_size();
        let mut config = surface
            .get_default_config(&gpu.adapter, size.width.max(1), size.height.max(1))
            .ok_or("the surface is not supported by the adapter")?;
        config.format = format;
        config.present_mode =
            if o.vsync { wgpu::PresentMode::AutoVsync } else { wgpu::PresentMode::AutoNoVsync };
        config.desired_maximum_frame_latency = 1;
        if o.transparent {
            use wgpu::CompositeAlphaMode as M;
            let modes = &caps.alpha_modes;
            if let Some(m) = [M::PreMultiplied, M::Inherit].into_iter().find(|m| modes.contains(m)) {
                config.alpha_mode = m;
            } else {
                log::warn!("the surface cannot be transparent (alpha modes {modes:?})");
            }
        }
        surface.configure(&gpu.device, &config);
        log::info!(target: "rust_glass::startup", "gpu device {:.1} ms", self.start.elapsed().as_secs_f64() * 1000.0);
        let renderer = match parked_renderer {
            Some(r) if parked_format == Some(format) => r,
            _ => Renderer::new(&gpu, format),
        };
        log::info!(target: "rust_glass::startup", "renderer {:.1} ms", self.start.elapsed().as_secs_f64() * 1000.0);
        log::info!("rendering on {}", gpu.describe());
        #[cfg(target_os = "linux")]
        let _blur = o.blur_behind.and_then(|r| crate::kwin_blur::apply(&window, r));
        Ok(Live {
            window,
            gpu,
            surface,
            config,
            renderer,
            cursor: Cursor::Default,
            access,
            ime: None,
            #[cfg(target_os = "linux")]
            _blur,
        })
    }

    /// Creates the window (reusing a parked GPU device), runs `setup` the first
    /// time and `shown` after a hide, draws the first frame and shows it.
    fn open(&mut self, el: &ActiveEventLoop) {
        let t0 = Instant::now();
        // `shown` runs before the window exists, so a size it asks for is the
        // size the window is created with.
        if self.set_up {
            self.app.shown(&mut self.ctx);
            for c in std::mem::take(&mut self.ctx.host) {
                match c {
                    HostCmd::Resize(w, h) => self.options.size = (w, h),
                    other => self.ctx.host.push(other),
                }
            }
        }
        match self.create(el) {
            Ok(l) => {
                self.live = Some(l);
                if !self.set_up {
                    self.app.setup(&mut self.ctx);
                    self.set_up = true;
                }
                self.frame();
                if let Some(l) = &self.live {
                    l.window.set_visible(true);
                    l.window.focus_window();
                }
                log::info!(target: "rust_glass::startup", "first frame shown {:.1} ms", self.start.elapsed().as_secs_f64() * 1000.0);
                log::info!(target: "rust_glass::startup", "window opened in {:.1} ms", t0.elapsed().as_secs_f64() * 1000.0);
                self.redraw = true;
            }
            Err(e) => {
                self.error = Some(e);
                el.exit();
            }
        }
    }

    /// Closes the window and keeps the GPU device and renderer for the next
    /// `show`. (klistra fork)
    fn hide(&mut self) {
        if let Some(l) = self.live.take() {
            // The blur refers to the window's wl_surface, so it goes first. (klistra fork)
            #[cfg(target_os = "linux")]
            let Live { window, gpu, surface, config, renderer, _blur, .. } = l;
            #[cfg(not(target_os = "linux"))]
            let Live { window, gpu, surface, config, renderer, .. } = l;
            #[cfg(target_os = "linux")]
            drop(_blur);
            drop(surface);
            drop(window);
            self.parked = Some((gpu, renderer, config.format));
            self.ctx.ime = None;
            self.events.clear();
        }
    }

    /// Destroys the window, blur first, while the event loop and its Wayland
    /// connection still exist. (klistra fork)
    fn close_window(&mut self) {
        if let Some(l) = self.live.take() {
            #[cfg(target_os = "linux")]
            let Live { window, surface, _blur, .. } = l;
            #[cfg(not(target_os = "linux"))]
            let Live { window, surface, .. } = l;
            #[cfg(target_os = "linux")]
            drop(_blur);
            drop(surface);
            drop(window);
        }
    }

    fn frame(&mut self) {
        let Some(live) = &mut self.live else { return };
        let PhysicalSize { width, height } = live.window.inner_size();
        if width == 0 || height == 0 {
            return;
        }
        if (width, height) != (live.config.width, live.config.height) {
            live.config.width = width;
            live.config.height = height;
            live.surface.configure(&live.gpu.device, &live.config);
        }
        let now = Instant::now();
        if self.was_animating {
            let iv = (now - self.last).as_secs_f32() * 1000.0;
            self.info.interval_ms =
                if self.info.interval_ms == 0.0 { iv } else { self.info.interval_ms * 0.9 + iv * 0.1 };
        }
        self.last = now;

        let stats = live.renderer.poll_stats();
        self.ctx.apply_stats(&stats);
        let ppp = live.window.scale_factor() as f32;
        let size = vec2(width as f32, height as f32) / ppp;
        let events = std::mem::take(&mut self.events);
        let time = (now - self.start).as_secs_f64();
        run_ui(&mut self.ctx, &mut self.app, &self.info, size, ppp, time, &events);
        if self.ctx.accessibility() {
            let (ctx, title) = (&self.ctx, &self.options.title);
            live.access.update_if_active(|| ctx.access_update(title));
        }
        if live.ime != self.ctx.ime {
            match self.ctx.ime {
                Some(r) => {
                    if live.ime.is_none() {
                        live.window.set_ime_allowed(true);
                    }
                    live.window.set_ime_cursor_area(
                        LogicalPosition::new(r.min.x, r.min.y),
                        LogicalSize::new(r.width().max(1.0), r.height().max(1.0)),
                    );
                }
                None => live.window.set_ime_allowed(false),
            }
            live.ime = self.ctx.ime;
        }
        let ui_done = Instant::now();
        let smooth = |old: f32, new: f32| if old == 0.0 { new } else { old * 0.9 + new * 0.1 };
        self.info.ui_ms = smooth(self.info.ui_ms, (ui_done - now).as_secs_f32() * 1000.0);

        for u in self.ctx.uploads.drain(..) {
            let id = live.renderer.add_image(u.w, u.h, &u.rgba);
            debug_assert_eq!(id, u.id);
        }
        live.renderer.upload_atlas(&mut self.ctx.text.uploads);

        use wgpu::CurrentSurfaceTexture as C;
        let frame = match live.surface.get_current_texture() {
            C::Success(t) => t,
            C::Suboptimal(t) => {
                // Use it now, reconfigure on the next frame.
                live.config.width = 0;
                t
            }
            C::Outdated | C::Lost => {
                live.surface.configure(&live.gpu.device, &live.config);
                self.redraw = true;
                return;
            }
            _ => {
                self.redraw = !live.window.is_minimized().unwrap_or(false);
                return;
            }
        };
        let enc = Instant::now();
        let view = frame.texture.create_view(&Default::default());
        live.renderer.render(&self.ctx.paint.data, &view, width, height);
        live.window.pre_present_notify();
        live.gpu.queue.present(frame);
        self.info.encode_ms = smooth(self.info.encode_ms, enc.elapsed().as_secs_f32() * 1000.0);
        self.info.gpu = live.renderer.frame_stats;

        if live.cursor != self.ctx.cursor {
            live.cursor = self.ctx.cursor;
            live.window.set_cursor(match live.cursor {
                Cursor::Default => CursorIcon::Default,
                Cursor::Pointer => CursorIcon::Pointer,
                Cursor::Text => CursorIcon::Text,
                Cursor::Grab => CursorIcon::Grab,
                Cursor::Move => CursorIcon::Move,
                Cursor::Resize(e) => {
                    use crate::context::ResizeEdge as E;
                    match e {
                        E::N | E::S => CursorIcon::NsResize,
                        E::E | E::W => CursorIcon::EwResize,
                        E::NE | E::SW => CursorIcon::NeswResize,
                        E::NW | E::SE => CursorIcon::NwseResize,
                    }
                }
                Cursor::ResizeH => CursorIcon::EwResize,
                Cursor::NotAllowed => CursorIcon::NotAllowed,
            });
        }
        self.was_animating = self.ctx.wants_repaint();
        self.redraw |= self.was_animating;
        log::trace!(target: "rust_glass::frames", "frame: animating {} events {}", self.was_animating, 0);
    }

    fn key(&mut self, k: &WKey) -> Option<Key> {
        Some(match k {
            WKey::Named(n) => match n {
                NamedKey::Enter => Key::Enter,
                NamedKey::Escape => Key::Escape,
                NamedKey::Tab => Key::Tab,
                NamedKey::Space => Key::Space,
                NamedKey::Backspace => Key::Backspace,
                NamedKey::Delete => Key::Delete,
                NamedKey::ArrowLeft => Key::Left,
                NamedKey::ArrowRight => Key::Right,
                NamedKey::ArrowUp => Key::Up,
                NamedKey::ArrowDown => Key::Down,
                NamedKey::Home => Key::Home,
                NamedKey::End => Key::End,
                NamedKey::PageUp => Key::PageUp,
                NamedKey::PageDown => Key::PageDown,
                _ => return None,
            },
            WKey::Character(s) => Key::Char(s.chars().next()?.to_ascii_lowercase()),
            _ => return None,
        })
    }
}

impl<A: App> ApplicationHandler<UserEvent> for Host<A> {
    fn user_event(&mut self, el: &ActiveEventLoop, ev: UserEvent) {
        use accesskit_winit::WindowEvent as W;
        let ev = match ev {
            UserEvent::Access(ev) => ev,
            UserEvent::Wake => {
                self.redraw = true;
                return;
            }
            UserEvent::Show => {
                if self.live.is_none() && self.set_up {
                    self.open(el);
                } else if let Some(l) = &self.live {
                    // Already open: bring it forward. (klistra fork)
                    l.window.set_minimized(false);
                    l.window.focus_window();
                }
                return;
            }
        };
        match ev.window_event {
            W::InitialTreeRequested => self.ctx.set_accessibility(true),
            W::ActionRequested(req) => {
                if let Some((id, a)) = crate::access::from_accesskit(&req) {
                    self.events.push(Event::Access(id, a));
                }
            }
            W::AccessibilityDeactivated => self.ctx.set_accessibility(false),
        }
        self.redraw = true;
    }

    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.live.is_some() || self.set_up {
            return;
        }
        if self.options.start_hidden {
            // Warm up everything except the window, so the first show is fast.
            match Gpu::new(Gpu::instance(), None, self.options.low_power) {
                Ok(gpu) => {
                    let format = wgpu::TextureFormat::Bgra8Unorm;
                    let renderer = Renderer::new(&gpu, format);
                    self.parked = Some((gpu, renderer, format));
                    self.app.setup(&mut self.ctx);
                    self.set_up = true;
                    log::info!(target: "rust_glass::startup", "ready, hidden {:.1} ms", self.start.elapsed().as_secs_f64() * 1000.0);
                }
                Err(e) => {
                    self.error = Some(e);
                    el.exit();
                }
            }
            return;
        }
        self.open(el);
    }


    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, ev: WindowEvent) {
        if let Some(l) = &mut self.live {
            l.access.process_event(&l.window, &ev);
        }
        let ppp = self.live.as_ref().map_or(1.0, |l| l.window.scale_factor());
        let mut dirty = true;
        match ev {
            WindowEvent::CloseRequested => {
                self.close_window();
                el.exit();
                return;
            }
            WindowEvent::RedrawRequested => {
                self.redraw = false;
                self.frame();
                dirty = false;
            }
            WindowEvent::CursorMoved { position, .. } => {
                let p = position.to_logical::<f32>(ppp);
                self.events.push(Event::PointerMoved(vec2(p.x, p.y)));
            }
            WindowEvent::CursorLeft { .. } => self.events.push(Event::PointerLeft),
            WindowEvent::MouseInput { state, button, .. } => match (state, button) {
                (ElementState::Pressed, MouseButton::Left) => self.events.push(Event::PointerDown),
                (ElementState::Released, MouseButton::Left) => self.events.push(Event::PointerUp),
                (ElementState::Pressed, MouseButton::Right) => self.events.push(Event::SecondaryDown),
                _ => dirty = false,
            },
            WindowEvent::Touch(t) => {
                let p = t.location.to_logical::<f32>(ppp);
                self.events.push(Event::PointerMoved(vec2(p.x, p.y)));
                match t.phase {
                    winit::event::TouchPhase::Started => self.events.push(Event::PointerDown),
                    winit::event::TouchPhase::Moved => {}
                    _ => {
                        self.events.push(Event::PointerUp);
                        self.events.push(Event::PointerLeft);
                    }
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let d = match delta {
                    MouseScrollDelta::LineDelta(x, y) => vec2(x, y) * 56.0,
                    MouseScrollDelta::PixelDelta(p) => {
                        let p = p.to_logical::<f32>(ppp);
                        vec2(p.x, p.y)
                    }
                };
                self.events.push(Event::Scroll(d));
            }
            WindowEvent::ModifiersChanged(m) => {
                let s = m.state();
                self.events.push(Event::Modifiers(Modifiers {
                    shift: s.shift_key(),
                    ctrl: s.control_key(),
                    alt: s.alt_key(),
                    command: if cfg!(target_os = "macos") { s.super_key() } else { s.control_key() },
                    logo: s.super_key(),
                }));
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                let m = self.ctx.input.modifiers;
                if let Some(k) = self.key(&event.logical_key) {
                    if k == Key::Char('v') && m.command {
                        if self.clipboard.is_none() {
                            self.clipboard = arboard::Clipboard::new().ok();
                        }
                        if let Some(t) = self.clipboard.as_mut().and_then(|c| c.get_text().ok()) {
                            self.events.push(Event::Paste(t));
                        }
                    } else {
                        self.events.push(Event::Key(k));
                    }
                }
                if !m.command
                    && let Some(t) = &event.text
                    && !t.chars().all(char::is_control)
                {
                    self.events.push(Event::Text(t.to_string()));
                }
            }
            WindowEvent::Ime(Ime::Commit(t)) => {
                self.events.push(Event::Preedit(String::new(), None));
                self.events.push(Event::Text(t));
            }
            WindowEvent::Ime(Ime::Preedit(t, c)) => self.events.push(Event::Preedit(t, c)),
            WindowEvent::Ime(Ime::Disabled) => self.events.push(Event::Preedit(String::new(), None)),
            WindowEvent::Focused(f) => self.events.push(Event::Focus(f)),
            WindowEvent::DroppedFile(p) => self.app.file_dropped(&mut self.ctx, &p),
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                // The blur behind follows the window's size. (klistra fork)
                #[cfg(target_os = "linux")]
                if let Some(l) = &mut self.live {
                    let size = l.window.inner_size().to_logical::<f32>(l.window.scale_factor());
                    if let Some(b) = &mut l._blur {
                        b.resize(size.width, size.height);
                    }
                }
            }
            WindowEvent::Occluded(false) | WindowEvent::ThemeChanged(_) => {}
            _ => dirty = false,
        }
        self.redraw |= dirty;
        for c in std::mem::take(&mut self.ctx.host) {
            match c {
                HostCmd::Copy(s) => {
                    if self.clipboard.is_none() {
                        self.clipboard = arboard::Clipboard::new().ok();
                    }
                    if let Some(cb) = &mut self.clipboard {
                        let _ = cb.set_text(s);
                    }
                }
                HostCmd::OpenUrl(u) => open_url(&u),
                HostCmd::Close => {
                    self.close_window();
                    el.exit();
                }
                HostCmd::DragWindow => {
                    if let Some(l) = &self.live {
                        let _ = l.window.drag_window();
                    }
                }
                HostCmd::Hide => self.hide(),
                HostCmd::Title(t) => {
                    if let Some(l) = &self.live {
                        l.window.set_title(&t);
                    }
                    self.options.title = t;
                }
                HostCmd::Resize(w, h) => {
                    self.options.size = (w, h);
                    if let Some(l) = &self.live {
                        let _ = l.window.request_inner_size(LogicalSize::new(w, h));
                    }
                }
                HostCmd::DragResize(e) => {
                    if let Some(l) = &self.live {
                        use crate::context::ResizeEdge as E;
                        use winit::window::ResizeDirection as D;
                        let d = match e {
                            E::N => D::North,
                            E::S => D::South,
                            E::E => D::East,
                            E::W => D::West,
                            E::NE => D::NorthEast,
                            E::NW => D::NorthWest,
                            E::SE => D::SouthEast,
                            E::SW => D::SouthWest,
                        };
                        let _ = l.window.drag_resize_window(d);
                    }
                }
            }
        }
    }

    fn new_events(&mut self, _: &ActiveEventLoop, cause: winit::event::StartCause) {
        // The time asked for with `request_repaint_at` came; other timed
        // wake-ups (polling backdrop measurements) draw only if they need to.
        // (klistra fork)
        if let winit::event::StartCause::ResumeTimeReached { requested_resume, .. } = cause
            && self.timed_frame == Some(requested_resume)
        {
            self.timed_frame = None;
            self.redraw = true;
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        // Commands issued by frames that no window event triggered. (klistra fork)
        for c in std::mem::take(&mut self.ctx.host) {
            match c {
                HostCmd::Copy(s) => {
                    if self.clipboard.is_none() {
                        self.clipboard = arboard::Clipboard::new().ok();
                    }
                    if let Some(cb) = &mut self.clipboard {
                        let _ = cb.set_text(s);
                    }
                }
                HostCmd::OpenUrl(u) => open_url(&u),
                HostCmd::Close => {
                    self.close_window();
                    el.exit();
                    return;
                }
                HostCmd::DragWindow => {
                    if let Some(l) = &self.live {
                        let _ = l.window.drag_window();
                    }
                }
                HostCmd::Hide => self.hide(),
                HostCmd::Title(t) => {
                    if let Some(l) = &self.live {
                        l.window.set_title(&t);
                    }
                    self.options.title = t;
                }
                HostCmd::Resize(w, h) => {
                    self.options.size = (w, h);
                    if let Some(l) = &self.live {
                        let _ = l.window.request_inner_size(LogicalSize::new(w, h));
                    }
                }
                HostCmd::DragResize(e) => {
                    if let Some(l) = &self.live {
                        use crate::context::ResizeEdge as E;
                        use winit::window::ResizeDirection as D;
                        let d = match e {
                            E::N => D::North,
                            E::S => D::South,
                            E::E => D::East,
                            E::W => D::West,
                            E::NE => D::NorthEast,
                            E::NW => D::NorthWest,
                            E::SE => D::SouthEast,
                            E::SW => D::SouthWest,
                        };
                        let _ = l.window.drag_resize_window(d);
                    }
                }
            }
        }
        let Some(live) = &mut self.live else { return };
        if self.redraw {
            live.window.request_redraw();
            el.set_control_flow(ControlFlow::Wait);
            return;
        }
        // Nothing to draw, but measurements may still be on their way.
        if live.renderer.stats_pending() {
            let stats = live.renderer.poll_stats();
            if self.ctx.apply_stats(&stats) {
                log::trace!(target: "rust_glass::frames", "redraw: backdrop measurement changed");
                live.window.request_redraw();
            }
            el.set_control_flow(ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(8)));
        } else if let Some(t) = self.ctx.repaint_at {
            // A timed frame (such as the next caret blink): sleep until then.
            let at = self.start + Duration::from_secs_f64(t.max(0.0));
            if at <= Instant::now() {
                live.window.request_redraw();
                el.set_control_flow(ControlFlow::Wait);
            } else {
                self.timed_frame = Some(at);
                el.set_control_flow(ControlFlow::WaitUntil(at));
            }
        } else {
            el.set_control_flow(ControlFlow::Wait);
        }
    }
}

/// Center the window on its monitor, smaller if it would not fit.
fn fit_on_screen(window: &Window) {
    let Some(m) = window.current_monitor().or_else(|| window.primary_monitor()) else { return };
    let (area, at) = (m.size(), m.position());
    // Room for a taskbar or dock and the title bar.
    let reserve = (96.0 * m.scale_factor()) as u32;
    let size = window.inner_size();
    let w = size.width.min(area.width.saturating_sub(reserve / 4));
    let h = size.height.min(area.height.saturating_sub(reserve));
    if (w, h) != (size.width, size.height) {
        let _ = window.request_inner_size(PhysicalSize::new(w, h));
    }
    let x = at.x + (area.width.saturating_sub(w) / 2) as i32;
    let y = at.y + (area.height.saturating_sub(h + reserve / 2) / 3) as i32;
    window.set_outer_position(winit::dpi::PhysicalPosition::new(x, y));
}

fn open_url(u: &str) {
    if !(u.starts_with("https://") || u.starts_with("http://")) {
        return;
    }
    #[cfg(target_os = "windows")]
    let r = std::process::Command::new("explorer").arg(u).spawn();
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open").arg(u).spawn();
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let r = std::process::Command::new("xdg-open").arg(u).spawn();
    if let Err(e) = r {
        log::warn!("could not open {u}: {e}");
    }
}
