//! Validation for everything the page hands the shell.
//!
//! Ported from `desktop/src/validate.js`. Its own module for one reason: this is
//! the **trust boundary**. The renderer's checks (`normalizeBrowserUrl` in
//! `crates/veld-daemon/ui/src/panes/model.ts`, `devices.ts`) are
//! defence-in-depth; these are the real gate, because a renderer is not a trust
//! boundary. Pure and free of GUI and browser dependencies, so it is tested on every
//! CI run.
//!
//! **Input is `serde_json::Value`, and the numeric rules are JavaScript's.** The
//! Electron validators ran on whatever structured-clone delivered, and the native
//! bridge receives the same payloads as JSON. Where the JS called `Number(raw)`
//! (so `"7"` is 7, `null` is 0, `[]` is 0, `{}` is NaN) this does too —
//! see [`js_number`] — because "stricter than before" is a behaviour change in a
//! privileged process just like "looser". Where the JS tested `typeof`, this
//! matches on the JSON type. JSON has no `undefined`: an absent key and an
//! explicit `null` differ only where the JS distinguished them (`Number(undefined)`
//! is NaN, `Number(null)` is 0), and [`js_number`] takes an `Option` for exactly that.

use std::collections::HashSet;

use serde::Serialize;
use serde_json::{Map, Value, json};
use url::Url;

// ---------------------------------------------------------------------------
// JavaScript semantics the rules depend on
// ---------------------------------------------------------------------------

/// `Number.MAX_SAFE_INTEGER`.
pub(crate) const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

/// JavaScript's `WhiteSpace` + `LineTerminator`, which is what `String.prototype.trim`
/// strips. Not `char::is_whitespace`: Rust's set includes U+0085 (NEL), which JS does
/// not trim, and omits U+FEFF (BOM), which JS does.
pub(crate) fn js_is_whitespace(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}'
}

/// `String.prototype.trim`.
pub(crate) fn js_trim(s: &str) -> &str {
    s.trim_matches(js_is_whitespace)
}

/// `Math.round`: halves go toward +infinity (`-2.5` rounds to `-2`), unlike
/// `f64::round`, which goes away from zero.
pub(crate) fn js_round(x: f64) -> f64 {
    let floor = x.floor();
    if x - floor >= 0.5 { floor + 1.0 } else { floor }
}

/// `s.slice(0, n)` over UTF-16 code units, for a Rust string.
///
/// A JS slice can end between the two halves of a surrogate pair and leave a lone
/// surrogate, which a Rust `String` cannot hold. Here the split character is dropped
/// whole instead: the same text minus one half-character, and valid UTF-8.
pub(crate) fn truncate_utf16(s: &str, units: usize) -> String {
    let mut out = String::new();
    let mut used = 0;
    for c in s.chars() {
        used += c.len_utf16();
        if used > units {
            break;
        }
        out.push(c);
    }
    out
}

/// `s.length` in UTF-16 code units.
pub(crate) fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// JavaScript's `StringToNumber`: trimmed, empty is 0, `Infinity`, `0x`/`0o`/`0b`
/// literals, and decimal literals. Rust's own `f64::from_str` also accepts `inf`,
/// `nan` and `infinity`, which `Number()` turns into NaN, so the grammar is checked
/// first.
fn string_to_number(s: &str) -> f64 {
    let t = js_trim(s);
    if t.is_empty() {
        return 0.0;
    }
    match t {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    let bytes = t.as_bytes();
    if bytes.len() > 2 && bytes[0] == b'0' {
        let radix = match bytes[1] {
            b'x' | b'X' => 16,
            b'o' | b'O' => 8,
            b'b' | b'B' => 2,
            _ => 0,
        };
        if radix != 0 {
            let mut n = 0.0_f64;
            for c in t[2..].chars() {
                match c.to_digit(radix) {
                    Some(d) => n = n * f64::from(radix) + f64::from(d),
                    None => return f64::NAN,
                }
            }
            return n;
        }
    }
    if is_decimal_literal(t) {
        t.parse::<f64>().unwrap_or(f64::NAN)
    } else {
        f64::NAN
    }
}

fn is_decimal_literal(t: &str) -> bool {
    let mut chars = t.chars().peekable();
    if matches!(chars.peek(), Some('+' | '-')) {
        chars.next();
    }
    let mut digits = 0;
    while chars.next_if(char::is_ascii_digit).is_some() {
        digits += 1;
    }
    if chars.next_if_eq(&'.').is_some() {
        while chars.next_if(char::is_ascii_digit).is_some() {
            digits += 1;
        }
    }
    if digits == 0 {
        return false;
    }
    if matches!(chars.peek(), Some('e' | 'E')) {
        chars.next();
        if matches!(chars.peek(), Some('+' | '-')) {
            chars.next();
        }
        let mut exponent = 0;
        while chars.next_if(char::is_ascii_digit).is_some() {
            exponent += 1;
        }
        if exponent == 0 {
            return false;
        }
    }
    chars.peek().is_none()
}

/// `Array.prototype.toString`, which is what `Number([...])` goes through.
fn array_to_string(items: &[Value]) -> String {
    items
        .iter()
        .map(|item| match item {
            Value::Null => String::new(),
            Value::Bool(b) => b.to_string(),
            Value::Number(n) => n.to_string(),
            Value::String(s) => s.clone(),
            Value::Array(inner) => array_to_string(inner),
            Value::Object(_) => "[object Object]".to_owned(),
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// `Number(raw)`. `None` is `undefined` (an absent key), which is NaN, unlike `null`,
/// which is 0.
pub(crate) fn js_number(raw: Option<&Value>) -> f64 {
    match raw {
        None => f64::NAN,
        Some(Value::Null) => 0.0,
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) => string_to_number(s),
        Some(Value::Array(items)) => string_to_number(&array_to_string(items)),
        Some(Value::Object(_)) => f64::NAN,
    }
}

/// `Number.isSafeInteger(v)` for a JSON value. No coercion: `"2"` is not one.
pub(crate) fn as_safe_integer(raw: &Value) -> Option<i64> {
    let n = raw.as_f64()?;
    (n.fract() == 0.0 && n.abs() <= MAX_SAFE_INTEGER).then_some(n as i64)
}

/// A finite `f64` as the JSON number `JSON.stringify` would write: integral values
/// without a fraction.
pub(crate) fn number_value(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < MAX_SAFE_INTEGER {
        json!(n as i64)
    } else {
        json!(n)
    }
}

// ---------------------------------------------------------------------------
// Identifiers
// ---------------------------------------------------------------------------

/// View ids come from the page. Kept to the same charset the daemon accepts for a
/// PTY session id (`/^[A-Za-z0-9_-]{1,64}$/`), since a browser tab id and a terminal
/// tab id are minted by the same generator (`newTabId`).
pub fn is_view_id_str(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Whether the page may address a view by this id.
pub fn is_view_id(id: &Value) -> bool {
    id.as_str().is_some_and(is_view_id_str)
}

/// Whether the page may name this session slot.
///
/// Session slot names become the tail of a browser partition string
/// (`/^[a-z0-9][a-z0-9-]{0,31}$/`). Lowercase, no dots, no slashes, bounded — so a
/// name can never traverse or collide with another namespace's partition.
pub fn is_profile_name(name: &Value) -> bool {
    let Some(name) = name.as_str() else {
        return false;
    };
    let bytes = name.as_bytes();
    let lower_or_digit = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    (1..=32).contains(&bytes.len())
        && lower_or_digit(bytes[0])
        && bytes[1..].iter().all(|&b| lower_or_digit(b) || b == b'-')
}

/// `persist:` so a slot's cookies survive a restart — the point of naming one.
/// Namespaced so it can never collide with the app's own session. (Native analogue:
/// a persistent cookie jar named `veld-browser-<profile>`.)
pub fn partition_for(profile: &str) -> String {
    format!("persist:veld-browser-{profile}")
}

/// A single tab id, as the page names one. Same charset as a view id and a daemon
/// PTY session id — a tab id is all three.
pub fn safe_tab_id(raw: &Value) -> Option<String> {
    raw.as_str()
        .filter(|s| is_view_id_str(s))
        .map(str::to_owned)
}

// ---------------------------------------------------------------------------
// URLs
// ---------------------------------------------------------------------------

/// Only `http(s)`. A browser pane is a preview of a dev server, and every other
/// scheme a URL parser accepts turns one into something else — `file:` into a
/// local-file reader, `javascript:` into script in the pane's own origin, `blob:`
/// and `data:` into content with no origin to attribute.
///
/// Returns the normalised URL, or `None` to reject. Never panics.
pub fn safe_url_str(raw: &str) -> Option<String> {
    if raw.is_empty() {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    matches!(url.scheme(), "http" | "https").then(|| url.to_string())
}

/// [`safe_url_str`] for a payload value: a non-string is a rejection.
pub fn safe_url(raw: &Value) -> Option<String> {
    safe_url_str(raw.as_str()?)
}

// ---------------------------------------------------------------------------
// Device emulation
// ---------------------------------------------------------------------------

/// Emulated viewport bounds, mirroring `MIN_DEVICE_PX`/`MAX_DEVICE_PX` in
/// `crates/veld-daemon/ui/src/panes/devices.ts`.
///
/// Restated rather than shared for the same reason [`safe_url`] restates
/// `normalizeBrowserUrl`: this is the copy that guards the privileged process, and
/// the renderer's is defence-in-depth. The renderer's numbers are what the pane's
/// controls offer; these are what the shell will actually apply.
pub const MIN_DEVICE_PX: f64 = 120.0;
/// See [`MIN_DEVICE_PX`].
pub const MAX_DEVICE_PX: f64 = 4096.0;
/// Longest user-agent string the shell will put in a request header.
pub const MAX_UA_LEN: usize = 512;
/// Lowest page zoom factor accepted (Chromium's own range).
pub const MIN_ZOOM: f64 = 0.25;
/// Highest page zoom factor accepted (Chromium's own range).
pub const MAX_ZOOM: f64 = 3.0;
/// A screen scaled below this is a few pixels of page; treat it as the floor rather
/// than rendering into nothing.
pub const MIN_SCALE: f64 = 0.02;
/// Largest screen corner radius, in drawn pixels.
pub const MAX_DEVICE_RADIUS: f64 = 64.0;
/// Mirrors `MAX_SAFE_AREA_PX` in the renderer's `panes/devices.ts`.
pub const MAX_SAFE_AREA_PX: f64 = 200.0;

/// A user-agent string the shell is willing to put in a request header, or `None`.
///
/// This is the one field of an emulation that leaves the process as protocol rather
/// than as geometry, so it is the one with a real threat behind it: the override
/// takes a header value, and a CR or LF in it is header injection against every
/// origin the pane visits. Printable ASCII only, bounded, and **rejected rather
/// than repaired** — a UA with a newline in it is not a UA with a typo.
pub fn safe_user_agent(raw: &Value) -> Option<String> {
    let text = js_trim(raw.as_str()?);
    if text.is_empty() || utf16_len(text) > MAX_UA_LEN {
        return None;
    }
    text.bytes()
        .all(|b| (0x20..=0x7e).contains(&b))
        .then(|| text.to_owned())
}

fn clamp_device_px(raw: Option<&Value>) -> Option<u32> {
    let v = js_number(raw);
    v.is_finite()
        .then(|| js_round(v).clamp(MIN_DEVICE_PX, MAX_DEVICE_PX) as u32)
}

/// The safe-area gutters of an emulated screen, in CSS pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct SafeArea {
    /// Top gutter.
    pub top: u32,
    /// Right gutter.
    pub right: u32,
    /// Bottom gutter.
    pub bottom: u32,
    /// Left gutter.
    pub left: u32,
}

/// The device-emulation parameters the page asked for, normalised.
///
/// Field parity with `PaneEmulation` (`crates/veld-daemon/ui/src/panes/devices.ts`) is
/// maintained by hand: nothing type-checks the two shapes against each other. A field
/// added there and forgotten here is silently *dropped at this boundary* — working
/// in a browser tab, absent in the desktop app, which is this codebase's worst
/// failure shape. The renderer holds the drift gate (a test asserting the exact key
/// set); this is the pointer from the side that does the dropping.
///
/// There is deliberately no `fit` (nor the preset id `device`). It reaches this
/// process on the wire and is dropped here: fitting is a question about the *pane*,
/// answered by `deviceLayout` in the renderer, which then sends the resulting factor
/// with the bounds. A validated field with no reader is an invitation to make the
/// shell re-derive the scale, which is the two-owners drift that split ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Emulation {
    /// Viewport width, clamped to the device range.
    pub width: u32,
    /// Viewport height, clamped to the device range.
    pub height: u32,
    /// Integer device scale factor; `0` means "the host display's own".
    pub device_scale_factor: u32,
    /// Whether to emulate a mobile device.
    pub mobile: bool,
    /// Whether to emulate touch input.
    pub touch: bool,
    /// A validated user agent, or `None`. A hostile UA drops only the UA.
    pub user_agent: Option<String>,
    /// Safe-area gutters, `None` when all four are zero.
    pub safe_area: Option<SafeArea>,
}

/// The device-emulation parameters the page asked for, normalised, or `None`.
///
/// `None` means "no emulation", which is also what an unusable payload degrades to:
/// a view showing itself at pane size is a correct state, while a view at a size
/// derived from `NaN` is not. Only the fields the browser's device-emulation call
/// consumes come out of here — see [`Emulation`] for what is dropped and why.
pub fn safe_emulation(raw: &Value) -> Option<Emulation> {
    let obj = raw.as_object()?;
    let width = clamp_device_px(obj.get("width"))?;
    let height = clamp_device_px(obj.get("height"))?;
    let dsf = js_number(obj.get("deviceScaleFactor"));
    Some(Emulation {
        width,
        height,
        // Typed Integer by the emulation API, and 0 means "the host display's own".
        device_scale_factor: if dsf.is_finite() {
            js_round(dsf).clamp(0.0, 4.0) as u32
        } else {
            0
        },
        mobile: obj.get("mobile") == Some(&Value::Bool(true)),
        touch: obj.get("touch") == Some(&Value::Bool(true)),
        user_agent: obj.get("ua").and_then(safe_user_agent),
        safe_area: obj.get("safeArea").and_then(safe_area_insets),
    })
}

/// The safe-area gutters a pane asked for, normalised, or `None` for none.
///
/// These become `Emulation.setSafeAreaInsetsOverride`, which is stricter than most of
/// this file's targets and strict in both directions: a fractional or string inset
/// is refused outright (`Invalid parameters`, which would reject the whole applier's
/// round), a negative one is accepted and silently clamped to zero, and an absurd one
/// is accepted *literally* — an inset of 100000 lays the page out inside a 100000px
/// gutter. So integers, floored at 0 and capped, per side.
///
/// All-zero collapses to `None`, keeping one representation of "no gutters" on this
/// side of the wire too: the applier tests this to decide whether the shared debugger
/// session is wanted at all, and two spellings of off would mean a session held for
/// an override that does nothing.
pub fn safe_area_insets(raw: &Value) -> Option<SafeArea> {
    let obj = raw.as_object()?;
    let side = |key: &str| {
        let n = js_number(obj.get(key));
        if n.is_finite() {
            js_round(n).clamp(0.0, MAX_SAFE_AREA_PX) as u32
        } else {
            0
        }
    };
    let insets = SafeArea {
        top: side("top"),
        right: side("right"),
        bottom: side("bottom"),
        left: side("left"),
    };
    (insets.top | insets.right | insets.bottom | insets.left != 0).then_some(insets)
}

/// The media-feature values a pane may ask the browser to emulate.
///
/// An allow-list rather than a string pass-through: these go straight into
/// `Emulation.setEmulatedMedia`, and the set of legal values per feature is fixed by
/// the CSS specs. Anything else is dropped, which means "whatever the host reports" —
/// the same thing as not overriding it.
pub const MEDIA_VALUES: [(&str, &[&str]); 3] = [
    ("prefers-color-scheme", &["light", "dark"]),
    ("prefers-reduced-motion", &["reduce", "no-preference"]),
    ("forced-colors", &["active", "none"]),
];

/// A media override set; each field is present only when the page's value was legal.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct MediaOverrides {
    /// `prefers-color-scheme`: `light` or `dark`.
    #[serde(
        rename = "prefers-color-scheme",
        skip_serializing_if = "Option::is_none"
    )]
    pub prefers_color_scheme: Option<String>,
    /// `prefers-reduced-motion`: `reduce` or `no-preference`.
    #[serde(
        rename = "prefers-reduced-motion",
        skip_serializing_if = "Option::is_none"
    )]
    pub prefers_reduced_motion: Option<String>,
    /// `forced-colors`: `active` or `none`.
    #[serde(rename = "forced-colors", skip_serializing_if = "Option::is_none")]
    pub forced_colors: Option<String>,
}

/// A media override set, with every unrecognised feature and value removed.
///
/// Returns `None` when nothing survives, so "no overrides" has one representation
/// rather than two — the shell tests it to decide whether the debugger is needed at
/// all.
pub fn safe_media(raw: &Value) -> Option<MediaOverrides> {
    let obj = raw.as_object()?;
    let pick = |feature: &str| {
        let allowed = MEDIA_VALUES.iter().find(|(f, _)| *f == feature)?.1;
        let value = obj.get(feature)?.as_str()?;
        allowed.contains(&value).then(|| value.to_owned())
    };
    let out = MediaOverrides {
        prefers_color_scheme: pick("prefers-color-scheme"),
        prefers_reduced_motion: pick("prefers-reduced-motion"),
        forced_colors: pick("forced-colors"),
    };
    (out != MediaOverrides::default()).then_some(out)
}

// ---------------------------------------------------------------------------
// Permission rules
// ---------------------------------------------------------------------------

/// Whether a permission rule handed over IPC has the shape the matcher expects.
///
/// This one guards *grants* — it decides which rules are allowed to answer a
/// permission request for arbitrary web content.
///
/// The daemon normalises these (`veld_core::ide::OriginPattern`) and the renderer only
/// relays them, but this process must not take that on trust. In particular it
/// re-applies the **wildcard confinement**: `veld_core` spends its longest comment
/// refusing `*.com`, and a copy of the check that omitted it would let a single
/// crafted rule grant every host under a TLD.
pub fn is_permission_rule(rule: &Value, permission_ids: &[&str]) -> bool {
    let Some(origin) = rule.get("origin").and_then(Value::as_object) else {
        return false;
    };
    if !matches!(
        origin.get("scheme").and_then(Value::as_str),
        Some("http" | "https")
    ) {
        return false;
    }
    let Some(host) = origin.get("host").and_then(Value::as_str) else {
        return false;
    };
    if host.is_empty() {
        return false;
    }
    // The host is the *matchable* part and must never carry a `*` of its own — the
    // wildcard is a separate flag, and a `*` left in the string would be compared
    // literally and silently match nothing, or worse be treated as a label.
    if host.contains('*') {
        return false;
    }
    match origin.get("wildcard") {
        None => {}
        Some(Value::Bool(true)) => {
            // One label under a wildcard is a whole TLD. `.localhost` is the deliberate
            // exception — RFC 6761 pins it to loopback.
            if !host.contains('.') && host != "localhost" {
                return false;
            }
            // An IP literal has no subdomains, so `*.` over one is meaningless.
            if host.starts_with('[') {
                return false;
            }
        }
        Some(Value::Bool(false)) => {}
        Some(_) => return false,
    }
    match origin.get("port") {
        None | Some(Value::Null) => {}
        Some(Value::Number(n)) => {
            let integral = n.is_i64() || n.is_u64() || n.as_f64().is_some_and(|f| f.fract() == 0.0);
            if !integral {
                return false;
            }
        }
        Some(_) => return false,
    }
    let ids = |list: Option<&Value>| match list {
        None => true,
        Some(Value::Array(items)) => items
            .iter()
            .all(|id| id.as_str().is_some_and(|s| permission_ids.contains(&s))),
        Some(_) => false,
    };
    ids(rule.get("allow")) && ids(rule.get("deny"))
}

// ---------------------------------------------------------------------------
// Colours, zoom, scale, radius
// ---------------------------------------------------------------------------

/// A CSS hex colour the shell is willing to hand to the view's background-colour
/// call, or `None`.
///
/// The page sends its own theme's surface colour so a view does not flash white in a
/// dark app before the guest paints. Hex only, and matched whole: Chromium accepts a
/// broad colour syntax, and there is no reason for this to be a place where a
/// page-supplied string is parsed liberally. Returns the trimmed original case.
pub fn safe_color(raw: &Value) -> Option<String> {
    let text = js_trim(raw.as_str()?);
    let digits = text.strip_prefix('#')?;
    (matches!(digits.len(), 3 | 6 | 8) && digits.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| text.to_owned())
}

/// A page zoom factor within Chromium's own range, or `None`, for an already-numeric
/// value. The call it feeds throws on a non-positive factor, and the pane is not a
/// trusted caller.
pub fn clamp_zoom(n: f64) -> Option<f64> {
    (n.is_finite() && n > 0.0).then(|| n.clamp(MIN_ZOOM, MAX_ZOOM))
}

/// [`clamp_zoom`] over a payload value, with `Number(raw)` coercion.
pub fn safe_zoom(raw: &Value) -> Option<f64> {
    clamp_zoom(js_number(Some(raw)))
}

/// The factor an emulated viewport is rendered at inside the view's box, clamped, for
/// an already-numeric value.
///
/// Computed by the renderer, which owns the pane's geometry (`deviceLayout` in
/// `panes/devices.ts`) — the shell only has to make sure the number it applies is
/// usable. Never above 1: emulation shrinks a screen to fit a pane, and magnifying one
/// is what page zoom is for. Never at zero either, which would render the page into
/// nothing and look identical to a broken view.
pub fn clamp_scale(n: f64) -> f64 {
    if !n.is_finite() || n <= 0.0 {
        return 1.0;
    }
    n.clamp(MIN_SCALE, 1.0)
}

/// [`clamp_scale`] over a payload value, with `Number(raw)` coercion.
pub fn safe_scale(raw: &Value) -> f64 {
    clamp_scale(js_number(Some(raw)))
}

/// The screen's corner radius, in the pixels the view is actually drawn at, for an
/// already-numeric value. Already scaled by the renderer, so this only bounds it.
pub fn clamp_radius(n: f64) -> u32 {
    if !n.is_finite() || n <= 0.0 {
        return 0;
    }
    js_round(n).min(MAX_DEVICE_RADIUS) as u32
}

/// [`clamp_radius`] over a payload value, with `Number(raw)` coercion.
pub fn safe_radius(raw: &Value) -> u32 {
    clamp_radius(js_number(Some(raw)))
}

// ---------------------------------------------------------------------------
// Window transfers (detach / hand-back)
// ---------------------------------------------------------------------------
//
// A tab record travels renderer -> main -> *another* renderer: out of the window it
// is being pulled from, held by the main process, and into the layout of the window
// that receives it — as a seed on a detach, or the pending-adopt queue on a
// hand-back.
//
// The **semantic** gate for one of these is `parseTab` in
// `crates/veld-daemon/ui/src/panes/model.ts`, which every restored layout already
// goes through — it re-validates the URL, the emulation and the zoom on the way in,
// and it is the copy with the tests. Restating it here would be a second owner of a
// shape that has already drifted once, so this side checks only what the *shell* is
// exposed to and the renderer cannot check for itself — that the payload is
// structurally a tab, and that it is small enough for the main process to hold and
// hand on.

/// Pane kinds, mirroring `PANE_KINDS` in `panes/model.ts` (a test parses that file
/// and compares). A kind missing here is a tab that cannot be detached; a stale extra
/// one is inert, because the receiving renderer validates the kind again.
pub const PANE_KINDS: [&str; 6] = ["terminal", "browser", "logs", "nodes", "file", "new"];

/// Ceiling on a serialized seed, in **UTF-8 bytes**.
///
/// Bytes rather than string length, because the two differ by up to 4x and the
/// earlier version measured the wrong one. A tab's `title` comes from a page the user
/// is previewing — arbitrary web content — so a document title of 50 000 CJK
/// characters produced a 50 KB string that passed a 64 KB check and a 200 KB payload
/// that did not. It mattered because the seed used to ride the new process's command
/// line, and an over-long argument fails the *launch*: the window never appeared,
/// after the origin had already released its tabs.
///
/// The seed no longer goes near argv, so this is now a bound on what the main process
/// will hold and hand over. Kept, and kept honest, because "we moved it, so the size
/// stopped mattering" is how the next transport inherits the same bug.
pub const MAX_SEED_BYTES: usize = 65_536;

/// Ceiling on one tab, in UTF-8 bytes.
///
/// [`safe_transfer_tab`] deliberately carries unknown fields through, so the tab is
/// the place a page-controlled string can grow without limit — and a *snapshot* is
/// retained in the main process and re-copied on every layout change, with no
/// seed-sized total to stop it. `title` is truncated rather than rejected, because a
/// long page title is ordinary; anything still oversized after that is not a tab this
/// shell needs to carry.
pub const MAX_TAB_BYTES: usize = 8192;

/// How many tabs one transfer may carry. Two docks of a window that has hit its view
/// budget, with room to spare.
pub const MAX_TRANSFER_TABS: usize = 64;

/// Titles are shown in a native title bar and nowhere else; bound them and strip the
/// control characters a title bar would render as boxes.
pub const MAX_TITLE_LEN: usize = 200;

/// How many tabs one window's strip may report.
///
/// **Not [`MAX_TRANSFER_TABS`].** That one bounds a *transfer*, which is at most the
/// two docks of a window that has hit its view budget; a strip has no such ceiling —
/// `addTab` appends freely, and a long-lived session accumulates. At 64 the
/// truncation was silent *and* undetectable: the shell still answered non-`None`, so
/// the renderer's own fallback never ran, and the tabs past the cut were simply
/// unreachable by keyboard for the life of the window.
///
/// Kept as a bound rather than removed, because the list is retained in the
/// privileged process at a page's request. 512 ids x 64 chars x 8 windows is well
/// under a megabyte, and is far past any strip a person can read.
pub const MAX_STRIP_TABS: usize = 512;

fn is_control(c: char) -> bool {
    matches!(c, '\u{0}'..='\u{1f}' | '\u{7f}')
}

/// A window title, or `None`.
///
/// Control characters become spaces rather than rejecting the whole title: a page
/// title carrying a stray newline is common and still worth showing. Truncated to
/// [`MAX_TITLE_LEN`] UTF-16 units.
pub fn safe_title(raw: &Value) -> Option<String> {
    let replaced: String = raw
        .as_str()?
        .chars()
        .map(|c| if is_control(c) { ' ' } else { c })
        .collect();
    let text = js_trim(&replaced);
    (!text.is_empty()).then(|| truncate_utf16(text, MAX_TITLE_LEN))
}

/// A worktree id, which is a SQLite rowid on the daemon side: `Number(raw)` must be a
/// safe integer above zero (so `"7"` is accepted).
pub fn safe_worktree_id(raw: &Value) -> Option<u64> {
    worktree_id_from_number(js_number(Some(raw)))
}

fn worktree_id_from_number(n: f64) -> Option<u64> {
    (n.is_finite() && n.fract() == 0.0 && n.abs() <= MAX_SAFE_INTEGER && n > 0.0)
        .then_some(n as u64)
}

/// A repository root, which the shell only ever puts in the `?repo=` parameter of a
/// URL it builds itself.
///
/// Not checked against the filesystem: the shell has no opinion about which checkouts
/// exist, the daemon does, and a `?repo=` that resolves to nothing already falls back
/// to the first repo in the UI. Bounded (4096 UTF-16 units) and control-character free
/// so it cannot bloat or split the URL it lands in. A space is legal and survives.
pub fn safe_repo_root(raw: &Value) -> Option<String> {
    let text = raw.as_str()?;
    if text.is_empty() || utf16_len(text) > 4096 || text.chars().any(is_control) {
        return None;
    }
    Some(text.to_owned())
}

/// One transferred tab, structurally, or `None`.
///
/// Unknown fields are carried through rather than dropped — the receiving renderer's
/// `parseTab` is what decides which of them mean anything, and a shell that silently
/// ate a field added on the renderer side would produce exactly the "works in a
/// browser tab, missing in the app" failure [`Emulation`]'s comment warns about.
///
/// Two fields on a tab are written by content rather than by the app, so both are
/// truncated rather than allowed to set the size of everything downstream: `title`
/// for a previewed page (`document.title` is pushed onto the tab record), and
/// `termTitle` for the OSC 0/2 title a terminal's own process sets — which every
/// config-declared pane now adopts by default, not just an opted-in one. Untruncated,
/// either can push the tab past [`MAX_TAB_BYTES`], and the tab is then dropped from
/// the transfer with nothing on screen to say a dragged pane went nowhere.
///
/// `termTitle` is cut by code point, not code unit: the renderer already clamps it to
/// [`MAX_TITLE_LEN`] code points, so an all-astral title can be twice that many units,
/// and a second unit-wise slice is exactly how a surrogate pair gets cut in half.
///
/// A `Value` is always JSON data, so the JS's "round-trip through JSON to reject
/// cyclic or unserialisable input" has nothing left to reject here.
pub fn safe_transfer_tab(raw: &Value) -> Option<Value> {
    let obj = raw.as_object()?;
    if !is_view_id(obj.get("id")?) {
        return None;
    }
    if !obj
        .get("kind")
        .and_then(Value::as_str)
        .is_some_and(|k| PANE_KINDS.contains(&k))
    {
        return None;
    }
    let mut round = raw.clone();
    if let Some(Value::String(title)) = round.get_mut("title") {
        *title = truncate_utf16(title, MAX_TITLE_LEN);
    }
    if let Some(Value::String(title)) = round.get_mut("termTitle") {
        *title = title.chars().take(MAX_TITLE_LEN).collect();
    }
    (serde_json::to_string(&round).ok()?.len() <= MAX_TAB_BYTES).then_some(round)
}

/// A transfer's tabs, deduplicated by id and bounded. Two tabs sharing an id would
/// fight over one shell in the window that receives them.
pub fn safe_transfer_tabs(raw: &Value) -> Vec<Value> {
    let Some(entries) = raw.as_array() else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for entry in entries {
        let Some(tab) = safe_transfer_tab(entry) else {
            continue;
        };
        let id = tab["id"].as_str().unwrap_or_default().to_owned();
        if !seen.insert(id) {
            continue;
        }
        out.push(tab);
        if out.len() >= MAX_TRANSFER_TABS {
            break;
        }
    }
    out
}

/// A window's tab ids in strip order, for the cross-window cycle order.
///
/// Deduplicated and bounded like [`safe_transfer_tabs`], and for the same two reasons:
/// a repeated id would appear twice in the cycle and the same press would land on it
/// twice in a row, and the list is *retained* on the record rather than consumed, so
/// its size is a page-controlled allocation this process holds.
///
/// Ids only — no titles, no URLs. Cycling needs to know what order the tabs are in and
/// which one is active, and nothing else; carrying the rest would put a second copy of
/// every browser pane's URL in the privileged process for a feature that never reads
/// it.
pub fn safe_tab_ids(raw: &Value) -> Vec<String> {
    let Some(entries) = raw.as_array() else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for entry in entries {
        let Some(id) = safe_tab_id(entry) else {
            continue;
        };
        if !seen.insert(id.clone()) {
            continue;
        }
        out.push(id);
        if out.len() >= MAX_STRIP_TABS {
            break;
        }
    }
    out
}

/// The layout a detached window boots with (a JSON document), or `None` when there is
/// nothing to seed or it is too large to carry.
///
/// Held by the main process and handed to the new renderer — **not** on a command
/// line, which is where it started and which was wrong on two counts; that history is
/// in [`MAX_SEED_BYTES`].
///
/// Built here rather than forwarded from the page, so the shell decides its shape and
/// its size. The result is read by `parseLayouts` in the new renderer, which is what
/// makes it a *layout* rather than a blob: it requires exactly two docks, so the second
/// is present and empty. A `ratio` that is not a number must not reach the JSON as
/// NaN, which serializes to `null`; it falls back to `0.5`, but through `Number(raw)`,
/// so `null` and `""` are the finite `0`.
pub fn build_seed_layout(worktree_id: u64, tabs: &[Value], ratio: &Value) -> Option<String> {
    let first = tabs.first()?;
    let r = js_number(Some(ratio));
    let seed = json!({
        worktree_id.to_string(): {
            "docks": [
                { "tabs": tabs, "activeId": first.get("id").cloned().unwrap_or(Value::Null) },
                { "tabs": [], "activeId": null },
            ],
            "ratio": number_value(if r.is_finite() { r } else { 0.5 }),
            "focused": 0,
        }
    })
    .to_string();
    (seed.len() <= MAX_SEED_BYTES).then_some(seed)
}

/// What a seed yields when handed back: the worktree and the tabs it carried.
#[derive(Debug, Clone, PartialEq)]
pub struct SeedTransfer {
    /// The worktree the seed was keyed by.
    pub worktree_id: u64,
    /// The validated tabs found in its docks.
    pub tabs: Vec<Value>,
}

/// `Object.entries` order: array-index-like keys ascending, then the rest. (The rest
/// is in the map's own order, which is sorted rather than insertion order here — only
/// non-canonical integer spellings such as `"007"` can tell, and a seed this shell
/// builds never has them.)
fn js_entry_order(map: &Map<String, Value>) -> Vec<(&String, &Value)> {
    let index_of = |key: &str| {
        let canonical = key == "0" || (!key.starts_with('0') && !key.is_empty());
        (canonical && key.bytes().all(|b| b.is_ascii_digit()))
            .then(|| key.parse::<u64>().ok())
            .flatten()
            .filter(|&n| n < u64::from(u32::MAX))
    };
    let mut indexed: Vec<_> = map
        .iter()
        .filter_map(|(k, v)| index_of(k).map(|n| (n, k, v)))
        .collect();
    indexed.sort_by_key(|(n, _, _)| *n);
    let rest = map.iter().filter(|(k, _)| index_of(k).is_none());
    indexed
        .into_iter()
        .map(|(_, k, v)| (k, v))
        .chain(rest)
        .collect()
}

/// Recover a hand-back payload from a seed, for a detached window that closed before
/// its renderer ever reported one.
///
/// The window is opened, the origin lets its tabs go, and then the window is closed
/// during the up-to-two-second daemon check — or while the waiting page is up. There
/// is no snapshot yet, so without this the tabs exist in no layout anywhere and their
/// shells die at the detach grace. The seed is exactly the set that was handed over,
/// which makes it the right thing to hand back.
pub fn transfer_from_seed(seed: &str) -> Option<SeedTransfer> {
    if seed.is_empty() {
        return None;
    }
    let parsed: Value = serde_json::from_str(seed).ok()?;
    let layouts = parsed.as_object()?;
    for (key, layout) in js_entry_order(layouts) {
        let Some(worktree_id) = worktree_id_from_number(string_to_number(key)) else {
            continue;
        };
        let docks = layout.get("docks").and_then(Value::as_array);
        let raw_tabs: Vec<Value> = docks
            .into_iter()
            .flatten()
            .filter_map(|dock| dock.get("tabs").and_then(Value::as_array))
            .flatten()
            .cloned()
            .collect();
        let tabs = safe_transfer_tabs(&Value::Array(raw_tabs));
        if !tabs.is_empty() {
            return Some(SeedTransfer { worktree_id, tabs });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    //! Ported from `desktop/src/validate.test.js` (26 cases), plus extra cases for
    //! `transfer_from_seed` and the JS number coercion the rules lean on, which the
    //! JS suite never exercised directly.

    use super::*;

    fn arr(n: usize, f: impl Fn(usize) -> Value) -> Value {
        Value::Array((0..n).map(f).collect())
    }

    #[test]
    fn safe_url_accepts_only_http_s() {
        assert_eq!(
            safe_url(&json!("http://localhost:3000/")).as_deref(),
            Some("http://localhost:3000/")
        );
        assert_eq!(
            safe_url(&json!("https://web.dev.veld.localhost/a?b=1#c")).as_deref(),
            Some("https://web.dev.veld.localhost/a?b=1#c")
        );

        // Each of these turns a preview pane into something else.
        for hostile in [
            "javascript:alert(1)",
            "file:///etc/passwd",
            "data:text/html,<b>x",
            "blob:https://x.test/1234",
            "chrome://settings",
            "devtools://devtools/bundled/inspector.html",
            "about:blank",
            "ws://localhost:19899/api/pty/attach",
            "mailto:someone@example.com",
            "tel:+15550100",
        ] {
            assert_eq!(safe_url(&json!(hostile)), None, "{hostile}");
        }

        // Non-strings and junk must return None, never panic — this runs on every
        // navigate from the page. (`undefined` is `null` on a JSON wire.)
        for junk in [
            json!(""),
            json!("   "),
            json!("http://"),
            json!("not a url"),
            json!(null),
            json!(42),
            json!({}),
            json!([]),
        ] {
            assert_eq!(safe_url(&junk), None, "{junk}");
        }
    }

    #[test]
    fn safe_url_does_not_lose_the_port_path_query_or_credentials_free_host() {
        // The renderer sends an already-normalised URL; the shell must not mangle it.
        assert_eq!(
            safe_url(&json!("http://127.0.0.1:5199/ide?repo=%2Ftmp%2Fx&wt=1")).as_deref(),
            Some("http://127.0.0.1:5199/ide?repo=%2Ftmp%2Fx&wt=1")
        );
        assert_eq!(
            safe_url(&json!("http://[::1]:3000/")).as_deref(),
            Some("http://[::1]:3000/")
        );
    }

    #[test]
    fn is_view_id_matches_the_daemons_session_id_charset() {
        assert!(is_view_id(&json!("probe-a")));
        assert!(is_view_id(&json!("0f9c1e42-6b3a-4d5f-9a1b-2c3d4e5f6a7b")));
        assert!(is_view_id(&json!("a".repeat(64))));

        assert!(!is_view_id(&json!("a".repeat(65))), "bounded");
        assert!(!is_view_id(&json!("")), "non-empty");
        for bad in [
            json!("../etc"),
            json!("a/b"),
            json!("a b"),
            json!("a.b"),
            json!("a:b"),
            json!("üñ"),
            json!("a\n"),
            json!(null),
            json!(7),
            json!({}),
        ] {
            assert!(!is_view_id(&bad), "{bad}");
        }
    }

    #[test]
    fn is_profile_name_cannot_escape_its_partition_namespace() {
        for ok in ["default", "otter", "session-2", "a", "0", &"a".repeat(32)] {
            assert!(is_profile_name(&json!(ok)), "{ok}");
        }
        for bad in [
            json!("../etc"),
            json!("a/b"),
            json!("persist:other"),
            json!("Otter"), // uppercase would make two names for one jar
            json!("-leading"),
            json!(".dotfile"),
            json!("a".repeat(33)),
            json!(""),
            json!(null),
            json!({}),
        ] {
            assert!(!is_profile_name(&bad), "{bad}");
        }
    }

    #[test]
    fn partition_for_is_namespaced_and_persistent() {
        assert_eq!(partition_for("otter"), "persist:veld-browser-otter");
        // `persist:` is what makes a named session mean anything across restarts, and
        // the prefix is what keeps it out of the app's own session.
        assert!(partition_for("default").starts_with("persist:veld-browser-"));
    }

    #[test]
    fn safe_user_agent_refuses_anything_that_could_not_be_a_header_value() {
        let real = "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Mobile/15E148 Safari/604.1";
        assert_eq!(safe_user_agent(&json!(real)).as_deref(), Some(real));
        assert_eq!(
            safe_user_agent(&json!("  trimmed/1.0  ")).as_deref(),
            Some("trimmed/1.0")
        );

        // The reason this function exists: the override takes a header value, so a CR
        // or LF in it is header injection against every origin the pane visits.
        for hostile in [
            "UA/1.0\r\nX-Injected: 1",
            "UA/1.0\nX-Injected: 1",
            "UA/1.0\r\n\r\nGET /admin HTTP/1.1",
            "UA/1.0\u{0}embedded",
            "UA/1.0\tTabbed",
            "UA/1.0 üñïçø∂é",
        ] {
            assert_eq!(safe_user_agent(&json!(hostile)), None, "{hostile:?}");
        }

        // Bounded, and non-strings are a None rather than a panic — this is on the
        // path of every emulation the page sets.
        assert_eq!(
            safe_user_agent(&json!("a".repeat(512))),
            Some("a".repeat(512))
        );
        assert_eq!(safe_user_agent(&json!("a".repeat(513))), None);
        for junk in [
            json!(""),
            json!("   "),
            json!(null),
            json!(42),
            json!({}),
            json!([]),
        ] {
            assert_eq!(safe_user_agent(&junk), None, "{junk}");
        }
    }

    #[test]
    fn safe_emulation_clamps_every_number_and_keeps_only_what_the_browser_consumes() {
        assert_eq!(
            safe_emulation(&json!({
                "device": "iphone-pro",
                "width": 393,
                "height": 852,
                "deviceScaleFactor": 3,
                "mobile": true,
                "touch": true,
                "ua": "UA/1.0",
                "fit": true,
                "safeArea": { "top": 59, "right": 0, "bottom": 34, "left": 0 },
            })),
            Some(Emulation {
                width: 393,
                height: 852,
                device_scale_factor: 3,
                mobile: true,
                touch: true,
                user_agent: Some("UA/1.0".into()),
                safe_area: Some(SafeArea {
                    top: 59,
                    right: 0,
                    bottom: 34,
                    left: 0
                }),
                // No `fit`: it arrives on the wire and is dropped here, because
                // fitting is a question about the pane that `deviceLayout` answers in
                // the renderer.
            })
        );

        let emulate = |v: Value| safe_emulation(&v).unwrap();
        // Out of range in both directions, and fractional sizes rounded.
        assert_eq!(emulate(json!({"width": 1, "height": 99999})).width, 120);
        assert_eq!(emulate(json!({"width": 1, "height": 99999})).height, 4096);
        assert_eq!(emulate(json!({"width": 390.6, "height": 800.2})).width, 391);

        // `deviceScaleFactor` is an integer, and 0 means "the display's own" — which
        // is also the honest answer for a value that makes no sense.
        let dsf = |v: Value| emulate(json!({"width": 400, "height": 800, "deviceScaleFactor": v}));
        assert_eq!(dsf(json!(2.625)).device_scale_factor, 3);
        assert_eq!(dsf(json!(-1)).device_scale_factor, 0);
        assert_eq!(dsf(json!(99)).device_scale_factor, 4);
        assert_eq!(dsf(json!("x")).device_scale_factor, 0);

        // Flags default to off. `fit` is not part of this shape at all — see above.
        let bare = emulate(json!({"width": 400, "height": 800}));
        assert!(!bare.mobile);
        assert!(!bare.touch);
        assert_eq!(bare.user_agent, None);
        assert!(!emulate(json!({"width": 400, "height": 800, "mobile": "yes"})).mobile);

        // A hostile user agent drops the UA, not the emulation: the size is still a
        // legitimate thing to apply.
        assert_eq!(
            emulate(json!({"width": 400, "height": 800, "ua": "UA\r\nX: 1"})).user_agent,
            None
        );

        // Unusable payloads degrade to "no emulation", which is a correct state.
        for junk in [
            json!(null),
            json!(42),
            json!("iphone"),
            json!([]),
            json!({}),
            json!({"width": 400}),
            json!({"width": "x", "height": 8}),
        ] {
            assert_eq!(safe_emulation(&junk), None, "{junk}");
        }
    }

    #[test]
    fn safe_emulation_forwards_exactly_the_fields_the_browser_applies() {
        // The other half of the drift gate. Its twin lives in
        // `crates/veld-daemon/ui/src/panes/devices.test.ts` ("the emulation's field
        // set") and catches a field *appearing* on the renderer's `PaneEmulation`; this
        // one catches a field quietly *vanishing* from what this process forwards — a
        // rename here, or a dropped `touch`, is otherwise silent in both packages: the
        // pane keeps offering the control and the shell stops applying it.
        //
        // `device` and `fit` are absent on purpose and documented on `Emulation`.
        let emulation = safe_emulation(&json!({"width": 400, "height": 800, "ua": "UA/1.0"}));
        let value = serde_json::to_value(emulation.unwrap()).unwrap();
        let mut keys: Vec<_> = value.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(
            keys,
            [
                "deviceScaleFactor",
                "height",
                "mobile",
                "safeArea",
                "touch",
                "userAgent",
                "width"
            ]
        );

        // `safeArea` is the one nested field, so its members cross this boundary
        // without the key-set check above seeing them — and it is the field where that
        // matters most: `Emulation.setSafeAreaInsetsOverride` replaces the whole set
        // per call rather than merging, so a side this validator stops reading is sent
        // as `0` and flattens that edge rather than keeping its previous number.
        let emulation = safe_emulation(
            &json!({"width": 400, "height": 800, "safeArea": {"top": 59, "bottom": 34}}),
        )
        .unwrap();
        let value = serde_json::to_value(emulation.safe_area).unwrap();
        let mut keys: Vec<_> = value.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(keys, ["bottom", "left", "right", "top"]);
    }

    #[test]
    fn safe_emulation_repairs_safe_area_insets_per_side_and_collapses_an_empty_set() {
        // These become `Emulation.setSafeAreaInsetsOverride`, which is strict in both
        // directions: it refuses a fractional inset outright — which would reject the
        // whole applier's CDP round, taking touch and the media overrides with it — and
        // accepts an absurd one *literally*, laying the page out inside a 100000px
        // gutter. Neither may reach it.
        let insets = |safe_area: Value| {
            safe_emulation(&json!({"width": 400, "height": 800, "safeArea": safe_area}))
                .unwrap()
                .safe_area
        };
        let area = |top, right, bottom, left| {
            Some(SafeArea {
                top,
                right,
                bottom,
                left,
            })
        };
        assert_eq!(insets(json!({"top": 59, "bottom": 34})), area(59, 0, 34, 0));
        assert_eq!(
            insets(json!({"top": 100000, "right": -5, "bottom": 34.6, "left": "x"})),
            area(200, 0, 35, 0)
        );
        // One representation of "no gutters" on this side of the wire too: the applier
        // tests this to decide whether the shared debugger session is wanted at all,
        // and a second spelling of off would hold it for an override that does nothing.
        assert_eq!(
            insets(json!({"top": 0, "right": 0, "bottom": 0, "left": 0})),
            None
        );
        assert_eq!(
            safe_emulation(&json!({"width": 400, "height": 800}))
                .unwrap()
                .safe_area,
            None
        );
        assert_eq!(insets(json!("59")), None);
        assert_eq!(insets(json!([])), None);
    }

    #[test]
    fn safe_color_takes_hex_and_nothing_else() {
        // The page sends its theme's surface so a view does not flash white in a dark app.
        assert_eq!(safe_color(&json!("#0d0e10")).as_deref(), Some("#0d0e10"));
        assert_eq!(safe_color(&json!("  #FFF  ")).as_deref(), Some("#FFF"));
        assert_eq!(
            safe_color(&json!("#0d0e10ff")).as_deref(),
            Some("#0d0e10ff")
        );
        // Chromium accepts a broad colour syntax; there is no reason for a
        // page-supplied string to be parsed liberally here, and a partial match is how
        // a validator becomes a hole.
        for bad in [
            json!("red"),
            json!("rgb(0,0,0)"),
            json!("#0d0e1"),
            json!("#0d0e10; background: url(x)"),
            json!("javascript:alert(1)"),
            json!(""),
            json!(null),
            json!(0x000d_0e10),
            json!({}),
        ] {
            assert_eq!(safe_color(&bad), None, "{bad}");
        }
    }

    #[test]
    fn safe_zoom_stays_inside_chromiums_own_range() {
        assert_eq!(safe_zoom(&json!(1)), Some(1.0));
        assert_eq!(safe_zoom(&json!(0.67)), Some(0.67));
        assert_eq!(safe_zoom(&json!(0.01)), Some(0.25));
        assert_eq!(safe_zoom(&json!(99)), Some(3.0));
        // The call throws on a non-positive factor, and the page is not a trusted
        // caller.
        for junk in [
            json!(0),
            json!(-1),
            json!("big"),
            json!(null),
            json!({}),
            // JSON cannot carry NaN or Infinity as numbers; as strings `Number()` reads
            // the second, and the first is `NaN` by failing to parse.
            json!("NaN"),
            json!("Infinity"),
        ] {
            assert_eq!(safe_zoom(&junk), None, "{junk}");
        }
        assert_eq!(clamp_zoom(f64::NAN), None);
        assert_eq!(clamp_zoom(f64::INFINITY), None);
    }

    #[test]
    fn safe_scale_bounds_what_the_renderer_asks_for() {
        // The fit calculation itself lives in the renderer (`deviceLayout`), which is
        // the side that knows the pane's padding and where the screen is centred. This
        // only has to keep the number applicable.
        assert_eq!(safe_scale(&json!(0.5)), 0.5);
        assert_eq!(safe_scale(&json!(1)), 1.0);
        // Never magnified — emulation shrinks a screen to fit a pane, and enlarging one
        // is what page zoom is for.
        assert_eq!(safe_scale(&json!(4)), 1.0);
        // Never zero: a page rendered into nothing looks exactly like a broken view.
        assert_eq!(safe_scale(&json!(0)), 1.0);
        assert_eq!(safe_scale(&json!(0.0001)), 0.02);
        for junk in [
            json!(-1),
            json!("NaN"),
            json!("Infinity"),
            json!("half"),
            json!(null),
            json!({}),
        ] {
            assert_eq!(safe_scale(&junk), 1.0, "{junk}");
        }
        assert_eq!(clamp_scale(f64::NAN), 1.0);
        assert_eq!(clamp_scale(f64::INFINITY), 1.0);
    }

    #[test]
    fn safe_radius_bounds_the_screens_corners() {
        assert_eq!(safe_radius(&json!(48)), 48);
        assert_eq!(safe_radius(&json!(12.4)), 12);
        assert_eq!(safe_radius(&json!(9999)), 64);
        // A square screen is the honest answer for anything unusable.
        for none in [
            json!(0),
            json!(-8),
            json!("NaN"),
            json!("round"),
            json!(null),
            json!({}),
        ] {
            assert_eq!(safe_radius(&none), 0, "{none}");
        }
        assert_eq!(clamp_radius(f64::NAN), 0);
    }

    // -----------------------------------------------------------------------
    // Window transfers
    // -----------------------------------------------------------------------

    #[test]
    fn safe_title_strips_what_a_title_bar_cannot_render() {
        assert_eq!(
            safe_title(&json!("npm run dev")).as_deref(),
            Some("npm run dev")
        );
        // Control characters become spaces rather than rejecting the whole title: a
        // page title carrying a stray newline is common and still worth showing.
        assert_eq!(safe_title(&json!("a\nb\tc")).as_deref(), Some("a b c"));
        assert_eq!(safe_title(&json!("  spaced  ")).as_deref(), Some("spaced"));
        assert_eq!(safe_title(&json!("x".repeat(500))).unwrap().len(), 200);
        for none in [
            json!(""),
            json!("   "),
            json!("\n"),
            json!(42),
            json!(null),
            json!({}),
        ] {
            assert_eq!(safe_title(&none), None, "{none}");
        }
    }

    #[test]
    fn safe_worktree_id_takes_a_rowid_and_nothing_else() {
        assert_eq!(safe_worktree_id(&json!(7)), Some(7));
        assert_eq!(safe_worktree_id(&json!("7")), Some(7));
        for none in [
            json!(0),
            json!(-1),
            json!(1.5),
            json!("NaN"),
            json!("Infinity"),
            json!(""),
            json!("abc"),
            json!(null),
            json!({}),
        ] {
            assert_eq!(safe_worktree_id(&none), None, "{none}");
        }
    }

    #[test]
    fn safe_repo_root_rejects_anything_that_could_not_be_a_path_in_a_url() {
        assert_eq!(
            safe_repo_root(&json!("/Users/x/code/veld")).as_deref(),
            Some("/Users/x/code/veld")
        );
        // A newline in a value the shell puts in a query parameter is the shape worth
        // refusing outright rather than escaping.
        assert_eq!(safe_repo_root(&json!("/Users/x\n/evil")), None);
        // A space is legal in a path and must survive — the query builder encodes it.
        assert_eq!(
            safe_repo_root(&json!("/Users/x/My Code")).as_deref(),
            Some("/Users/x/My Code")
        );
        assert_eq!(
            safe_repo_root(&json!(format!("/{}", "x".repeat(5000)))),
            None
        );
        for none in [json!(""), json!(42), json!(null), json!({})] {
            assert_eq!(safe_repo_root(&none), None, "{none}");
        }
    }

    #[test]
    fn pane_kinds_agrees_with_the_renderers() {
        // A tab crosses into this process when a pane is detached into its own window,
        // so `safe_transfer_tab` needs the kind list — and nothing type-checks the two
        // copies against each other. A kind added on the renderer side and forgotten
        // here works everywhere *except* detach, which refuses with "the desktop shell
        // refused the request" and points nowhere near the cause. That is this
        // codebase's worst failure shape, and the same one `Emulation`'s field-set gate
        // exists for.
        let source = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../veld-daemon/ui/src/panes/model.ts"
        ))
        .unwrap();
        let marker = "export const PANE_KINDS = [";
        let start = source
            .find(marker)
            .expect("PANE_KINDS not found in panes/model.ts")
            + marker.len();
        let list = &source[start..start + source[start..].find(']').unwrap()];
        let theirs: Vec<&str> = list
            .split(',')
            .map(|s| s.trim().trim_matches(|c| c == '"' || c == '\''))
            .filter(|s| !s.is_empty())
            .collect();
        assert_eq!(PANE_KINDS.to_vec(), theirs);
    }

    #[test]
    fn safe_transfer_tab_keeps_a_tabs_own_fields_and_refuses_a_non_tab() {
        let tab = json!({
            "id": "abc_123",
            "kind": "browser",
            "title": "Preview",
            "url": "http://localhost:3000/",
            "profile": "otter",
            "emulation": { "width": 390, "height": 844, "ua": "Mozilla/5.0" },
            "zoom": 1.25,
        });
        // Carried through whole: the receiving renderer's `parseTab` is what decides
        // which fields mean anything, and a field dropped here is invisible until the
        // pane arrives in the new window without it.
        assert_eq!(safe_transfer_tab(&tab), Some(tab));

        assert_eq!(
            safe_transfer_tab(&json!({"id": "a", "kind": "wormhole"})),
            None
        );
        assert_eq!(
            safe_transfer_tab(&json!({"id": "not a valid id!", "kind": "terminal"})),
            None
        );
        assert_eq!(safe_transfer_tab(&json!({"kind": "terminal"})), None);
        for none in [json!(null), json!(42), json!("tab"), json!([])] {
            assert_eq!(safe_transfer_tab(&none), None, "{none}");
        }
    }

    #[test]
    fn safe_tab_ids_keeps_strip_order_drops_junk_deduplicates_and_bounds() {
        assert_eq!(
            safe_tab_ids(&json!(["a", "b", "c"])),
            ["a", "b", "c"],
            "order is the strip's"
        );

        // A repeated id would appear twice in the cycle, so the same press would land
        // on it twice running.
        assert_eq!(safe_tab_ids(&json!(["a", "b", "a"])), ["a", "b"]);

        // The charset is the daemon's PTY session charset — a tab id is one.
        assert_eq!(
            safe_tab_ids(&json!(["ok-1", "", "has space", "../../etc", 7, null, {}])),
            ["ok-1"]
        );

        // Bounded by the *strip* ceiling, not the transfer one: a transfer is at most
        // two docks of a window, a strip just accumulates. At 64 the cut was silent
        // AND undetectable — the shell still answered, so the renderer's own fallback
        // never ran, and the tabs past it were unreachable by keyboard for good.
        const { assert!(MAX_STRIP_TABS > MAX_TRANSFER_TABS) };
        let many = arr(MAX_STRIP_TABS + 20, |i| json!(format!("t{i}")));
        assert_eq!(safe_tab_ids(&many).len(), MAX_STRIP_TABS);

        for not_a_list in [json!(null), json!("a"), json!(7), json!({"0": "a"})] {
            assert!(safe_tab_ids(&not_a_list).is_empty());
        }
    }

    #[test]
    fn safe_transfer_tabs_deduplicates_by_id_and_bounds_the_list() {
        let tabs = safe_transfer_tabs(&json!([
            { "id": "a", "kind": "terminal", "title": "one" },
            // Two tabs on one id would fight over one shell in the receiving window.
            { "id": "a", "kind": "terminal", "title": "again" },
            { "id": "b", "kind": "new", "title": "two" },
            { "id": "!!", "kind": "new" },
            "not a tab",
        ]));
        let ids: Vec<_> = tabs.iter().map(|t| t["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["a", "b"]);
        assert_eq!(tabs[0]["title"], "one");

        let many = arr(
            MAX_TRANSFER_TABS + 20,
            |i| json!({ "id": format!("t{i}"), "kind": "new" }),
        );
        assert_eq!(safe_transfer_tabs(&many).len(), MAX_TRANSFER_TABS);
        assert!(safe_transfer_tabs(&json!("nope")).is_empty());
    }

    #[test]
    fn build_seed_layout_produces_a_layout_the_renderer_can_parse() {
        let tabs =
            safe_transfer_tabs(&json!([{ "id": "sh1", "kind": "terminal", "title": "Terminal" }]));
        let seed: Value =
            serde_json::from_str(&build_seed_layout(9, &tabs, &json!(0.3)).unwrap()).unwrap();
        let keys: Vec<_> = seed.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["9"]);
        assert_eq!(seed["9"]["docks"][0]["tabs"], json!(tabs));
        assert_eq!(seed["9"]["docks"][0]["activeId"], "sh1");
        // The second dock exists and is empty: `parseLayout` requires exactly two and
        // returns null for a layout that has any other number.
        assert_eq!(seed["9"]["docks"][1], json!({"tabs": [], "activeId": null}));
        assert_eq!(seed["9"]["ratio"], 0.3);
        assert_eq!(seed["9"]["focused"], 0);

        // A ratio that is not a number must not reach the JSON as NaN, which
        // serializes to `null` and would clamp to the default on the far side anyway —
        // but only after `Number(null)` had quietly made it 0.
        let wide: Value =
            serde_json::from_str(&build_seed_layout(9, &tabs, &json!("wide")).unwrap()).unwrap();
        assert_eq!(wide["9"]["ratio"], 0.5);
        assert_eq!(build_seed_layout(9, &[], &json!(0.5)), None);
    }

    #[test]
    fn a_pages_title_cannot_set_the_size_of_a_transfer() {
        // `document.title` is pushed onto the tab record from a *previewed page* —
        // arbitrary web content. It is the one page-controlled string in a tab, so it
        // is truncated at the boundary rather than allowed to size everything
        // downstream: the seed, and the snapshot the main process retains and
        // re-copies on every layout change.
        let tab =
            safe_transfer_tab(&json!({"id": "v1", "kind": "browser", "title": "x".repeat(50_000)}))
                .unwrap();
        assert_eq!(tab["title"].as_str().unwrap().len(), 200);
    }

    #[test]
    fn a_transfer_is_bounded_in_utf8_bytes_not_string_length() {
        // The bug this replaced: the ceiling counted string length while what had to
        // fit was the UTF-8 encoding — up to 4x larger. A 50 000-character CJK title
        // measured 50 000 and encoded to 150 000 bytes, so it passed a 64 KB check and
        // produced a payload well past Linux's 128 KB per-argument limit back when the
        // seed rode argv. The window never started, *after* the origin had already
        // released its tabs to it.
        let cjk = "中".repeat(50_000);
        assert!(cjk.chars().count() < MAX_SEED_BYTES);
        assert!(cjk.len() > MAX_SEED_BYTES);
        // Truncation now stops it at the tab, and the seed is measured in bytes below.
        let tab = safe_transfer_tab(&json!({"id": "v1", "kind": "browser", "title": cjk})).unwrap();
        assert_eq!(utf16_len(tab["title"].as_str().unwrap()), 200);

        // A tab too big for reasons other than its title is dropped whole.
        assert_eq!(
            safe_transfer_tab(
                &json!({"id": "v1", "kind": "new", "padding": "x".repeat(MAX_TAB_BYTES)})
            ),
            None
        );
    }

    #[test]
    fn build_seed_layout_refuses_a_seed_too_large_to_carry() {
        let fat = arr(MAX_TRANSFER_TABS, |i| {
            json!({
                "id": format!("t{i}"),
                "kind": "browser",
                "title": "x".repeat(200),
                // Under the per-tab cap individually; over the seed's ceiling together.
                "url": format!("http://localhost/{}", "p".repeat(6000)),
            })
        });
        let tabs = safe_transfer_tabs(&fat);
        assert_eq!(tabs.len(), MAX_TRANSFER_TABS);
        assert!(serde_json::to_string(&tabs).unwrap().len() > MAX_SEED_BYTES);
        assert_eq!(build_seed_layout(1, &tabs, &json!(0.5)), None);
    }

    #[test]
    fn safe_media_keeps_only_features_and_values_chromium_accepts() {
        let dark = Some(MediaOverrides {
            prefers_color_scheme: Some("dark".into()),
            ..MediaOverrides::default()
        });
        assert_eq!(safe_media(&json!({"prefers-color-scheme": "dark"})), dark);
        // One bad value must not cost a good override beside it.
        assert_eq!(
            safe_media(&json!({"prefers-color-scheme": "dark", "forced-colors": "sideways"})),
            dark
        );
        // Nothing left means None, which is what releases the debugger.
        assert_eq!(safe_media(&json!({"prefers-color-scheme": "sepia"})), None);
        assert_eq!(safe_media(&json!({"prefers-contrast": "more"})), None);
        assert_eq!(safe_media(&json!(null)), None);
        assert_eq!(safe_media(&json!("dark")), None);
    }

    #[test]
    fn is_permission_rule_re_applies_the_wildcard_confinement_the_config_parser_enforces() {
        const IDS: [&str; 2] = ["camera", "display-capture"];
        let origin = |over: Value| {
            let mut base = json!({"scheme": "https", "host": "veld.localhost", "port": 443});
            for (k, v) in over.as_object().unwrap() {
                base[k] = v.clone();
            }
            base
        };
        let rule = |origin: Value| json!({"origin": origin, "allow": ["camera"]});

        assert!(is_permission_rule(&rule(origin(json!({}))), &IDS));
        assert!(is_permission_rule(
            &rule(origin(json!({"wildcard": true}))),
            &IDS
        ));
        assert!(
            is_permission_rule(&rule(origin(json!({"port": null}))), &IDS),
            "null port = any port"
        );

        // The confinement `veld_core::ide` spends its longest comment on. A copy of the
        // check that omitted it would let one crafted rule grant every host under a TLD.
        assert!(!is_permission_rule(
            &rule(origin(json!({"host": "com", "wildcard": true}))),
            &IDS
        ));
        assert!(!is_permission_rule(
            &rule(origin(json!({"host": "dev", "wildcard": true}))),
            &IDS
        ));
        // ...but the loopback TLD stays legal, as it is in the parser.
        assert!(is_permission_rule(
            &rule(origin(json!({"host": "localhost", "wildcard": true}))),
            &IDS
        ));
        // An IP literal has no subdomains.
        assert!(!is_permission_rule(
            &rule(origin(json!({"host": "[::1]", "wildcard": true}))),
            &IDS
        ));
        // A `*` left in the host would be compared literally, or read as a label.
        assert!(!is_permission_rule(
            &rule(origin(json!({"host": "*.veld.localhost"}))),
            &IDS
        ));

        assert!(!is_permission_rule(
            &rule(origin(json!({"scheme": "file"}))),
            &IDS
        ));
        assert!(!is_permission_rule(
            &rule(origin(json!({"host": ""}))),
            &IDS
        ));
        assert!(!is_permission_rule(
            &rule(origin(json!({"port": "443"}))),
            &IDS
        ));
        assert!(!is_permission_rule(
            &rule(origin(json!({"wildcard": "yes"}))),
            &IDS
        ));
        let mut root_access = rule(origin(json!({})));
        root_access["allow"] = json!(["root-access"]);
        assert!(!is_permission_rule(&root_access, &IDS));
        let mut deny_string = rule(origin(json!({})));
        deny_string["deny"] = json!("camera");
        assert!(!is_permission_rule(&deny_string, &IDS));
        assert!(!is_permission_rule(&json!(null), &IDS));
        assert!(!is_permission_rule(&json!({"origin": "https://x"}), &IDS));
    }

    // -----------------------------------------------------------------------
    // Beyond the JS suite
    // -----------------------------------------------------------------------

    #[test]
    fn transfer_from_seed_recovers_what_build_seed_layout_handed_over() {
        // No JS test covered this path; the round trip is its whole contract.
        let tabs = safe_transfer_tabs(&json!([
            { "id": "a", "kind": "terminal" },
            { "id": "b", "kind": "browser", "url": "http://localhost:3000/" },
        ]));
        let seed = build_seed_layout(9, &tabs, &json!(0.5)).unwrap();
        assert_eq!(
            transfer_from_seed(&seed),
            Some(SeedTransfer {
                worktree_id: 9,
                tabs
            })
        );
        for bad in [
            "",
            "not json",
            "[]",
            "7",
            "{}",
            r#"{"x": {"docks": []}}"#,
            r#"{"0": {"docks": [{"tabs": [{"id": "a", "kind": "new"}]}]}}"#,
        ] {
            assert_eq!(transfer_from_seed(bad), None, "{bad}");
        }
        // The first worktree that yields a tab wins, in numeric key order, skipping an
        // invalid key and an empty layout.
        let seed = r#"{"10": {"docks": [{"tabs": [{"id": "ten", "kind": "new"}]}]},
                       "9": {"docks": [{"tabs": [{"id": "nine", "kind": "new"}]}]},
                       "x": {"docks": [{"tabs": [{"id": "x", "kind": "new"}]}]},
                       "3": {"docks": [{"tabs": []}]}}"#;
        let got = transfer_from_seed(seed).unwrap();
        assert_eq!(
            (got.worktree_id, got.tabs[0]["id"].as_str()),
            (9, Some("nine"))
        );
    }

    #[test]
    fn js_number_coerces_like_number() {
        let n = |v: Value| js_number(Some(&v));
        assert_eq!(n(json!("  7 ")), 7.0);
        assert_eq!(n(json!("")), 0.0);
        assert_eq!(n(json!(null)), 0.0);
        assert_eq!(n(json!(true)), 1.0);
        assert_eq!(n(json!([])), 0.0);
        assert_eq!(n(json!([5])), 5.0);
        assert_eq!(n(json!(["0x10"])), 16.0);
        assert_eq!(n(json!("1e3")), 1000.0);
        assert_eq!(n(json!(".5")), 0.5);
        assert_eq!(n(json!("-Infinity")), f64::NEG_INFINITY);
        for nan in [
            json!("inf"),
            json!("nan"),
            json!("1_0"),
            json!("1e"),
            json!({}),
            json!([1, 2]),
        ] {
            assert!(n(nan.clone()).is_nan(), "{nan}");
        }
        assert!(js_number(None).is_nan(), "undefined is NaN, unlike null");
        // `Math.round` rounds halves toward +infinity.
        assert_eq!(js_round(-2.5), -2.0);
        assert_eq!(js_round(2.5), 3.0);
        // An absent size is no emulation; an explicit null is a 120px one — the same
        // asymmetry as `Number(undefined)` and `Number(null)`.
        assert_eq!(safe_emulation(&json!({"width": 400})), None);
        assert_eq!(
            safe_emulation(&json!({"width": null, "height": null}))
                .unwrap()
                .width,
            120
        );
    }

    #[test]
    fn js_whitespace_is_not_rusts() {
        // JS trims the BOM and leaves NEL alone; Rust does the opposite.
        assert_eq!(js_trim("\u{feff}x\u{feff}"), "x");
        assert_eq!(js_trim("\u{85}x"), "\u{85}x");
        assert_eq!(
            truncate_utf16("a😀b", 2),
            "a",
            "a split surrogate pair is dropped whole"
        );
        assert_eq!(truncate_utf16("a😀b", 3), "a😀");
    }
}
