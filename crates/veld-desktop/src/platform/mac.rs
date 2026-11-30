//! macOS: AppKit views, the way CEF windowed browsers attach to GPUI windows.
//!
//! A CEF "windowed" browser is a native child view. It is parented into GPUI's
//! content view (`GPUIView`) and is laid out by AppKit, not by GPUI, so this
//! module owns every frame computation. Main thread only.

use std::ffi::c_void;

use cef::{Rect, RuntimeStyle, WindowInfo};
use gpui::Window;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use veld_desktop_core::browser_pane::native_frame;
use veld_desktop_core::window_state::Bounds;

pub mod nsapp;

/// What `BrowserHost::window_handle` returns here: the browser's `NSView`.
pub type NativeHandle = *mut c_void;

/// Whether `do_close` takes over the teardown by removing the browser's view
/// (see `detach_child`).
pub const DO_CLOSE_OWNS_TEARDOWN: bool = true;

/// GPUI's native content view for a window: the parent of its CEF browser.
#[derive(Clone, Copy, Debug)]
pub struct Parent(pub(crate) *mut AnyObject);

/// What must happen in every browser-process start before CEF or GPUI is touched:
/// see `nsapp`.
pub fn prepare_process() {
    nsapp::install();
}

/// The parent view of `window`, **retained**.
///
/// The extra retain is not tidiness: without it the view becomes a zombie
/// (`-[CrFatZombie bounds]: method not found`) after the first browser close
/// cycle, because the view's reference count does not account for CEF taking it
/// as a parent. One reference per window is the price, paid for the life of the
/// process.
pub fn parent_from_window(window: &Window) -> Option<Parent> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::AppKit(handle) => {
            let view = handle.ns_view.as_ptr() as *mut AnyObject;
            // SAFETY: a valid NSView pointer straight from the window handle.
            unsafe {
                let _: *mut AnyObject = msg_send![&*view, retain];
            }
            Some(Parent(view))
        }
        _ => None,
    }
}

/// The parent's content size in points (DIP), which is the unit CEF's child
/// frames use on macOS.
pub fn content_size(parent: Parent) -> (f64, f64) {
    // SAFETY: `parent` was retained in `parent_from_window` and is never freed.
    let bounds: NSRect = unsafe { msg_send![&*parent.0, bounds] };
    (bounds.size.width, bounds.size.height)
}

/// Window info for a browser that fills `parent`, in the Alloy runtime style (the
/// only one that supports a windowed child).
pub fn child_window_info(parent: Parent, width: i32, height: i32) -> WindowInfo {
    WindowInfo {
        runtime_style: RuntimeStyle::ALLOY,
        ..Default::default()
    }
    .set_as_child(
        parent.0 as *mut c_void,
        &Rect {
            x: 0,
            y: 0,
            width,
            height,
        },
    )
}

/// Make the browser's view exactly `width` x `height` at the parent's origin.
///
/// AppKit's origin is bottom-left and GPUI's view is not flipped, so a frame
/// anchored at (0, 0) with the parent's size covers it whole. CEF's default
/// autoresizing is switched off because layout is driven explicitly from here and
/// two systems moving one view fight.
pub fn set_child_frame(child: NativeHandle, width: f64, height: f64) {
    let view = child as *mut AnyObject;
    if view.is_null() {
        return;
    }
    let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(width, height));
    // SAFETY: `child` is the live NSView `BrowserHost::window_handle` returned.
    unsafe {
        let _: () = msg_send![&*view, setAutoresizingMask: 0usize];
        let _: () = msg_send![&*view, setFrame: frame];
    }
}

/// Put a pane's view at `b` (top-left origin, points) inside a parent of height
/// `parent_height`.
///
/// The view is anchored to the parent's **top** (`NSViewMinYMargin`, a flexible
/// bottom margin): AppKit's origin is bottom-left, so a window resize would
/// otherwise slide every pane by the height change until the page's next bounds
/// push, which arrives a frame later.
pub fn place_child(child: NativeHandle, parent_height: f64, b: Bounds) {
    let view = child as *mut AnyObject;
    if view.is_null() {
        return;
    }
    let f = native_frame(b, parent_height);
    let frame = NSRect::new(
        NSPoint::new(f.x, f.y_from_bottom),
        NSSize::new(f.width, f.height),
    );
    // SAFETY: `child` is the live NSView `BrowserHost::window_handle` returned.
    unsafe {
        let _: () = msg_send![&*view, setAutoresizingMask: 8usize];
        let _: () = msg_send![&*view, setFrame: frame];
    }
}

/// Show or hide a pane's view. Hiding keeps its process and page alive; it is what
/// lets the page paint a still over the spot while a menu is open.
pub fn set_child_visible(child: NativeHandle, visible: bool) {
    let view = child as *mut AnyObject;
    if view.is_null() {
        return;
    }
    // SAFETY: as `place_child`.
    unsafe {
        let _: () = msg_send![&*view, setHidden: !visible];
    }
}

/// Round a pane's corners. CEF cannot clip a windowed browser to a radius, but its
/// view is layer-backed, so the layer's own `cornerRadius` with `masksToBounds`
/// clips what the compositor draws into it. Zero turns the mask off, which also
/// keeps the layer from costing an offscreen pass for an unrounded pane.
pub fn set_child_radius(child: NativeHandle, radius: f64) {
    let view = child as *mut AnyObject;
    if view.is_null() {
        return;
    }
    // SAFETY: as `place_child`; the layer is nil only before `setWantsLayer:`,
    // which is called first.
    unsafe {
        let _: () = msg_send![&*view, setWantsLayer: true];
        let layer: *mut AnyObject = msg_send![&*view, layer];
        if layer.is_null() {
            return;
        }
        let _: () = msg_send![&*layer, setCornerRadius: radius];
        let _: () = msg_send![&*layer, setMasksToBounds: radius > 0.0];
    }
}

/// Remove a browser's view from its parent. Called from `do_close`: a windowed
/// browser otherwise closes the *top-level window it lives in*, which is GPUI's,
/// and returning `1` from `do_close` means we own the teardown. Removing the view
/// lets it deallocate, which is what lets CEF finish and call `on_before_close`.
pub fn detach_child(child: NativeHandle) {
    let view = child as *mut AnyObject;
    if view.is_null() {
        return;
    }
    // SAFETY: as above.
    unsafe {
        let _: () = msg_send![&*view, removeFromSuperview];
    }
}

/// Leave NSApp's run loop so `gpui::Application::run` returns.
///
/// `stop:` only takes effect once the loop processes another event, hence the
/// dummy `NSApplicationDefined` event posted after it. `cef::shutdown()` then runs
/// in `main`, after `run` has returned, as `cefclient` does.
pub fn stop_app_loop(_cx: &mut gpui::App) {
    // SAFETY: plain AppKit calls on the shared application, on the main thread.
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![&*app, stop: std::ptr::null_mut::<AnyObject>()];
        let event: *mut AnyObject = msg_send![class!(NSEvent),
            otherEventWithType: 15usize,
            location: NSPoint::new(0.0, 0.0),
            modifierFlags: 0usize,
            timestamp: 0.0f64,
            windowNumber: 0isize,
            context: std::ptr::null_mut::<AnyObject>(),
            subtype: 0i16,
            data1: 0isize,
            data2: 0isize];
        let _: () = msg_send![&*app, postEvent: event, atStart: true];
    }
}

/// Close every NSWindow the app still has. Returns how many there were.
pub fn close_all_windows() -> usize {
    // SAFETY: AppKit calls on the main thread; the array is iterated from the end
    // because closing removes the window from `windows`.
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let windows: *mut AnyObject = msg_send![&*app, windows];
        let count: usize = msg_send![&*windows, count];
        for i in (0..count).rev() {
            let window: *mut AnyObject = msg_send![&*windows, objectAtIndex: i];
            let _: () = msg_send![&*window, close];
        }
        count
    }
}
