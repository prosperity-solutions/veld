//! Pure window-registry logic: slot naming, the persisted window list, which
//! suffix the next window gets, and the geometry and routing rules of
//! multi-window drag and drop.
//!
//! Its own module, free of any window system, for the same reason `validate` is
//! one: the interesting failures here are arithmetic and parsing (a suffix that
//! collides, a stored list that no longer parses), and they can only be tested
//! without a GUI. The native shell holds everything that needs a real window.
//!
//! Everything that the Electron shell took from `BrowserWindow` or `screen` is
//! plain data here: display work areas, window rectangles, the cursor point and
//! the stacking order are inputs.
//!
//! The persisted file (`windows.json`) keeps the exact JSON shape the Electron
//! app wrote, so a file from either shell stays readable by the other:
//!
//! ```json
//! { "<slotBase>": [ { "suffix": null, "kind": "main", "origin": null,
//!                     "worktreeId": null, "repoRoot": null, "bounds": null } ],
//!   "lastMainBounds": { "x": 0, "y": 0, "width": 1280, "height": 800 } }
//! ```

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsString;
use std::io;
use std::path::Path;

use serde::Serialize;
use serde_json::Value;
use serde_json::value::{RawValue, to_raw_value};

/// How many windows one app may have open at once.
///
/// Not a resource limit: it is the backstop on a detach that goes wrong. Detach
/// opens a window from a renderer request, so a loop in the page (or a stuck
/// `dragend`) turns into windows until the machine gives up. Each one also costs
/// a renderer process and its own budget of 16 embedded views, so the ceiling is
/// real either way. Eight is past what a two-monitor desk uses.
pub const MAX_WINDOWS: usize = 8;

/// Minimum a window may be restored at, so a stored 1x1 rect cannot render the
/// app unusable and unresizable-in-practice.
pub const MIN_BOUND_PX: i32 = 200;
pub const MAX_BOUND_PX: i32 = 20000;

// ---------------------------------------------------------------------------
// JavaScript number semantics
// ---------------------------------------------------------------------------
//
// The persisted file and the renderer's IPC payloads were validated with JS's
// `Number(x)` and `Math.round`. Reproducing both keeps files written by the old
// shell parsing identically, which is the point of the port.

/// `Math.round`: half rounds toward positive infinity (Rust's `f64::round` rounds
/// half away from zero, which differs for negative `.5`).
pub fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}

/// JS `Number(value)` over a JSON value: strings are parsed (empty is 0), `null`
/// is 0, booleans are 0/1, a one-element array is its element, and everything
/// else is NaN.
pub fn js_number(value: &Value) -> f64 {
    match value {
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::String(s) => js_string_to_number(s),
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::Null => 0.0,
        Value::Array(items) => match items.as_slice() {
            [] => 0.0,
            [Value::Null] => 0.0,
            [Value::Bool(_) | Value::Object(_)] => f64::NAN,
            [one] => js_number(one),
            _ => f64::NAN,
        },
        Value::Object(_) => f64::NAN,
    }
}

fn js_string_to_number(s: &str) -> f64 {
    let s = s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    if s.is_empty() {
        return 0.0;
    }
    match s {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    for (prefix, radix) in [
        ("0x", 16),
        ("0X", 16),
        ("0o", 8),
        ("0O", 8),
        ("0b", 2),
        ("0B", 2),
    ] {
        if let Some(digits) = s.strip_prefix(prefix) {
            return u64::from_str_radix(digits, radix).map_or(f64::NAN, |n| n as f64);
        }
    }
    // Rust also accepts `inf`, `nan` and `infinity`; JS does not.
    if s.chars()
        .any(|c| c.is_ascii_alphabetic() && c != 'e' && c != 'E')
    {
        return f64::NAN;
    }
    s.parse::<f64>().unwrap_or(f64::NAN)
}

// ---------------------------------------------------------------------------
// Geometry
// ---------------------------------------------------------------------------

/// A window or display rectangle in device-independent pixels, top-left origin.
/// Integers, because that is what the persisted file holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Bounds {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Bounds {
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Whether a point is inside, inclusive on both edges (`x <= px <= x + w`).
    pub fn contains_inclusive(&self, p: Point) -> bool {
        p.x >= self.x && p.x <= self.x + self.width && p.y >= self.y && p.y <= self.y + self.height
    }

    /// The same range checks [`safe_bounds`] applies to a raw rect, for a rect
    /// that is already typed.
    pub fn validated(self) -> Option<Self> {
        if self.width < MIN_BOUND_PX || self.height < MIN_BOUND_PX {
            return None;
        }
        if self.width > MAX_BOUND_PX || self.height > MAX_BOUND_PX {
            return None;
        }
        if self.x.abs() > MAX_BOUND_PX || self.y.abs() > MAX_BOUND_PX {
            return None;
        }
        Some(self)
    }

    fn overlap_area(&self, other: &Bounds) -> i64 {
        let w = (self.x + self.width).min(other.x + other.width) - self.x.max(other.x);
        let h = (self.y + self.height).min(other.y + other.height) - self.y.max(other.y);
        if w > 0 && h > 0 {
            i64::from(w) * i64::from(h)
        } else {
            0
        }
    }

    /// Squared distance between the nearest points of two rectangles (0 when
    /// they touch or overlap).
    fn gap_squared(&self, other: &Bounds) -> i64 {
        let dx = (other.x - (self.x + self.width))
            .max(self.x - (other.x + other.width))
            .max(0);
        let dy = (other.y - (self.y + self.height))
            .max(self.y - (other.y + other.height))
            .max(0);
        i64::from(dx) * i64::from(dx) + i64::from(dy) * i64::from(dy)
    }
}

/// A screen point in device-independent pixels, top-left origin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

/// One display, as far as window placement is concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Display {
    /// The area windows may occupy: the display minus the menu bar, dock and
    /// taskbar.
    pub work_area: Bounds,
    pub primary: bool,
}

/// The display whose work area overlaps `bounds` most; the nearest one when none
/// overlaps (the same answer Electron's `getDisplayMatching` gives).
pub fn display_matching(bounds: &Bounds, displays: &[Display]) -> Option<Display> {
    let top = displays
        .iter()
        .map(|d| d.work_area.overlap_area(bounds))
        .max()?;
    if top > 0 {
        // The first display wins a tie.
        return displays
            .iter()
            .find(|d| d.work_area.overlap_area(bounds) == top)
            .copied();
    }
    displays
        .iter()
        .min_by_key(|d| d.work_area.gap_squared(bounds))
        .copied()
}

/// The display nearest `point` (the one containing it, when one does).
pub fn display_nearest_point(point: Point, displays: &[Display]) -> Option<Display> {
    let at = Bounds::new(point.x, point.y, 0, 0);
    displays
        .iter()
        .min_by_key(|d| d.work_area.gap_squared(&at))
        .copied()
}

fn primary_display(displays: &[Display]) -> Option<Display> {
    displays
        .iter()
        .find(|d| d.primary)
        .or(displays.first())
        .copied()
}

/// Clamp a `width` x `height` window at (`x`, `y`) into `area` so its title bar
/// can never land off-screen, which on macOS is unrecoverable without the Window
/// menu. Without an area (no display information) the position is only rounded.
fn clamp_to_area(x: f64, y: f64, width: f64, height: f64, area: Option<Bounds>) -> Bounds {
    let Some(a) = area else {
        return Bounds::new(
            js_round(x) as i32,
            js_round(y) as i32,
            width as i32,
            height as i32,
        );
    };
    let (ax, ay, aw, ah) = (
        f64::from(a.x),
        f64::from(a.y),
        f64::from(a.width),
        f64::from(a.height),
    );
    let width = width.min(aw);
    let height = height.min(ah);
    Bounds::new(
        js_round(ax.max(x.min(ax + aw - width))) as i32,
        js_round(ay.max(y.min(ay + ah - height))) as i32,
        width as i32,
        height as i32,
    )
}

/// A remembered rect, moved and shrunk to be on a display.
///
/// The display chosen is the one the rect overlaps most, and the size is capped
/// to that display's work area. `None` in, `None` out: nothing remembered is the
/// first-launch case, and the caller falls back to the default size. With no
/// displays reported the rect is returned as it was.
///
/// Applied to `lastMainBounds` only: a restored window keeps its stored bounds
/// as [`safe_bounds`] left them and is left to the OS to rescue if it is
/// off-screen.
pub fn bounds_on_screen(bounds: Option<Bounds>, displays: &[Display]) -> Option<Bounds> {
    let b = bounds?;
    let Some(display) = display_matching(&b, displays) else {
        return Some(b);
    };
    Some(clamp_to_area(
        f64::from(b.x),
        f64::from(b.y),
        f64::from(b.width),
        f64::from(b.height),
        Some(display.work_area),
    ))
}

/// Where the pointer sits inside a freshly detached window: just inside its tab
/// strip, so the pane you dragged is under the cursor when the window appears.
pub const GRAB_X: i32 = 90;
pub const GRAB_Y: i32 = 18;
/// The size a detached window opens at (capped to the work area).
pub const DETACH_WIDTH: i32 = 1000;
pub const DETACH_HEIGHT: i32 = 700;

/// Where a new detached window goes.
///
/// `origin` is the window it was pulled out of (its *normal*, un-maximised
/// bounds), `None` when it is gone. `cursor` is the global pointer position.
///
/// Placed under the pointer on the display it is on, which for this gesture is
/// the whole point: dragging a pane to a second monitor and having the window
/// appear back on the first is the one outcome that makes it useless. The
/// pointer lands just inside the new window's tab strip, the way a tab torn out
/// of a browser does, so the thing you were dragging is under the cursor when it
/// arrives rather than somewhere else on screen. Placing it by the *origin*
/// window was the previous rule, and it was right only while there was no
/// trustworthy drop point to use instead.
///
/// Exactly (0, 0) is treated as "no idea": it is a legal cursor position and also
/// what Wayland reports when it will not say, and being wrong about a real
/// top-left corner costs an offset window, while trusting Wayland's 0,0 would
/// send every detach to the primary display. Then the origin window decides,
/// offset by 48 px down and right and on its display, and with no origin the
/// window is centred on the primary display.
///
/// Clamped to the work area of the display it is going to, so the title bar can
/// never land off-screen.
pub fn detach_bounds(origin: Option<Bounds>, cursor: Point, displays: &[Display]) -> Bounds {
    let known = cursor.x != 0 || cursor.y != 0;
    let display = if known {
        display_nearest_point(cursor, displays)
    } else if let Some(from) = origin {
        display_matching(&from, displays)
    } else {
        primary_display(displays)
    };
    let area = display.map(|d| d.work_area);

    let (w, h) = (f64::from(DETACH_WIDTH), f64::from(DETACH_HEIGHT));
    let centre = |a: Option<Bounds>| match a {
        Some(a) => (
            f64::from(a.x) + (f64::from(a.width) - w) / 2.0,
            f64::from(a.y) + (f64::from(a.height) - h) / 2.0,
        ),
        None => (0.0, 0.0),
    };
    let (x, y) = if known {
        (f64::from(cursor.x - GRAB_X), f64::from(cursor.y - GRAB_Y))
    } else if let Some(from) = origin {
        (f64::from(from.x + 48), f64::from(from.y + 48))
    } else {
        centre(area)
    };
    clamp_to_area(x, y, w, h, area)
}

/// One window as the drag poll sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DragWindow {
    pub id: u64,
    pub minimized: bool,
    pub visible: bool,
    /// The window frame, in screen coordinates.
    pub bounds: Bounds,
    /// The content view's rect in screen coordinates (excludes a native title
    /// bar); drag positions are reported relative to its origin.
    pub content_bounds: Bounds,
}

/// The window a screen point lands on.
///
/// `windows` is ordered **front to back**, so the first hit is the one on top.
/// Pass creation order to reproduce the Electron shell, which had no stacking
/// order and so picked whichever window was created first when two overlapped
/// under the pointer; pass the real z-order (e.g. `NSApp.orderedWindows`) to fix
/// that. Minimized and hidden windows are excluded because their bounds are still
/// their restore bounds, and a window you cannot see swallowing the drop is the
/// worst version of the ambiguity. Edges are inclusive.
pub fn hit_test(point: Point, windows: &[DragWindow]) -> Option<&DragWindow> {
    windows
        .iter()
        .find(|w| !w.minimized && w.visible && w.bounds.contains_inclusive(point))
}

/// What one tick of the drag poll decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DragPoll {
    /// The window now under the pointer, `None` over the source window or over
    /// nothing. This is the new `overId` to store.
    pub over_id: Option<u64>,
    /// The previous window to tell the pointer left, only when the target changed
    /// and that window is still in `windows`.
    pub drag_out_to: Option<u64>,
    /// The window to forward the pointer to and the point in *its content
    /// coordinates* (which is what its DOM works in). `None` when `over_id` is.
    pub drag_over: Option<(u64, Point)>,
}

/// One tick of the cross-window drag poll.
///
/// Only the window *under* the cursor hears about it, and only it. The source is
/// included in the hit test: while the pointer is back over it, its own DOM drag
/// events are doing the job and a forwarded position would fight them, so it is
/// told the pointer left instead (`over_id` is `None`). A consequence worth
/// knowing: if the source is the topmost window under the pointer, a non-source
/// window beneath it is not a target either, which is right with a real z-order.
pub fn poll_drag(
    point: Point,
    windows: &[DragWindow],
    source_id: u64,
    previous_over_id: Option<u64>,
) -> DragPoll {
    let over = hit_test(point, windows);
    let over_id = over.map(|w| w.id).filter(|&id| id != source_id);
    let drag_out_to = previous_over_id
        .filter(|&prev| Some(prev) != over_id && windows.iter().any(|w| w.id == prev));
    let drag_over = over_id.and_then(|id| {
        over.map(|w| {
            (
                id,
                Point {
                    x: point.x - w.content_bounds.x,
                    y: point.y - w.content_bounds.y,
                },
            )
        })
    });
    DragPoll {
        over_id,
        drag_out_to,
        drag_over,
    }
}

// ---------------------------------------------------------------------------
// Slots and suffixes
// ---------------------------------------------------------------------------

/// Whether `value` is a window suffix: `w2`... `w99`.
///
/// Window suffixes become the tail of a layout slot and therefore of a
/// `localStorage` key. The first window has no suffix at all and keeps the bare
/// base (`main` / `dev`), so an app that never opens a second window reads
/// exactly the key it read before slots were per-window: an upgrade must not lose
/// the layout it already had. `w1` is not a suffix for the same reason: accepting
/// both spellings would let two windows sit on two keys for one intended slot.
pub fn is_suffix(value: &str) -> bool {
    let Some(digits) = value.strip_prefix('w') else {
        return false;
    };
    matches!(
        digits.as_bytes(),
        [b'2'..=b'9'] | [b'1'..=b'9', b'0'..=b'9']
    )
}

fn suffix_of(value: &Value) -> Option<String> {
    value.as_str().filter(|s| is_suffix(s)).map(str::to_owned)
}

/// The layout slot a window owns.
///
/// `base` is the per-*process* namespace (`main` when packaged, `dev` otherwise,
/// or a pid-derived fallback when another live process already holds it), and the
/// suffix is what makes it per-window. Both halves are needed: the base keeps a
/// dev run out of the installed app's terminals, and the suffix keeps two windows
/// of one app out of each other's.
pub fn slot_for(base: &str, suffix: Option<&str>) -> String {
    match suffix {
        Some(s) => format!("{base}-{s}"),
        None => base.to_owned(),
    }
}

/// The lowest suffix nobody is using, or `None` when the app is at its ceiling.
///
/// *Lowest*, not next-after-the-highest: closing window 2 and opening another
/// should reuse `w2` rather than march the numbering upward forever, because the
/// suffix ends up in a durable storage key. Reuse plus [`MAX_WINDOWS`] is what
/// bounds `localStorage` here: the set of layout keys one base can ever produce
/// is the eight this can return, so a closed window's abandoned layout is
/// overwritten by the next window rather than accumulating. Nothing prunes those
/// keys, and nothing should: a pruner running in one window would be deleting
/// another window's live layout.
///
/// `taken` holds the suffixes currently in use; `None` is the first window's bare
/// base, which is why the search starts at 2.
pub fn next_suffix(taken: &HashSet<Option<String>>) -> Option<String> {
    (2..=99)
        .map(|n| format!("w{n}"))
        .find(|candidate| !taken.contains(&Some(candidate.clone())))
}

/// Whether another window may be opened. Counts the base window too.
pub fn can_open_another(count: usize) -> bool {
    count < MAX_WINDOWS
}

/// The kinds of window. `Main` is the full `/ide`; `Detached` is a bare dock
/// holding tabs pulled out of another window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum WindowKind {
    Main,
    Detached,
}

/// Whether a suffix is explicit (reopen on that slot, including the bare base)
/// or to be allocated. Never encode "allocate" as an absent suffix: a window
/// reopened on the bare base is an explicit `None`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SuffixChoice {
    Allocate,
    Explicit(Option<String>),
}

// ---------------------------------------------------------------------------
// Pixel arithmetic
// ---------------------------------------------------------------------------

/// The vertical position of a macOS traffic light, centred against the top bar.
///
/// The OS draws the traffic lights at a fixed size while the top bar is CSS and
/// scales with the page's zoom factor, so a light centred on the *unzoomed* bar
/// drifts off the bar's own controls as the page zooms. `zoom` scales the bar's
/// height: a `topbar_height`-pixel CSS bar renders `topbar_height x zoom`
/// device-independent pixels tall, and the light stays centred on that.
///
/// `topbar_height` and `traffic_light_size` mirror `TOPBAR_HEIGHT` (40) and
/// `TRAFFIC_LIGHT_SIZE` (14), and at `zoom = 1` the answer is the pure centred
/// value, deliberately no fudge constant, since the centred 100% position is the
/// correct one (an earlier `- 2` nudge up only compensated for testing at 90%
/// zoom). Below roughly 0.35 zoom the bar is shorter than the light and the answer
/// goes negative; that is a genuine limit of the centring, not something to clamp
/// into a wrong position.
pub fn traffic_light_y(topbar_height: f64, traffic_light_size: f64, zoom: f64) -> i32 {
    js_round((topbar_height * zoom - traffic_light_size) / 2.0) as i32
}

/// The page zoom factor to compute with, from whatever was read or received.
///
/// The factor travels over IPC and sits in a window record that starts unset,
/// and a zero or negative one collapses every box multiplied by it, which looks
/// like a missing view rather than a bad number. 1 is the only safe reading of
/// "we do not know how far this page is zoomed".
pub fn zoom_factor(raw: f64) -> f64 {
    if raw.is_finite() && raw > 0.0 {
        raw
    } else {
        1.0
    }
}

/// [`zoom_factor`] over a loosely typed JSON value, with JS `Number` coercion
/// (`"1.25"` is 1.25, `null` is 1).
pub fn zoom_factor_from_value(raw: &Value) -> f64 {
    zoom_factor(js_number(raw))
}

/// A renderer's CSS-pixel box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CssBox {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// A renderer's CSS-pixel box in the device-independent pixels a native view's
/// bounds are measured in.
///
/// The whole conversion between the two coordinate spaces an embedded browser
/// pane straddles: the page measures its panes in CSS pixels, which page zoom
/// stretches, while a native view's bounds are DIP relative to the window's
/// content view, which it does not. Standard zoom menu items are one keystroke
/// from making the factor anything.
///
/// Here because it is the same arithmetic as [`traffic_light_y`] and, like it,
/// checkable without a window: the failure mode is a view over the wrong region
/// rather than an exception, so it is worth being able to assert the numbers
/// directly. A NaN coordinate becomes 0 (the JS version passed NaN through).
pub fn css_box_to_dip(box_: CssBox, zoom: f64) -> Bounds {
    let factor = zoom_factor(zoom);
    let dip = |v: f64| js_round(v * factor) as i32;
    Bounds::new(dip(box_.x), dip(box_.y), dip(box_.width), dip(box_.height))
}

/// The factor an emulated viewport has to be rendered at inside its native view.
///
/// `scale` is the renderer's own number (`deviceLayout` in `panes/devices.ts`):
/// how far the emulated screen is shrunk to fit the pane, **in CSS pixels**. The
/// view it renders into is sized in DIP by [`css_box_to_dip`], so the same factor
/// has to reach device emulation or the two disagree by exactly the page's zoom:
/// a 402-wide phone in a `/ide` at 150% paints 402 DIP of page into a 603 DIP
/// view, which reads as a device frame two thirds full, and at 80% it paints 402
/// into 322 and the page is clipped by its own frame.
///
/// **Not clamped to 1 the way the wire value is.** `safeScale` caps the
/// renderer's number there because emulation shrinks a screen to fit a pane and
/// magnifying one is what page zoom is for; above 1 here is not magnification, it
/// is the DIP a zoomed-in page's CSS pixel is worth.
pub fn emulation_scale(scale: f64, zoom: f64) -> f64 {
    let base = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    base * zoom_factor(zoom)
}

/// A rect read from storage or the wire, or `None` if it is unusable.
///
/// Each of `x`, `y`, `width`, `height` goes through JS `Number` coercion, must be
/// finite, and is rounded. Position is allowed to be negative (a display to the
/// left of the primary); size is not allowed to be nonsense. A rect that fails
/// is dropped whole rather than repaired: half a remembered position is worse
/// than none, since the OS centres a window with no bounds and that is a sane
/// answer.
pub fn safe_bounds(raw: &Value) -> Option<Bounds> {
    if !(raw.is_object() || raw.is_array()) {
        return None;
    }
    let mut out = [0i64; 4];
    for (slot, key) in out.iter_mut().zip(["x", "y", "width", "height"]) {
        let n = raw.get(key).map_or(f64::NAN, js_number);
        if !n.is_finite() {
            return None;
        }
        // Far outside the accepted range anyway; the clamp only keeps the cast
        // defined before the range check below rejects it.
        *slot = js_round(n).clamp(-1e12, 1e12) as i64;
    }
    let [x, y, width, height] = out;
    let wide = |v: i64| i32::try_from(v).ok();
    Bounds::new(wide(x)?, wide(y)?, wide(width)?, wide(height)?).validated()
}

// ---------------------------------------------------------------------------
// The persisted window set
// ---------------------------------------------------------------------------

/// One persisted window.
///
/// Field order is the key order of the file (`suffix, kind, origin, worktreeId,
/// repoRoot, bounds`), and absent values are written as `null`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredWindow {
    pub suffix: Option<String>,
    pub kind: WindowKind,
    /// The suffix of the window this one was detached from, so closing it hands
    /// its tabs back to the same place across an app restart.
    pub origin: Option<String>,
    /// The worktree a detached window is a dock *for*.
    pub worktree_id: Option<u64>,
    pub repo_root: Option<String>,
    pub bounds: Option<Bounds>,
}

impl StoredWindow {
    /// A record with nothing but a suffix and kind.
    pub fn bare(suffix: Option<&str>, kind: WindowKind) -> Self {
        Self {
            suffix: suffix.map(str::to_owned),
            kind,
            origin: None,
            worktree_id: None,
            repo_root: None,
            bounds: None,
        }
    }
}

/// One persisted window, or `None` if the entry is unusable.
///
/// This parses a file this process wrote, so nothing here is adversarial, but it
/// is written by *older builds* and read on every launch, and a failure in the
/// launch path is an app that does not start. Everything degrades.
pub fn parse_window_record(value: &Value) -> Option<StoredWindow> {
    if !(value.is_object() || value.is_array()) {
        return None;
    }
    let kind = match value.get("kind").and_then(Value::as_str) {
        Some("detached") => WindowKind::Detached,
        _ => WindowKind::Main,
    };
    let suffix = value.get("suffix").and_then(suffix_of);
    // A detached window remembers which window it came from, so closing it hands
    // its tabs back to the same place across an app restart. An origin naming a
    // window that no longer exists is resolved at hand-back time, not here.
    let origin = value.get("origin").and_then(suffix_of);
    // ...and which worktree it is a dock *for*. A detached window has no rail, so
    // it cannot resolve a selection the way a main window does; without this it
    // reopened against whatever the main window last selected, rendered blank
    // (its real tabs sitting unread in its slot's layout), and handed back
    // nothing when closed. A main window needs none of this: it has the rail,
    // and its own slot-scoped selection key. Strictly a number here: a numeric
    // string is rejected, unlike the wire validator.
    let worktree_id = value
        .get("worktreeId")
        .and_then(Value::as_f64)
        .filter(|n| n.fract() == 0.0 && *n > 0.0 && *n <= 9_007_199_254_740_991.0)
        .map(|n| n as u64);
    let repo_root = value
        .get("repoRoot")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.encode_utf16().count() <= 4096)
        .map(str::to_owned);
    let bounds = value.get("bounds").and_then(safe_bounds);
    Some(StoredWindow {
        suffix,
        kind,
        origin,
        worktree_id,
        repo_root,
        bounds,
    })
}

/// The windows to reopen for `base`, in the order they were created.
///
/// Duplicate suffixes are dropped rather than merged: two windows on one slot
/// would restore one layout twice and fight over every terminal in it, which is
/// the exact failure slots exist to prevent. Stops at [`MAX_WINDOWS`].
pub fn parse_window_list(raw: &str, base: &str) -> Vec<StoredWindow> {
    let Ok(Value::Object(all)) = serde_json::from_str::<Value>(raw) else {
        return Vec::new();
    };
    let Some(Value::Array(list)) = all.get(base) else {
        return Vec::new();
    };
    let mut seen: HashSet<Option<String>> = HashSet::new();
    let mut out = Vec::new();
    for entry in list {
        let Some(record) = parse_window_record(entry) else {
            continue;
        };
        if !seen.insert(record.suffix.clone()) {
            continue;
        }
        out.push(record);
        if out.len() >= MAX_WINDOWS {
            break;
        }
    }
    out
}

/// How many stored windows may be reopened.
///
/// One short of the ceiling **only when the stored set has no main window**, in
/// which case one has to be opened afterwards: an app whose every window is a
/// bare dock has no rail and no way back. Reserving unconditionally was the first
/// version and it silently dropped the last window of a full set, taking its
/// layout and the live shells its terminal ids name with it; the next quit then
/// rewrote the set one shorter, making the loss permanent.
pub fn restore_budget(stored: &[StoredWindow]) -> usize {
    if stored.iter().any(|e| e.kind == WindowKind::Main) {
        MAX_WINDOWS
    } else {
        MAX_WINDOWS - 1
    }
}

/// Whether a pid is still running. Signal 0 is the existence check only, the
/// same question the slot claim asks of the same pids.
///
/// It answers "is *a* process alive", not "is *that instance* alive": a pid
/// recycled after a reboot reads as live and keeps its base one launch longer,
/// and `EPERM` (alive, another owner) reads as dead. Both are harmless for a
/// per-user `userData`, and the pruning only has to converge, not be exact.
#[cfg(unix)]
pub fn live_pid(pid: u32) -> bool {
    use nix::sys::signal::kill;
    use nix::unistd::Pid;
    i32::try_from(pid).is_ok_and(|p| kill(Pid::from_raw(p), None).is_ok())
}

/// Without signals there is no cheap existence check: treat every pid as dead,
/// which only costs a stale base surviving until its own process rewrites it.
#[cfg(not(unix))]
pub fn live_pid(_pid: u32) -> bool {
    false
}

/// The pid in a `main-<pid>` / `dev-<pid>` base. `Some(None)` is a pid-shaped
/// name whose number does not fit a pid, which is dead by construction.
fn pid_of_base(key: &str) -> Option<Option<u32>> {
    let digits = key
        .strip_prefix("main-")
        .or_else(|| key.strip_prefix("dev-"))?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(digits.parse().ok())
}

/// Merge this base's windows into whatever the file already holds.
///
/// Other bases are carried through untouched: a packaged app and a dev run share
/// one `userData`, and the one quitting must not delete the other's windows.
/// Compact JSON. Key order across bases is sorted (a `BTreeMap`), where the
/// Electron shell kept insertion order; nothing reads order.
pub fn serialize_window_list(
    previous_raw: &str,
    base: &str,
    records: &[StoredWindow],
    is_pid_alive: impl Fn(u32) -> bool,
    last_main_bounds: Option<Bounds>,
) -> String {
    // An unreadable or absent previous file starts a fresh one rather than
    // refusing to write.
    //
    // Values are carried as raw text so other bases keep their exact bytes, and so
    // a record's key order is the struct's rather than alphabetical.
    let mut all: BTreeMap<String, Box<RawValue>> =
        serde_json::from_str(previous_raw).unwrap_or_default();
    if let Ok(list) = to_raw_value(records) {
        all.insert(base.to_owned(), list);
    }
    // Drop the bases nobody will ever read again. A second instance mints a
    // `main-<pid>` / `dev-<pid>` base whenever it finds the preferred one held,
    // and once that run ends the key is unreachable, so without pruning, every
    // such collision leaves one behind and the file grows monotonically across
    // launches.
    //
    // **Liveness, not just the shape of the name.** Pruning every pid-derived base
    // but our own deletes the windows of a second instance that is *still
    // running*: two dev instances are a normal thing to want, the first owns
    // `dev` and the second `dev-<pid>`, and the first one's next persist would
    // wipe the second's set out from under it. `kill(pid, 0)` is the same
    // question the slot claim asks of the same pids, and the OS answers it
    // exactly.
    let keys: Vec<String> = all.keys().cloned().collect();
    for key in keys {
        let is_empty_list = all.get(&key).is_some_and(
            |v| matches!(serde_json::from_str(v.get()), Ok(Value::Array(a)) if a.is_empty()),
        );
        if is_empty_list {
            all.remove(&key);
            continue;
        }
        if key == base {
            continue;
        }
        if let Some(pid) = pid_of_base(&key)
            && !pid.is_some_and(&is_pid_alive)
        {
            all.remove(&key);
        }
    }
    // The last main window's bounds, kept apart from the window set: closing the
    // last window on macOS empties the set, and without this the next fresh main
    // window would open at the default size. It is not a base: it is never
    // reopened, only recalled as the size/position a new main window starts at.
    let last = last_main_bounds
        .and_then(Bounds::validated)
        .and_then(|b| to_raw_value(&b).ok())
        .or_else(|| RawValue::from_string("null".to_owned()).ok());
    if let Some(last) = last {
        all.insert("lastMainBounds".to_owned(), last);
    }
    serde_json::to_string(&all).unwrap_or_else(|_| "{}".to_owned())
}

/// The bounds a fresh main window should start at, or `None` when nothing has
/// ever been remembered (a first launch, or an unreadable file).
///
/// [`safe_bounds`] guards the same way it does for a window record: a corrupted
/// value must not render the app unresizable-in-practice.
pub fn read_last_main_bounds(raw: &str) -> Option<Bounds> {
    match serde_json::from_str::<Value>(raw) {
        Ok(Value::Object(all)) => all.get("lastMainBounds").and_then(safe_bounds),
        _ => None,
    }
}

/// The raw contents of the state file, empty when it is absent or unreadable
/// (which every reader above treats as a first launch).
pub fn read_state_raw(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

/// Write the state file: parent directories created, contents written to
/// `<file>.tmp` and renamed over, so a crash mid-write cannot leave half a file
/// for the next launch to fail on.
pub fn write_state_atomically(path: &Path, contents: &str) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = OsString::from(path.as_os_str());
    tmp.push(".tmp");
    let tmp = Path::new(&tmp);
    std::fs::write(tmp, contents)?;
    std::fs::rename(tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(tmp);
    })
}

/// Re-read the state file, merge this base's windows into it and write it back.
///
/// The previous contents are read at write time, not cached, so another running
/// instance's bases are carried through as they are now.
pub fn persist_window_set(
    path: &Path,
    base: &str,
    records: &[StoredWindow],
    last_main_bounds: Option<Bounds>,
) -> io::Result<()> {
    let previous = read_state_raw(path);
    let next = serialize_window_list(&previous, base, records, live_pid, last_main_bounds);
    write_state_atomically(path, &next)
}

// ---------------------------------------------------------------------------
// Hand-back
// ---------------------------------------------------------------------------

/// The part of a window the hand-back decision looks at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowSummary {
    /// Creation-order id, **never reused** (unlike a suffix).
    pub id: u64,
    pub suffix: Option<String>,
    pub kind: WindowKind,
}

/// The window that is closing and where it came from.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ClosingWindow {
    /// The persisted origin suffix.
    pub origin: Option<String>,
    /// The origin's record id, set only when this process opened the window by
    /// detaching from another one.
    pub origin_id: Option<u64>,
}

/// Which live window should receive a closing detached window's tabs.
///
/// `origin_id` is the discriminator, and the two cases are exclusive rather than
/// a fallback chain.
///
/// **It is set** when this process opened the window by detaching from another
/// one, so the id is authoritative: a match is the origin, and *no* match means
/// the origin has closed. Falling through to the suffix there is exactly the bug
/// this function exists to avoid: suffixes are recycled lowest-first, so after
/// `w2` closes and a new window takes the free number, `origin: "w2"` names a
/// window these tabs never came from. A plausible-looking wrong answer is worse
/// than the generic fallback.
///
/// **It is `None`** for a window restored from `windows.json`, where only the
/// suffix survived. Every record is new so no id could match, and no suffix has
/// been recycled yet either, which is what makes the persisted one usable.
///
/// Either way the last resort is any main window, because the alternative is
/// nowhere and these tabs name live shells.
pub fn hand_back_target<'a>(
    closing: &ClosingWindow,
    others: &'a [WindowSummary],
) -> Option<&'a WindowSummary> {
    if let Some(origin_id) = closing.origin_id {
        if let Some(by_id) = others.iter().find(|r| r.id == origin_id) {
            return Some(by_id);
        }
    } else if let Some(origin) = &closing.origin
        && let Some(by_suffix) = others
            .iter()
            .find(|r| r.suffix.as_deref() == Some(origin.as_str()))
    {
        return Some(by_suffix);
    }
    others.iter().find(|r| r.kind == WindowKind::Main)
}

/// A worktree's tabs travelling between windows. `T` is the validated tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabTransfer<T> {
    pub worktree_id: u64,
    pub tabs: Vec<T>,
}

/// Everything a closing window has to hand on, queue first.
///
/// Two sources and they are not the same thing. `carried` is what was handed *to*
/// this window and never collected (a drop routed here while it was loading,
/// whose source has already let go on the strength of the shell taking custody)
/// and it travels on whatever kind of window this is: **a queue is a resting
/// place, never a grave.** `own` is the window's own tabs, which only a detached
/// window hands back, because a main window's tabs are its own and closing it is
/// not a transfer.
///
/// Queue first so the order tabs arrive in is the order they were sent, and an
/// `own` with no tabs is dropped rather than travelling as an empty transfer.
pub fn hand_back_transfers<T>(
    kind: WindowKind,
    carried: Vec<TabTransfer<T>>,
    own: Option<TabTransfer<T>>,
) -> Vec<TabTransfer<T>> {
    let mut out = carried;
    if kind == WindowKind::Detached
        && let Some(own) = own.filter(|o| !o.tabs.is_empty())
    {
        out.push(own);
    }
    out
}

// ---------------------------------------------------------------------------
// Which window is displaying what
// ---------------------------------------------------------------------------
//
// One map: worktree -> the window showing it, reported by the renderer once the
// *daemon* has granted it (`veld:window:shows`). **Not ownership**: who may show a
// worktree, who has to let go, and what a click on a taken one does are the
// daemon's, because `/ide` also runs in a browser tab this process cannot see.
// What is left here is routing a cross-window tab drop at a window those tabs
// belong in, which is a question about this process's own windows.

/// The part of a window [`owns_worktree`] looks at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OwnerRecord {
    pub id: u64,
    pub kind: WindowKind,
    /// What the window was opened for (a main window's is stale as soon as the
    /// user picks another worktree).
    pub worktree_id: Option<u64>,
}

/// Whether `record` is a window this worktree's panes belong in.
///
/// The one question about worktrees this process still answers, and only because
/// it is about *its own windows*: when tabs are dropped onto a window, do they
/// belong there? Who may show a worktree moved to the daemon, which is the only
/// party a browser tab also talks to.
///
/// Two ways to qualify, and the second is not a special case. A **main** window
/// qualifies by displaying the worktree: its own `worktree_id` records what it
/// was opened for, which is not what it shows now, so that field must never be
/// read for one. A **detached** window never reports what it displays (it is a
/// satellite of its origin), so the field is the only thing that says which
/// worktree its dock is for, and matching on the map alone made a detached dock
/// impossible to drop onto.
///
/// Liveness and "is this the window the drag started in" are the caller's, since
/// neither is set arithmetic.
pub fn owns_worktree(record: &OwnerRecord, worktree_id: u64, showing: &HashMap<u64, u64>) -> bool {
    if showing.get(&worktree_id) == Some(&record.id) {
        return true;
    }
    record.kind == WindowKind::Detached && record.worktree_id == Some(worktree_id)
}

/// Where a window's drop listener stands.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DropListener {
    /// Loaded, and has not reported: either an older `/ide` bundle that never
    /// will, or a current one between its load and `PaneArea` mounting.
    #[default]
    Unknown,
    Ready,
    /// Reported ready, and has since navigated.
    Gone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropDelivery {
    Send,
    Queue,
}

/// Whether a cross-window drop may be pushed at a window's drop listener, or has
/// to be queued for it.
///
/// A window reports what it displays only once the daemon has granted it *and*
/// React has committed, which is after `PaneArea` registers its drop handler, so
/// for a current bundle the two now arrive in the safe order. The gap that
/// remains is a page that is **loading or reloading**: it is still in the map
/// from before, its handler is gone, and pushing there means the push goes
/// nowhere, the ack times out, and the gesture reports `refused` after two
/// seconds of looking like a hang.
///
/// **This is only half the question, and the smaller half.** A page that has not
/// finished *loading* has no listener either, and that is the longer gap: the
/// waiting page through a daemon restart, the bundle load, a reload. The caller
/// asks the window itself about that (is it loading), because it is the shell's
/// own knowledge and does not depend on the UI's version. What is left for this
/// function is a page that has loaded and still has no handler.
///
/// [`DropListener::Unknown`] therefore means *loaded, and has not reported*. It
/// **sends**, because for the older bundle send-and-answer is the only thing that
/// works at all, and for the newer one the drop ack's own timeout is the safety
/// net: a queue, not a refusal. Only a window that has reported, and has since
/// said its listener is gone, is queued for outright.
pub fn drop_delivery(listener: DropListener) -> DropDelivery {
    if listener == DropListener::Gone {
        DropDelivery::Queue
    } else {
        DropDelivery::Send
    }
}

/// A navigation as the listener-state rule sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Navigation {
    pub is_main_frame: bool,
    pub is_same_document: bool,
}

/// What a window's listener state becomes when its page navigates.
///
/// Only a main-frame, cross-document navigation counts. A navigation start is the
/// tab spinner and an iframe's load turns it too; a same-document navigation
/// (`pushState`, a fragment) does not replace a listener at all. Demoting on
/// either would strand the window in `Gone` with nothing able to undo it, since
/// the renderer reports `ready` when its effect mounts and it is already mounted.
///
/// `Unknown` is left alone rather than demoted: it means "has never reported",
/// which a reload does not change, and turning it into `Gone` would hold an older
/// bundle in the degraded path for the rest of the session.
pub fn next_listener_state(current: DropListener, nav: Navigation) -> DropListener {
    if !nav.is_main_frame || nav.is_same_document {
        return current;
    }
    if current == DropListener::Ready {
        DropListener::Gone
    } else {
        current
    }
}

/// Drop every entry pointing at `record_id`. A window displays one worktree at a
/// time, so reporting a new one clears the old through here too.
pub fn release_claims(claims: &mut HashMap<u64, u64>, record_id: u64) {
    claims.retain(|_, id| *id != record_id);
}

// ---------------------------------------------------------------------------
// Cross-window tab cycling
// ---------------------------------------------------------------------------

/// The tab strip a window last reported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CycleTabs {
    pub worktree_id: u64,
    pub ids: Vec<String>,
}

/// A window as [`cycle_order`] reads one: its id, and the tab strip its renderer
/// last reported (`None` before it has reported, or mid-load). Nothing else about
/// a window is looked at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CycleRecord {
    pub id: u64,
    pub tabs: Option<CycleTabs>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CycleEntry {
    pub record_id: u64,
    pub tab_id: String,
}

/// Every tab of one worktree, across every window showing it, in the order
/// keyboard cycling walks them.
///
/// Windows by `record.id`: creation order, and **never reused**, unlike a
/// suffix, so detaching and closing windows cannot renumber the order under the
/// user. Then each window's own tabs exactly as its strip draws them: dock 0
/// left-to-right, then dock 1. The renderer reports that flattening (`allTabs` in
/// `panes/model.ts`); this side never reconstructs it.
///
/// `records` is expected to be pre-filtered for liveness by the caller, which is
/// where "destroyed" and "closing" live, the same division [`owns_worktree`]
/// makes and for the same reason.
///
/// Pure so that the ordering is testable on its own. That is not decoration: the
/// cross-window half of this feature was attempted once (#315) and pulled after
/// four rounds, each fix breaking in the next round, with none of the ordering or
/// position logic under test at any point.
pub fn cycle_order(records: &[CycleRecord], worktree_id: u64) -> Vec<CycleEntry> {
    let mut sorted: Vec<&CycleRecord> = records.iter().collect();
    sorted.sort_by_key(|r| r.id);
    sorted
        .into_iter()
        .filter_map(|r| r.tabs.as_ref().map(|t| (r.id, t)))
        .filter(|(_, tabs)| tabs.worktree_id == worktree_id)
        .flat_map(|(id, tabs)| {
            tabs.ids.iter().map(move |tab| CycleEntry {
                record_id: id,
                tab_id: tab.clone(),
            })
        })
        .collect()
}

/// Where one press lands: `delta` steps from `active_id` in the calling window,
/// wrapping at both ends.
///
/// **Position is a parameter, not state.** The pair `(sender_id, active_id)` is
/// everything, and both come from the window that received the keystroke, which
/// is the whole reason this cannot get lost. After a press moves focus to another
/// window, that window has OS focus, so the next press arrives from *its*
/// renderer carrying *its* active tab. #315 instead remembered the position in
/// the window the cycle started in, could not represent "parked on a window whose
/// tabs I cannot read", and ping-ponged between one tab and one detached window.
///
/// "Not found" (no active tab, or one that belongs to a window that has since
/// stopped reporting) steps to the first entry going forward and the last going
/// backward. Not folded into the modulo: `(-1 - 1) % n` lands second-from-last
/// rather than last, which makes the bug one-sided and easy to miss. The
/// renderer's `nextIndex` (`shortcuts/registry.ts`) carries the same special case
/// for the same reason; this is a second copy because the two processes share no
/// code, and both are tested. An empty `active_id` is no active tab.
///
/// Returns `None` for an empty order.
pub fn next_in_cycle<'a>(
    order: &'a [CycleEntry],
    sender_id: u64,
    active_id: Option<&str>,
    delta: i32,
) -> Option<&'a CycleEntry> {
    if order.is_empty() {
        return None;
    }
    let at = active_id.filter(|a| !a.is_empty()).and_then(|a| {
        order
            .iter()
            .position(|e| e.record_id == sender_id && e.tab_id == a)
    });
    let Some(at) = at else {
        return if delta > 0 {
            order.first()
        } else {
            order.last()
        };
    };
    let n = order.len() as i64;
    let next = (at as i64 + i64::from(delta)).rem_euclid(n);
    order.get(next as usize)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn some(s: &str) -> Option<String> {
        Some(s.to_owned())
    }

    fn set(items: &[Option<&str>]) -> HashSet<Option<String>> {
        items.iter().map(|i| i.map(str::to_owned)).collect()
    }

    fn b(x: i32, y: i32, width: i32, height: i32) -> Bounds {
        Bounds::new(x, y, width, height)
    }

    fn stored(suffix: Option<&str>, kind: WindowKind) -> StoredWindow {
        StoredWindow::bare(suffix, kind)
    }

    fn keys(json: &str) -> Vec<String> {
        let Value::Object(m) = serde_json::from_str(json).unwrap() else {
            panic!("not an object");
        };
        let mut k: Vec<String> = m.keys().cloned().collect();
        k.sort();
        k
    }

    // -- slots, suffixes, pixel arithmetic ---------------------------------

    #[test]
    fn the_first_window_keeps_the_bare_base_slot() {
        // Load-bearing across an upgrade: before slots were per-window the app wrote
        // `veld.panes.slot.main.v1`, and a first window that suddenly wanted
        // `main-w1` would come back from the update with no layout and no terminals.
        assert_eq!(slot_for("main", None), "main");
        assert_eq!(slot_for("main", Some("w2")), "main-w2");
        assert_eq!(slot_for("dev-4211", Some("w3")), "dev-4211-w3");
    }

    #[test]
    fn traffic_light_y_centres_the_light_on_the_zoomed_bar() {
        let (bar, size) = (40.0, 14.0);
        // At 100% the answer is the pure centred value, (40 - 14) / 2 = 13: no
        // fudge constant. (An earlier `- 2` nudge up was an artifact of testing at
        // 90% zoom.)
        assert_eq!(traffic_light_y(bar, size, 1.0), 13);
        // Zooming scales the bar's DIP height, so the light drops to stay centred on
        // the taller bar: (40*1.5 - 14) / 2 = 23.
        assert_eq!(traffic_light_y(bar, size, 1.5), 23);
        // Half-integer DIP positions are rounded (half up), like every other rect
        // this module hands to the window system.
        assert_eq!(traffic_light_y(bar, size, 1.25), 18);
        // Below ~0.35 zoom the bar is shorter than the light and the centred answer
        // goes negative: the light no longer fits, which is a genuine limit of the
        // centring, not something to clamp into a wrong position.
        assert!(traffic_light_y(bar, size, 0.25) < 0);
    }

    #[test]
    fn zoom_factor_falls_back_to_1_for_anything_unusable() {
        assert_eq!(zoom_factor(1.5), 1.5);
        assert_eq!(zoom_factor(0.8), 0.8);
        // A zero or negative factor would collapse every box multiplied by it, which
        // reads as a missing view rather than a bad number.
        assert_eq!(zoom_factor(0.0), 1.0);
        assert_eq!(zoom_factor(-2.0), 1.0);
        assert_eq!(zoom_factor(f64::NAN), 1.0);
        // The JS cases that arrive as loosely typed values.
        assert_eq!(zoom_factor_from_value(&Value::Null), 1.0);
        assert_eq!(zoom_factor_from_value(&json!("1.25")), 1.25);
        assert_eq!(zoom_factor_from_value(&json!(null)), 1.0);
    }

    #[test]
    fn css_box_to_dip_scales_a_css_box_into_the_views_own_pixels() {
        let css = CssBox {
            x: 10.0,
            y: 20.0,
            width: 402.0,
            height: 874.0,
        };
        // At 100% the two spaces coincide, which is why this was invisible for so long.
        assert_eq!(css_box_to_dip(css, 1.0), b(10, 20, 402, 874));
        // A zoomed-in page's CSS pixel is worth more than a DIP, so the same box covers
        // more of the window.
        assert_eq!(css_box_to_dip(css, 1.5), b(15, 30, 603, 1311));
        assert_eq!(css_box_to_dip(css, 0.5), b(5, 10, 201, 437));
        // Rounded, because native bounds are integers.
        let origin = CssBox {
            x: 0.0,
            y: 0.0,
            ..css
        };
        assert_eq!(css_box_to_dip(origin, 1.25), b(0, 0, 503, 1093));
        // A bad factor is 1, never a collapsed box.
        assert_eq!(css_box_to_dip(css, 0.0), b(10, 20, 402, 874));
    }

    #[test]
    fn emulation_scale_folds_the_page_zoom_into_the_renderers_fit_factor() {
        // The renderer's number passes through untouched at 100%.
        assert_eq!(emulation_scale(1.0, 1.0), 1.0);
        assert_eq!(emulation_scale(0.5, 1.0), 0.5);
        // The bug this exists for: a phone that fits its pane has `scale` 1, so a /ide
        // at 150% asked Chromium to paint 1 DIP per CSS pixel into a view sized 1.5:
        // a device frame two thirds full. Above 1 is not magnification here, it is
        // what one of the page's CSS pixels is worth.
        assert_eq!(emulation_scale(1.0, 1.5), 1.5);
        // And the inverse: at 80% the page was painted larger than the frame holding it.
        assert_eq!(emulation_scale(1.0, 0.8), 0.8);
        // A scaled-down device composes with the page zoom rather than replacing it.
        assert_eq!(emulation_scale(0.5, 1.5), 0.75);
        // Nonsense on either side reads as "we do not know", never as zero.
        assert_eq!(emulation_scale(0.0, 1.5), 1.5);
        assert_eq!(emulation_scale(f64::NAN, 2.0), 2.0);
        assert_eq!(emulation_scale(0.5, -1.0), 0.5);
    }

    #[test]
    fn is_suffix_takes_w2_to_w99_and_nothing_else() {
        assert!(is_suffix("w2"));
        assert!(is_suffix("w99"));
        // `w1` is not a suffix: window one is the bare base, and accepting both
        // spellings would let two windows sit on two keys for one intended slot.
        assert!(!is_suffix("w1"));
        assert!(!is_suffix("w0"));
        assert!(!is_suffix("w100"));
        for none in ["", "w", "main", "w2 ", "../w2"] {
            assert!(!is_suffix(none), "{none:?}");
        }
        // The non-string JS cases (a number, null) never reach a suffix.
        assert_eq!(suffix_of(&json!(2)), None);
        assert_eq!(suffix_of(&Value::Null), None);
        assert_eq!(suffix_of(&json!("w2")), some("w2"));
    }

    #[test]
    fn next_suffix_reuses_the_lowest_free_number() {
        assert_eq!(next_suffix(&set(&[None])), some("w2"));
        assert_eq!(next_suffix(&set(&[None, Some("w2")])), some("w3"));
        // Lowest, not highest-plus-one: a suffix ends up in a durable storage key, so
        // marching upward forever leaves an unbounded set of abandoned layouts behind.
        assert_eq!(
            next_suffix(&set(&[None, Some("w2"), Some("w4")])),
            some("w3")
        );
        let mut full = set(&[None]);
        for n in 2..=99 {
            full.insert(Some(format!("w{n}")));
        }
        assert_eq!(next_suffix(&full), None);
    }

    #[test]
    fn can_open_another_stops_at_the_ceiling() {
        assert!(can_open_another(0));
        assert!(can_open_another(MAX_WINDOWS - 1));
        assert!(!can_open_another(MAX_WINDOWS));
        assert!(!can_open_another(MAX_WINDOWS + 5));
    }

    #[test]
    fn suffix_choice_keeps_an_explicit_bare_base_distinct_from_allocate() {
        // Never pass an absent suffix to mean "allocate": reopening on the bare
        // base is an explicit `None`.
        assert_ne!(SuffixChoice::Allocate, SuffixChoice::Explicit(None));
    }

    #[test]
    fn safe_bounds_drops_a_rect_whole_rather_than_repairing_half_of_it() {
        assert_eq!(
            safe_bounds(&json!({"x": 10, "y": 20, "width": 900, "height": 700})),
            Some(b(10, 20, 900, 700))
        );
        // Negative position is legal: a display to the left of the primary one.
        assert_eq!(
            safe_bounds(&json!({"x": -1400, "y": 0, "width": 800, "height": 600})),
            Some(b(-1400, 0, 800, 600))
        );
        assert_eq!(
            safe_bounds(&json!({"x": 0.4, "y": 0.6, "width": 800.2, "height": 600.8})),
            Some(b(0, 1, 800, 601))
        );
        // A stored 1x1 would restore a window nobody can find or grab.
        assert_eq!(
            safe_bounds(&json!({"x": 0, "y": 0, "width": 1, "height": 600})),
            None
        );
        assert_eq!(
            safe_bounds(&json!({"x": 0, "y": 0, "width": 900, "height": 99999})),
            None
        );
        assert_eq!(safe_bounds(&json!({"x": 0, "y": 0, "width": 900})), None);
        for none in [
            Value::Null,
            json!(42),
            json!("big"),
            json!({"x": "a", "y": 0, "width": 900, "height": 700}),
        ] {
            assert_eq!(safe_bounds(&none), None, "{none}");
        }
    }

    #[test]
    fn safe_bounds_rounds_half_up_and_coerces_like_js_number() {
        // `Math.round(-0.5)` is -0, `Math.round(-1.5)` is -1: half goes up.
        assert_eq!(
            safe_bounds(&json!({"x": -0.5, "y": -1.5, "width": 300, "height": 300})),
            Some(b(0, -1, 300, 300))
        );
        // Numeric strings are accepted, as `Number("900")` accepts them.
        assert_eq!(
            safe_bounds(&json!({"x": "5", "y": "6", "width": "900", "height": 700})),
            Some(b(5, 6, 900, 700))
        );
    }

    // -- the persisted set --------------------------------------------------

    #[test]
    fn parse_window_record_degrades_every_field_it_cannot_use() {
        let r = parse_window_record(&json!({"suffix": "w2", "kind": "detached", "origin": null}));
        assert_eq!(
            r,
            Some(StoredWindow {
                suffix: some("w2"),
                kind: WindowKind::Detached,
                origin: None,
                worktree_id: None,
                repo_root: None,
                bounds: None,
            })
        );
        // An unknown kind from a newer build becomes a main window rather than
        // nothing: a window that fails to reopen is a layout, and its shells, lost.
        assert_eq!(
            parse_window_record(&json!({"kind": "floating", "suffix": "nope"})),
            Some(stored(None, WindowKind::Main))
        );
        assert_eq!(parse_window_record(&Value::Null), None);
        assert_eq!(parse_window_record(&json!("main")), None);
    }

    #[test]
    fn parse_window_record_is_strict_about_worktree_id_and_repo_root() {
        let r = parse_window_record(&json!({
            "kind": "detached", "suffix": "w2", "worktreeId": 12, "repoRoot": "/r",
        }))
        .unwrap();
        assert_eq!(
            (r.worktree_id, r.repo_root.as_deref()),
            (Some(12), Some("/r"))
        );
        // A numeric string is rejected here, unlike the wire validator; zero and
        // fractions too; an empty or oversized root is dropped.
        for bad in [json!("12"), json!(0), json!(1.5), json!(-3)] {
            let r = parse_window_record(&json!({"worktreeId": bad.clone()})).unwrap();
            assert_eq!(r.worktree_id, None, "{bad}");
        }
        let long = "x".repeat(4097);
        for bad in [json!(""), json!(long), json!(7)] {
            let r = parse_window_record(&json!({"repoRoot": bad.clone()})).unwrap();
            assert_eq!(r.repo_root, None);
        }
    }

    #[test]
    fn parse_window_list_refuses_two_windows_on_one_slot() {
        let raw = json!({
            "main": [
                {"suffix": null, "kind": "main"},
                {"suffix": "w2", "kind": "detached", "origin": null},
                // Two windows restoring one slot would restore one layout twice and fight
                // over every terminal in it: the exact collision slots exist to prevent.
                {"suffix": "w2", "kind": "main"},
            ],
            "dev": [{"suffix": null, "kind": "main"}],
        })
        .to_string();
        let got: Vec<_> = parse_window_list(&raw, "main")
            .into_iter()
            .map(|r| (r.suffix, r.kind))
            .collect();
        assert_eq!(
            got,
            [(None, WindowKind::Main), (some("w2"), WindowKind::Detached)]
        );
        // Bases are separate namespaces: a dev run must not reopen the packaged app's
        // windows.
        assert_eq!(parse_window_list(&raw, "dev").len(), 1);
        assert_eq!(parse_window_list(&raw, "main-991"), []);
    }

    #[test]
    fn parse_window_list_never_fails_on_a_file_it_cannot_read() {
        for junk in [
            "",
            "{",
            "null",
            "[]",
            r#"{"main":42}"#,
            r#"{"main":[null,7,"x"]}"#,
        ] {
            assert_eq!(parse_window_list(junk, "main"), [], "{junk:?}");
        }
    }

    #[test]
    fn parse_window_list_stops_at_the_window_ceiling() {
        let many: Vec<Value> = (0..MAX_WINDOWS + 5)
            .map(|i| {
                json!({
                    "suffix": if i == 0 { Value::Null } else { json!(format!("w{}", i + 1)) },
                    "kind": "main",
                })
            })
            .collect();
        let raw = json!({ "main": many }).to_string();
        assert_eq!(parse_window_list(&raw, "main").len(), MAX_WINDOWS);
    }

    fn rec(suffix: Option<&str>, kind: WindowKind, bounds: Option<Bounds>) -> StoredWindow {
        StoredWindow {
            bounds,
            ..stored(suffix, kind)
        }
    }

    #[test]
    fn serialize_window_list_leaves_the_other_base_alone() {
        // A packaged app and a dev run share one userData. The one quitting must not
        // delete the other's windows.
        let previous = r#"{"dev":[{"suffix":null,"kind":"main","origin":null}]}"#;
        let written: Value = serde_json::from_str(&serialize_window_list(
            previous,
            "main",
            &[
                rec(None, WindowKind::Main, None),
                rec(Some("w2"), WindowKind::Detached, Some(b(1, 2, 3, 4))),
            ],
            |_| false,
            None,
        ))
        .unwrap();
        assert_eq!(written["dev"].as_array().unwrap().len(), 1);
        assert_eq!(written["main"].as_array().unwrap().len(), 2);
        assert_eq!(
            written["main"][1]["bounds"],
            json!({"x": 1, "y": 2, "width": 3, "height": 4})
        );

        // An unreadable previous file starts a fresh one rather than refusing to
        // write. An empty list is not worth a key: a base with no windows and a base
        // that is absent reopen identically. (`lastMainBounds` is null on a first
        // launch, so it is always present but says nothing.)
        assert_eq!(
            serialize_window_list("{oops", "main", &[], |_| false, None),
            r#"{"lastMainBounds":null}"#
        );
    }

    #[test]
    fn serialize_window_list_keeps_the_exact_shape_electron_wrote() {
        // Key order inside a record, and `null` for every absent value, so a file
        // written here reads identically in the old shell.
        let out = serialize_window_list(
            "",
            "main",
            &[
                StoredWindow {
                    suffix: some("w2"),
                    kind: WindowKind::Detached,
                    origin: some("w3"),
                    worktree_id: Some(12),
                    repo_root: some("/r"),
                    bounds: Some(b(1, 2, 300, 400)),
                },
                stored(None, WindowKind::Main),
            ],
            |_| false,
            Some(b(5, 6, 700, 800)),
        );
        assert_eq!(
            out,
            concat!(
                r#"{"lastMainBounds":{"x":5,"y":6,"width":700,"height":800},"#,
                r#""main":[{"suffix":"w2","kind":"detached","origin":"w3","worktreeId":12,"#,
                r#""repoRoot":"/r","bounds":{"x":1,"y":2,"width":300,"height":400}},"#,
                r#"{"suffix":null,"kind":"main","origin":null,"worktreeId":null,"#,
                r#""repoRoot":null,"bounds":null}]}"#
            )
        );
    }

    #[test]
    fn serialize_window_list_prunes_bases_nobody_will_read_again() {
        // A second instance mints a `main-<pid>` base whenever it finds the preferred
        // one held, and once that run ends the key is unreachable, so without
        // pruning, every collision leaves one behind and the file grows
        // monotonically across launches.
        let previous = json!({
            "main": [{"suffix": null, "kind": "main", "origin": null}],
            "dev-41231": [{"suffix": null, "kind": "main", "origin": null}],
            "main-9982": [{"suffix": "w2", "kind": "detached", "origin": null}],
            "dev": [{"suffix": null, "kind": "main", "origin": null}],
            "stale": [],
        })
        .to_string();
        let out = serialize_window_list(
            &previous,
            "main",
            &[rec(None, WindowKind::Main, None)],
            |_| false,
            None,
        );
        // `dev` is a real base, not a pid-derived one, so it survives whatever its
        // instance is doing; the two dead pid bases and the empty list go.
        assert_eq!(keys(&out), ["dev", "lastMainBounds", "main"]);
    }

    #[test]
    fn serialize_window_list_does_not_delete_a_live_instances_windows() {
        // The trap. Two dev instances are a normal thing to want: the first owns
        // `dev`, the second `dev-<pid>`. Pruning on the *shape* of the name meant the
        // first one's next persist wiped the second's window set out from under it
        // while it was still running, and since a quit suppresses persistence, the
        // second would never write it back.
        let previous = json!({
            "dev-41231": [{"suffix": null, "kind": "main", "origin": null}],
            "dev-9982": [{"suffix": null, "kind": "main", "origin": null}],
        })
        .to_string();
        let written: Value = serde_json::from_str(&serialize_window_list(
            &previous,
            "dev",
            &[rec(None, WindowKind::Main, None)],
            |pid| pid == 41231,
            None,
        ))
        .unwrap();
        assert!(
            written.get("dev-41231").is_some(),
            "a running second instance keeps its windows"
        );
        assert!(written.get("dev-9982").is_none(), "a dead one is pruned");
    }

    #[test]
    fn serialize_window_list_keeps_the_pid_derived_base_it_is_currently_writing() {
        // A second dev instance *is* `dev-<pid>` for its whole run, and has to be able
        // to reopen its own windows, even though a liveness check on its own pid
        // would be answering a question about itself.
        let out = serialize_window_list(
            "{}",
            "dev-41231",
            &[rec(None, WindowKind::Main, None)],
            |_| false,
            None,
        );
        assert_eq!(keys(&out), ["dev-41231", "lastMainBounds"]);
    }

    #[test]
    fn serialize_window_list_writes_the_last_main_windows_bounds() {
        // The recalled size/position of a fresh main window, kept apart from the
        // window set so it survives a macOS close that empties the set.
        let out = serialize_window_list("", "main", &[], |_| false, Some(b(40, 33, 1500, 887)));
        let written: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(
            written["lastMainBounds"],
            json!({"x": 40, "y": 33, "width": 1500, "height": 887})
        );
        // No remembered bounds yet (first launch): the key is present but null.
        let none: Value =
            serde_json::from_str(&serialize_window_list("", "main", &[], |_| false, None)).unwrap();
        assert_eq!(none["lastMainBounds"], Value::Null);
        // Bounds that fail validation are written as nothing rather than repaired.
        let bad: Value = serde_json::from_str(&serialize_window_list(
            "",
            "main",
            &[],
            |_| false,
            Some(b(0, 0, 1, 1)),
        ))
        .unwrap();
        assert_eq!(bad["lastMainBounds"], Value::Null);
    }

    #[test]
    fn last_main_bounds_survives_a_close_that_empties_the_window_set() {
        // The macOS red-X path: the only window closes, the base is pruned to an
        // empty array, but the recalled bounds must still be there for the next
        // fresh window. This is the regression the fix exists for.
        let bounds = b(12, 33, 1500, 887);
        let out = serialize_window_list("", "main", &[], |_| false, Some(bounds));
        assert_eq!(keys(&out), ["lastMainBounds"]);
        assert_eq!(read_last_main_bounds(&out), Some(bounds));
    }

    #[test]
    fn read_last_main_bounds_degrades_to_none() {
        // Nothing remembered, unreadable, or corrupt all mean "no recall", which is
        // the first-launch fallback to the default size.
        assert_eq!(read_last_main_bounds(""), None);
        assert_eq!(read_last_main_bounds("{oops"), None);
        assert_eq!(read_last_main_bounds("{}"), None);
        assert_eq!(
            read_last_main_bounds(r#"{"lastMainBounds":{"width":1,"height":1}}"#),
            None
        );
    }

    #[test]
    fn a_serialized_list_round_trips_through_the_parser() {
        let records = vec![
            rec(None, WindowKind::Main, Some(b(0, 0, 1280, 800))),
            // A detached window is a dock *for* a worktree and has no rail to
            // re-resolve one, so this has to survive a restart or it reopens blank.
            StoredWindow {
                worktree_id: Some(12),
                repo_root: some("/Users/x/code/veld"),
                ..stored(Some("w2"), WindowKind::Detached)
            },
        ];
        let raw = serialize_window_list("", "main", &records, |_| false, None);
        assert_eq!(parse_window_list(&raw, "main"), records);
    }

    #[test]
    fn restore_budget_reserves_a_window_only_when_one_will_be_needed() {
        let main = stored(None, WindowKind::Main);
        let detached = stored(Some("w2"), WindowKind::Detached);
        // A stored set with a main window reopens whole: reserving unconditionally
        // dropped the last window of a full set, and with it a layout naming live
        // shells; the next quit then rewrote the set one shorter and made it permanent.
        assert_eq!(
            restore_budget(&[main.clone(), detached.clone()]),
            MAX_WINDOWS
        );
        assert_eq!(restore_budget(&vec![main; MAX_WINDOWS]), MAX_WINDOWS);
        // No main stored: one has to be opened afterwards, because an app whose every
        // window is a bare dock has no rail and no way back.
        assert_eq!(
            restore_budget(&[detached.clone(), detached]),
            MAX_WINDOWS - 1
        );
        assert_eq!(restore_budget(&[]), MAX_WINDOWS - 1);
    }

    #[test]
    fn the_state_file_is_written_atomically_and_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("windows.json");
        assert_eq!(read_state_raw(&path), "", "absent reads as empty");

        let records = vec![rec(None, WindowKind::Main, Some(b(1, 2, 900, 700)))];
        persist_window_set(&path, "main", &records, Some(b(1, 2, 900, 700))).unwrap();
        // No temp file is left behind, and the contents parse back.
        assert!(!dir.path().join("nested").join("windows.json.tmp").exists());
        let raw = read_state_raw(&path);
        assert_eq!(parse_window_list(&raw, "main"), records);
        assert_eq!(read_last_main_bounds(&raw), Some(b(1, 2, 900, 700)));

        // A second persist re-reads the file, so another base written in between is
        // carried through.
        let mut with_other: Value = serde_json::from_str(&raw).unwrap();
        with_other["dev"] = json!([{"suffix": null, "kind": "main"}]);
        write_state_atomically(&path, &with_other.to_string()).unwrap();
        persist_window_set(&path, "main", &[], None).unwrap();
        let raw = read_state_raw(&path);
        assert_eq!(parse_window_list(&raw, "dev").len(), 1);
        assert_eq!(read_last_main_bounds(&raw), None);
    }

    #[cfg(unix)]
    #[test]
    fn live_pid_knows_this_process_and_not_an_impossible_pid() {
        assert!(live_pid(std::process::id()));
        // Larger than any pid: dead by construction, and no signal is sent.
        assert!(!live_pid(u32::MAX));
    }

    #[test]
    fn a_pid_shaped_base_too_large_for_a_pid_is_pruned_not_kept() {
        let previous = json!({"dev-99999999999999999999": [{"suffix": null, "kind": "main"}]});
        let out = serialize_window_list(&previous.to_string(), "main", &[], |_| true, None);
        assert_eq!(keys(&out), ["lastMainBounds"]);
    }

    // -- hand-back -----------------------------------------------------------

    fn summary(id: u64, suffix: Option<&str>, kind: WindowKind) -> WindowSummary {
        WindowSummary {
            id,
            suffix: suffix.map(str::to_owned),
            kind,
        }
    }

    #[test]
    fn hand_back_target_prefers_the_window_the_tabs_actually_came_from() {
        let main = summary(1, None, WindowKind::Main);
        let w2 = summary(2, Some("w2"), WindowKind::Detached);
        let closing = ClosingWindow {
            origin: some("w2"),
            origin_id: Some(2),
        };
        let others = [main, w2.clone()];
        assert_eq!(hand_back_target(&closing, &others), Some(&w2));
    }

    #[test]
    fn hand_back_target_does_not_deliver_to_a_window_that_inherited_the_number() {
        // The trap suffix reuse sets. `w2` opens a detached `w3`, then `w2` closes and
        // a *new* window is allocated the free `w2`. Matching on the suffix would hand
        // w3's tabs to a window they never came from: a plausible-looking wrong
        // answer, which is worse than the fallback.
        let main = summary(1, None, WindowKind::Main);
        let recycled = summary(9, Some("w2"), WindowKind::Main);
        let closing = ClosingWindow {
            origin: some("w2"),
            origin_id: Some(2),
        };
        let others = [main.clone(), recycled.clone()];
        let target = hand_back_target(&closing, &others);
        assert_ne!(target, Some(&recycled));
        assert_eq!(target, Some(&main));
    }

    #[test]
    fn hand_back_target_uses_the_suffix_only_for_a_restored_window() {
        // A restored window carries no origin id: only the suffix survived into
        // `windows.json`. Every record is new so no id could match, and no suffix has
        // been recycled yet either, which is what makes the persisted one usable here
        // and unusable in the test above.
        let restored_origin = summary(41, Some("w2"), WindowKind::Detached);
        let main = summary(40, None, WindowKind::Main);
        let closing = ClosingWindow {
            origin: some("w2"),
            origin_id: None,
        };
        let others = [main, restored_origin.clone()];
        assert_eq!(hand_back_target(&closing, &others), Some(&restored_origin));
    }

    #[test]
    fn hand_back_target_ends_at_any_main_window_then_at_nothing() {
        let main = summary(1, None, WindowKind::Main);
        let orphan = ClosingWindow::default();
        // Anywhere beats nowhere: these tabs name live shells, and a shell nobody
        // adopts is hung up by the detach grace.
        assert_eq!(
            hand_back_target(&orphan, std::slice::from_ref(&main)),
            Some(&main)
        );
        assert_eq!(hand_back_target(&orphan, &[]), None);
        // Only detached windows left: nothing to hand to rather than a wrong guess.
        assert_eq!(
            hand_back_target(&orphan, &[summary(6, Some("w2"), WindowKind::Detached)]),
            None
        );
    }

    fn transfer(worktree_id: u64, tabs: &[&'static str]) -> TabTransfer<&'static str> {
        TabTransfer {
            worktree_id,
            tabs: tabs.to_vec(),
        }
    }

    #[test]
    fn hand_back_transfers_carries_a_queue_on_from_any_window_its_own_tabs_only_from_a_dock() {
        let carried = vec![transfer(7, &["t1"])];
        let own = transfer(8, &["t2"]);

        // The branch this change added. A drop routed at a loading window parks in its
        // queue and the *source has already let go* on the strength of that, so closing
        // the window before it drained would end exactly the shells the ack protocol
        // protects. A queue is a resting place, never a grave.
        assert_eq!(
            hand_back_transfers(WindowKind::Main, carried.clone(), Some(own.clone())),
            carried,
            "no snapshot from a main window"
        );
        assert_eq!(
            hand_back_transfers(WindowKind::Main, vec![], Some(own.clone())),
            vec![]
        );

        // A detached window hands both on, queue first, so tabs arrive in the order they
        // were sent.
        assert_eq!(
            hand_back_transfers(WindowKind::Detached, carried.clone(), Some(own.clone())),
            vec![carried[0].clone(), own.clone()]
        );
        assert_eq!(
            hand_back_transfers(WindowKind::Detached, vec![], Some(own.clone())),
            vec![own]
        );
        // An empty snapshot travels as nothing rather than as an empty transfer.
        assert_eq!(
            hand_back_transfers(WindowKind::Detached, vec![], Some(transfer(8, &[]))),
            vec![]
        );
        assert_eq!(
            hand_back_transfers::<&str>(WindowKind::Detached, vec![], None),
            vec![]
        );
    }

    #[test]
    fn a_hand_back_end_to_end_delivers_the_queue_then_the_docks_own_tabs_to_the_origin() {
        let closing = ClosingWindow {
            origin: None,
            origin_id: Some(2),
        };
        let origin = summary(2, Some("w2"), WindowKind::Main);
        let main = summary(1, None, WindowKind::Main);
        let others = [main, origin.clone()];
        let transfers = hand_back_transfers(
            WindowKind::Detached,
            vec![transfer(7, &["queued"])],
            Some(transfer(7, &["own"])),
        );
        assert_eq!(hand_back_target(&closing, &others), Some(&origin));
        let order: Vec<_> = transfers.iter().flat_map(|t| t.tabs.clone()).collect();
        assert_eq!(order, ["queued", "own"]);
        // No target at all: the tabs are abandoned (the shells die at the daemon's
        // detach grace).
        assert_eq!(hand_back_target(&closing, &[]), None);
    }

    // -- ownership and drop routing -----------------------------------------

    #[test]
    fn owns_worktree_reads_the_display_map_for_a_main_window_and_the_field_for_a_detached_one() {
        let showing = HashMap::from([(7, 1)]);
        let main = OwnerRecord {
            id: 1,
            kind: WindowKind::Main,
            worktree_id: Some(42),
        };
        let other = OwnerRecord {
            id: 2,
            kind: WindowKind::Main,
            worktree_id: Some(7),
        };
        let dock = OwnerRecord {
            id: 3,
            kind: WindowKind::Detached,
            worktree_id: Some(8),
        };

        assert!(
            owns_worktree(&main, 7, &showing),
            "the window displaying it"
        );
        // The trap: `worktree_id` on a *main* window is what it was opened for, not
        // what it shows now. Reading it there routes a drop at a window that moved on.
        assert!(!owns_worktree(&main, 42, &showing));
        assert!(
            !owns_worktree(&other, 7, &showing),
            "wanting it is not showing it"
        );
        // A detached window never reports what it displays (it is a satellite of its
        // origin), so the field is the only thing that says which dock it is. Matching
        // on the map alone made a detached window impossible to drop onto.
        assert!(owns_worktree(&dock, 8, &showing));
        assert!(!owns_worktree(&dock, 7, &showing));
    }

    #[test]
    fn drop_delivery_queues_only_for_a_window_that_said_its_listener_is_gone() {
        // A claim is recorded when a window *asks* for a worktree; the listener that
        // answers a drop arrives once `/ide` has mounted. Pushing into that gap went
        // nowhere and reported a refusal two seconds later.
        assert_eq!(drop_delivery(DropListener::Gone), DropDelivery::Queue);
        assert_eq!(drop_delivery(DropListener::Ready), DropDelivery::Send);
        // "Never reported" is not "gone". It means *loaded and has not reported*: an
        // older /ide bundle that never will, or a current one between its load and
        // `PaneArea` mounting. Sending is right for both. A page that has not
        // finished loading is queued for by the *caller*, which asks the window
        // itself rather than waiting for the page to report.
        assert_eq!(drop_delivery(DropListener::Unknown), DropDelivery::Send);
        assert_eq!(drop_delivery(DropListener::default()), DropDelivery::Send);
    }

    #[test]
    fn next_listener_state_demotes_a_live_listener_only_on_a_real_document_swap() {
        let swap = Navigation {
            is_main_frame: true,
            is_same_document: false,
        };
        assert_eq!(
            next_listener_state(DropListener::Ready, swap),
            DropListener::Gone
        );
        // An iframe's load turns the tab spinner and a `pushState` is not a new
        // document; demoting on either would strand the window in "gone" with nothing
        // able to undo it, since the renderer reports `ready` on mount and it is already
        // mounted.
        let iframe = Navigation {
            is_main_frame: false,
            is_same_document: false,
        };
        let push_state = Navigation {
            is_main_frame: true,
            is_same_document: true,
        };
        assert_eq!(
            next_listener_state(DropListener::Ready, iframe),
            DropListener::Ready
        );
        assert_eq!(
            next_listener_state(DropListener::Ready, push_state),
            DropListener::Ready
        );
        // `Unknown` means "has never reported", which a reload does not change. Demoting
        // it would hold an older bundle in the degraded path for the rest of the session:
        // the trap this function exists to hold.
        assert_eq!(
            next_listener_state(DropListener::Unknown, swap),
            DropListener::Unknown
        );
        assert_eq!(
            next_listener_state(DropListener::Gone, swap),
            DropListener::Gone
        );
    }

    #[test]
    fn release_claims_drops_every_claim_a_window_held() {
        // A window shows one worktree at a time, so taking a claim releases the old
        // one through here, and closing releases all of them. A claim outliving its
        // window would refuse every other window forever.
        let mut claims = HashMap::from([(7, 1), (8, 2), (9, 1)]);
        release_claims(&mut claims, 1);
        assert_eq!(claims, HashMap::from([(8, 2)]));
        release_claims(&mut claims, 99);
        assert_eq!(
            claims,
            HashMap::from([(8, 2)]),
            "an unknown window changes nothing"
        );
    }

    // -- cycle ordering -------------------------------------------------------

    /// A window record as `cycle_order` reads one: id, and the tab strip its renderer
    /// last reported.
    fn win(id: u64, worktree_id: Option<u64>, ids: &[&str]) -> CycleRecord {
        CycleRecord {
            id,
            tabs: worktree_id.map(|worktree_id| CycleTabs {
                worktree_id,
                ids: ids.iter().map(|s| (*s).to_owned()).collect(),
            }),
        }
    }

    fn entry(record_id: u64, tab: &str) -> CycleEntry {
        CycleEntry {
            record_id,
            tab_id: tab.to_owned(),
        }
    }

    #[test]
    fn cycle_order_is_windows_by_record_id_then_each_windows_strip_as_drawn() {
        // Deliberately out of id order in the input: the caller's list is whatever
        // its registry iterates, and insertion order is not creation order once a
        // window has been closed and another opened.
        let order = cycle_order(
            &[
                win(3, Some(7), &["c1"]),
                win(1, Some(7), &["a1", "a2"]),
                win(2, Some(7), &["b1"]),
            ],
            7,
        );
        assert_eq!(
            order.iter().map(|e| e.tab_id.as_str()).collect::<Vec<_>>(),
            ["a1", "a2", "b1", "c1"]
        );
        // The record id travels with each entry: the caller needs to know whether the
        // answer is its own tab (activate it here) or somebody else's (raise them).
        assert_eq!(
            order.iter().map(|e| e.record_id).collect::<Vec<_>>(),
            [1, 1, 2, 3]
        );
    }

    #[test]
    fn cycle_order_takes_only_the_windows_showing_this_worktree() {
        let records = [
            win(1, Some(7), &["a1"]),
            win(2, Some(9), &["b1"]), // another worktree's dock: never in this cycle
            win(3, None, &[]),        // reported nothing yet: mid-load, or a settings window
            win(4, Some(7), &[]),     // showing it, but with an empty strip
            win(5, Some(7), &["e1"]),
        ];
        assert_eq!(
            cycle_order(&records, 7)
                .iter()
                .map(|e| e.tab_id.as_str())
                .collect::<Vec<_>>(),
            ["a1", "e1"]
        );
        assert_eq!(
            cycle_order(&records, 100),
            [],
            "a worktree no window is showing"
        );
    }

    #[test]
    fn next_in_cycle_steps_and_wraps_across_windows_from_the_callers_own_position() {
        let order = cycle_order(
            &[win(1, Some(7), &["a1", "a2"]), win(2, Some(7), &["b1"])],
            7,
        );

        assert_eq!(
            next_in_cycle(&order, 1, Some("a1"), 1),
            Some(&entry(1, "a2"))
        );
        // Off the end of this window's own tabs and into the next window's.
        assert_eq!(
            next_in_cycle(&order, 1, Some("a2"), 1),
            Some(&entry(2, "b1"))
        );
        // ...and around, which is what makes a small fixed strip feel like a strip.
        assert_eq!(
            next_in_cycle(&order, 2, Some("b1"), 1),
            Some(&entry(1, "a1"))
        );
        assert_eq!(
            next_in_cycle(&order, 1, Some("a1"), -1),
            Some(&entry(2, "b1"))
        );
    }

    #[test]
    fn next_in_cycle_does_not_ping_pong_between_a_tab_and_another_window() {
        // The failure that pulled #315. There, the position was remembered in the
        // window the cycle started in, which had no way to represent "parked on a
        // window whose tabs I cannot read", so a second press recomputed from the
        // same stale docked tab and landed on the same detached window again.
        //
        // Here the position is `(sender, active_id)`, and after the first press the
        // *other* window has focus, so the second press arrives from it. Stepping on
        // is then ordinary arithmetic, and the caller cannot pass a position it does
        // not actually have.
        let order = cycle_order(
            &[
                win(1, Some(7), &["a1", "a2"]),
                win(2, Some(7), &["b1", "b2"]),
            ],
            7,
        );
        assert_eq!(
            next_in_cycle(&order, 1, Some("a2"), 1),
            Some(&entry(2, "b1"))
        );
        assert_eq!(
            next_in_cycle(&order, 2, Some("b1"), 1),
            Some(&entry(2, "b2"))
        );
        assert_eq!(
            next_in_cycle(&order, 2, Some("b2"), 1),
            Some(&entry(1, "a1"))
        );
    }

    #[test]
    fn next_in_cycle_starts_at_an_end_when_there_is_no_position() {
        let order = cycle_order(
            &[win(1, Some(7), &["a1", "a2"]), win(2, Some(7), &["b1"])],
            7,
        );
        assert_eq!(next_in_cycle(&order, 1, None, 1), Some(&entry(1, "a1")));
        // The one-sided bug: `(-1 - 1) % 3` is second-from-last, not last. Backward
        // from nothing has to be the *last* entry, so it is special-cased rather than
        // folded into the modulo.
        assert_eq!(next_in_cycle(&order, 1, None, -1), Some(&entry(2, "b1")));
        // An id that is real but belongs to another window is "not found" too: the
        // match is on the pair, so one window cannot claim another's position.
        assert_eq!(
            next_in_cycle(&order, 1, Some("b1"), 1),
            Some(&entry(1, "a1"))
        );
        assert_eq!(next_in_cycle(&[], 1, None, 1), None, "nothing to step to");
    }

    // -- display clamping and detach geometry --------------------------------

    /// A 1440x900 laptop panel with a 25 px menu bar on top.
    const LAPTOP: Display = Display {
        work_area: Bounds::new(0, 25, 1440, 875),
        primary: true,
    };
    /// A second monitor to the right.
    const RIGHT: Display = Display {
        work_area: Bounds::new(1440, 0, 2560, 1400),
        primary: false,
    };

    #[test]
    fn bounds_on_screen_moves_a_remembered_rect_back_onto_a_display() {
        // Nothing remembered: first launch, the caller uses the default size.
        assert_eq!(bounds_on_screen(None, &[LAPTOP]), None);
        // Already on screen: unchanged.
        assert_eq!(
            bounds_on_screen(Some(b(100, 100, 900, 700)), &[LAPTOP]),
            Some(b(100, 100, 900, 700))
        );
        // Hanging off the bottom-right: pulled back so the title bar is reachable.
        assert_eq!(
            bounds_on_screen(Some(b(1300, 800, 900, 700)), &[LAPTOP]),
            Some(b(540, 200, 900, 700))
        );
        // Above the work area (under the menu bar): pushed down to it.
        assert_eq!(
            bounds_on_screen(Some(b(100, -50, 900, 700)), &[LAPTOP]),
            Some(b(100, 25, 900, 700))
        );
        // Larger than the display: capped to its work area.
        assert_eq!(
            bounds_on_screen(Some(b(0, 0, 3000, 2000)), &[LAPTOP]),
            Some(b(0, 25, 1440, 875))
        );
        // No display information: left as it was.
        assert_eq!(
            bounds_on_screen(Some(b(5, 5, 900, 700)), &[]),
            Some(b(5, 5, 900, 700))
        );
    }

    #[test]
    fn bounds_on_screen_picks_the_display_the_rect_overlaps_most() {
        // 100 px on the laptop, 800 on the right-hand monitor: it belongs to the
        // monitor, so it is pulled fully onto it.
        let r = b(1340, 100, 900, 700);
        assert_eq!(
            bounds_on_screen(Some(r), &[LAPTOP, RIGHT]),
            Some(b(1440, 100, 900, 700))
        );
        // A rect on a display that was unplugged: nearest remaining display.
        assert_eq!(
            bounds_on_screen(Some(b(5000, 100, 900, 700)), &[LAPTOP]),
            Some(b(540, 100, 900, 700))
        );
        // Equal overlap goes to the first display listed.
        let m = display_matching(&b(1340, 100, 200, 200), &[RIGHT, LAPTOP]).unwrap();
        assert_eq!(m, RIGHT);
    }

    #[test]
    fn detach_bounds_lands_under_the_pointer_on_the_display_it_is_on() {
        // Known cursor: the window opens with the pointer 90/18 px inside it.
        assert_eq!(
            detach_bounds(None, Point { x: 500, y: 100 }, &[LAPTOP]),
            b(410, 82, 1000, 700)
        );
        // On the second monitor the window follows it, not the origin window.
        assert_eq!(
            detach_bounds(
                Some(b(100, 100, 900, 700)),
                Point { x: 2000, y: 600 },
                &[LAPTOP, RIGHT]
            ),
            b(1910, 582, 1000, 700)
        );
    }

    #[test]
    fn detach_bounds_is_clamped_so_the_title_bar_cannot_land_off_screen() {
        // Dropped in the bottom-right corner: pulled back inside the work area.
        assert_eq!(
            detach_bounds(None, Point { x: 1430, y: 860 }, &[LAPTOP]),
            b(440, 200, 1000, 700)
        );
        // Dropped above the work area: pushed down to it.
        assert_eq!(
            detach_bounds(None, Point { x: 5, y: 3 }, &[LAPTOP]),
            b(0, 25, 1000, 700)
        );
    }

    #[test]
    fn detach_bounds_caps_the_size_to_a_small_work_area() {
        let small = Display {
            work_area: b(0, 0, 800, 500),
            primary: true,
        };
        assert_eq!(
            detach_bounds(None, Point { x: 400, y: 300 }, &[small]),
            b(0, 0, 800, 500)
        );
    }

    #[test]
    fn detach_bounds_treats_an_exact_zero_cursor_as_unknown() {
        // Wayland reports (0, 0) when it will not say. With an origin window the new
        // window is offset 48 px from it, on its display...
        assert_eq!(
            detach_bounds(
                Some(b(1500, 100, 900, 600)),
                Point { x: 0, y: 0 },
                &[LAPTOP, RIGHT]
            ),
            b(1548, 148, 1000, 700)
        );
        // ...and with neither it is centred on the primary display; the half pixel in
        // the vertical centre rounds up like `Math.round`.
        assert_eq!(
            detach_bounds(None, Point { x: 0, y: 0 }, &[RIGHT, LAPTOP]),
            b(220, 113, 1000, 700)
        );
        // No display information at all: no clamping, no panic.
        assert_eq!(
            detach_bounds(None, Point { x: 300, y: 300 }, &[]),
            b(210, 282, 1000, 700)
        );
    }

    // -- drag hit-testing -------------------------------------------------------

    fn dw(id: u64, bounds: Bounds) -> DragWindow {
        DragWindow {
            id,
            minimized: false,
            visible: true,
            bounds,
            // 28 px of native title bar above the content.
            content_bounds: b(bounds.x, bounds.y + 28, bounds.width, bounds.height - 28),
        }
    }

    #[test]
    fn hit_test_picks_the_first_window_in_the_order_given() {
        let front = dw(2, b(100, 100, 500, 400));
        let back = dw(1, b(0, 0, 800, 600));
        let p = Point { x: 200, y: 200 };
        // Creation order (the Electron shell's only option): the first created wins.
        assert_eq!(hit_test(p, &[back, front]).map(|w| w.id), Some(1));
        // Real z-order, front to back: the topmost wins.
        assert_eq!(hit_test(p, &[front, back]).map(|w| w.id), Some(2));
        assert_eq!(hit_test(Point { x: 900, y: 900 }, &[front, back]), None);
    }

    #[test]
    fn hit_test_excludes_minimized_and_hidden_windows_and_includes_both_edges() {
        // Their bounds are still their restore bounds, and a window you cannot see
        // swallowing the drop is the worst version of the ambiguity.
        let mut minimized = dw(1, b(0, 0, 800, 600));
        minimized.minimized = true;
        let mut hidden = dw(2, b(0, 0, 800, 600));
        hidden.visible = false;
        let p = Point { x: 10, y: 10 };
        assert_eq!(hit_test(p, &[minimized, hidden]), None);

        let w = dw(3, b(100, 100, 500, 400));
        assert!(hit_test(Point { x: 100, y: 100 }, &[w]).is_some());
        assert!(hit_test(Point { x: 600, y: 500 }, &[w]).is_some());
        assert!(hit_test(Point { x: 601, y: 500 }, &[w]).is_none());
    }

    #[test]
    fn poll_drag_never_targets_the_source_and_reports_positions_in_content_coordinates() {
        let source = dw(1, b(0, 0, 700, 600));
        let other = dw(2, b(800, 50, 600, 500));
        let windows = [source, other];

        // Over the source: its own DOM events are doing the job, so it is a miss.
        let over_source = poll_drag(Point { x: 100, y: 100 }, &windows, 1, None);
        assert_eq!(
            over_source,
            DragPoll {
                over_id: None,
                drag_out_to: None,
                drag_over: None
            }
        );

        // Over the other window: the point is relative to its *content* origin, which
        // sits below the native title bar.
        let over_other = poll_drag(Point { x: 900, y: 200 }, &windows, 1, None);
        assert_eq!(over_other.over_id, Some(2));
        assert_eq!(over_other.drag_over, Some((2, Point { x: 100, y: 122 })));
    }

    #[test]
    fn poll_drag_sends_drag_out_only_when_the_target_changes() {
        let windows = [dw(1, b(0, 0, 700, 600)), dw(2, b(800, 50, 600, 500))];
        // Still over the same window: nothing to leave.
        let stay = poll_drag(Point { x: 900, y: 200 }, &windows, 1, Some(2));
        assert_eq!(stay.drag_out_to, None);
        // Moved back over the source: the previous target is told the pointer left.
        let left = poll_drag(Point { x: 100, y: 100 }, &windows, 1, Some(2));
        assert_eq!(left.drag_out_to, Some(2));
        assert_eq!(left.over_id, None);
        // Moved over nothing at all: same.
        let gone = poll_drag(Point { x: 5000, y: 5000 }, &windows, 1, Some(2));
        assert_eq!(gone.drag_out_to, Some(2));
        // The previous window has since closed: nobody to tell.
        let closed = poll_drag(Point { x: 100, y: 100 }, &windows[..1], 1, Some(2));
        assert_eq!(closed.drag_out_to, None);
        // Nothing was targeted before: nothing to leave.
        let first = poll_drag(Point { x: 100, y: 100 }, &windows, 1, None);
        assert_eq!(first.drag_out_to, None);
    }

    #[test]
    fn a_source_on_top_hides_a_window_beneath_it_given_a_real_z_order() {
        // The creation-order quirk made a non-source window under the source
        // ambiguous; with the stacking order the topmost window is the answer, and
        // when that is the source nothing underneath is a target.
        let source = dw(1, b(0, 0, 800, 600));
        let under = dw(2, b(100, 100, 400, 300));
        let p = Point { x: 200, y: 200 };
        assert_eq!(poll_drag(p, &[source, under], 1, None).over_id, None);
        assert_eq!(poll_drag(p, &[under, source], 1, None).over_id, Some(2));
    }

    #[test]
    fn js_number_matches_the_coercions_the_validators_relied_on() {
        assert_eq!(js_number(&json!(null)), 0.0);
        assert_eq!(js_number(&json!(true)), 1.0);
        assert_eq!(js_number(&json!("")), 0.0);
        assert_eq!(js_number(&json!(" 12 ")), 12.0);
        assert_eq!(js_number(&json!("0x10")), 16.0);
        assert_eq!(js_number(&json!([5])), 5.0);
        assert_eq!(js_number(&json!([])), 0.0);
        assert!(js_number(&json!("12px")).is_nan());
        assert!(js_number(&json!("inf")).is_nan());
        assert!(js_number(&json!({})).is_nan());
        assert!(js_number(&json!([1, 2])).is_nan());
        assert_eq!(js_number(&json!("Infinity")), f64::INFINITY);
        assert_eq!(js_round(-0.5), 0.0);
        assert_eq!(js_round(2.5), 3.0);
        assert_eq!(js_round(-2.5), -2.0);
    }
}
