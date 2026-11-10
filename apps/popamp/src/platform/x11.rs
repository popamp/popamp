//! X11: window types through winit, shapes, struts and work areas through
//! a connection of our own.

use super::{shape_rects, Mask, WindowRole};
use crate::bar::{Edge, Screen, Strip};
use winit::platform::x11::{WindowAttributesExtX11, WindowType};
use winit::window::{Window, WindowAttributes};
use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::shape::{self, ConnectionExt as _, SK, SO};
use x11rb::protocol::xproto::{AtomEnum, ClipOrdering, ConnectionExt as _, PropMode, Rectangle};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

/// Fixed-size window attributes for `role`, borderless but for dialogs.
pub fn attributes(role: WindowRole) -> WindowAttributes {
    let attrs = Window::default_attributes().with_decorations(false).with_resizable(false).with_name("popamp", "Popamp");
    match role {
        WindowRole::Main => attrs,
        WindowRole::Docked => attrs.with_x11_window_type(vec![WindowType::Utility]),
        WindowRole::Bar => attrs.with_x11_window_type(vec![WindowType::Dock]),
        WindowRole::Popup => attrs.with_override_redirect(true).with_x11_window_type(vec![WindowType::PopupMenu]),
        WindowRole::Tooltip => attrs.with_override_redirect(true).with_active(false).with_x11_window_type(vec![WindowType::Tooltip]),
        WindowRole::Dialog => attrs.with_decorations(true).with_x11_window_type(vec![WindowType::Dialog]),
    }
}

/// A connection to the X server for what winit does not cover.
pub struct Platform {
    x11: Option<RustConnection>,
}

impl Platform {
    pub fn connect() -> Platform {
        let x11 = x11rb::connect(None).map(|(c, _)| c).map_err(|e| log::warn!("no X11 connection for window shapes: {e}")).ok();
        Platform { x11 }
    }

    /// Cuts `window` to the `region.txt` polygons (`None` restores the
    /// rectangle). `size` is in skin pixels, drawn at `scale`.
    /// Shows only the pixels `mask` covers of a window `size` screen pixels
    /// big; all of it without a mask.
    pub fn set_shape(&self, window: &Window, mask: Option<&Mask>, size: (i32, i32)) -> Result<(), String> {
        let (Some(conn), Some(xid)) = (&self.x11, x11_window_id(window)) else { return Ok(()) };
        let err = |e: &dyn std::fmt::Display| e.to_string();
        if conn.extension_information(shape::X11_EXTENSION_NAME).map_err(|e| err(&e))?.is_none() {
            return Err("X server has no SHAPE extension".into());
        }
        let rects: Vec<Rectangle> =
            shape_rects(mask, size).into_iter().map(|(x, y, width, height)| Rectangle { x, y, width, height }).collect();
        conn.shape_rectangles(SO::SET, SK::BOUNDING, ClipOrdering::UNSORTED, xid, 0, 0, &rects).map_err(|e| err(&e))?;
        conn.flush().map_err(|e| err(&e))?;
        Ok(())
    }

    /// Reserves `strip` for `window` (`_NET_WM_STRUT_PARTIAL`).
    pub fn reserve(&self, window: &Window, strip: Strip) -> Result<(), String> {
        let (Some(conn), Some(xid), Some(root)) = (&self.x11, x11_window_id(window), self.root_size()) else { return Ok(()) };
        let strut = strut(strip, root)?;
        let err = |e: &dyn std::fmt::Display| e.to_string();
        // The old four-number form for window managers without the partial one.
        for (name, values) in [("_NET_WM_STRUT_PARTIAL", &strut[..]), ("_NET_WM_STRUT", &strut[..4])] {
            conn.change_property32(PropMode::REPLACE, xid, atom(conn, name)?, AtomEnum::CARDINAL, values).map_err(|e| err(&e))?;
        }
        conn.flush().map_err(|e| err(&e))?;
        Ok(())
    }

    /// Gives back the strip reserved for `window`.
    pub fn release(&self, window: &Window) {
        let (Some(conn), Some(xid)) = (&self.x11, x11_window_id(window)) else { return };
        let gone = ["_NET_WM_STRUT_PARTIAL", "_NET_WM_STRUT"].into_iter().try_for_each(|name| {
            conn.delete_property(xid, atom(conn, name)?).map_err(|e| e.to_string())?;
            Ok::<(), String>(())
        });
        if let Err(e) = gone.and_then(|()| conn.flush().map_err(|e| e.to_string())) {
            log::warn!("cannot give back the reserved strip: {e}");
        }
    }

    /// Makes `window` a companion of `owner` (`WM_TRANSIENT_FOR`): the
    /// window manager then keeps it above the owner and brings it up and
    /// minimizes it together with the owner, as when the owner's taskbar
    /// icon is clicked. `None` makes it a window of its own again.
    pub fn attach(&self, window: &Window, owner: Option<&Window>) -> Result<(), String> {
        let (Some(conn), Some(xid)) = (&self.x11, x11_window_id(window)) else { return Ok(()) };
        let err = |e: &dyn std::fmt::Display| e.to_string();
        match owner.and_then(x11_window_id) {
            Some(owner) => conn.change_property32(PropMode::REPLACE, xid, AtomEnum::WM_TRANSIENT_FOR, AtomEnum::WINDOW, &[owner]),
            None => conn.delete_property(xid, AtomEnum::WM_TRANSIENT_FOR.into()),
        }
        .map_err(|e| err(&e))?;
        conn.flush().map_err(|e| err(&e))
    }

    /// The work areas the window manager publishes for the current desktop:
    /// one per monitor where it says so (`_GTK_WORKAREAS_Dn`), else one
    /// for all of them (`_NET_WORKAREA`).
    pub fn work_areas(&self) -> Vec<Screen> {
        let Some(conn) = &self.x11 else { return Vec::new() };
        let Some(root) = conn.setup().roots.first().map(|r| r.root) else { return Vec::new() };
        let cardinals = |name: &str| -> Option<Vec<u32>> {
            let atom = conn.intern_atom(true, name.as_bytes()).ok()?.reply().ok()?.atom;
            let reply = conn.get_property(false, root, atom, AtomEnum::CARDINAL, 0, 1024).ok()?.reply().ok()?;
            let values = reply.value32()?.collect();
            Some(values)
        };
        let desktop = cardinals("_NET_CURRENT_DESKTOP").and_then(|d| d.first().copied()).unwrap_or(0) as usize;
        let rects = |v: &[u32]| -> Vec<Screen> {
            v.as_chunks::<4>().0.iter().map(|r| Screen { x: r[0] as i32, y: r[1] as i32, w: r[2] as i32, h: r[3] as i32 }).collect()
        };
        match cardinals(&format!("_GTK_WORKAREAS_D{desktop}")) {
            Some(per_monitor) if !per_monitor.is_empty() => rects(&per_monitor),
            _ => cardinals("_NET_WORKAREA").map(|all| rects(&all).into_iter().skip(desktop).take(1).collect()).unwrap_or_default(),
        }
    }

    /// The size of the X screen all monitors are part of.
    fn root_size(&self) -> Option<(i32, i32)> {
        let root = self.x11.as_ref()?.setup().roots.first()?;
        Some((root.width_in_pixels as i32, root.height_in_pixels as i32))
    }
}

fn atom(conn: &RustConnection, name: &str) -> Result<u32, String> {
    let err = |e: &dyn std::fmt::Display| e.to_string();
    Ok(conn.intern_atom(false, name.as_bytes()).map_err(|e| err(&e))?.reply().map_err(|e| err(&e))?.atom)
}

fn x11_window_id(w: &Window) -> Option<u32> {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match w.window_handle().ok()?.as_raw() {
        RawWindowHandle::Xlib(h) => Some(h.window as u32),
        RawWindowHandle::Xcb(h) => Some(h.window.get()),
        _ => None,
    }
}

/// `_NET_WM_STRUT_PARTIAL` for `strip`: what it takes from the root window,
/// `root` pixels big. A strut counts from the root window's edge, so a side
/// strip between two monitors would take the whole neighbour too: refused.
fn strut(strip: Strip, root: (i32, i32)) -> Result<[u32; 12], String> {
    let Screen { x, y, w, h } = strip.area();
    let (x0, x1, y0, y1) = (x as u32, (x + w - 1) as u32, y as u32, (y + h - 1) as u32);
    let inner = || Err("the strip is at an edge between two monitors".to_string());
    Ok(match strip.edge {
        Edge::Top => [0, 0, (y + h) as u32, 0, 0, 0, 0, 0, x0, x1, 0, 0],
        Edge::Bottom => [0, 0, 0, (root.1 - y) as u32, 0, 0, 0, 0, 0, 0, x0, x1],
        Edge::Left if x != 0 => return inner(),
        Edge::Left => [(x + w) as u32, 0, 0, 0, y0, y1, 0, 0, 0, 0, 0, 0],
        Edge::Right if x + w != root.0 => return inner(),
        Edge::Right => [0, (root.0 - x) as u32, 0, 0, 0, 0, y0, y1, 0, 0, 0, 0],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn struts_count_from_the_root_window_edges() {
        // The right monitor is shorter than the 1080-pixel root window.
        let screen = Screen { x: 1920, y: 0, w: 1280, h: 1024 };
        let bottom = strut(Strip { edge: Edge::Bottom, screen, thickness: 28 }, (3200, 1080));
        assert_eq!(bottom, Ok([0, 0, 0, 56 + 28, 0, 0, 0, 0, 0, 0, 1920, 3199]));
        let top = strut(Strip { edge: Edge::Top, screen, thickness: 28 }, (3200, 1080));
        assert_eq!(top, Ok([0, 0, 28, 0, 0, 0, 0, 0, 1920, 3199, 0, 0]));
        let right = strut(Strip { edge: Edge::Right, screen, thickness: 275 }, (3200, 1080));
        assert_eq!(right, Ok([0, 275, 0, 0, 0, 0, 0, 1023, 0, 0, 0, 0]));
        let left = Strip { edge: Edge::Left, screen: Screen { x: 0, y: 0, w: 1920, h: 1080 }, thickness: 275 };
        assert_eq!(strut(left, (3200, 1080)), Ok([275, 0, 0, 0, 0, 1079, 0, 0, 0, 0, 0, 0]));
    }

    #[test]
    fn side_struts_between_monitors_are_refused() {
        let screen = Screen { x: 1920, y: 0, w: 1280, h: 1024 };
        assert!(strut(Strip { edge: Edge::Left, screen, thickness: 275 }, (3200, 1080)).is_err());
        let left_monitor = Screen { x: 0, y: 0, w: 1920, h: 1080 };
        assert!(strut(Strip { edge: Edge::Right, screen: left_monitor, thickness: 275 }, (3200, 1080)).is_err());
    }
}
