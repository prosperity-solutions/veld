//! Linux (X11): CEF child windows inside GPUI windows.
//!
//! GPUI is forced onto X11 (XWayland under Wayland) because a CEF windowed child
//! needs an X11 parent: `prepare_process` removes `WAYLAND_DISPLAY`, the only
//! variable gpui 0.2.2's `guess_compositor` consults before `DISPLAY`, and the one
//! Chromium's ozone auto-detection reads in every subprocess too.
//!
//! Chromium's sandbox stays on. CEF's Linux sandbox is the user-namespace one (the
//! packaged app ships no setuid `chrome-sandbox`), and Ubuntu 23.10+ blocks
//! unprivileged user namespaces through AppArmor unless a profile allows them;
//! `scripts/bundle-linux.sh` emits that profile next to the bundle.

use std::cell::RefCell;
use std::ffi::c_ulong;
use std::path::PathBuf;

use cef::{Rect, RuntimeStyle, WindowInfo};
use gpui::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use veld_desktop_core::window_state::Bounds;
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

/// The name `scripts/bundle-linux.sh` gives the CEF subprocess binary.
const BUNDLED_HELPER: &str = "veld-native-helper";
/// The name cargo gives it, which is what a development run has next to it.
const BUILT_HELPER: &str = "veld-desktop-helper";

/// Whether the Chromium sandbox is turned off. Never by default; the one escape
/// hatch is `VELD_DESKTOP_NO_SANDBOX=1`, for a development machine that blocks
/// user namespaces and where installing the AppArmor profile is not an option.
pub fn no_sandbox() -> bool {
    std::env::var_os("VELD_DESKTOP_NO_SANDBOX").is_some_and(|v| v == "1")
}

/// The binary CEF re-executes for its GPU, renderer and utility processes: the
/// helper next to the running executable. `None` leaves CEF to re-run the main
/// binary, which this app's `main` does not support.
pub fn browser_subprocess_path() -> Option<PathBuf> {
    let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    [BUNDLED_HELPER, BUILT_HELPER]
        .iter()
        .map(|name| dir.join(name))
        .find(|path| path.is_file())
}

fn userns_restricted() -> bool {
    let sysctl = |name: &str| std::fs::read_to_string(format!("/proc/sys/kernel/{name}")).ok();
    let apparmor = sysctl("apparmor_restrict_unprivileged_userns").is_some_and(|v| v.trim() == "1");
    let disabled = sysctl("unprivileged_userns_clone").is_some_and(|v| v.trim() == "0");
    if !(apparmor || disabled) {
        return false;
    }
    // A process under the app's own AppArmor profile is allowed `userns,`.
    let confined = std::fs::read_to_string("/proc/self/attr/current")
        .is_ok_and(|v| v.starts_with("veld-desktop-native"));
    !confined
}

/// Runs first in the browser process, before CEF or GPUI start a thread.
pub fn prepare_process() {
    // Force X11. Under a Wayland session GPUI would otherwise pick its Wayland
    // backend, and CEF's windowed children need an X11 parent (XWayland is fine).
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        if std::env::var_os("DISPLAY").is_none_or(|d| d.is_empty()) {
            eprintln!("veld-desktop: WAYLAND_DISPLAY is set but there is no DISPLAY (no XWayland)");
        }
        // SAFETY: the first thing the browser process does, on its main thread,
        // before CEF, GPUI or the pump have started any other thread.
        unsafe { std::env::remove_var("WAYLAND_DISPLAY") };
    }
    if no_sandbox() {
        eprintln!("veld-desktop: VELD_DESKTOP_NO_SANDBOX=1, the Chromium sandbox is OFF");
    } else if userns_restricted() {
        eprintln!(
            "veld-desktop: this system blocks unprivileged user namespaces, which the Chromium \
             sandbox needs; install /etc/apparmor.d/veld-desktop-native (emitted by \
             scripts/bundle-linux.sh) and load it with `sudo apparmor_parser -r`"
        );
    }
}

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

/// Put a pane's window at `b` (top-left origin, which X11 shares) in its parent.
pub fn place_child(child: NativeHandle, _parent_height: f64, b: Bounds) {
    with_connection(|conn| {
        let aux = ConfigureWindowAux::new()
            .x(b.x)
            .y(b.y)
            .width(b.width.max(1) as u32)
            .height(b.height.max(1) as u32);
        conn.configure_window(child as u32, &aux).ok()?;
        conn.flush().ok()
    });
}

/// Show or hide a pane's window (map / unmap keeps the page alive).
pub fn set_child_visible(child: NativeHandle, visible: bool) {
    with_connection(|conn| {
        if visible {
            conn.map_window(child as u32).ok()?;
        } else {
            conn.unmap_window(child as u32).ok()?;
        }
        conn.flush().ok()
    });
}

/// Pane corners are not rounded on X11: a child window is a rectangle, and
/// clipping it needs the Shape extension on a window CEF reparents and repaints
/// itself. The page's own frame still draws rounded corners around the pane, and
/// the pane's square corners show inside them (documented gap, not a failure).
pub fn set_child_radius(_child: NativeHandle, _radius: f64) {}

pub fn detach_child(_child: NativeHandle) {}

pub fn stop_app_loop(cx: &mut gpui::App) {
    cx.quit();
}

pub fn close_all_windows() -> usize {
    0
}
