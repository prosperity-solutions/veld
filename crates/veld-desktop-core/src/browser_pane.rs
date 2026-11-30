//! The pure half of the native browser panes (`desktop/src/browserViews.js`).
//!
//! The shell side owns the Chromium calls; every decision that does not need a
//! browser lives here so it is tested on every platform: what a pane's wire state
//! looks like, how a page rect becomes a native frame, which DevTools-protocol
//! calls an emulation needs and what they report, which keys a focused pane must
//! hand back to the app, what a find action means, how a certificate error is
//! named, and which origins a profile has stored data for.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::focus_steal::{FocusEntry, is_load_focus};
use crate::safe_area::{SafeAreaInsets, safe_area_payload};
use crate::validate::{Emulation, MediaOverrides, SafeArea};
use crate::window_state::{Bounds, CssBox, css_box_to_dip, js_number, js_round, zoom_factor};

/// Most panes one window may hold (`MAX_VIEWS` in the Electron module).
pub const MAX_PANES: usize = 16;

// ---------------------------------------------------------------------------
// Geometry
// ---------------------------------------------------------------------------

/// A page rect (`{x, y, width, height}`, CSS px relative to the window), or `None`
/// when any field is not a finite number. The page's own numbers go through JS
/// `Number` coercion first, as the Electron handler did.
pub fn css_rect(raw: &Value) -> Option<CssBox> {
    let field = |key: &str| {
        let n = raw.get(key).map_or(f64::NAN, js_number);
        n.is_finite().then_some(n)
    };
    Some(CssBox {
        x: field("x")?,
        y: field("y")?,
        width: field("width")?,
        height: field("height")?,
    })
}

/// The device-independent rect for a page rect at page zoom `zoom`, or `None` when
/// the result is under one point on a side.
///
/// Rejected rather than clamped: a hidden or mid-layout pane reports a zero box,
/// and applying it would flash a 1 px view; the last good bounds stay instead
/// (R27).
pub fn pane_rect(raw: &Value, zoom: f64) -> Option<Bounds> {
    let dip = css_box_to_dip(css_rect(raw)?, zoom);
    (dip.width >= 1 && dip.height >= 1).then_some(dip)
}

/// A rect in the parent view's own coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NativeFrame {
    pub x: f64,
    /// Distance from the parent's **bottom** edge to the view's bottom edge, which
    /// is AppKit's convention. X11 callers want [`Bounds::y`] unchanged.
    pub y_from_bottom: f64,
    pub width: f64,
    pub height: f64,
}

/// A top-left rect inside a parent of height `parent_height`, as an AppKit frame.
pub fn native_frame(b: Bounds, parent_height: f64) -> NativeFrame {
    NativeFrame {
        x: f64::from(b.x),
        y_from_bottom: parent_height - f64::from(b.y) - f64::from(b.height),
        width: f64::from(b.width),
        height: f64::from(b.height),
    }
}

/// The corner radius to clip a pane view to, in points: the page's radius is in
/// CSS px, which page zoom stretches and a native view's units are not.
pub fn radius_dip(radius: u32, zoom: f64) -> u32 {
    js_round(f64::from(radius) * zoom_factor(zoom)) as u32
}

/// Whether the point (top-left origin, window-relative points) is inside `b`.
pub fn contains(b: &Bounds, x: f64, y: f64) -> bool {
    x >= f64::from(b.x)
        && y >= f64::from(b.y)
        && x < f64::from(b.x) + f64::from(b.width)
        && y < f64::from(b.y) + f64::from(b.height)
}

// ---------------------------------------------------------------------------
// Wire state
// ---------------------------------------------------------------------------

/// A load failure shown in the pane (`error` on the state push).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneError {
    /// `load`, `cert` or `crash`.
    pub kind: &'static str,
    pub code: Option<i32>,
    pub text: String,
    pub url: String,
}

/// What `veld:browser:state` carries. Flat primitives only: the renderer diffs the
/// fields with `!==`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneState<'a> {
    pub view_id: &'a str,
    pub url: &'a str,
    pub title: &'a str,
    pub loading: bool,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub profile: &'a str,
    pub touch_active: bool,
    pub media_active: bool,
    pub safe_area_active: bool,
    pub dev_tools_open: bool,
}

/// The state object. `error` is the push's third argument: `None` leaves the key
/// out, `Some(None)` clears a sticky error (a navigation started), `Some(Some)` sets
/// one, exactly the three cases the Electron `stateOf` distinguished.
pub fn state_json(state: &PaneState<'_>, error: Option<Option<&PaneError>>) -> Value {
    let mut v = json!({
        "viewId": state.view_id,
        "url": state.url,
        "title": state.title,
        "loading": state.loading,
        "canGoBack": state.can_go_back,
        "canGoForward": state.can_go_forward,
        "profile": state.profile,
        "touchActive": state.touch_active,
        "mediaActive": state.media_active,
        "safeAreaActive": state.safe_area_active,
        "devToolsOpen": state.dev_tools_open,
    });
    if let Some(error) = error {
        v["error"] = match error {
            None => Value::Null,
            Some(e) => json!({
                "kind": e.kind,
                "code": e.code,
                "text": e.text,
                "url": e.url,
            }),
        };
    }
    v
}

/// The URL a pane reports: the blank page every browser is created on is not a
/// page, and Electron's fresh view reported `""`.
pub fn reported_url(url: &str) -> &str {
    if url == "about:blank" { "" } else { url }
}

// ---------------------------------------------------------------------------
// Emulation
// ---------------------------------------------------------------------------

/// Whether a change of emulation needs the page reloaded to show.
///
/// Size and scale are live. The user agent and touch support are read by a
/// document once while it loads, so those two reload (R42).
pub fn emulation_needs_reload(prev: Option<&Emulation>, next: Option<&Emulation>) -> bool {
    let ua = |e: Option<&Emulation>| e.and_then(|e| e.user_agent.clone());
    let touch = |e: Option<&Emulation>| e.is_some_and(|e| e.touch);
    ua(prev) != ua(next) || touch(prev) != touch(next)
}

/// `Emulation.setDeviceMetricsOverride`'s parameters.
///
/// `scale` is already the *applied* factor (`emulation_scale`: the page's fit
/// factor folded with the host zoom). The screen size is the viewport's, so the
/// emulated device reports a screen that matches its window, and the position is
/// zero. `deviceScaleFactor` 0 is "the host display's own", as in Electron.
pub fn device_metrics_params(e: &Emulation, scale: f64) -> Value {
    json!({
        "width": e.width,
        "height": e.height,
        "deviceScaleFactor": e.device_scale_factor,
        "mobile": e.mobile,
        "scale": scale,
        "screenWidth": e.width,
        "screenHeight": e.height,
        "positionX": 0,
        "positionY": 0,
    })
}

/// What a DevTools-protocol call is for, so its answer can be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CdpTag {
    Touch,
    TouchMouse,
    Media,
    SafeArea,
    /// The safe-area revoke of the off path.
    SafeAreaReset,
}

/// One protocol call.
#[derive(Debug, Clone, PartialEq)]
pub struct CdpCall {
    pub tag: CdpTag,
    pub method: &'static str,
    pub params: Value,
}

fn call(tag: CdpTag, method: &'static str, params: Value) -> CdpCall {
    CdpCall {
        tag,
        method,
        params,
    }
}

fn insets(a: &SafeArea) -> SafeAreaInsets {
    SafeAreaInsets {
        top: f64::from(a.top),
        right: f64::from(a.right),
        bottom: f64::from(a.bottom),
        left: f64::from(a.left),
    }
}

/// The calls that make a pane's touch, media and safe-area overrides match what it
/// was asked for (R44-R46).
///
/// Idempotent and whole: every call replaces the previous state, so "last caller
/// wins" needs no queue of intents, only this plan computed from the latest ones.
/// `held` is what the page may currently be holding (an override reported active,
/// or a safe-area inset applied): with nothing wanted and nothing held there is
/// nothing to send, and the safe-area reset comes first on the way off so a
/// failing touch call cannot leave gutters behind.
pub fn cdp_plan(
    emulation: Option<&Emulation>,
    media: Option<&MediaOverrides>,
    held: bool,
) -> Vec<CdpCall> {
    let want_touch = emulation.is_some_and(|e| e.touch);
    let features = media_features(media);
    let safe = emulation.and_then(|e| e.safe_area.as_ref());
    if !want_touch && features.is_empty() && safe.is_none() {
        if !held {
            return Vec::new();
        }
        return vec![
            call(
                CdpTag::SafeAreaReset,
                "Emulation.setSafeAreaInsetsOverride",
                json!({ "insets": safe_area_payload(None) }),
            ),
            call(
                CdpTag::TouchMouse,
                "Emulation.setEmitTouchEventsForMouse",
                json!({ "enabled": false }),
            ),
            call(
                CdpTag::Touch,
                "Emulation.setTouchEmulationEnabled",
                json!({ "enabled": false }),
            ),
            call(
                CdpTag::Media,
                "Emulation.setEmulatedMedia",
                json!({ "features": [] }),
            ),
        ];
    }
    vec![
        call(
            CdpTag::Touch,
            "Emulation.setTouchEmulationEnabled",
            // `maxTouchPoints` only when enabling: the protocol requires 1..16 and
            // refuses 0.
            if want_touch {
                json!({ "enabled": true, "maxTouchPoints": 1 })
            } else {
                json!({ "enabled": false })
            },
        ),
        call(
            CdpTag::TouchMouse,
            "Emulation.setEmitTouchEventsForMouse",
            if want_touch {
                json!({ "enabled": true, "configuration": "mobile" })
            } else {
                json!({ "enabled": false })
            },
        ),
        call(
            CdpTag::Media,
            "Emulation.setEmulatedMedia",
            json!({ "features": features }),
        ),
        // Last and alone: the one experimental command, so its refusal costs only
        // the gutters.
        call(
            CdpTag::SafeArea,
            "Emulation.setSafeAreaInsetsOverride",
            json!({ "insets": safe_area_payload(safe.map(insets)) }),
        ),
    ]
}

fn media_features(media: Option<&MediaOverrides>) -> Vec<Value> {
    let Some(m) = media else { return Vec::new() };
    [
        ("prefers-color-scheme", &m.prefers_color_scheme),
        ("prefers-reduced-motion", &m.prefers_reduced_motion),
        ("forced-colors", &m.forced_colors),
    ]
    .into_iter()
    .filter_map(|(name, value)| value.as_ref().map(|v| json!({ "name": name, "value": v })))
    .collect()
}

/// What a pane reports active after a plan ran: `(touch, media, safe_area)`.
///
/// `results` is each call's tag with whether the browser accepted it. A refusal of
/// touch or media reports none of the three, as the Electron applier's catch did;
/// a refusal of the safe-area call alone costs only that flag.
pub fn cdp_report(
    emulation: Option<&Emulation>,
    media: Option<&MediaOverrides>,
    results: &[(CdpTag, bool)],
) -> (bool, bool, bool) {
    let ok = |tag| {
        results
            .iter()
            .find(|(t, _)| *t == tag)
            .is_none_or(|(_, ok)| *ok)
    };
    if !(ok(CdpTag::Touch) && ok(CdpTag::TouchMouse) && ok(CdpTag::Media)) {
        return (false, false, false);
    }
    let want_touch = emulation.is_some_and(|e| e.touch);
    let want_media = !media_features(media).is_empty();
    let safe = emulation.is_some_and(|e| e.safe_area.is_some()) && ok(CdpTag::SafeArea);
    (want_touch, want_media, safe)
}

/// `#rgb`, `#rrggbb` or `#rrggbbaa` as RGBA bytes. The inputs are `safe_color`'s,
/// so anything else is `None`.
pub fn parse_hex_color(s: &str) -> Option<[u8; 4]> {
    let hex = s.strip_prefix('#')?;
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let pair = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
    let nibble = |i: usize| u8::from_str_radix(&hex[i..=i], 16).ok().map(|n| n * 17);
    match hex.len() {
        3 => Some([nibble(0)?, nibble(1)?, nibble(2)?, 255]),
        6 => Some([pair(0)?, pair(2)?, pair(4)?, 255]),
        8 => Some([pair(0)?, pair(2)?, pair(4)?, pair(6)?]),
        _ => None,
    }
}

/// `Emulation.setDefaultBackgroundColorOverride`'s parameters. Alpha goes as the
/// protocol's 0..1 number.
pub fn background_params(color: &str) -> Option<Value> {
    let [r, g, b, a] = parse_hex_color(color)?;
    Some(json!({ "color": { "r": r, "g": g, "b": b, "a": f64::from(a) / 255.0 } }))
}

/// The page-load `ARGB` word `BrowserSettings::background_color` takes.
pub fn argb(color: &str) -> Option<u32> {
    let [r, g, b, a] = parse_hex_color(color)?;
    Some(u32::from(a) << 24 | u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b))
}

// ---------------------------------------------------------------------------
// Accelerators a focused pane would swallow
// ---------------------------------------------------------------------------

const CONTROL: u32 = 1 << 2;
const SHIFT: u32 = 1 << 1;
const ALT: u32 = 1 << 3;
const COMMAND: u32 = 1 << 7;

const VK_TAB: i32 = 0x09;
const VK_BACKQUOTE: i32 = 0xC0;

/// The page accelerator for a key press in a pane, or `None` when it is the
/// page's own (R66).
///
/// The same table and order as the Electron `before-input-event` handler, on
/// Windows virtual-key codes (which CEF reports on every platform): the first
/// chord that matches wins, and a chord that matches none is left to the page.
/// `Alt` is deliberately not checked for the palette (the JS did not either).
pub fn pane_accelerator(key_code: i32, modifiers: u32) -> Option<String> {
    let ctrl = modifiers & CONTROL != 0;
    let meta = modifiers & COMMAND != 0;
    let shift = modifiers & SHIFT != 0;
    let alt = modifiers & ALT != 0;
    let primary = ctrl || meta;
    let letter = |c: u8| key_code == i32::from(c);

    // 1. find
    if primary && !shift && !alt && letter(b'F') {
        return Some("find".to_owned());
    }
    // 2. Tab: tabs with ctrl, worktrees with alt, neither when both are held.
    if key_code == VK_TAB && !meta {
        let dir = if shift { "previous" } else { "next" };
        if ctrl && !alt {
            return Some(format!("tab:{dir}"));
        }
        if alt && !ctrl {
            return Some(format!("worktree:{dir}"));
        }
        return None;
    }
    // 3. split / next unread
    if primary && shift && !alt {
        if letter(b'D') {
            return Some("split".to_owned());
        }
        if letter(b'J') {
            return Some("next-unread".to_owned());
        }
    }
    // 4. worktree by keyboard
    if ctrl && shift && !alt && !meta {
        if letter(b'B') {
            return Some("worktree:previous".to_owned());
        }
        if letter(b'N') {
            return Some("worktree:next".to_owned());
        }
    }
    // 5. projects: the top-row digits, and the numpad's (the JS fell back to
    // `key`, which a numpad digit produces too), and the back-quote toggle.
    if primary && !shift && !alt {
        let digit = match key_code {
            0x31..=0x39 => Some(key_code - 0x30),
            0x61..=0x69 => Some(key_code - 0x60),
            _ => None,
        };
        if let Some(d) = digit {
            return Some(format!("project:{d}"));
        }
        if key_code == VK_BACKQUOTE {
            return Some("project:toggle".to_owned());
        }
    }
    // 6. palette
    if shift && primary && letter(b'P') {
        return Some("palette".to_owned());
    }
    None
}

// ---------------------------------------------------------------------------
// Focus
// ---------------------------------------------------------------------------

/// What to do with a focus request a pane's browser raises.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusVerdict {
    /// Let the pane take the keyboard and tell the page.
    Take,
    /// A load grabbing the keyboard it was not asked for: refuse, say nothing.
    Refuse,
}

/// Decide a focus request. `from_navigation` is CEF's own `FOCUS_SOURCE_NAVIGATION`;
/// only that source can be a load stealing focus, so a click (`SYSTEM`) is never
/// refused and the press-timing heuristics of the Electron guard are not needed.
pub fn focus_verdict(entry: &FocusEntry, now_ms: f64, from_navigation: bool) -> FocusVerdict {
    if from_navigation && is_load_focus(entry, now_ms) {
        FocusVerdict::Refuse
    } else {
        FocusVerdict::Take
    }
}

// ---------------------------------------------------------------------------
// Find in page
// ---------------------------------------------------------------------------

/// What a `find` invoke asks the browser for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FindPlan {
    /// Clear the highlights and the selection.
    Stop,
    /// A fresh search from the page's current text.
    Start(String),
    Next(String),
    Previous(String),
    /// Nothing to do (an unknown action with text).
    Noop,
}

/// R55: `stop`, or empty text for any action, stops; otherwise the action picks.
pub fn find_plan(action: &str, text: &str) -> FindPlan {
    if action == "stop" || text.is_empty() {
        return FindPlan::Stop;
    }
    match action {
        "start" => FindPlan::Start(text.to_owned()),
        "next" => FindPlan::Next(text.to_owned()),
        "previous" => FindPlan::Previous(text.to_owned()),
        _ => FindPlan::Noop,
    }
}

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// Chromium's name for a certificate error code, in the `net::ERR_*` spelling the
/// Electron event reported (`String(error)`).
pub fn cert_error_text(code: i32) -> String {
    let name = match code {
        -200 => "ERR_CERT_COMMON_NAME_INVALID",
        -201 => "ERR_CERT_DATE_INVALID",
        -202 => "ERR_CERT_AUTHORITY_INVALID",
        -203 => "ERR_CERT_CONTAINS_ERRORS",
        -204 => "ERR_CERT_NO_REVOCATION_MECHANISM",
        -205 => "ERR_CERT_UNABLE_TO_CHECK_REVOCATION",
        -206 => "ERR_CERT_REVOKED",
        -207 => "ERR_CERT_INVALID",
        -208 => "ERR_CERT_WEAK_SIGNATURE_ALGORITHM",
        -210 => "ERR_CERT_NON_UNIQUE_NAME",
        -211 => "ERR_CERT_WEAK_KEY",
        -212 => "ERR_CERT_NAME_CONSTRAINT_VIOLATION",
        -213 => "ERR_CERT_VALIDITY_TOO_LONG",
        -214 => "ERR_CERTIFICATE_TRANSPARENCY_REQUIRED",
        -215 => "ERR_CERT_SYMANTEC_LEGACY",
        -217 => "ERR_CERT_KNOWN_INTERCEPTION_BLOCKED",
        _ => return format!("net::ERR_CERT ({code})"),
    };
    format!("net::{name}")
}

/// Whether a load-error code is a certificate failure. The certificate handler has
/// already reported those with their own `cert` kind, so the load error that
/// follows the same failure must not overwrite it.
pub fn is_cert_error_code(code: i32) -> bool {
    (-219..=-200).contains(&code)
}

/// Chromium's `ERR_ABORTED`: a user cancel or a navigation superseded by another,
/// neither of which is a failure to show.
pub const ERR_ABORTED: i32 = -3;

// ---------------------------------------------------------------------------
// Origins a profile has stored data for
// ---------------------------------------------------------------------------

/// Origins kept per profile before the oldest are dropped.
pub const MAX_ORIGINS_PER_PROFILE: usize = 512;

/// The origins each profile has loaded a page from, which is what *clear session*
/// has to name: CEF has no "clear everything for this profile" call for DOM
/// storage the way `session.clearStorageData()` was one, so storage is cleared
/// origin by origin through the DevTools `Storage` domain (R107).
///
/// Persisted, because a profile's storage outlives the process and the origins it
/// holds data for are not recoverable from the disk layout.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OriginLog {
    by_profile: BTreeMap<String, Vec<String>>,
}

impl OriginLog {
    /// Note that `profile` loaded a page from `origin`. Returns whether the log
    /// changed (and so needs writing).
    pub fn record(&mut self, profile: &str, origin: &str) -> bool {
        let list = self.by_profile.entry(profile.to_owned()).or_default();
        if list.iter().any(|o| o == origin) {
            return false;
        }
        list.push(origin.to_owned());
        if list.len() > MAX_ORIGINS_PER_PROFILE {
            list.remove(0);
        }
        true
    }

    pub fn origins(&self, profile: &str) -> &[String] {
        self.by_profile.get(profile).map_or(&[], Vec::as_slice)
    }

    /// Forget a profile after it was cleared. Returns whether anything was held.
    pub fn forget(&mut self, profile: &str) -> bool {
        self.by_profile.remove(profile).is_some()
    }

    pub fn to_json(&self) -> Value {
        json!(self.by_profile)
    }

    /// Read a stored log, dropping anything that is not `{profile: [origin...]}`
    /// with an http(s) origin. A corrupt file is an empty log: the cost is a
    /// clear that misses an old origin, never a crash.
    pub fn from_json(raw: &Value) -> Self {
        let mut log = Self::default();
        let Some(map) = raw.as_object() else {
            return log;
        };
        for (profile, list) in map {
            if !crate::validate::is_profile_name(&Value::String(profile.clone())) {
                continue;
            }
            for origin in list.as_array().into_iter().flatten() {
                if let Some(o) = origin.as_str().filter(|o| is_http_origin(o)) {
                    log.record(profile, o);
                }
            }
        }
        log
    }
}

fn is_http_origin(origin: &str) -> bool {
    url::Url::parse(origin).is_ok_and(|u| {
        matches!(u.scheme(), "http" | "https") && u.host_str().is_some() && u.path() == "/"
    })
}

/// The origin of `url` in serialised form (`https://host[:port]`), or `None` for an
/// opaque one or any scheme but http(s).
pub fn http_origin_of(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let origin = parsed.origin();
    origin.is_tuple().then(|| origin.ascii_serialization())
}

/// The directory name of a profile's cache under the root cache path: the
/// partition string Electron used, made filesystem-safe (`persist:` has a colon).
pub fn profile_dir_name(profile: &str) -> String {
    crate::validate::partition_for(profile).replace(':', "-")
}

// ---------------------------------------------------------------------------
// Context menu ids
// ---------------------------------------------------------------------------

/// The first command id CEF leaves to the application (`MENU_ID_USER_FIRST`).
pub const MENU_ID_USER_FIRST: i32 = 26500;

/// The CEF edit-state bits (`cef_context_menu_edit_state_flags_t`).
pub mod edit_flags {
    pub const CAN_UNDO: u32 = 1 << 0;
    pub const CAN_REDO: u32 = 1 << 1;
    pub const CAN_CUT: u32 = 1 << 2;
    pub const CAN_COPY: u32 = 1 << 3;
    pub const CAN_PASTE: u32 = 1 << 4;
    pub const CAN_SELECT_ALL: u32 = 1 << 6;
}

/// The menu's edit flags from CEF's bitmask. Always `Some`: CEF states each one,
/// so none of the "engine did not say" cases of the Electron params arises.
pub fn menu_edit_flags(bits: u32) -> crate::browser_menu::EditFlags {
    let has = |bit| Some(bits & bit != 0);
    crate::browser_menu::EditFlags {
        can_undo: has(edit_flags::CAN_UNDO),
        can_redo: has(edit_flags::CAN_REDO),
        can_cut: has(edit_flags::CAN_CUT),
        can_copy: has(edit_flags::CAN_COPY),
        can_paste: has(edit_flags::CAN_PASTE),
        can_select_all: has(edit_flags::CAN_SELECT_ALL),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::validate::{safe_emulation, safe_media};

    fn emu(v: Value) -> Emulation {
        safe_emulation(&v).expect("emulation")
    }

    fn phone() -> Emulation {
        emu(json!({
            "width": 390, "height": 844, "deviceScaleFactor": 3,
            "mobile": true, "touch": true, "ua": "Mozilla/5.0 (iPhone)",
            "safeArea": {"top": 47, "bottom": 34}
        }))
    }

    #[test]
    fn a_page_rect_becomes_points_and_a_flat_box_is_refused() {
        let r = json!({"x": 10.4, "y": 20.6, "width": 300, "height": 200});
        assert_eq!(pane_rect(&r, 1.0), Some(Bounds::new(10, 21, 300, 200)));
        // Page zoom stretches CSS px; the native view is in points.
        assert_eq!(pane_rect(&r, 1.5), Some(Bounds::new(16, 31, 450, 300)));
        assert_eq!(
            pane_rect(&json!({"x": 0, "y": 0, "width": 0, "height": 5}), 1.0),
            None
        );
        assert_eq!(
            pane_rect(&json!({"x": 0, "y": 0, "width": 0.4, "height": 5}), 1.0),
            None
        );
        assert_eq!(
            pane_rect(&json!({"x": "a", "y": 0, "width": 5, "height": 5}), 1.0),
            None
        );
        assert_eq!(pane_rect(&json!({"x": 0, "y": 0, "width": 5}), 1.0), None);
        assert_eq!(pane_rect(&Value::Null, 1.0), None);
    }

    #[test]
    fn appkit_frames_count_from_the_bottom() {
        let f = native_frame(Bounds::new(40, 100, 300, 200), 800.0);
        assert_eq!(
            f,
            NativeFrame {
                x: 40.0,
                y_from_bottom: 500.0,
                width: 300.0,
                height: 200.0
            }
        );
    }

    #[test]
    fn the_radius_follows_page_zoom() {
        assert_eq!(radius_dip(12, 1.0), 12);
        assert_eq!(radius_dip(12, 1.5), 18);
        assert_eq!(radius_dip(0, 2.0), 0);
        assert_eq!(radius_dip(10, f64::NAN), 10);
    }

    #[test]
    fn hit_testing_is_half_open() {
        let b = Bounds::new(10, 10, 100, 50);
        assert!(contains(&b, 10.0, 10.0));
        assert!(contains(&b, 109.9, 59.9));
        assert!(!contains(&b, 110.0, 30.0));
        assert!(!contains(&b, 50.0, 60.0));
        assert!(!contains(&b, 9.9, 30.0));
    }

    #[test]
    fn state_carries_the_error_key_only_when_asked() {
        let s = PaneState {
            view_id: "v1",
            url: "https://a.test/",
            title: "A",
            loading: true,
            can_go_back: false,
            can_go_forward: true,
            profile: "default",
            touch_active: false,
            media_active: true,
            safe_area_active: false,
            dev_tools_open: false,
        };
        let plain = state_json(&s, None);
        assert!(plain.get("error").is_none());
        assert_eq!(plain["viewId"], "v1");
        assert_eq!(plain["canGoForward"], true);
        assert_eq!(plain["mediaActive"], true);
        // A navigation starting clears the sticky error with an explicit null.
        assert_eq!(state_json(&s, Some(None))["error"], Value::Null);
        let err = PaneError {
            kind: "cert",
            code: None,
            text: "net::ERR_CERT_DATE_INVALID".into(),
            url: "https://a.test/".into(),
        };
        let with = state_json(&s, Some(Some(&err)));
        assert_eq!(
            with["error"],
            json!({"kind": "cert", "code": null, "text": "net::ERR_CERT_DATE_INVALID", "url": "https://a.test/"})
        );
        // Exactly the keys the renderer's drift gate expects.
        let mut keys: Vec<_> = plain.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(
            keys,
            [
                "canGoBack",
                "canGoForward",
                "devToolsOpen",
                "loading",
                "mediaActive",
                "profile",
                "safeAreaActive",
                "title",
                "touchActive",
                "url",
                "viewId"
            ]
        );
    }

    #[test]
    fn the_blank_page_is_not_a_url() {
        assert_eq!(reported_url("about:blank"), "");
        assert_eq!(reported_url("https://a.test/"), "https://a.test/");
    }

    #[test]
    fn only_a_changed_agent_or_touch_flag_reloads() {
        let a = phone();
        let mut b = a.clone();
        assert!(!emulation_needs_reload(Some(&a), Some(&b)));
        b.width = 360;
        b.device_scale_factor = 2;
        b.safe_area = None;
        assert!(
            !emulation_needs_reload(Some(&a), Some(&b)),
            "size, dsf and gutters are live"
        );
        b.user_agent = Some("other".into());
        assert!(emulation_needs_reload(Some(&a), Some(&b)));
        let mut c = a.clone();
        c.touch = false;
        assert!(emulation_needs_reload(Some(&a), Some(&c)));
        // On and off: the agent and touch both change.
        assert!(emulation_needs_reload(None, Some(&a)));
        assert!(emulation_needs_reload(Some(&a), None));
        assert!(!emulation_needs_reload(None, None));
        // No agent and no touch on either side: a plain resize.
        let plain = emu(json!({"width": 500, "height": 500}));
        assert!(!emulation_needs_reload(None, Some(&plain)));
    }

    #[test]
    fn device_metrics_carry_the_applied_scale() {
        let p = device_metrics_params(&phone(), 0.75);
        assert_eq!(p["width"], 390);
        assert_eq!(p["height"], 844);
        assert_eq!(p["deviceScaleFactor"], 3);
        assert_eq!(p["mobile"], true);
        assert_eq!(p["scale"], 0.75);
        assert_eq!(p["screenWidth"], 390);
        assert_eq!(p["positionX"], 0);
    }

    fn methods(plan: &[CdpCall]) -> Vec<&'static str> {
        plan.iter().map(|c| c.method).collect()
    }

    #[test]
    fn nothing_wanted_and_nothing_held_sends_nothing() {
        assert!(cdp_plan(None, None, false).is_empty());
        let plain = emu(json!({"width": 500, "height": 500}));
        assert!(cdp_plan(Some(&plain), None, false).is_empty());
    }

    #[test]
    fn turning_everything_off_revokes_the_gutters_first() {
        let plan = cdp_plan(None, None, true);
        assert_eq!(
            methods(&plan),
            [
                "Emulation.setSafeAreaInsetsOverride",
                "Emulation.setEmitTouchEventsForMouse",
                "Emulation.setTouchEmulationEnabled",
                "Emulation.setEmulatedMedia",
            ]
        );
        assert_eq!(plan[0].params, json!({"insets": {}}));
        assert_eq!(plan[3].params, json!({"features": []}));
    }

    #[test]
    fn wanting_anything_sends_the_whole_set_with_gutters_last() {
        let media = safe_media(&json!({"prefers-color-scheme": "dark"}));
        let plan = cdp_plan(Some(&phone()), media.as_ref(), false);
        assert_eq!(
            methods(&plan),
            [
                "Emulation.setTouchEmulationEnabled",
                "Emulation.setEmitTouchEventsForMouse",
                "Emulation.setEmulatedMedia",
                "Emulation.setSafeAreaInsetsOverride",
            ]
        );
        assert_eq!(
            plan[0].params,
            json!({"enabled": true, "maxTouchPoints": 1})
        );
        assert_eq!(
            plan[1].params,
            json!({"enabled": true, "configuration": "mobile"})
        );
        assert_eq!(
            plan[2].params,
            json!({"features": [{"name": "prefers-color-scheme", "value": "dark"}]})
        );
        // All eight gutter fields, each Max mirroring its inset.
        let insets = &plan[3].params["insets"];
        assert_eq!(insets["top"], 47.0);
        assert_eq!(insets["topMax"], 47.0);
        assert_eq!(insets["bottom"], 34.0);
        assert_eq!(insets["leftMax"], 0.0);
    }

    #[test]
    fn media_alone_does_not_enable_touch_and_never_sends_max_touch_points_off() {
        let media = safe_media(&json!({"prefers-reduced-motion": "reduce"}));
        let plan = cdp_plan(None, media.as_ref(), false);
        assert_eq!(plan[0].params, json!({"enabled": false}));
        assert_eq!(plan[1].params, json!({"enabled": false}));
        assert_eq!(plan[3].params, json!({"insets": {}}));
    }

    #[test]
    fn the_report_is_all_or_nothing_for_touch_and_media_but_not_for_gutters() {
        let media = safe_media(&json!({"forced-colors": "active"}));
        let ph = phone();
        let all_ok = [
            (CdpTag::Touch, true),
            (CdpTag::TouchMouse, true),
            (CdpTag::Media, true),
            (CdpTag::SafeArea, true),
        ];
        assert_eq!(
            cdp_report(Some(&ph), media.as_ref(), &all_ok),
            (true, true, true)
        );
        let gutters_refused = [
            (CdpTag::Touch, true),
            (CdpTag::TouchMouse, true),
            (CdpTag::Media, true),
            (CdpTag::SafeArea, false),
        ];
        assert_eq!(
            cdp_report(Some(&ph), media.as_ref(), &gutters_refused),
            (true, true, false)
        );
        let touch_refused = [(CdpTag::Touch, false), (CdpTag::SafeArea, true)];
        assert_eq!(
            cdp_report(Some(&ph), media.as_ref(), &touch_refused),
            (false, false, false)
        );
        // Nothing wanted: nothing active, whatever was sent.
        assert_eq!(cdp_report(None, None, &all_ok), (false, false, false));
    }

    #[test]
    fn colours_parse_in_every_hex_spelling() {
        assert_eq!(parse_hex_color("#fff"), Some([255, 255, 255, 255]));
        assert_eq!(parse_hex_color("#0d0e10"), Some([13, 14, 16, 255]));
        assert_eq!(parse_hex_color("#0d0e1080"), Some([13, 14, 16, 128]));
        assert_eq!(parse_hex_color("#abc"), Some([170, 187, 204, 255]));
        for bad in ["", "fff", "#ff", "#fffff", "#gggggg", "red", "#ffffffffff"] {
            assert_eq!(parse_hex_color(bad), None, "{bad}");
        }
        assert_eq!(argb("#0d0e10"), Some(0xFF0D_0E10));
        let p = background_params("#ffffff80").unwrap();
        assert_eq!(p["color"]["r"], 255);
        assert!((p["color"]["a"].as_f64().unwrap() - 128.0 / 255.0).abs() < 1e-9);
    }

    const F: i32 = b'F' as i32;
    const D: i32 = b'D' as i32;
    const J: i32 = b'J' as i32;
    const B: i32 = b'B' as i32;
    const N: i32 = b'N' as i32;
    const P: i32 = b'P' as i32;

    fn acc(key: i32, mods: u32) -> Option<String> {
        pane_accelerator(key, mods)
    }

    #[test]
    fn find_needs_exactly_the_primary_modifier() {
        assert_eq!(acc(F, CONTROL).as_deref(), Some("find"));
        assert_eq!(acc(F, COMMAND).as_deref(), Some("find"));
        assert_eq!(acc(F, CONTROL | SHIFT), None);
        assert_eq!(acc(F, CONTROL | ALT), None);
        assert_eq!(acc(F, 0), None);
    }

    #[test]
    fn tab_switches_tabs_with_ctrl_and_worktrees_with_alt() {
        assert_eq!(acc(VK_TAB, CONTROL).as_deref(), Some("tab:next"));
        assert_eq!(
            acc(VK_TAB, CONTROL | SHIFT).as_deref(),
            Some("tab:previous")
        );
        assert_eq!(acc(VK_TAB, ALT).as_deref(), Some("worktree:next"));
        assert_eq!(
            acc(VK_TAB, ALT | SHIFT).as_deref(),
            Some("worktree:previous")
        );
        assert_eq!(acc(VK_TAB, CONTROL | ALT), None, "both matches neither");
        assert_eq!(acc(VK_TAB, COMMAND), None, "Cmd+Tab is the OS's");
        assert_eq!(acc(VK_TAB, CONTROL | COMMAND), None);
        assert_eq!(acc(VK_TAB, 0), None);
    }

    #[test]
    fn split_next_unread_and_worktree_chords() {
        assert_eq!(acc(D, CONTROL | SHIFT).as_deref(), Some("split"));
        assert_eq!(acc(D, COMMAND | SHIFT).as_deref(), Some("split"));
        assert_eq!(acc(J, COMMAND | SHIFT).as_deref(), Some("next-unread"));
        assert_eq!(acc(D, CONTROL), None);
        assert_eq!(acc(D, CONTROL | SHIFT | ALT), None);
        assert_eq!(
            acc(B, CONTROL | SHIFT).as_deref(),
            Some("worktree:previous")
        );
        assert_eq!(acc(N, CONTROL | SHIFT).as_deref(), Some("worktree:next"));
        // Rule 4 is ctrl-only: Cmd+Shift+N is the app's New Window.
        assert_eq!(acc(N, COMMAND | SHIFT), None);
        assert_eq!(acc(B, COMMAND | SHIFT), None);
    }

    #[test]
    fn digits_pick_projects_and_the_backquote_toggles() {
        assert_eq!(acc(0x31, CONTROL).as_deref(), Some("project:1"));
        assert_eq!(acc(0x39, COMMAND).as_deref(), Some("project:9"));
        assert_eq!(acc(0x30, CONTROL), None, "0 is not a project");
        assert_eq!(acc(0x61, CONTROL).as_deref(), Some("project:1"), "numpad");
        assert_eq!(acc(0x69, CONTROL).as_deref(), Some("project:9"));
        assert_eq!(acc(0x60, CONTROL), None);
        assert_eq!(acc(0x31, CONTROL | SHIFT), None);
        assert_eq!(acc(0x31, CONTROL | ALT), None);
        assert_eq!(acc(0x31, 0), None);
        assert_eq!(
            acc(VK_BACKQUOTE, CONTROL).as_deref(),
            Some("project:toggle")
        );
        assert_eq!(
            acc(VK_BACKQUOTE, COMMAND).as_deref(),
            Some("project:toggle")
        );
        assert_eq!(acc(VK_BACKQUOTE, 0), None);
    }

    #[test]
    fn the_palette_ignores_alt_like_the_original() {
        assert_eq!(acc(P, CONTROL | SHIFT).as_deref(), Some("palette"));
        assert_eq!(acc(P, COMMAND | SHIFT | ALT).as_deref(), Some("palette"));
        assert_eq!(acc(P, CONTROL), None);
        assert_eq!(acc(P, SHIFT), None);
    }

    #[test]
    fn keys_the_app_does_not_forward_stay_the_pages() {
        // Cmd+K, plain letters, arrows with Cmd.
        assert_eq!(acc(b'K' as i32, COMMAND), None);
        assert_eq!(acc(F, 0), None);
        assert_eq!(acc(0x25, COMMAND), None);
    }

    #[test]
    fn only_a_navigation_sourced_focus_can_be_refused() {
        let mut e = FocusEntry::default();
        assert_eq!(
            focus_verdict(&e, 5000.0, true),
            FocusVerdict::Take,
            "no load in flight"
        );
        e.nav_started_at = 4900.0;
        assert_eq!(focus_verdict(&e, 5000.0, true), FocusVerdict::Refuse);
        assert_eq!(
            focus_verdict(&e, 5000.0, false),
            FocusVerdict::Take,
            "a click is never refused"
        );
        e.requested_at = 4990.0;
        assert_eq!(
            focus_verdict(&e, 5000.0, true),
            FocusVerdict::Take,
            "it was asked for"
        );
        e.requested_at = f64::NEG_INFINITY;
        e.focused = true;
        assert_eq!(
            focus_verdict(&e, 5000.0, true),
            FocusVerdict::Take,
            "already held"
        );
    }

    #[test]
    fn find_actions_map_as_the_spec_says() {
        assert_eq!(find_plan("stop", "x"), FindPlan::Stop);
        assert_eq!(find_plan("start", ""), FindPlan::Stop);
        assert_eq!(find_plan("next", ""), FindPlan::Stop);
        assert_eq!(find_plan("start", "foo"), FindPlan::Start("foo".into()));
        assert_eq!(find_plan("next", "foo"), FindPlan::Next("foo".into()));
        assert_eq!(
            find_plan("previous", "foo"),
            FindPlan::Previous("foo".into())
        );
        assert_eq!(find_plan("nope", "foo"), FindPlan::Noop);
    }

    #[test]
    fn certificate_errors_are_named_and_recognised() {
        assert_eq!(cert_error_text(-202), "net::ERR_CERT_AUTHORITY_INVALID");
        assert_eq!(cert_error_text(-201), "net::ERR_CERT_DATE_INVALID");
        assert_eq!(cert_error_text(-299), "net::ERR_CERT (-299)");
        assert!(is_cert_error_code(-200));
        assert!(is_cert_error_code(-219));
        assert!(!is_cert_error_code(-3));
        assert!(!is_cert_error_code(-105));
        assert_eq!(ERR_ABORTED, -3);
    }

    #[test]
    fn the_origin_log_records_dedupes_caps_and_forgets() {
        let mut log = OriginLog::default();
        assert!(log.record("default", "https://a.test"));
        assert!(!log.record("default", "https://a.test"));
        assert!(log.record("default", "http://localhost:3000"));
        assert!(log.record("work", "https://a.test"));
        assert_eq!(
            log.origins("default"),
            ["https://a.test", "http://localhost:3000"]
        );
        assert_eq!(log.origins("none"), [] as [String; 0]);
        assert!(log.forget("default"));
        assert!(!log.forget("default"));
        assert!(log.origins("default").is_empty());
        assert_eq!(log.origins("work"), ["https://a.test"]);

        let mut big = OriginLog::default();
        for i in 0..MAX_ORIGINS_PER_PROFILE + 5 {
            big.record("p", &format!("https://h{i}.test"));
        }
        assert_eq!(big.origins("p").len(), MAX_ORIGINS_PER_PROFILE);
        assert_eq!(big.origins("p")[0], "https://h5.test", "the oldest went");
    }

    #[test]
    fn the_origin_log_round_trips_and_distrusts_its_file() {
        let mut log = OriginLog::default();
        log.record("default", "https://a.test");
        log.record("work", "http://127.0.0.1:8080");
        assert_eq!(OriginLog::from_json(&log.to_json()), log);
        let hostile = json!({
            "default": ["https://ok.test", "file:///etc", 7, "javascript:1", "https://x.test/path"],
            "Bad Name": ["https://a.test"],
            "../x": ["https://a.test"],
            "work": "not a list"
        });
        let read = OriginLog::from_json(&hostile);
        assert_eq!(read.origins("default"), ["https://ok.test"]);
        assert!(read.origins("work").is_empty());
        assert!(read.origins("Bad Name").is_empty());
        assert_eq!(OriginLog::from_json(&json!([1, 2])), OriginLog::default());
        assert_eq!(OriginLog::from_json(&Value::Null), OriginLog::default());
    }

    #[test]
    fn origins_come_from_http_urls_only() {
        assert_eq!(
            http_origin_of("https://A.test:443/x?y").as_deref(),
            Some("https://a.test")
        );
        assert_eq!(
            http_origin_of("http://localhost:3000/").as_deref(),
            Some("http://localhost:3000")
        );
        assert_eq!(http_origin_of("data:text/html,x"), None);
        assert_eq!(http_origin_of("about:blank"), None);
        assert_eq!(http_origin_of("file:///x"), None);
        assert_eq!(http_origin_of("nope"), None);
    }

    #[test]
    fn a_profile_directory_has_no_colon() {
        assert_eq!(profile_dir_name("default"), "persist-veld-browser-default");
        assert!(!profile_dir_name("work-2").contains(':'));
    }

    #[test]
    fn cef_edit_bits_read_as_the_menus_flags() {
        let f = menu_edit_flags(edit_flags::CAN_COPY | edit_flags::CAN_PASTE);
        assert_eq!(f.can_copy, Some(true));
        assert_eq!(f.can_paste, Some(true));
        assert_eq!(f.can_cut, Some(false));
        assert_eq!(f.can_undo, Some(false));
        assert_eq!(f.can_select_all, Some(false));
        assert_eq!(menu_edit_flags(0x7f).can_select_all, Some(true));
        assert_eq!(MENU_ID_USER_FIRST, 26500);
    }

    #[test]
    fn the_cap_is_the_electron_one() {
        assert_eq!(MAX_PANES, 16);
    }
}
