//! macOS: AppKit and UserNotifications. Main thread only unless a function says
//! otherwise.
//!
//! AppKit's origin is the bottom-left of the primary screen and everything the
//! shell reasons about (`window_state`, GPUI, the page) is top-left, so every
//! rectangle and point that crosses this boundary is flipped here, once, by the
//! primary screen's height. That is the one conversion a second monitor above or
//! below the primary does not change.

use std::sync::Mutex;

use block2::{DynBlock, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, ProtocolObject};
use objc2::{MainThreadMarker, MainThreadOnly, class, define_class, msg_send};
use objc2_foundation::{NSError, NSObject, NSObjectProtocol, NSPoint, NSRect, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotification,
    UNNotificationPresentationOptions, UNNotificationRequest, UNNotificationResponse,
    UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};
use veld_desktop_core::drag_region::{DoubleClickAction, double_click_action};
use veld_desktop_core::window_state::{Bounds, Display, Point};

use super::{NotifyTarget, PointerKind, PressAction, TrayAction, TrayEntry};
use crate::commands::{self, Command};
use crate::platform::Parent;

fn ns(s: &str) -> Retained<NSString> {
    NSString::from_str(s)
}

// ---------------------------------------------------------------------------
// Geometry
// ---------------------------------------------------------------------------

/// The primary screen's height: the one number the bottom-left to top-left flip
/// needs. The primary screen is the first of `NSScreen.screens` (the one with the
/// menu bar), whatever the user's arrangement.
fn primary_height() -> f64 {
    // SAFETY: AppKit class calls on the main thread; the array is checked before
    // it is indexed.
    unsafe {
        let screens: *mut AnyObject = msg_send![class!(NSScreen), screens];
        if screens.is_null() {
            return 0.0;
        }
        let count: usize = msg_send![&*screens, count];
        if count == 0 {
            return 0.0;
        }
        let first: *mut AnyObject = msg_send![&*screens, objectAtIndex: 0usize];
        let frame: NSRect = msg_send![&*first, frame];
        frame.size.height
    }
}

fn top_left(rect: NSRect, primary_h: f64) -> Bounds {
    Bounds::new(
        rect.origin.x.round() as i32,
        (primary_h - (rect.origin.y + rect.size.height)).round() as i32,
        rect.size.width.round() as i32,
        rect.size.height.round() as i32,
    )
}

/// The pointer on screen, top-left origin, in DIP. `NSEvent.mouseLocation` is
/// global and needs no window, which is why the cross-window drag can poll it.
pub fn cursor_position() -> Point {
    // SAFETY: a class call returning a plain struct.
    let p: NSPoint = unsafe { msg_send![class!(NSEvent), mouseLocation] };
    Point {
        x: p.x.round() as i32,
        y: (primary_height() - p.y).round() as i32,
    }
}

/// Every display's work area (the screen less the menu bar and Dock).
pub fn displays() -> Vec<Display> {
    let primary_h = primary_height();
    // SAFETY: as `primary_height`; each element is a live NSScreen.
    unsafe {
        let screens: *mut AnyObject = msg_send![class!(NSScreen), screens];
        if screens.is_null() {
            return Vec::new();
        }
        let count: usize = msg_send![&*screens, count];
        (0..count)
            .map(|i| {
                let screen: *mut AnyObject = msg_send![&*screens, objectAtIndex: i];
                let visible: NSRect = msg_send![&*screen, visibleFrame];
                Display {
                    work_area: top_left(visible, primary_h),
                    primary: i == 0,
                }
            })
            .collect()
    }
}

fn window_of(parent: Parent) -> *mut AnyObject {
    // SAFETY: `parent` is the retained content view of a GPUI window.
    unsafe { msg_send![&*parent.0, window] }
}

/// The window's frame on screen.
pub fn window_frame(parent: Parent) -> Option<Bounds> {
    let window = window_of(parent);
    if window.is_null() {
        return None;
    }
    // SAFETY: `window` was just read off a live view.
    let frame: NSRect = unsafe { msg_send![&*window, frame] };
    Some(top_left(frame, primary_height()))
}

/// The content view's rect on screen: where the page's origin is, which a native
/// title bar (a detached window has one) pushes down. Drag positions are reported
/// relative to this.
pub fn content_frame(parent: Parent) -> Option<Bounds> {
    let window = window_of(parent);
    if window.is_null() {
        return None;
    }
    // SAFETY: as `window_frame`.
    unsafe {
        let bounds: NSRect = msg_send![&*parent.0, bounds];
        let in_window: NSRect =
            msg_send![&*parent.0, convertRect: bounds, toView: std::ptr::null::<AnyObject>()];
        let on_screen: NSRect = msg_send![&*window, convertRectToScreen: in_window];
        Some(top_left(on_screen, primary_height()))
    }
}

/// Whether the window is miniaturised or hidden: a window you cannot see must not
/// swallow a drop, and its bounds are still its restore bounds.
pub fn window_hidden(parent: Parent) -> bool {
    let window = window_of(parent);
    if window.is_null() {
        return true;
    }
    // SAFETY: as `window_frame`.
    unsafe {
        let mini: Bool = msg_send![&*window, isMiniaturized];
        let visible: Bool = msg_send![&*window, isVisible];
        mini.as_bool() || !visible.as_bool()
    }
}

// ---------------------------------------------------------------------------
// Traffic lights
// ---------------------------------------------------------------------------

/// Put the traffic lights `x` points from the left and `y` points from the top of
/// the title bar.
///
/// GPUI places them once, at window creation, from its own options, and has no call
/// to move them; the page's zoom moves the top bar they sit beside, so this
/// repeats GPUI's own arithmetic (its `move_traffic_light`) for a position that
/// follows the zoom. Idempotent, so it can be re-applied whenever GPUI's resize
/// handling has put them back.
pub fn set_traffic_lights(parent: Parent, x: f64, y: f64) {
    let window = window_of(parent);
    if window.is_null() {
        return;
    }
    // SAFETY: `window` is live; the buttons are nil only in a window without them,
    // which is checked.
    unsafe {
        let frame: NSRect = msg_send![&*window, frame];
        let layout: NSRect = msg_send![&*window, contentLayoutRect];
        let titlebar = frame.size.height - layout.size.height;
        let close: *mut AnyObject = msg_send![&*window, standardWindowButton: 0usize];
        let mini: *mut AnyObject = msg_send![&*window, standardWindowButton: 1usize];
        let zoom: *mut AnyObject = msg_send![&*window, standardWindowButton: 2usize];
        if close.is_null() || mini.is_null() || zoom.is_null() {
            return;
        }
        let close_frame: NSRect = msg_send![&*close, frame];
        let mini_frame: NSRect = msg_send![&*mini, frame];
        let spacing = mini_frame.origin.x - close_frame.origin.x;
        let oy = titlebar - y - close_frame.size.height;
        for (i, button) in [close, mini, zoom].into_iter().enumerate() {
            let origin = NSPoint::new(x + spacing * i as f64, oy);
            let _: () = msg_send![&*button, setFrameOrigin: origin];
        }
    }
}

// ---------------------------------------------------------------------------
// Window actions the page-drawn title bar needs
// ---------------------------------------------------------------------------

/// The user's title-bar double-click preference, from the global defaults domain.
fn double_click_pref() -> Option<String> {
    // SAFETY: `NSUserDefaults` calls with live strings.
    unsafe {
        let defaults: *mut AnyObject = msg_send![class!(NSUserDefaults), standardUserDefaults];
        let value: *mut AnyObject =
            msg_send![&*defaults, stringForKey: &*ns("AppleActionOnDoubleClick")];
        if value.is_null() {
            return None;
        }
        let utf8: *const std::ffi::c_char = msg_send![&*value, UTF8String];
        (!utf8.is_null()).then(|| {
            std::ffi::CStr::from_ptr(utf8)
                .to_string_lossy()
                .into_owned()
        })
    }
}

/// Which window each mouse-down is for. Keyed by the content view's address (a
/// plain number, so the table can sit behind a lock), valued by the shell's id.
static WINDOWS: Mutex<Vec<(usize, u64)>> = Mutex::new(Vec::new());

/// Tell the drag monitor that `parent` is window `id`.
pub fn register_window(parent: Parent, id: u64) {
    if let Ok(mut windows) = WINDOWS.lock() {
        windows.push((parent.0 as usize, id));
    }
}

pub fn unregister_window(id: u64) {
    if let Ok(mut windows) = WINDOWS.lock() {
        windows.retain(|(_, w)| *w != id);
    }
}

fn window_for_view(view: usize) -> Option<u64> {
    WINDOWS
        .lock()
        .ok()
        .and_then(|w| w.iter().find(|(v, _)| *v == view).map(|(_, id)| *id))
}

/// Zoom (the green light's action) or miniaturise `parent`'s window.
pub fn zoom_window(parent: Parent) {
    let window = window_of(parent);
    if !window.is_null() {
        // SAFETY: a live window.
        unsafe {
            let _: () = msg_send![&*window, zoom: std::ptr::null::<AnyObject>()];
        }
    }
}

pub fn miniaturize_window(parent: Parent) {
    let window = window_of(parent);
    if !window.is_null() {
        // SAFETY: a live window.
        unsafe {
            let _: () = msg_send![&*window, miniaturize: std::ptr::null::<AnyObject>()];
        }
    }
}

/// Install the local mouse-down monitor, once.
///
/// A page that draws its own title bar marks the parts that move the window with
/// `-webkit-app-region: drag`, and Chromium's own handling of those regions is
/// not there in a CEF child view, so the shell does it: a left mouse-down inside a
/// drag region and outside every no-drag one starts `performWindowDragWithEvent:`,
/// and a double-click does what the user's setting says a title-bar double-click
/// does. `decide` answers for one press; the monitor swallows what it handles so
/// the page never sees a click it would read as one on a control.
pub fn install_drag_monitor(decide: fn(u64, f64, f64, bool) -> PressAction) {
    static INSTALLED: Mutex<bool> = Mutex::new(false);
    let Ok(mut installed) = INSTALLED.lock() else {
        return;
    };
    if *installed {
        return;
    }
    *installed = true;

    let handler = RcBlock::new(move |event: *mut AnyObject| -> *mut AnyObject {
        // SAFETY: AppKit hands the monitor a live event, on the main thread.
        unsafe {
            let window: *mut AnyObject = msg_send![&*event, window];
            if window.is_null() {
                return event;
            }
            let view: *mut AnyObject = msg_send![&*window, contentView];
            let Some(id) = window_for_view(view as usize) else {
                return event;
            };
            let loc: NSPoint = msg_send![&*event, locationInWindow];
            let p: NSPoint =
                msg_send![&*view, convertPoint: loc, fromView: std::ptr::null::<AnyObject>()];
            let bounds: NSRect = msg_send![&*view, bounds];
            let clicks: isize = msg_send![&*event, clickCount];
            match decide(id, p.x, bounds.size.height - p.y, clicks >= 2) {
                PressAction::Pass => event,
                PressAction::Drag => {
                    let _: () = msg_send![&*window, performWindowDragWithEvent: &*event];
                    std::ptr::null_mut()
                }
                PressAction::Zoom => {
                    let _: () = msg_send![&*window, zoom: std::ptr::null::<AnyObject>()];
                    std::ptr::null_mut()
                }
                PressAction::Minimize => {
                    let _: () = msg_send![&*window, miniaturize: std::ptr::null::<AnyObject>()];
                    std::ptr::null_mut()
                }
                PressAction::Swallow => std::ptr::null_mut(),
            }
        }
    });
    // NSEventMaskLeftMouseDown is 1 << NSEventTypeLeftMouseDown (1).
    // SAFETY: the monitor and its block live for the life of the process.
    unsafe {
        let monitor: *mut AnyObject = msg_send![class!(NSEvent),
            addLocalMonitorForEventsMatchingMask: 1u64 << 1,
            handler: &*handler];
        let _ = monitor;
    }
    std::mem::forget(handler);
}

/// Report the pointer's moves and releases in every shell window, once.
///
/// A pane's page is a native view of its own that owns the pointer inside its
/// rect, so a drag the app page started (a screen-edge resize) goes quiet where it
/// crosses one. While the page has armed forwarding (`veldDesktop.browser.drag`) it
/// asks for the pointer back, and this is where it comes from: a local monitor sees
/// every event the app is sent, before any view does. `forward` gets the window,
/// the kind, and the position in the content view's points with a top-left origin.
/// The events pass through untouched.
pub fn install_pointer_monitor(forward: fn(u64, PointerKind, f64, f64)) {
    static INSTALLED: Mutex<bool> = Mutex::new(false);
    let Ok(mut installed) = INSTALLED.lock() else {
        return;
    };
    if *installed {
        return;
    }
    *installed = true;

    let handler = RcBlock::new(move |event: *mut AnyObject| -> *mut AnyObject {
        // SAFETY: AppKit hands the monitor a live event, on the main thread.
        unsafe {
            let event_type: usize = msg_send![&*event, type];
            let kind = match event_type {
                2usize => PointerKind::Up,
                5usize | 6usize => PointerKind::Move,
                _ => return event,
            };
            let window: *mut AnyObject = msg_send![&*event, window];
            if window.is_null() {
                return event;
            }
            let view: *mut AnyObject = msg_send![&*window, contentView];
            let Some(id) = window_for_view(view as usize) else {
                return event;
            };
            let loc: NSPoint = msg_send![&*event, locationInWindow];
            let p: NSPoint =
                msg_send![&*view, convertPoint: loc, fromView: std::ptr::null::<AnyObject>()];
            let bounds: NSRect = msg_send![&*view, bounds];
            forward(id, kind, p.x, bounds.size.height - p.y);
        }
        event
    });
    // NSEventMask: LeftMouseUp (2), MouseMoved (5), LeftMouseDragged (6).
    // SAFETY: the monitor and its block live for the life of the process.
    unsafe {
        let mask = (1u64 << 2) | (1u64 << 5) | (1u64 << 6);
        let monitor: *mut AnyObject = msg_send![class!(NSEvent),
            addLocalMonitorForEventsMatchingMask: mask,
            handler: &*handler];
        let _ = monitor;
    }
    std::mem::forget(handler);
}

/// What a double-click on the bar should do, from the user's setting.
pub fn double_click_press() -> PressAction {
    match double_click_action(double_click_pref().as_deref()) {
        DoubleClickAction::Zoom => PressAction::Zoom,
        DoubleClickAction::Minimize => PressAction::Minimize,
        DoubleClickAction::Nothing => PressAction::Swallow,
    }
}

// ---------------------------------------------------------------------------
// Dock and bundle
// ---------------------------------------------------------------------------

/// Set the Dock badge. `""` clears it.
pub fn set_dock_badge(text: &str) {
    // SAFETY: `NSApp.dockTile` on the main thread; nil clears the label.
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let tile: *mut AnyObject = msg_send![&*app, dockTile];
        if text.is_empty() {
            let _: () = msg_send![&*tile, setBadgeLabel: std::ptr::null::<AnyObject>()];
        } else {
            let _: () = msg_send![&*tile, setBadgeLabel: &*ns(text)];
        }
    }
}

/// Bring a window forward the way a click on it would: out of the Dock if it was
/// miniaturised, to the front, and key. GPUI's `activate_window` is only the last
/// of these, which leaves a miniaturised window where it was.
pub fn raise_window(parent: Parent) {
    let window = window_of(parent);
    if window.is_null() {
        return;
    }
    // SAFETY: a live window.
    unsafe {
        let mini: Bool = msg_send![&*window, isMiniaturized];
        if mini.as_bool() {
            let _: () = msg_send![&*window, deminiaturize: std::ptr::null::<AnyObject>()];
        }
        let _: () = msg_send![&*window, makeKeyAndOrderFront: std::ptr::null::<AnyObject>()];
    }
}

/// Whether the Dock exists to badge: always on macOS.
pub const HAS_DOCK: bool = true;

fn main_bundle() -> *mut AnyObject {
    // SAFETY: a class call.
    unsafe { msg_send![class!(NSBundle), mainBundle] }
}

/// The bundle's identifier, `None` when this is a bare binary (a `cargo run`),
/// which is also when UserNotifications must not be touched: it throws without a
/// bundle.
pub fn bundle_identifier() -> Option<String> {
    // SAFETY: the main bundle is always present; the string is checked for nil.
    unsafe {
        let id: *mut AnyObject = msg_send![&*main_bundle(), bundleIdentifier];
        if id.is_null() {
            return None;
        }
        let utf8: *const std::ffi::c_char = msg_send![&*id, UTF8String];
        (!utf8.is_null()).then(|| {
            std::ffi::CStr::from_ptr(utf8)
                .to_string_lossy()
                .into_owned()
        })
    }
}

/// `CFBundleShortVersionString`, which the bundle script writes from the version
/// the rest of the repo ships: the app's version, for the skew check.
pub fn bundle_version() -> Option<String> {
    // SAFETY: as `bundle_identifier`.
    unsafe {
        let value: *mut AnyObject = msg_send![&*main_bundle(), objectForInfoDictionaryKey: &*ns("CFBundleShortVersionString")];
        if value.is_null() {
            return None;
        }
        let utf8: *const std::ffi::c_char = msg_send![&*value, UTF8String];
        (!utf8.is_null()).then(|| {
            std::ffi::CStr::from_ptr(utf8)
                .to_string_lossy()
                .into_owned()
        })
    }
}

// ---------------------------------------------------------------------------
// Notifications
// ---------------------------------------------------------------------------

define_class!(
    /// Shows a notification while the app is frontmost (UserNotifications does not
    /// by default; a terminal's OSC 9 is exactly when the app is in front) and hears
    /// the click.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "VeldNotificationDelegate"]
    struct NotificationDelegate;

    unsafe impl NSObjectProtocol for NotificationDelegate {}

    unsafe impl UNUserNotificationCenterDelegate for NotificationDelegate {
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _center: &UNUserNotificationCenter,
            _notification: &UNNotification,
            handler: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            handler
                .call((UNNotificationPresentationOptions::Banner
                    | UNNotificationPresentationOptions::List,));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(
            &self,
            _center: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            handler: &DynBlock<dyn Fn()>,
        ) {
            let id = response.notification().request().identifier().to_string();
            if let Some(target) = decode_target(&id) {
                commands::send(Command::NotifyClick(target));
            }
            handler.call(());
        }
    }
);

/// The identifier carries the click's payload (`<n>:<json>`): a notification has
/// no slot for one that survives the round trip through the system, and the
/// identifier does.
fn decode_target(identifier: &str) -> Option<NotifyTarget> {
    let (_, json) = identifier.split_once(':')?;
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    Some(NotifyTarget {
        window_id: v.get("w")?.as_u64()?,
        worktree_id: v.get("t").and_then(serde_json::Value::as_u64),
        session_id: v.get("s")?.as_str()?.to_owned(),
    })
}

fn encode_target(seq: u64, target: Option<&NotifyTarget>) -> String {
    let json = target.map_or(
        serde_json::Value::Null,
        |t| serde_json::json!({ "w": t.window_id, "t": t.worktree_id, "s": t.session_id }),
    );
    format!("{seq}:{json}")
}

thread_local! {
    static DELEGATE: std::cell::RefCell<Option<Retained<NotificationDelegate>>> =
        const { std::cell::RefCell::new(None) };
}

/// Show a native notification: silent (a terminal that rings its own bell does
/// not need the system to as well), and carrying `target` for the click.
///
/// Returns whether it was handed to the system. `false` for a bare binary with no
/// bundle (UserNotifications throws without one) and when the user has not allowed
/// notifications for the app, which the first call asks about.
pub fn notify(title: &str, body: &str, target: Option<&NotifyTarget>) -> bool {
    if bundle_identifier().is_none() {
        eprintln!("[veld] cannot show a notification: this is not running from an app bundle");
        return false;
    }
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    static SEQ: Mutex<u64> = Mutex::new(0);
    let seq = SEQ.lock().map_or(0, |mut s| {
        *s += 1;
        *s
    });
    // SAFETY: UserNotifications calls on the main thread, from a bundle.
    unsafe {
        let center = UNUserNotificationCenter::currentNotificationCenter();
        DELEGATE.with(|d| {
            let mut d = d.borrow_mut();
            if d.is_none() {
                let this = mtm.alloc::<NotificationDelegate>();
                let delegate: Retained<NotificationDelegate> =
                    msg_send![super(this.set_ivars(())), init];
                center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
                // The first call is also the first the system hears of the app: ask
                // for permission to show banners. Later calls find it settled.
                let done = RcBlock::new(|_granted: Bool, _error: *mut NSError| {});
                center.requestAuthorizationWithOptions_completionHandler(
                    UNAuthorizationOptions::Alert,
                    &done,
                );
                *d = Some(delegate);
            }
        });
        let content = UNMutableNotificationContent::new();
        content.setTitle(&ns(title));
        content.setBody(&ns(body));
        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
            &ns(&encode_target(seq, target)),
            &content,
            None,
        );
        let failed = RcBlock::new(|error: *mut NSError| {
            if !error.is_null() {
                eprintln!(
                    "[veld] macOS refused to display a notification: grant this app notification permission in System Settings, and check Do Not Disturb / Focus."
                );
            }
        });
        center.addNotificationRequest_withCompletionHandler(&request, Some(&failed));
    }
    true
}

// ---------------------------------------------------------------------------
// Menu-bar icon
// ---------------------------------------------------------------------------

mod tray_icon_mac {
    use std::cell::RefCell;

    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

    use super::{TrayAction, TrayEntry};
    use crate::commands::{self, Command};

    thread_local! {
        pub static TRAY: RefCell<Option<TrayIcon>> = const { RefCell::new(None) };
        /// Row id -> what it does, rebuilt with the menu.
        static ACTIONS: RefCell<Vec<TrayAction>> = const { RefCell::new(Vec::new()) };
    }

    /// The veld mark as a template image: macOS tints a `Template` icon for the
    /// current menu bar, the only way one asset stays legible in light and dark.
    const ICON_2X: &[u8] = include_bytes!("../../../../desktop/assets/trayTemplate@2x.png");

    /// Decode the embedded PNG to RGBA, or plot the fallback "v" (a packaging slip
    /// should cost the icon's looks, not the icon).
    fn icon() -> Option<Icon> {
        let decoded = (|| {
            let mut decoder = png::Decoder::new(std::io::Cursor::new(ICON_2X));
            decoder.set_transformations(png::Transformations::EXPAND);
            let mut reader = decoder.read_info().ok()?;
            let mut buf = vec![0; reader.output_buffer_size()?];
            let info = reader.next_frame(&mut buf).ok()?;
            let data = &buf[..info.buffer_size()];
            let rgba: Vec<u8> = match info.color_type {
                png::ColorType::Rgba => data.to_vec(),
                png::ColorType::Rgb => data
                    .chunks_exact(3)
                    .flat_map(|p| [p[0], p[1], p[2], 255])
                    .collect(),
                png::ColorType::GrayscaleAlpha => data
                    .chunks_exact(2)
                    .flat_map(|p| [p[0], p[0], p[0], p[1]])
                    .collect(),
                png::ColorType::Grayscale => data.iter().flat_map(|g| [*g, *g, *g, 255]).collect(),
                png::ColorType::Indexed => return None,
            };
            Icon::from_rgba(rgba, info.width, info.height).ok()
        })();
        decoded.or_else(fallback_icon)
    }

    /// A 16x16 template plotted by hand: a 1-bit "v".
    fn fallback_icon() -> Option<Icon> {
        let size = 16usize;
        let mut rgba = vec![0u8; size * size * 4];
        let mut set = |x: usize, y: usize| {
            let i = (y * size + x) * 4;
            rgba[i + 3] = 255;
        };
        for s in 0..7 {
            set(3 + s, 4 + s);
            set(4 + s, 4 + s);
            set(12 - s, 4 + s);
            set(11 - s, 4 + s);
        }
        Icon::from_rgba(rgba, size as u32, size as u32).ok()
    }

    pub fn present() -> bool {
        TRAY.with(|t| t.borrow().is_some())
    }

    pub fn create() {
        if present() {
            return;
        }
        let Some(icon) = icon() else { return };
        MenuEvent::set_event_handler(Some(|event: MenuEvent| {
            let index = event.id.0.parse::<usize>().ok();
            let action = index.and_then(|i| ACTIONS.with(|a| a.borrow().get(i).copied()));
            match action {
                Some(TrayAction::FocusPrimary) => commands::send(Command::FocusPrimary),
                Some(TrayAction::NewWindow) => commands::send(Command::NewWindow {
                    repo_root: None,
                    worktree_id: None,
                }),
                Some(TrayAction::Quit) => commands::send(Command::Quit),
                Some(TrayAction::None) | None => {}
            }
        }));
        let built = TrayIconBuilder::new()
            .with_icon(icon)
            .with_icon_as_template(true)
            .with_tooltip("Veld")
            .build();
        match built {
            Ok(tray) => TRAY.with(|t| *t.borrow_mut() = Some(tray)),
            Err(err) => eprintln!("[veld] cannot create the menu-bar icon: {err}"),
        }
    }

    pub fn destroy() {
        TRAY.with(|t| *t.borrow_mut() = None);
        ACTIONS.with(|a| a.borrow_mut().clear());
    }

    /// Replace the menu. A no-op when the icon is gone by now: the menu was built
    /// across an await, and a destroy that landed meanwhile must win.
    pub fn set_menu(entries: &[TrayEntry]) {
        TRAY.with(|t| {
            let t = t.borrow();
            let Some(tray) = t.as_ref() else { return };
            let menu = Menu::new();
            let mut actions = Vec::new();
            for entry in entries {
                match entry {
                    TrayEntry::Separator => {
                        let _ = menu.append(&PredefinedMenuItem::separator());
                    }
                    TrayEntry::Item {
                        action,
                        label,
                        enabled,
                    } => {
                        let item =
                            MenuItem::with_id(actions.len().to_string(), label, *enabled, None);
                        actions.push(*action);
                        let _ = menu.append(&item);
                    }
                }
            }
            ACTIONS.with(|a| *a.borrow_mut() = actions);
            tray.set_menu(Some(Box::new(menu)));
        });
    }
}

/// Whether the menu-bar icon exists.
pub fn tray_present() -> bool {
    tray_icon_mac::present()
}

pub fn tray_create() {
    tray_icon_mac::create();
}

pub fn tray_destroy() {
    tray_icon_mac::destroy();
}

pub fn tray_set_menu(entries: &[TrayEntry]) {
    tray_icon_mac::set_menu(entries);
}

// ---------------------------------------------------------------------------
// Key events
// ---------------------------------------------------------------------------

/// NSEventTypeKeyDown.
const NS_KEY_DOWN: usize = 10;

/// The timestamp of `event` (an `NSEvent*`) as bits, when it is a key-down.
fn stamp_of(event: *mut AnyObject) -> Option<u64> {
    if event.is_null() {
        return None;
    }
    // SAFETY: a non-null NSEvent that AppKit or CEF handed to a handler that is
    // still running, so it is alive for this call.
    unsafe {
        let kind: usize = msg_send![&*event, type];
        if kind != NS_KEY_DOWN {
            return None;
        }
        let at: f64 = msg_send![&*event, timestamp];
        Some(at.to_bits())
    }
}

/// The identity of the key event CEF reports in `on_pre_key_event` (`os_event` is
/// the `NSEvent*`), for the chord dedupe.
pub fn key_event_stamp(os_event: *mut u8) -> Option<u64> {
    stamp_of(os_event.cast())
}

/// The identity of the key-down AppKit is dispatching right now, which is the
/// event that triggered a menu key equivalent. `None` when the menu item was
/// clicked (the current event is then a mouse event).
pub fn current_key_stamp() -> Option<u64> {
    // SAFETY: class calls on the main thread; `currentEvent` is nil or a live event.
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        if app.is_null() {
            return None;
        }
        let event: *mut AnyObject = msg_send![&*app, currentEvent];
        stamp_of(event)
    }
}
