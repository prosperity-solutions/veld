//! Linux (X11): CEF child windows inside GPUI windows.
//!
//! GPUI is forced onto X11 (XWayland under Wayland) because a CEF windowed child
//! needs an X11 parent. This module has not been compiled or run by the author of
//! the macOS side; it is the same shape as `mac.rs` and the first thing to check
//! when Linux gets its own CI leg.

use std::cell::RefCell;
use std::ffi::c_ulong;

use cef::{Rect, RuntimeStyle, WindowInfo};
use gpui::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConfigureWindowAux, ConnectionExt};
use x11rb::rust_connection::RustConnection;

/// What `BrowserHost::window_handle` returns here: an X11 window id.
pub type NativeHandle = c_ulong;

/// Whether `do_close` takes over the teardown (macOS removes the view). On X11
/// CEF may destroy its own child window, so it is left to.
pub const DO_CLOSE_OWNS_TEARDOWN: bool = false;

/// The X11 window GPUI draws into: the parent of its CEF browser.
#[derive(Clone, Copy, Debug)]
pub struct Parent(u32);

thread_local! {
    static CONNECTION: RefCell<Option<RustConnection>> = const { RefCell::new(None) };
}

fn with_connection<T>(f: impl FnOnce(&RustConnection) -> Option<T>) -> Option<T> {
    CONNECTION.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_none() {
            *slot = RustConnection::connect(None).ok().map(|(conn, _)| conn);
        }
        slot.as_ref().and_then(f)
    })
}

pub fn prepare_process() {}

pub fn parent_from_window(window: &Window) -> Option<Parent> {
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Xcb(handle) => Some(Parent(handle.window.get())),
        RawWindowHandle::Xlib(handle) => Some(Parent(handle.window as u32)),
        _ => None,
    }
}

pub fn content_size(parent: Parent) -> (f64, f64) {
    with_connection(|conn| {
        let geometry = conn.get_geometry(parent.0).ok()?.reply().ok()?;
        Some((f64::from(geometry.width), f64::from(geometry.height)))
    })
    .unwrap_or((0.0, 0.0))
}

pub fn child_window_info(parent: Parent, width: i32, height: i32) -> WindowInfo {
    WindowInfo {
        runtime_style: RuntimeStyle::ALLOY,
        ..Default::default()
    }
    .set_as_child(
        c_ulong::from(parent.0) as _,
        &Rect {
            x: 0,
            y: 0,
            width,
            height,
        },
    )
}

pub fn set_child_frame(child: NativeHandle, width: f64, height: f64) {
    with_connection(|conn| {
        let aux = ConfigureWindowAux::new()
            .x(0)
            .y(0)
            .width(width.max(1.0) as u32)
            .height(height.max(1.0) as u32);
        conn.configure_window(child as u32, &aux).ok()?;
        conn.flush().ok()
    });
}

pub fn detach_child(_child: NativeHandle) {}

pub fn stop_app_loop(cx: &mut gpui::App) {
    cx.quit();
}

pub fn close_all_windows() -> usize {
    0
}
