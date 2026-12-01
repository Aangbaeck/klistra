//! Blur behind the window on KDE Plasma (Wayland), limited to a rounded
//! rectangle so transparent corners stay clear. (klistra fork)
//!
//! winit can only blur the whole surface. This talks to the same Wayland
//! connection as winit, through the system library, and gives KWin a region
//! made of one rectangle per pixel row in the corners.

use wayland_backend::client::{Backend, ObjectId};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_compositor::WlCompositor, wl_region::WlRegion, wl_registry::WlRegistry, wl_surface::WlSurface};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle};
use wayland_protocols_plasma::blur::client::{org_kde_kwin_blur::OrgKdeKwinBlur, org_kde_kwin_blur_manager::OrgKdeKwinBlurManager};
use winit::raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use winit::window::Window;

pub struct Blur {
    // Dropped in this order: objects, then their queue, then the connection. (klistra fork)
    _blur: OrgKdeKwinBlur,
    _region: WlRegion,
    comp: WlCompositor,
    radius: f32,
    size: (i32, i32),
    queue: EventQueue<St>,
    conn: Connection,
}

impl Drop for Blur {
    fn drop(&mut self) {
        self._blur.release();
        self._region.destroy();
        let _ = self.conn.flush();
    }
}

struct St;

impl Dispatch<WlRegistry, GlobalListContents> for St {
    fn event(_: &mut Self, _: &WlRegistry, _: <WlRegistry as Proxy>::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}
macro_rules! nothing {
    ($($t:ty),*) => {$(
        impl Dispatch<$t, ()> for St {
            fn event(_: &mut Self, _: &$t, _: <$t as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
        }
    )*};
}
nothing!(WlCompositor, WlRegion, OrgKdeKwinBlurManager, OrgKdeKwinBlur);

/// Rows of a rounded rectangle `w` by `h` with corner radius `r`, as (x, y, w, h).
pub fn rounded_rows(w: i32, h: i32, r: i32) -> Vec<(i32, i32, i32, i32)> {
    let r = r.clamp(0, w.min(h) / 2);
    let mut v = Vec::with_capacity(2 * r as usize + 1);
    for y in 0..r {
        let dy = r as f32 - y as f32 - 0.5;
        let inset = (r as f32 - (r as f32 * r as f32 - dy * dy).max(0.0).sqrt()).round() as i32;
        v.push((inset, y, w - 2 * inset, 1));
        v.push((inset, h - 1 - y, w - 2 * inset, 1));
    }
    v.push((0, r, w, h - 2 * r));
    v
}

impl Blur {
    /// Follows a new window size (logical points). Applied with the next
    /// commit of the surface, which the next frame makes.
    pub fn resize(&mut self, w: f32, h: f32) {
        let size = (w.round() as i32, h.round() as i32);
        if size == self.size {
            return;
        }
        self.size = size;
        let qh = self.queue.handle();
        let region = self.comp.create_region(&qh, ());
        for (x, y, rw, rh) in rounded_rows(size.0, size.1, self.radius.round() as i32) {
            region.add(x, y, rw, rh);
        }
        self._blur.set_region(Some(&region));
        self._blur.commit();
        self._region.destroy();
        self._region = region;
        let _ = self.conn.flush();
    }
}

/// Asks KWin to blur what is behind the window, inside a rounded rectangle of
/// the window's logical size. `None` when not on Wayland or KWin lacks blur.
pub fn apply(window: &Window, radius: f32) -> Option<Blur> {
    let RawDisplayHandle::Wayland(d) = window.display_handle().ok()?.as_raw() else { return None };
    let RawWindowHandle::Wayland(wh) = window.window_handle().ok()?.as_raw() else { return None };
    let backend = unsafe { Backend::from_foreign_display(d.display.as_ptr().cast()) };
    let conn = Connection::from_backend(backend);
    let (globals, queue) = registry_queue_init::<St>(&conn).ok()?;
    let qh = queue.handle();
    let mgr: OrgKdeKwinBlurManager = globals.bind(&qh, 1..=1, ()).ok()?;
    let comp: WlCompositor = globals.bind(&qh, 1..=4, ()).ok()?;
    let sid = unsafe { ObjectId::from_ptr(WlSurface::interface(), wh.surface.as_ptr().cast()) }.ok()?;
    let surface = WlSurface::from_id(&conn, sid).ok()?;
    let size = window.inner_size().to_logical::<f64>(window.scale_factor());
    let region = comp.create_region(&qh, ());
    for (x, y, w, h) in rounded_rows(size.width.round() as i32, size.height.round() as i32, radius.round() as i32) {
        region.add(x, y, w, h);
    }
    let blur = mgr.create(&surface, &qh, ());
    blur.set_region(Some(&region));
    blur.commit();
    conn.flush().ok()?;
    log::info!("KWin blur behind enabled");
    let size = (size.width.round() as i32, size.height.round() as i32);
    Some(Blur { _blur: blur, _region: region, comp, radius, size, queue, conn })
}

#[cfg(test)]
mod tests {
    #[test]
    fn rows_cover_the_rect() {
        let rows = super::rounded_rows(100, 60, 10);
        let area: i32 = rows.iter().map(|r| r.2 * r.3).sum();
        // A rounded rect loses (4 - pi) r^2 of its corners.
        let expect = 100.0 * 60.0 - (4.0 - std::f32::consts::PI) * 100.0;
        assert!((area as f32 - expect).abs() < 40.0, "{area} vs {expect}");
    }
}
