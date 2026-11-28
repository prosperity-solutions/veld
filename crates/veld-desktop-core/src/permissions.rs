//! Permission policy for embedded browser panes: the veld id mapping, origin
//! matching, and the precedence rules that turn a project config, a user's stored
//! answers and veld's defaults into one verdict.
//!
//! Ported from `desktop/src/permissions.js`. Everything here is table lookup and
//! string parsing with no browser engine attached; the shell owns the half that
//! needs one (wiring the verdict to Chromium's callbacks, showing the prompt,
//! reading and writing the permissions file).
//!
//! **Why panes need a policy at all.** Every permission used to be refused
//! outright, because a prompt raised by an embedded pane has no chrome to
//! attribute it to: "example.com wants your camera" is a lie when the window says
//! Veld. Blanket denial has its own cost: a page that screenshots itself through
//! `getDisplayMedia({ preferCurrentTab: true })` could not do so inside a browser
//! pane, though that is exactly the page a developer is working on.
//!
//! So the answer is a policy with three sources, and a prompt that *can* name the
//! pane, its session and the origin:
//!
//!   1. the user's own stored answer for (session, origin, permission)
//!   2. the project's `ide.permissions` in `veld.json`, versioned with the repo
//!   3. veld's defaults, which is what a browser would do without asking
//!
//! A config grant is deliberately powerful: a repo that can already run arbitrary
//! commands through `veld orchestrator start` is not meaningfully constrained by
//! withholding camera access from its own dev server. What it is *not* is
//! invisible. Every config-sourced grant shows in the pane's per-site panel
//! labelled as coming from veld.json, and a user answer always outranks it.
//!
//! # Where the inputs come from
//!
//! The Electron shell received a permission *name* plus a details object. The
//! native shell (CEF) receives bitmasks instead: `OnRequestMediaAccessPermission`
//! delivers `cef_media_access_permission_types_t` flags and `OnShowPermissionPrompt`
//! delivers `cef_permission_request_types_t` flags. Both entry points converge on
//! a [`Subject`] (the veld ids a request covers, or a fixed verdict), which
//! [`decide`] turns into an [`Outcome`]. The Electron-shaped entry
//! ([`PermissionRequest`] + [`resolve`]) is kept because the behaviour spec and
//! the ported tests are written against it.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

// ---------------------------------------------------------------------------
// Permission ids
// ---------------------------------------------------------------------------

/// Veld's permission ids.
///
/// Kept in this order (variant order = schema order) and asserted against
/// `$defs.permissionId` in `schema/v3/veld.schema.json` by this module's tests, by
/// `the_schema_enum_matches_the_parser` for `veld_core::ide::PERMISSION_IDS`, and
/// by `panes/permissions.test.ts` for the TypeScript union and its label map. The
/// schema is the one source; the other copies are gated against it. The wire
/// spelling (`as_str`, and serde) is the renderer's `PermissionId` string union.
///
/// Two prose copies are **not** gated: `docs/configuration.md` and
/// `crates/veld/src/commands/skills/config.md` (what `veld agent skills config`
/// prints) both list the ids for a reader. Adding an id means editing those by
/// hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PermissionId {
    Camera,
    ClipboardRead,
    ClipboardWrite,
    DisplayCapture,
    FileSystem,
    Fullscreen,
    Geolocation,
    Hid,
    IdleDetection,
    KeyboardLock,
    Microphone,
    Midi,
    Notifications,
    OpenExternal,
    PointerLock,
    ProtectedMedia,
    Serial,
    SpeakerSelection,
    StorageAccess,
    Usb,
    WindowManagement,
}

/// `VELD_PERMISSIONS`: every id, in schema order.
pub const VELD_PERMISSIONS: [PermissionId; 21] = [
    PermissionId::Camera,
    PermissionId::ClipboardRead,
    PermissionId::ClipboardWrite,
    PermissionId::DisplayCapture,
    PermissionId::FileSystem,
    PermissionId::Fullscreen,
    PermissionId::Geolocation,
    PermissionId::Hid,
    PermissionId::IdleDetection,
    PermissionId::KeyboardLock,
    PermissionId::Microphone,
    PermissionId::Midi,
    PermissionId::Notifications,
    PermissionId::OpenExternal,
    PermissionId::PointerLock,
    PermissionId::ProtectedMedia,
    PermissionId::Serial,
    PermissionId::SpeakerSelection,
    PermissionId::StorageAccess,
    PermissionId::Usb,
    PermissionId::WindowManagement,
];

impl PermissionId {
    /// The id's wire spelling, identical to the schema enum and the renderer's
    /// `PermissionId` union.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Camera => "camera",
            Self::ClipboardRead => "clipboard-read",
            Self::ClipboardWrite => "clipboard-write",
            Self::DisplayCapture => "display-capture",
            Self::FileSystem => "file-system",
            Self::Fullscreen => "fullscreen",
            Self::Geolocation => "geolocation",
            Self::Hid => "hid",
            Self::IdleDetection => "idle-detection",
            Self::KeyboardLock => "keyboard-lock",
            Self::Microphone => "microphone",
            Self::Midi => "midi",
            Self::Notifications => "notifications",
            Self::OpenExternal => "open-external",
            Self::PointerLock => "pointer-lock",
            Self::ProtectedMedia => "protected-media",
            Self::Serial => "serial",
            Self::SpeakerSelection => "speaker-selection",
            Self::StorageAccess => "storage-access",
            Self::Usb => "usb",
            Self::WindowManagement => "window-management",
        }
    }

    /// The id for a wire string, or `None` for anything veld does not model.
    pub fn parse(raw: &str) -> Option<Self> {
        VELD_PERMISSIONS
            .iter()
            .copied()
            .find(|id| id.as_str() == raw)
    }
}

impl fmt::Display for PermissionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

// ---------------------------------------------------------------------------
// Verdicts, answers, sources
// ---------------------------------------------------------------------------

/// A user's stored answer. Only these two are ever stored; "back to default" is
/// the absence of an entry, never a third value (see [`set_answer`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Answer {
    Allow,
    Deny,
}

/// What the policy says about one request: the strings the renderer's
/// `PermissionSetting.verdict` carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Allow,
    Deny,
    /// Raise a prompt. A *check* (which cannot prompt) treats it as a refusal.
    Ask,
}

impl Verdict {
    /// The verdict's wire spelling (`"allow"`, `"deny"`, `"ask"`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Deny => "deny",
            Self::Ask => "ask",
        }
    }
}

impl From<Answer> for Verdict {
    fn from(answer: Answer) -> Self {
        match answer {
            Answer::Allow => Self::Allow,
            Answer::Deny => Self::Deny,
        }
    }
}

/// Where a verdict came from.
///
/// The first three are the per-site panel's `source` column (the renderer's
/// `PermissionSetting.source`); the rest are request-level reasons used for the
/// `[veld] permission "<x>" denied: <why>` log line. They are reported apart
/// because they are different bugs: a request veld could not attribute to a site
/// (`NoOrigin`) is not a request that resolved to no permission veld models
/// (`NoPermission`), and collapsing them sent the reader hunting for a missing
/// origin that was right there in the message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Source {
    User,
    Config,
    Default,
    /// Answered without consulting the policy (see [`FIXED_VERDICTS`]).
    Fixed,
    /// A permission name veld has no mapping for: denied, fail closed.
    Unmapped,
    /// No origin to attribute the request to.
    NoOrigin,
    /// No origin, but the clipboard exemption applied (see [`NO_ORIGIN_ALLOW`]).
    NoOriginClipboard,
    /// The request resolved to zero veld ids.
    NoPermission,
}

impl Source {
    /// The source's wire / log spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Config => "config",
            Self::Default => "default",
            Self::Fixed => "fixed",
            Self::Unmapped => "unmapped",
            Self::NoOrigin => "no-origin",
            Self::NoOriginClipboard => "no-origin-clipboard",
            Self::NoPermission => "no-permission",
        }
    }
}

// ---------------------------------------------------------------------------
// Electron-shaped names (kept for the spec and the ported tests)
// ---------------------------------------------------------------------------

/// Electron's permission names → veld's.
///
/// Electron 43's request and check unions are not the same set, and this table
/// covers both: `hid`, `serial`, `usb` and `deprecated-sync-clipboard-read` only
/// ever appear in a *check*, while `display-capture`, `window-management`,
/// `speaker-selection` and `keyboardLock` only appear in a *request*.
///
/// Three names collapse onto one id on purpose: sysex is not a separate switch in
/// any browser's UI, the deprecated synchronous clipboard read is the same
/// capability as the async one, and top-level storage access is storage access.
/// One name splits the other way: `media` is camera and/or microphone and is
/// handled by [`media_ids`], not by this table.
pub const ELECTRON_TO_VELD: [(&str, PermissionId); 22] = [
    ("clipboard-read", PermissionId::ClipboardRead),
    ("clipboard-sanitized-write", PermissionId::ClipboardWrite),
    (
        "deprecated-sync-clipboard-read",
        PermissionId::ClipboardRead,
    ),
    ("display-capture", PermissionId::DisplayCapture),
    ("mediaKeySystem", PermissionId::ProtectedMedia),
    ("fileSystem", PermissionId::FileSystem),
    ("fullscreen", PermissionId::Fullscreen),
    ("geolocation", PermissionId::Geolocation),
    ("hid", PermissionId::Hid),
    ("idle-detection", PermissionId::IdleDetection),
    ("keyboardLock", PermissionId::KeyboardLock),
    ("midi", PermissionId::Midi),
    ("midiSysex", PermissionId::Midi),
    ("notifications", PermissionId::Notifications),
    ("openExternal", PermissionId::OpenExternal),
    ("pointerLock", PermissionId::PointerLock),
    ("serial", PermissionId::Serial),
    ("speaker-selection", PermissionId::SpeakerSelection),
    ("storage-access", PermissionId::StorageAccess),
    ("top-level-storage-access", PermissionId::StorageAccess),
    ("usb", PermissionId::Usb),
    ("window-management", PermissionId::WindowManagement),
];

/// The names answered without ever reaching the policy.
///
/// `unknown` is Electron's escape hatch for a permission this version does not
/// model, and the only safe answer to a capability nobody can name is no. It is a
/// *denial*, which is why it can live here: it grants nothing, and there is
/// nothing for a per-site panel to show.
///
/// Two allows used to sit beside it (sanitized clipboard **write** and encrypted
/// media) on the reasoning that no browser exposes either as a per-site switch.
/// That reasoning was wrong for this surface: an allow with no row in the panel is
/// one nobody can see and nobody can revoke, which is exactly the "hidden clever
/// default" a permission UI exists to abolish. They are ordinary permissions now
/// (`clipboard-write`, `protected-media`) with a row in the panel; the clipboard
/// pair is default-allowed through [`DEFAULT_ALLOW`], encrypted media asks.
pub const FIXED_VERDICTS: [(&str, Verdict); 1] = [("unknown", Verdict::Deny)];

/// What an Electron permission name means to the policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PermissionName {
    /// `media`: camera and/or microphone, told apart only in the details; or,
    /// with no type at all, `getDisplayMedia`. See [`media_ids`].
    Media,
    /// `unknown`: a permission the engine does not model. Always denied.
    Unknown,
    /// Any other name veld maps to exactly one id.
    Known(PermissionId),
    /// A name veld has no mapping for. Denied rather than panicking: a future
    /// engine adding a permission must fail closed, not crash the handler and
    /// leave the request hanging.
    Unmapped(String),
}

impl PermissionName {
    /// Classify an Electron permission name.
    pub fn from_electron(name: &str) -> Self {
        if let Some((_, verdict)) = FIXED_VERDICTS.iter().find(|(n, _)| *n == name) {
            debug_assert_eq!(*verdict, Verdict::Deny);
            return Self::Unknown;
        }
        if name == "media" {
            return Self::Media;
        }
        match ELECTRON_TO_VELD.iter().find(|(n, _)| *n == name) {
            Some((_, id)) => Self::Known(*id),
            None => Self::Unmapped(name.to_owned()),
        }
    }
}

/// One entry of a `media` request's type list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaType {
    Video,
    Audio,
    /// Anything else, notably a *check*'s `mediaType: "unknown"`, which is
    /// `enumerateDevices` asking whether labels may be shown.
    Unknown,
}

/// The parts of Electron's permission `details` the policy reads.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MediaDetails {
    /// `details.mediaTypes`: populated only for *device* capture.
    pub media_types: Vec<MediaType>,
    /// `details.mediaType`: the single-valued spelling a check uses.
    pub media_type: Option<MediaType>,
}

/// Which handler a request came through. The same empty media details mean
/// different things on the two, and nothing else can tell them apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RequestKind {
    /// The asynchronous request handler: can prompt.
    #[default]
    Request,
    /// The synchronous check handler: cannot prompt; `ask` becomes a refusal.
    Check,
}

/// An Electron-shaped permission request: a name plus its details.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionRequest {
    pub name: PermissionName,
    pub details: MediaDetails,
    pub kind: RequestKind,
}

impl PermissionRequest {
    /// A request with no media details.
    pub fn new(name: PermissionName, kind: RequestKind) -> Self {
        Self {
            name,
            details: MediaDetails::default(),
            kind,
        }
    }
}

// ---------------------------------------------------------------------------
// Defaults
// ---------------------------------------------------------------------------

/// What veld answers when neither the user nor the project has said anything.
///
/// The rule for this table is "what would a browser do without asking": the
/// capabilities below are granted on a user gesture by every browser and are
/// reversible with Escape, so prompting for them would make a pane *worse* than
/// the browser it embeds. Everything absent from this table defaults to `ask`.
///
/// `keyboard-lock` was here and was removed: the justification is "reversible with
/// Escape", and capturing Escape is precisely what keyboard lock does, the one
/// entry the sentence was false for. The shell also has no
/// `enter-html-full-screen` handling for a pane whose bounds it owns, so there is
/// no exit affordance of veld's own to fall back on. One prompt in a rare case is
/// the cheaper side of that trade.
///
/// `clipboard-read` and `clipboard-write` are here because prompting for copy
/// and paste in every site a pane opens was all friction and no protection: the
/// maintainer asked for them always on. They are still *defaults*: each shows a
/// row in the per-site panel, and a user Block or a `veld.json` `deny` still wins.
///
/// `display-capture` is conditional rather than listed here; see
/// [`default_verdict`].
pub const DEFAULT_ALLOW: [PermissionId; 4] = [
    PermissionId::ClipboardRead,
    PermissionId::ClipboardWrite,
    PermissionId::Fullscreen,
    PermissionId::PointerLock,
];

/// The ids still granted when the top-level page has no origin at all.
///
/// A pane showing `file:`, `about:blank` or `data:` has no origin to look a rule
/// or a stored answer up under, so [`decide`] refuses it outright, and that used
/// to include copy and paste, the one thing the maintainer asked to always work in
/// a pane. The clipboard is the only exemption, and for a reason that holds for
/// nothing else on the list: it is already default-allowed *everywhere*, so
/// granting it here grants nothing an http page would not get. Every other id is
/// either a prompt (which would have to name an origin it does not have) or a
/// device, and both stay refused.
///
/// **Main frame only.** An opaque-origin *subframe* (a `data:` or sandboxed
/// iframe) inside an https page would otherwise get the clipboard even where the
/// user Blocked it for that page: a Block escaped by wrapping the call in an
/// iframe. The exemption is for the page the pane itself is showing.
pub const NO_ORIGIN_ALLOW: [PermissionId; 2] =
    [PermissionId::ClipboardRead, PermissionId::ClipboardWrite];

// ---------------------------------------------------------------------------
// Origins
// ---------------------------------------------------------------------------

/// A comparable origin. Only `http` and `https` ever produce one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    pub scheme: String,
    pub host: String,
    pub port: u16,
}

/// Default ports, so an origin with no port compares equal to one with it.
fn default_port(scheme: &str) -> Option<u16> {
    match scheme {
        "http" => Some(80),
        "https" => Some(443),
        _ => None,
    }
}

/// Split a URL into a comparable origin, or `None` if it has none.
///
/// `None` is the answer for `about:blank`, `data:` and a frame that has navigated
/// away, all of which reach the handlers, and none of which can be matched
/// against a rule. A caller that gets `None` must deny: there is nothing to
/// attribute a grant to.
pub fn parse_origin(url: &str) -> Option<Origin> {
    if url.is_empty() {
        return None;
    }
    let parsed = url::Url::parse(url).ok()?;
    let scheme = parsed.scheme().to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let raw_host = parsed.host_str()?;
    if raw_host.is_empty() {
        return None;
    }
    // A single trailing dot is the fully-qualified spelling of the same name and
    // resolves identically, but it is a different string, so without this a page
    // escapes a user's Block by linking to the dotted form and getting a fresh
    // prompt, and every config rule quietly stops matching. Stripped here, once,
    // so the store key and the matcher agree.
    let lowered = raw_host.to_lowercase();
    let host = lowered.strip_suffix('.').unwrap_or(&lowered).to_owned();
    if host.is_empty() {
        return None;
    }
    // `port_or_known_default` is the explicit port, else 80/443: the same answer
    // the JS gave, since the URL parser also drops an explicit default port.
    let port = parsed.port_or_known_default()?;
    Some(Origin { scheme, host, port })
}

/// The stable string an origin is stored and displayed under.
///
/// `scheme://host` when the port is the scheme's default, else
/// `scheme://host:port`.
pub fn origin_key(origin: &Origin) -> String {
    if default_port(&origin.scheme) == Some(origin.port) {
        format!("{}://{}", origin.scheme, origin.host)
    } else {
        format!("{}://{}:{}", origin.scheme, origin.host, origin.port)
    }
}

/// One origin pattern of a project rule, as normalised by the daemon
/// (`veld_core::ide::OriginPattern`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct OriginPattern {
    pub scheme: String,
    pub host: String,
    /// A leading `*.` on the host.
    #[serde(default)]
    pub wildcard: bool,
    /// `None` is the pattern's `*`: any port.
    #[serde(default)]
    pub port: Option<u16>,
}

/// One entry of the project's `ide.permissions`.
///
/// Validation (`isPermissionRule`) happens where the policy is pushed in, not
/// here; this is the already-validated shape.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ProjectRule {
    pub origin: OriginPattern,
    #[serde(default)]
    pub allow: Vec<PermissionId>,
    #[serde(default)]
    pub deny: Vec<PermissionId>,
}

/// Whether a parsed origin matches a config rule's pattern.
///
/// The pattern arrives already normalised from the daemon
/// (`veld_core::ide::OriginPattern`), so this is comparison only, deliberately, so
/// that what `veld orchestrator lint` accepted and what the matcher applies cannot
/// drift apart. `port: None` is the pattern's `*`; a pattern with a number matches
/// that port only.
///
/// `wildcard` is a leading `*.` on the host, and the match is **label-wise**: the
/// host must end with `.` + the suffix. Never a bare `ends_with(suffix)`, which is
/// the version of this check that lets `evilveld.localhost` through for
/// `*.veld.localhost`. It also does not match the suffix itself:
/// `*.veld.localhost` is subdomains, and `veld.localhost` is written out if it is
/// wanted.
pub fn matches_pattern(origin: &Origin, pattern: &OriginPattern) -> bool {
    if origin.scheme != pattern.scheme {
        return false;
    }
    let host = pattern.host.to_lowercase();
    let host_matches = if pattern.wildcard {
        origin.host.ends_with(&format!(".{host}"))
    } else {
        origin.host == host
    };
    if !host_matches {
        return false;
    }
    pattern.port.is_none_or(|port| origin.port == port)
}

/// The project config's answer for one permission at one origin, or `None`.
///
/// `deny` wins over `allow` across every matching rule, not just within one: two
/// rules can match the same origin (`http://localhost:*` and
/// `http://localhost:3000`), and the safe reading of a config that says both
/// things is the restrictive one.
pub fn config_verdict(
    rules: &[ProjectRule],
    origin: Option<&Origin>,
    id: PermissionId,
) -> Option<Answer> {
    let origin = origin?;
    let mut allowed = false;
    for rule in rules {
        if !matches_pattern(origin, &rule.origin) {
            continue;
        }
        if rule.deny.contains(&id) {
            return Some(Answer::Deny);
        }
        if rule.allow.contains(&id) {
            allowed = true;
        }
    }
    allowed.then_some(Answer::Allow)
}

/// Whether an origin names only this machine.
///
/// Mirrors `veld_core::ide::is_local_origin`. Loopback and `.localhost` (RFC 6761:
/// resolvers must not send it to the network) are the origins a grant cannot
/// reach past the developer's own machine to serve.
pub fn is_local_origin(origin: &Origin) -> bool {
    // The JS stripped one leading `[` and one trailing `]` independently.
    let host = origin.host.strip_prefix('[').unwrap_or(&origin.host);
    let host = host.strip_suffix(']').unwrap_or(host);
    host == "localhost" || host.ends_with(".localhost") || host == "::1" || is_loopback_v4(host)
}

/// `^127\.\d{1,3}\.\d{1,3}\.\d{1,3}$` with ASCII digits only (JS `\d`).
fn is_loopback_v4(host: &str) -> bool {
    let Some(rest) = host.strip_prefix("127.") else {
        return false;
    };
    let parts: Vec<&str> = rest.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| (1..=3).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()))
}

/// The machine-local origins of a pushed policy, as origin keys.
///
/// Trusted origins MUST be machine-local so a repo's `url_template` cannot put a
/// public origin in the silent-capture set (see [`default_verdict`]): each URL is
/// parsed, dropped when it has no origin or is not local, and keyed. Deduplication
/// is not applied; the JS kept duplicates and membership is all that is asked.
pub fn trusted_origin_keys<'a>(urls: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    urls.into_iter()
        .filter_map(parse_origin)
        .filter(is_local_origin)
        .map(|o| origin_key(&o))
        .collect()
}

// ---------------------------------------------------------------------------
// The policy
// ---------------------------------------------------------------------------

/// One session partition's stored answers: origin key → id → answer.
pub type PartitionAnswers = BTreeMap<String, BTreeMap<PermissionId, Answer>>;

/// Everything stored, keyed by session partition (`persist:veld-browser-<profile>`).
pub type Store = BTreeMap<String, PartitionAnswers>;

/// The inputs shared by every decision in one pane's session.
#[derive(Debug, Clone, Copy, Default)]
pub struct Context<'a> {
    /// The origin the request is attributed to; `None` when it has none.
    pub origin: Option<&'a Origin>,
    /// The user's stored answers **for this session's partition**.
    pub stored: Option<&'a PartitionAnswers>,
    /// The project's `ide.permissions`.
    pub rules: &'a [ProjectRule],
    /// Origin keys veld itself serves (machine-local; see [`trusted_origin_keys`]).
    pub trusted_origins: &'a [String],
    /// True when the request comes from the pane's top-level page; it only
    /// matters when there is no origin (see [`NO_ORIGIN_ALLOW`]).
    pub main_frame: bool,
}

/// Veld's own answer for one permission at one origin.
///
/// `display-capture` is the conditional one: granted only at an origin veld itself
/// serves, because that is the case with no policy question in it: a page there
/// captures the pane's own frame through `preferCurrentTab`, and the frame is all
/// the pane ever hands over, so nothing is shared beyond what is already on
/// screen. At any other origin it prompts like everything else.
pub fn default_verdict(
    id: PermissionId,
    origin: Option<&Origin>,
    trusted_origins: &[String],
) -> Verdict {
    if DEFAULT_ALLOW.contains(&id) {
        return Verdict::Allow;
    }
    if id == PermissionId::DisplayCapture {
        let trusted = origin
            .map(origin_key)
            .is_some_and(|key| trusted_origins.contains(&key));
        return if trusted {
            Verdict::Allow
        } else {
            Verdict::Ask
        };
    }
    Verdict::Ask
}

/// One id's resolved state, with where it came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Part {
    pub id: PermissionId,
    pub verdict: Verdict,
    pub source: Source,
}

/// Resolve one permission id.
///
/// Precedence, highest first: the user's stored answer, the project config, then
/// veld's default. A user answer outranks the repo in *both* directions: someone
/// who denies the camera to a config-granted origin has to stay denied, or the
/// panel that offered them the switch was decorative.
fn resolve_one(id: PermissionId, ctx: &Context<'_>, inferred: bool) -> Part {
    let user = ctx
        .origin
        .map(origin_key)
        .and_then(|key| ctx.stored.and_then(|stored| stored.get(&key)))
        .and_then(|answers| answers.get(&id));
    if let Some(answer) = user {
        return Part {
            id,
            verdict: (*answer).into(),
            source: Source::User,
        };
    }
    if let Some(answer) = config_verdict(ctx.rules, ctx.origin, id) {
        return Part {
            id,
            verdict: answer.into(),
            source: Source::Config,
        };
    }
    // An inferred id never reaches the defaults; see `Subject::inferred`.
    if inferred {
        return Part {
            id,
            verdict: Verdict::Ask,
            source: Source::Default,
        };
    }
    Part {
        id,
        verdict: default_verdict(id, ctx.origin, ctx.trusted_origins),
        source: Source::Default,
    }
}

/// The ids one Electron `media` permission covers.
///
/// Electron reports camera and microphone as a single `media` permission and
/// distinguishes them only inside the details, while every browser's per-site UI
/// shows them as two switches. Splitting here is what lets the panel do the same.
///
/// **A `media` *request* naming no type at all is `getDisplayMedia`.** Electron
/// populates `mediaTypes` only for *device* capture, so a screen-capture request
/// arrives as `media` with neither `video` nor `audio`; it does not arrive as
/// `display-capture`, despite that name existing in the request union. Treating the
/// empty case as a device enumeration and refusing it is what denied every
/// screenshot taken inside a pane, before the display-media handler was ever
/// consulted.
///
/// A *check* is the opposite: `mediaType: "unknown"` there is `enumerateDevices`
/// asking whether labels may be shown, which is not access and is not worth a
/// prompt. Hence the `kind` argument: the same empty details mean different
/// things on the two handlers, and nothing else can tell them apart.
pub fn media_ids(details: &MediaDetails, kind: RequestKind) -> Vec<PermissionId> {
    let types = details.media_types.iter().chain(details.media_type.iter());
    let (mut video, mut audio) = (false, false);
    for t in types {
        match t {
            MediaType::Video => video = true,
            MediaType::Audio => audio = true,
            MediaType::Unknown => {}
        }
    }
    let mut ids = Vec::new();
    if video {
        ids.push(PermissionId::Camera);
    }
    if audio {
        ids.push(PermissionId::Microphone);
    }
    if ids.is_empty() && kind == RequestKind::Request {
        return vec![PermissionId::DisplayCapture];
    }
    ids
}

/// Whether the ids were *inferred* rather than stated by the engine.
///
/// Only true for the empty-`mediaTypes` Electron `media` case above. It matters
/// because that inference is not provable: `MediaAccessPermissionRequest.mediaTypes`
/// is optional in Electron's typings, so "no types" is *probably*
/// `getDisplayMedia` and cannot be shown to be.
///
/// **R90 quirk, kept on purpose.** Combined with the trusted-origin default-allow
/// for `display-capture`, a request veld could not identify would have been
/// granted silently at a veld URL with one `callback(true)` covering whatever it
/// really was, camera included. So an inferred id gets no *default*: it still
/// honours an explicit grant from the project or the user, and otherwise asks.
/// The consequence is that a first-pass `getDisplayMedia` at a trusted origin with
/// no explicit grant still **prompts**; the trusted default only takes effect in
/// the per-site panel ([`site_settings`], which never infers) and in the
/// display-media second pass ([`resolve_display_media`], where the request is a
/// stated `display-capture`). Do not "fix" this by letting inferred ids ride the
/// defaults.
pub fn is_inferred(name: &PermissionName, details: &MediaDetails) -> bool {
    *name == PermissionName::Media && !has_device_type(details)
}

fn has_device_type(details: &MediaDetails) -> bool {
    details
        .media_types
        .iter()
        .chain(details.media_type.iter())
        .any(|t| matches!(t, MediaType::Video | MediaType::Audio))
}

/// What a request resolves to before the policy runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mapped {
    /// The veld ids the request covers. May be empty (`no-permission`).
    Ids(Vec<PermissionId>),
    /// Answered without consulting the policy.
    Fixed(Verdict),
    /// A name veld does not map. Denied: fail closed, not a panic.
    Unmapped,
}

/// The veld ids an Electron permission name resolves to, or a fixed verdict.
///
/// Anything unmapped returns [`Mapped::Unmapped`] (a denial) rather than
/// failing: a future engine adding a permission must fail closed, not crash the
/// handler and leave the request hanging.
pub fn permission_ids(name: &PermissionName, details: &MediaDetails, kind: RequestKind) -> Mapped {
    match name {
        PermissionName::Unknown => Mapped::Fixed(Verdict::Deny),
        PermissionName::Media => Mapped::Ids(media_ids(details, kind)),
        PermissionName::Known(id) => Mapped::Ids(vec![*id]),
        PermissionName::Unmapped(_) => Mapped::Unmapped,
    }
}

/// A request reduced to what [`decide`] needs, whatever engine delivered it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subject {
    pub mapped: Mapped,
    /// See [`is_inferred`].
    pub inferred: bool,
}

/// The [`Subject`] of an Electron-shaped request.
pub fn subject_for_request(request: &PermissionRequest) -> Subject {
    Subject {
        mapped: permission_ids(&request.name, &request.details, request.kind),
        inferred: is_inferred(&request.name, &request.details),
    }
}

/// The verdict for a whole request, with the evidence for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub verdict: Verdict,
    pub ids: Vec<PermissionId>,
    pub source: Source,
    /// Per-id detail; empty when the request was answered before the per-id step.
    pub parts: Vec<Part>,
}

fn answered(verdict: Verdict, ids: Vec<PermissionId>, source: Source) -> Outcome {
    Outcome {
        verdict,
        ids,
        source,
        parts: Vec::new(),
    }
}

/// The verdict for a whole permission request.
///
/// A request can cover more than one id (`media` with both camera and microphone),
/// and the engine takes one boolean for the pair. The combination is the strict
/// one: any deny denies, any ask asks, and it is allowed only when every id is.
/// The alternative, granting the half that was allowed, would hand a page a
/// microphone stream it never got a prompt for.
pub fn decide(subject: &Subject, ctx: &Context<'_>) -> Outcome {
    let ids = match &subject.mapped {
        Mapped::Fixed(verdict) => return answered(*verdict, Vec::new(), Source::Fixed),
        Mapped::Unmapped => return answered(Verdict::Deny, Vec::new(), Source::Unmapped),
        Mapped::Ids(ids) => ids.clone(),
    };
    // Both are denials, and they are reported apart because they are different
    // bugs: one is a request veld could not attribute to a site, the other is one
    // that resolved to no permission veld models.
    if ctx.origin.is_none() {
        if ctx.main_frame && !ids.is_empty() && ids.iter().all(|id| NO_ORIGIN_ALLOW.contains(id)) {
            return answered(Verdict::Allow, ids, Source::NoOriginClipboard);
        }
        return answered(Verdict::Deny, ids, Source::NoOrigin);
    }
    if ids.is_empty() {
        return answered(Verdict::Deny, ids, Source::NoPermission);
    }

    let parts: Vec<Part> = ids
        .iter()
        .map(|id| resolve_one(*id, ctx, subject.inferred))
        .collect();
    let (verdict, source) = if let Some(p) = parts.iter().find(|p| p.verdict == Verdict::Deny) {
        (Verdict::Deny, p.source)
    } else if let Some(p) = parts.iter().find(|p| p.verdict == Verdict::Ask) {
        (Verdict::Ask, p.source)
    } else {
        (Verdict::Allow, parts[0].source)
    };
    Outcome {
        verdict,
        ids,
        source,
        parts,
    }
}

/// [`decide`] for an Electron-shaped request.
pub fn resolve(request: &PermissionRequest, ctx: &Context<'_>) -> Outcome {
    decide(&subject_for_request(request), ctx)
}

/// One row of the per-site panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SiteSetting {
    pub id: PermissionId,
    pub verdict: Verdict,
    pub source: Source,
}

/// Every permission's current state at one origin: what the per-site panel shows.
///
/// Includes the ids nobody has asked for yet, so the panel is a place to grant
/// something *before* hitting the feature that needs it, the way a browser's site
/// settings are. `source` is what lets the row say "set by veld.json" instead of
/// presenting a repo's decision as the user's own. Never *inferred*: the panel
/// describes the stated permission, so a trusted origin's `display-capture` row
/// reads Allowed even though an unidentifiable request there would ask (R90).
pub fn site_settings(ctx: &Context<'_>) -> Vec<SiteSetting> {
    VELD_PERMISSIONS
        .iter()
        .map(|id| {
            let part = resolve_one(*id, ctx, false);
            SiteSetting {
                id: *id,
                verdict: part.verdict,
                source: part.source,
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Display media (the second pass of getDisplayMedia)
// ---------------------------------------------------------------------------

/// A display-media request, as the second-pass handler sees it.
#[derive(Debug, Clone, Copy)]
pub struct DisplayMediaRequest {
    /// True when the requesting frame is the pane's own top-level frame.
    pub main_frame: bool,
    /// Whether the call carried a user gesture.
    pub user_gesture: bool,
    /// Whether the page asked for audio too.
    pub audio_requested: bool,
}

/// What a display-media request is granted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayMediaGrant {
    /// Refused: the callback gets an empty answer.
    None,
    /// The requesting frame's video, and its audio only when asked for. Only the
    /// requesting frame is ever offered; there is no picker.
    Frame { audio: bool },
}

/// The display-media handler's decision.
///
/// The request is resolved as a *stated* `display-capture` (not inferred), so the
/// trusted-origin default applies here even though the first-pass `media`
/// request at the same origin asked (R90). The verdict must be `allow`, and then
/// a user gesture is **required** on top: a stored Allow must not become a silent
/// script-callable capture, so a call without one is refused whatever the policy
/// says.
pub fn resolve_display_media(
    request: &DisplayMediaRequest,
    ctx: &Context<'_>,
) -> DisplayMediaGrant {
    let ctx = Context {
        main_frame: request.main_frame,
        ..*ctx
    };
    let subject = Subject {
        mapped: Mapped::Ids(vec![PermissionId::DisplayCapture]),
        inferred: false,
    };
    if decide(&subject, &ctx).verdict != Verdict::Allow {
        return DisplayMediaGrant::None;
    }
    if !request.user_gesture {
        return DisplayMediaGrant::None;
    }
    DisplayMediaGrant::Frame {
        audio: request.audio_requested,
    }
}

// ---------------------------------------------------------------------------
// CEF bitmasks
// ---------------------------------------------------------------------------

/// `cef_media_access_permission_types_t` (cef_types.h), as delivered to
/// `CefPermissionHandler::OnRequestMediaAccessPermission`. Values confirmed
/// against the generated `cef-dll-sys` 158 bindings.
pub mod cef_media {
    pub const DEVICE_AUDIO_CAPTURE: u32 = 1; // CEF_MEDIA_PERMISSION_DEVICE_AUDIO_CAPTURE
    pub const DEVICE_VIDEO_CAPTURE: u32 = 2; // CEF_MEDIA_PERMISSION_DEVICE_VIDEO_CAPTURE
    pub const DESKTOP_AUDIO_CAPTURE: u32 = 4; // CEF_MEDIA_PERMISSION_DESKTOP_AUDIO_CAPTURE
    pub const DESKTOP_VIDEO_CAPTURE: u32 = 8; // CEF_MEDIA_PERMISSION_DESKTOP_VIDEO_CAPTURE
    /// Every bit this module understands.
    pub const KNOWN: u32 =
        DEVICE_AUDIO_CAPTURE | DEVICE_VIDEO_CAPTURE | DESKTOP_AUDIO_CAPTURE | DESKTOP_VIDEO_CAPTURE;
}

/// `cef_permission_request_types_t` (cef_types.h), as delivered to
/// `CefPermissionHandler::OnShowPermissionPrompt`. Values confirmed against the
/// generated `cef-dll-sys` 158 bindings; the list is "kept in sync with
/// Chromium's `permissions::RequestType`", so a CEF upgrade can add bits, which
/// [`subject_for_cef_permission_types`](super::subject_for_cef_permission_types)
/// refuses rather than guesses at.
pub mod cef_permission {
    pub const AR_SESSION: u32 = 1;
    pub const CAMERA_PAN_TILT_ZOOM: u32 = 2;
    pub const CAMERA_STREAM: u32 = 4;
    pub const CAPTURED_SURFACE_CONTROL: u32 = 8;
    pub const CLIPBOARD: u32 = 16;
    pub const TOP_LEVEL_STORAGE_ACCESS: u32 = 32;
    pub const DISK_QUOTA: u32 = 64;
    pub const LOCAL_FONTS: u32 = 128;
    pub const GEOLOCATION: u32 = 256;
    pub const HAND_TRACKING: u32 = 512;
    pub const IDENTITY_PROVIDER: u32 = 1024;
    pub const IDLE_DETECTION: u32 = 2048;
    pub const MIC_STREAM: u32 = 4096;
    pub const MIDI_SYSEX: u32 = 8192;
    pub const MULTIPLE_DOWNLOADS: u32 = 16384;
    pub const NOTIFICATIONS: u32 = 32768;
    pub const KEYBOARD_LOCK: u32 = 65536;
    pub const POINTER_LOCK: u32 = 131072;
    pub const PROTECTED_MEDIA_IDENTIFIER: u32 = 262144;
    pub const REGISTER_PROTOCOL_HANDLER: u32 = 524288;
    pub const STORAGE_ACCESS: u32 = 1048576;
    pub const VR_SESSION: u32 = 2097152;
    pub const WEB_APP_INSTALLATION: u32 = 4194304;
    pub const WINDOW_MANAGEMENT: u32 = 8388608;
    pub const FILE_SYSTEM_ACCESS: u32 = 16777216;
    pub const LOCAL_NETWORK_ACCESS_DEPRECATED: u32 = 33554432;
    pub const LOCAL_NETWORK: u32 = 67108864;
    pub const LOOPBACK_NETWORK: u32 = 134217728;
    pub const SENSORS: u32 = 268435456;
    pub const AMBIENT_LOGIN: u32 = 536870912;
}

/// The [`Subject`] of a CEF media-access request
/// (`cef_media_access_permission_types_t` flags).
///
/// Unlike Electron, CEF *states* what is being captured: device bits are camera
/// and microphone, and the desktop bits are `getDisplayMedia`. So desktop capture
/// maps to a stated `display-capture` and is **not** inferred: a mask CEF
/// reported is not the unidentifiable request R90 guards against. The R90 path
/// stays exactly as it was for Electron-shaped input ([`is_inferred`]).
///
/// A mask with no bits, or with a bit this function does not know (a future CEF),
/// is denied rather than guessed at: Electron's empty-`media` fallback to
/// `display-capture` has no counterpart here because nothing needs it.
pub fn subject_for_cef_media_access(mask: u32) -> Subject {
    if mask & !cef_media::KNOWN != 0 {
        return Subject {
            mapped: Mapped::Unmapped,
            inferred: false,
        };
    }
    let mut ids = Vec::new();
    if mask & cef_media::DEVICE_VIDEO_CAPTURE != 0 {
        ids.push(PermissionId::Camera);
    }
    if mask & cef_media::DEVICE_AUDIO_CAPTURE != 0 {
        ids.push(PermissionId::Microphone);
    }
    if mask & (cef_media::DESKTOP_VIDEO_CAPTURE | cef_media::DESKTOP_AUDIO_CAPTURE) != 0 {
        ids.push(PermissionId::DisplayCapture);
    }
    Subject {
        mapped: Mapped::Ids(ids),
        inferred: false,
    }
}

/// The [`Subject`] of a CEF permission prompt
/// (`cef_permission_request_types_t` flags).
///
/// Bits veld models map to its ids (deduplicated, in bit order). Any bit it does
/// not model (AR/VR sessions, disk quota, local fonts, protocol handlers, local
/// network, ...) makes the whole request [`Mapped::Unmapped`], a denial: one
/// boolean answers the whole prompt, so granting the modelled half would grant
/// what was never named. A zero mask resolves to no ids (`no-permission`).
///
/// `fullscreen`, `hid`, `serial`, `usb`, `speaker-selection`, `open-external` and
/// `display-capture` have no prompt bit: Chromium handles them through other
/// callbacks (display handler, device choosers, media access), so they reach the
/// policy through those paths instead.
pub fn subject_for_cef_permission_types(mask: u32) -> Subject {
    use cef_permission as p;
    const MAP: [(u32, PermissionId); 14] = [
        (p::CAMERA_PAN_TILT_ZOOM, PermissionId::Camera),
        (p::CAMERA_STREAM, PermissionId::Camera),
        // Chromium's `kClipboard` is the async-clipboard *read* prompt: sanitized
        // write needs none, and is default-allowed. The bit value is confirmed;
        // that it means read-only is not.
        (p::CLIPBOARD, PermissionId::ClipboardRead), // verify against cef_types.h
        (p::TOP_LEVEL_STORAGE_ACCESS, PermissionId::StorageAccess),
        (p::GEOLOCATION, PermissionId::Geolocation),
        (p::IDLE_DETECTION, PermissionId::IdleDetection),
        (p::MIC_STREAM, PermissionId::Microphone),
        (p::MIDI_SYSEX, PermissionId::Midi),
        (p::NOTIFICATIONS, PermissionId::Notifications),
        (p::KEYBOARD_LOCK, PermissionId::KeyboardLock),
        (p::POINTER_LOCK, PermissionId::PointerLock),
        (p::PROTECTED_MEDIA_IDENTIFIER, PermissionId::ProtectedMedia),
        (p::STORAGE_ACCESS, PermissionId::StorageAccess),
        (p::WINDOW_MANAGEMENT, PermissionId::WindowManagement),
    ];
    // FILE_SYSTEM_ACCESS is the fifteenth modelled bit; kept out of the array so
    // its length stays a plain count of the rows above.
    let modelled: u32 = MAP
        .iter()
        .fold(p::FILE_SYSTEM_ACCESS, |acc, (bit, _)| acc | bit);
    if mask & !modelled != 0 {
        return Subject {
            mapped: Mapped::Unmapped,
            inferred: false,
        };
    }
    let mut ids: Vec<PermissionId> = Vec::new();
    let mut push = |id: PermissionId| {
        if !ids.contains(&id) {
            ids.push(id);
        }
    };
    for bit in (0..32).map(|i| 1u32 << i) {
        if mask & bit == 0 {
            continue;
        }
        if bit == p::FILE_SYSTEM_ACCESS {
            push(PermissionId::FileSystem);
        } else if let Some((_, id)) = MAP.iter().find(|(b, _)| *b == bit) {
            push(*id);
        }
    }
    Subject {
        mapped: Mapped::Ids(ids),
        inferred: false,
    }
}

// ---------------------------------------------------------------------------
// The store
// ---------------------------------------------------------------------------

/// Store (or clear) a user's answer, returning a new store.
///
/// Pure, and clears empty branches as it goes: a user who sets a permission back
/// to *Default* (`answer: None`) should leave no trace, or the file grows a row
/// for every switch anyone has ever toggled and "nothing is set here" becomes
/// unrepresentable. A missing origin or an empty partition changes nothing.
pub fn set_answer(
    stored: &Store,
    partition: &str,
    origin: Option<&Origin>,
    id: PermissionId,
    answer: Option<Answer>,
) -> Store {
    let Some(origin) = origin else {
        return stored.clone();
    };
    if partition.is_empty() {
        return stored.clone();
    }
    let key = origin_key(origin);
    let mut next = stored.clone();
    let mut for_partition = next.remove(partition).unwrap_or_default();
    let mut for_origin = for_partition.remove(&key).unwrap_or_default();
    match answer {
        Some(answer) => {
            for_origin.insert(id, answer);
        }
        None => {
            for_origin.remove(&id);
        }
    }
    if !for_origin.is_empty() {
        for_partition.insert(key, for_origin);
    }
    if !for_partition.is_empty() {
        next.insert(partition.to_owned(), for_partition);
    }
    next
}

/// [`set_answer`] as the `set-permission` invoke delivers it: the id and the
/// verdict are untrusted strings.
///
/// An id that is not a veld id is ignored (nothing is written); a verdict other
/// than `allow` or `deny` clears the answer, which is how the panel's *Default*
/// button reaches here (`"default"` is the only spelling it sends).
pub fn set_answer_raw(
    stored: &Store,
    partition: &str,
    origin: Option<&Origin>,
    id: &str,
    verdict: &str,
) -> Store {
    let Some(id) = PermissionId::parse(id) else {
        return stored.clone();
    };
    let answer = match verdict {
        "allow" => Some(Answer::Allow),
        "deny" => Some(Answer::Deny),
        _ => None,
    };
    set_answer(stored, partition, origin, id, answer)
}

/// Drop everything remembered for one session partition.
///
/// A pane's session can already be cleared from the menu (cookies, storage, the
/// lot), and a permission grant that survived that would be the one piece of
/// "this site knows me" the clear silently missed.
pub fn forget_partition(stored: &Store, partition: &str) -> Store {
    let mut next = stored.clone();
    next.remove(partition);
    next
}

/// Deletions that must reach the file, because an absence in memory cannot say
/// them. See [`merge_for_write`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Deletions {
    /// [`revocation_key`]s of single answers set back to Default.
    pub revoked: BTreeSet<String>,
    /// Whole sessions signed out.
    pub cleared: BTreeSet<String>,
}

/// The key a single removed answer is recorded under: `partition\0origin\0id`.
pub fn revocation_key(partition: &str, origin_key: &str, id: PermissionId) -> String {
    format!("{partition}\u{0}{origin_key}\u{0}{id}")
}

/// The store to write, given what is on disk and what this process holds.
///
/// Pure, and **here rather than beside the file I/O** because this exact logic was
/// wrong twice in review (once clobbering a second instance's answers, then once
/// resurrecting revoked ones) before anything could execute it.
///
/// Merging is what stops two app instances (an unpackaged one beside the packaged
/// one, sharing a `userData`) from deleting each other's answers. Its cost is that
/// an *absence* means nothing: "never seen here" and "deleted here" are the same
/// shape, and a plain merge resolves both in favour of the file, which is
/// fail-**open**, because the thing most worth deleting is a grant.
///
/// So deletions arrive explicitly. `revoked` is `partition\0origin\0id` for single
/// answers set back to Default; `cleared` is whole sessions signed out. This
/// process wins for an answer both hold.
pub fn merge_for_write(on_disk: &Store, in_memory: &Store, deletions: &Deletions) -> Store {
    let mut merged = on_disk.clone();
    for (partition, origins) in in_memory {
        let target = merged.entry(partition.clone()).or_default();
        for (origin, ids) in origins {
            let slot = target.entry(origin.clone()).or_default();
            for (id, answer) in ids {
                slot.insert(*id, *answer);
            }
        }
    }
    // A cleared session keeps only what *this* process has recorded since: the
    // file's pre-clear contents are dropped rather than the whole partition being
    // deleted. Deleting it meant the marker had to survive until the write landed,
    // and the shell swallows write failures: a failed clear followed by any later
    // answer would merge every signed-out grant back. Fail-open, on the one
    // operation whose entire purpose is deletion.
    for partition in &deletions.cleared {
        let mine = in_memory.get(partition).cloned().unwrap_or_default();
        if mine.is_empty() {
            merged.remove(partition);
        } else {
            merged.insert(partition.clone(), mine);
        }
    }
    for key in &deletions.revoked {
        let mut parts = key.split('\u{0}');
        let (Some(partition), Some(origin), Some(id)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let Some(id) = PermissionId::parse(id) else {
            continue;
        };
        let Some(origins) = merged.get_mut(partition) else {
            continue;
        };
        let Some(ids) = origins.get_mut(origin) else {
            continue;
        };
        ids.remove(&id);
        if ids.is_empty() {
            origins.remove(origin);
        }
        if origins.is_empty() {
            merged.remove(partition);
        }
    }
    merged
}

/// Coerce a parsed permissions file into a store, dropping anything malformed.
///
/// The file is written by a previous version of this app and read by this one, so
/// the only safe assumption is that it is JSON. An unrecognised verdict or a stray
/// key is dropped rather than kept: this file grants capabilities, and "we could
/// not read it, so we assumed allow" is not a failure mode worth having.
pub fn sanitize_store(raw: &Value) -> Store {
    let mut out = Store::new();
    let Some(partitions) = raw.as_object() else {
        return out;
    };
    for (partition, origins) in partitions {
        let Some(origins) = origins.as_object() else {
            continue;
        };
        let mut clean_origins = PartitionAnswers::new();
        for (origin, ids) in origins {
            if parse_origin(origin).is_none() {
                continue;
            }
            let Some(ids) = ids.as_object() else {
                continue;
            };
            let mut clean_ids = BTreeMap::new();
            for (id, verdict) in ids {
                let Some(id) = PermissionId::parse(id) else {
                    continue;
                };
                let answer = match verdict.as_str() {
                    Some("allow") => Answer::Allow,
                    Some("deny") => Answer::Deny,
                    _ => continue,
                };
                clean_ids.insert(id, answer);
            }
            if !clean_ids.is_empty() {
                clean_origins.insert(origin.clone(), clean_ids);
            }
        }
        if !clean_origins.is_empty() {
            out.insert(partition.clone(), clean_origins);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Prompts
// ---------------------------------------------------------------------------

/// How long an unanswered prompt lives before it is abandoned, in milliseconds.
///
/// A backstop, not a feature: a background pane whose chrome is unmounted never
/// gets its prompt answered, and the page behind it would hang forever. Expiry
/// resolves the prompt as unanswered (see [`PromptAnswer::Unanswered`]).
pub const PROMPT_BACKSTOP_MS: u64 = 5 * 60 * 1000;

/// How a prompt ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptAnswer {
    /// The user said yes. Remembered per id.
    Allow,
    /// The user said no. Remembered per id.
    Deny,
    /// Nobody answered (abandoned, window gone, backstop). The page is refused
    /// and **nothing is remembered**: the user never said no.
    Unanswered,
}

impl PromptAnswer {
    /// The answer to remember, or `None` for [`PromptAnswer::Unanswered`].
    pub fn remembered(self) -> Option<Answer> {
        match self {
            Self::Allow => Some(Answer::Allow),
            Self::Deny => Some(Answer::Deny),
            Self::Unanswered => None,
        }
    }

    /// What the engine's one-boolean callback gets: `true` only for an Allow.
    pub fn granted(self) -> bool {
        self == Self::Allow
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PendingPrompt {
    window_id: u64,
    view_id: String,
    expiry_ms: u64,
}

/// The table of prompts awaiting an answer.
///
/// Pure bookkeeping: the caller owns the callbacks and the clock. Each method
/// returns which prompts ended and how, so the caller fires exactly one callback
/// per prompt (the callback must always fire, or the page hangs). Request ids
/// start at 1 and only grow.
#[derive(Debug, Clone)]
pub struct PromptTable {
    next_id: u64,
    pending: BTreeMap<u64, PendingPrompt>,
}

impl Default for PromptTable {
    fn default() -> Self {
        Self {
            next_id: 1,
            pending: BTreeMap::new(),
        }
    }
}

impl PromptTable {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a prompt and return its request id. `now_ms` is a monotonic
    /// clock reading. A window that is already gone must not call this: it
    /// resolves [`PromptAnswer::Unanswered`] immediately.
    pub fn open(&mut self, window_id: u64, view_id: &str, now_ms: u64) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.pending.insert(
            id,
            PendingPrompt {
                window_id,
                view_id: view_id.to_owned(),
                expiry_ms: now_ms.saturating_add(PROMPT_BACKSTOP_MS),
            },
        );
        id
    }

    /// How many prompts are waiting.
    pub fn len(&self) -> usize {
        self.pending.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    /// The renderer's reply. Anything but `"allow"` is a deny. The reply is
    /// honoured only when it comes from the window that owns the prompt, so one
    /// window cannot answer another's prompt; otherwise `None` and the prompt
    /// stays open.
    pub fn reply(
        &mut self,
        window_id: u64,
        request_id: u64,
        verdict: &str,
    ) -> Option<PromptAnswer> {
        self.take_owned(window_id, request_id)?;
        Some(if verdict == "allow" {
            PromptAnswer::Allow
        } else {
            PromptAnswer::Deny
        })
    }

    /// The renderer giving up on a prompt (its chrome went away): resolves
    /// [`PromptAnswer::Unanswered`], same window-ownership rule as [`reply`](Self::reply).
    pub fn abandon(&mut self, window_id: u64, request_id: u64) -> Option<PromptAnswer> {
        self.take_owned(window_id, request_id)?;
        Some(PromptAnswer::Unanswered)
    }

    /// Resolve every prompt of a window (`view_id: None`: the window closed) or
    /// of one view (the pane was disposed) as unanswered. Returns their ids.
    pub fn abandon_matching(&mut self, window_id: u64, view_id: Option<&str>) -> Vec<u64> {
        let hit: Vec<u64> = self
            .pending
            .iter()
            .filter(|(_, p)| p.window_id == window_id && view_id.is_none_or(|v| p.view_id == v))
            .map(|(id, _)| *id)
            .collect();
        for id in &hit {
            self.pending.remove(id);
        }
        hit
    }

    /// Resolve every prompt past its backstop as unanswered. Returns their ids.
    pub fn expire_due(&mut self, now_ms: u64) -> Vec<u64> {
        let due: Vec<u64> = self
            .pending
            .iter()
            .filter(|(_, p)| now_ms >= p.expiry_ms)
            .map(|(id, _)| *id)
            .collect();
        for id in &due {
            self.pending.remove(id);
        }
        due
    }

    fn take_owned(&mut self, window_id: u64, request_id: u64) -> Option<PendingPrompt> {
        if self.pending.get(&request_id)?.window_id != window_id {
            return None;
        }
        self.pending.remove(&request_id)
    }
}

// ---------------------------------------------------------------------------
// Tests: ported from desktop/src/permissions.test.js (34 JS tests)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn origin(url: &str) -> Origin {
        parse_origin(url).unwrap_or_else(|| panic!("{url} has no origin"))
    }

    fn localhost() -> Origin {
        origin("http://localhost:3000")
    }

    fn any_port() -> OriginPattern {
        OriginPattern {
            scheme: "http".into(),
            host: "localhost".into(),
            wildcard: false,
            port: None,
        }
    }

    fn fixed_port(port: u16) -> OriginPattern {
        OriginPattern {
            port: Some(port),
            ..any_port()
        }
    }

    fn veld_wildcard() -> OriginPattern {
        OriginPattern {
            scheme: "https".into(),
            host: "veld.localhost".into(),
            wildcard: true,
            port: Some(443),
        }
    }

    fn rule(origin: OriginPattern, allow: &[PermissionId], deny: &[PermissionId]) -> ProjectRule {
        ProjectRule {
            origin,
            allow: allow.to_vec(),
            deny: deny.to_vec(),
        }
    }

    fn details(types: &[MediaType]) -> MediaDetails {
        MediaDetails {
            media_types: types.to_vec(),
            media_type: None,
        }
    }

    fn named(name: &str, kind: RequestKind) -> PermissionRequest {
        PermissionRequest::new(PermissionName::from_electron(name), kind)
    }

    fn media(types: &[MediaType], kind: RequestKind) -> PermissionRequest {
        PermissionRequest {
            name: PermissionName::Media,
            details: details(types),
            kind,
        }
    }

    // -- the drift gate ----------------------------------------------------

    #[test]
    fn the_id_list_matches_the_json_schema() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../schema/v3/veld.schema.json");
        let schema: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let schema_ids: Vec<&str> = schema["$defs"]["permissionId"]["enum"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        let ours: Vec<&str> = VELD_PERMISSIONS.iter().map(|id| id.as_str()).collect();
        assert_eq!(schema_ids, ours);
    }

    // The mapping is the half a schema cannot check: an engine upgrade that adds a
    // permission name leaves it unmapped, and unmapped means denied, which is safe,
    // but silently so. This at least pins what today's Electron says.
    #[test]
    fn every_electron_43_permission_name_is_answered() {
        let request = [
            "clipboard-read",
            "clipboard-sanitized-write",
            "display-capture",
            "fullscreen",
            "geolocation",
            "idle-detection",
            "media",
            "mediaKeySystem",
            "midi",
            "midiSysex",
            "notifications",
            "pointerLock",
            "keyboardLock",
            "openExternal",
            "speaker-selection",
            "storage-access",
            "top-level-storage-access",
            "window-management",
            "unknown",
            "fileSystem",
        ];
        let check = [
            "clipboard-read",
            "clipboard-sanitized-write",
            "geolocation",
            "fullscreen",
            "hid",
            "idle-detection",
            "media",
            "mediaKeySystem",
            "midi",
            "midiSysex",
            "notifications",
            "openExternal",
            "pointerLock",
            "serial",
            "storage-access",
            "top-level-storage-access",
            "usb",
            "deprecated-sync-clipboard-read",
            "fileSystem",
        ];
        let names: BTreeSet<&str> = request.iter().chain(check.iter()).copied().collect();
        for name in names {
            let mapped = permission_ids(
                &PermissionName::from_electron(name),
                &details(&[MediaType::Video]),
                RequestKind::Request,
            );
            assert_ne!(
                mapped,
                Mapped::Unmapped,
                "{name} is not in ELECTRON_TO_VELD or FIXED_VERDICTS: it would fail closed and silently"
            );
        }
    }

    #[test]
    fn every_mapped_id_is_a_real_veld_permission() {
        for (name, id) in ELECTRON_TO_VELD {
            assert!(
                VELD_PERMISSIONS.contains(&id),
                "{name} -> {id} is not a veld permission"
            );
            assert_eq!(PermissionId::parse(id.as_str()), Some(id));
        }
        for (_, verdict) in FIXED_VERDICTS {
            assert!(matches!(verdict, Verdict::Allow | Verdict::Deny));
        }
    }

    // -- origins -----------------------------------------------------------

    #[test]
    fn an_origin_normalises_its_port_and_case() {
        assert_eq!(
            parse_origin("http://LOCALHOST:3000/path?q=1#x"),
            Some(Origin {
                scheme: "http".into(),
                host: "localhost".into(),
                port: 3000
            })
        );
        assert_eq!(
            parse_origin("https://example.com"),
            Some(Origin {
                scheme: "https".into(),
                host: "example.com".into(),
                port: 443
            })
        );
    }

    #[test]
    fn a_url_with_no_usable_origin_is_none_not_a_guess() {
        for url in [
            "about:blank",
            "data:text/html,x",
            "file:///tmp/x",
            "",
            "nonsense",
        ] {
            assert_eq!(parse_origin(url), None, "{url}");
        }
    }

    #[test]
    fn the_origin_key_hides_a_default_port_and_keeps_a_real_one() {
        assert_eq!(
            origin_key(&origin("https://example.com:443")),
            "https://example.com"
        );
        assert_eq!(
            origin_key(&origin("http://example.com:8080")),
            "http://example.com:8080"
        );
    }

    #[test]
    fn a_leading_star_dot_matches_any_depth_of_subdomain_label_wise() {
        // The case that needs it: veld's own URLs carry the run name in the
        // hostname, and `website.<run>.veld.localhost` is two labels under the
        // suffix, so single-label wildcard semantics would not reach it.
        let wild = veld_wildcard();
        assert!(matches_pattern(
            &origin("https://website.my-run.veld.localhost"),
            &wild
        ));
        assert!(matches_pattern(
            &origin("https://api.veld.localhost"),
            &wild
        ));
        // Not a bare string suffix: this is the version of the check that leaks.
        assert!(!matches_pattern(
            &origin("https://evilveld.localhost"),
            &wild
        ));
        // And not the suffix itself: `*.x` is subdomains of x. Write `x` out if wanted.
        assert!(!matches_pattern(&origin("https://veld.localhost"), &wild));
        // The scheme and port still apply.
        assert!(!matches_pattern(
            &origin("http://website.my-run.veld.localhost"),
            &wild
        ));
    }

    #[test]
    fn a_star_port_matches_any_port_and_a_fixed_port_matches_only_itself() {
        let any = any_port();
        assert!(matches_pattern(&localhost(), &any));
        assert!(matches_pattern(&origin("http://localhost:9999"), &any));
        assert!(
            !matches_pattern(&origin("https://localhost:3000"), &any),
            "scheme must match"
        );
        assert!(
            !matches_pattern(&origin("http://localhost.evil.com:3000"), &any),
            "the host is exact: a suffix must not match"
        );
        let fixed = fixed_port(3000);
        assert!(matches_pattern(&localhost(), &fixed));
        assert!(!matches_pattern(&origin("http://localhost:3001"), &fixed));
    }

    // -- precedence --------------------------------------------------------

    #[test]
    fn deny_wins_over_allow_across_separate_matching_rules() {
        let rules = [
            rule(any_port(), &[PermissionId::Camera], &[]),
            rule(fixed_port(3000), &[], &[PermissionId::Camera]),
        ];
        assert_eq!(
            config_verdict(&rules, Some(&localhost()), PermissionId::Camera),
            Some(Answer::Deny)
        );
        assert_eq!(
            config_verdict(
                &rules,
                Some(&origin("http://localhost:4000")),
                PermissionId::Camera
            ),
            Some(Answer::Allow)
        );
    }

    #[test]
    fn a_user_answer_outranks_the_project_config_in_both_directions() {
        let rules = [rule(
            any_port(),
            &[PermissionId::Camera],
            &[PermissionId::Geolocation],
        )];
        let stored: PartitionAnswers = BTreeMap::from([(
            "http://localhost:3000".to_owned(),
            BTreeMap::from([
                (PermissionId::Camera, Answer::Deny),
                (PermissionId::Geolocation, Answer::Allow),
            ]),
        )]);
        let o = localhost();
        let ctx = Context {
            origin: Some(&o),
            stored: Some(&stored),
            rules: &rules,
            ..Default::default()
        };
        let denied = resolve(&media(&[MediaType::Video], RequestKind::Request), &ctx);
        assert_eq!(denied.verdict, Verdict::Deny);
        assert_eq!(denied.source, Source::User);
        let allowed = resolve(&named("geolocation", RequestKind::Request), &ctx);
        assert_eq!(allowed.verdict, Verdict::Allow);
        assert_eq!(allowed.source, Source::User);
    }

    fn verdict_at(origin: &Origin, name: &str) -> Verdict {
        let ctx = Context {
            origin: Some(origin),
            ..Default::default()
        };
        resolve(&named(name, RequestKind::Request), &ctx).verdict
    }

    #[test]
    fn with_nothing_set_most_permissions_ask_and_the_display_only_ones_do_not() {
        let o = localhost();
        assert_eq!(verdict_at(&o, "geolocation"), Verdict::Ask);
        assert_eq!(verdict_at(&o, "notifications"), Verdict::Ask);
        assert_eq!(verdict_at(&o, "fullscreen"), Verdict::Allow);
        assert_eq!(verdict_at(&o, "pointerLock"), Verdict::Allow);
        // `keyboard-lock` is deliberately NOT in the default-allow set: the set is
        // justified as "reversible with Escape", and capturing Escape is exactly
        // what keyboard lock does. The shell also has no fullscreen handling of its
        // own for a pane, so there is no exit affordance to fall back on.
        assert_eq!(verdict_at(&o, "keyboardLock"), Verdict::Ask);
    }

    // An inferred id is one veld could not identify: an empty `media` request,
    // which is *probably* getDisplayMedia and cannot be shown to be, since
    // `mediaTypes` is optional in Electron's typings. Letting that ride the
    // trusted-origin default-allow would have granted an unidentified media request
    // at a veld URL with one `callback(true)` covering whatever it really was,
    // camera included.
    #[test]
    fn an_inferred_permission_honours_an_explicit_grant_but_never_a_default() {
        let veld_origin = origin("https://website.my-run.veld.localhost");
        let trusted = ["https://website.my-run.veld.localhost".to_owned()];
        let inferred = media(&[], RequestKind::Request);
        let base = Context {
            origin: Some(&veld_origin),
            trusted_origins: &trusted,
            ..Default::default()
        };

        // Default alone: asks, even though display-capture is default-allowed here.
        assert_eq!(resolve(&inferred, &base).verdict, Verdict::Ask);
        // A *stated* display-capture request at the same origin still gets the default.
        assert_eq!(
            resolve(&named("display-capture", RequestKind::Request), &base).verdict,
            Verdict::Allow
        );
        // And the project's own grant still applies to the inferred one.
        let rules = [rule(veld_wildcard(), &[PermissionId::DisplayCapture], &[])];
        let with_rules = Context {
            rules: &rules,
            ..base
        };
        assert_eq!(resolve(&inferred, &with_rules).verdict, Verdict::Allow);
    }

    #[test]
    fn screen_capture_is_granted_at_an_origin_veld_serves_and_asked_for_anywhere_else() {
        let trusted = ["http://web.run.proj.localhost:19899".to_owned()];
        let veld_origin = origin("http://web.run.proj.localhost:19899");
        let req = named("display-capture", RequestKind::Request);
        let at_veld = Context {
            origin: Some(&veld_origin),
            trusted_origins: &trusted,
            ..Default::default()
        };
        assert_eq!(resolve(&req, &at_veld).verdict, Verdict::Allow);
        let lh = localhost();
        let elsewhere = Context {
            origin: Some(&lh),
            trusted_origins: &trusted,
            ..Default::default()
        };
        assert_eq!(resolve(&req, &elsewhere).verdict, Verdict::Ask);
    }

    #[test]
    fn a_project_can_withdraw_a_veld_default() {
        let rules = [rule(
            any_port(),
            &[],
            &[PermissionId::DisplayCapture, PermissionId::Fullscreen],
        )];
        let trusted = ["http://localhost:3000".to_owned()];
        let o = localhost();
        let ctx = Context {
            origin: Some(&o),
            rules: &rules,
            trusted_origins: &trusted,
            ..Default::default()
        };
        assert_eq!(
            resolve(&named("display-capture", RequestKind::Request), &ctx).verdict,
            Verdict::Deny
        );
        assert_eq!(
            resolve(&named("fullscreen", RequestKind::Request), &ctx).verdict,
            Verdict::Deny
        );
    }

    // -- media splitting ---------------------------------------------------

    #[test]
    fn camera_and_microphone_are_separate_switches_behind_one_electron_request() {
        let rules = [rule(any_port(), &[PermissionId::Camera], &[])];
        let o = localhost();
        let ctx = Context {
            origin: Some(&o),
            rules: &rules,
            ..Default::default()
        };
        assert_eq!(
            resolve(&media(&[MediaType::Video], RequestKind::Request), &ctx).verdict,
            Verdict::Allow
        );
        assert_eq!(
            resolve(&media(&[MediaType::Audio], RequestKind::Request), &ctx).verdict,
            Verdict::Ask,
            "the microphone was never granted"
        );
    }

    #[test]
    fn a_request_for_both_is_only_allowed_when_both_are() {
        let both = media(&[MediaType::Video, MediaType::Audio], RequestKind::Request);
        let o = localhost();
        let rules = [rule(
            any_port(),
            &[PermissionId::Camera, PermissionId::Microphone],
            &[],
        )];
        let ctx = Context {
            origin: Some(&o),
            rules: &rules,
            ..Default::default()
        };
        assert_eq!(resolve(&both, &ctx).verdict, Verdict::Allow);
        // Granting only the camera must not hand over a microphone stream that
        // never got a prompt: the pair is one boolean to the engine.
        let half = [rule(any_port(), &[PermissionId::Camera], &[])];
        let ctx = Context {
            origin: Some(&o),
            rules: &half,
            ..Default::default()
        };
        assert_eq!(resolve(&both, &ctx).verdict, Verdict::Ask);
    }

    #[test]
    fn a_media_check_naming_no_type_is_a_device_enumeration_and_is_refused() {
        let o = localhost();
        let rules = [rule(
            any_port(),
            &[PermissionId::Camera, PermissionId::Microphone],
            &[],
        )];
        let ctx = Context {
            origin: Some(&o),
            rules: &rules,
            ..Default::default()
        };
        let request = PermissionRequest {
            name: PermissionName::Media,
            details: MediaDetails {
                media_types: vec![],
                media_type: Some(MediaType::Unknown),
            },
            kind: RequestKind::Check,
        };
        let enumeration = resolve(&request, &ctx);
        assert_eq!(enumeration.verdict, Verdict::Deny);
        assert_eq!(enumeration.source, Source::NoPermission);
    }

    // The regression this exists for, and it cost three test rounds to find:
    // Electron raises `getDisplayMedia` as a `media` REQUEST with an empty
    // `mediaTypes` (it populates that array only for device capture), so it never
    // arrives under the `display-capture` name that also exists in the request
    // union. Reading the empty case as an enumeration refused every screenshot
    // taken inside a pane, before the display-media handler was ever consulted,
    // and with nothing to name it could not even prompt.
    #[test]
    fn a_media_request_naming_no_type_is_get_display_media_not_an_enumeration() {
        assert_eq!(
            permission_ids(
                &PermissionName::Media,
                &MediaDetails::default(),
                RequestKind::Request
            ),
            Mapped::Ids(vec![PermissionId::DisplayCapture])
        );
        assert_eq!(
            permission_ids(&PermissionName::Media, &details(&[]), RequestKind::Request),
            Mapped::Ids(vec![PermissionId::DisplayCapture])
        );
        // ...and the config grant on veld's own URLs then applies to it.
        let rules = [rule(veld_wildcard(), &[PermissionId::DisplayCapture], &[])];
        let o = origin("https://website.my-run.veld.localhost");
        let ctx = Context {
            origin: Some(&o),
            rules: &rules,
            ..Default::default()
        };
        let outcome = resolve(&media(&[], RequestKind::Request), &ctx);
        assert_eq!(outcome.verdict, Verdict::Allow);
        assert_eq!(outcome.ids, vec![PermissionId::DisplayCapture]);
    }

    // With nothing pre-allowed the same request must ASK, never silently refuse: a
    // permission the user could grant that is denied without a prompt has no
    // recourse in the UI at all.
    #[test]
    fn an_unconfigured_screen_capture_request_asks_instead_of_denying() {
        let o = origin("https://example.com");
        let ctx = Context {
            origin: Some(&o),
            ..Default::default()
        };
        let outcome = resolve(&media(&[], RequestKind::Request), &ctx);
        assert_eq!(outcome.verdict, Verdict::Ask);
    }

    // -- unattributable and unknown ----------------------------------------

    #[test]
    fn a_request_with_no_origin_is_denied_whatever_the_config_says() {
        let rules = [rule(any_port(), &[PermissionId::Camera], &[])];
        let ctx = Context {
            origin: None,
            rules: &rules,
            ..Default::default()
        };
        let outcome = resolve(&media(&[MediaType::Video], RequestKind::Request), &ctx);
        assert_eq!(outcome.verdict, Verdict::Deny);
        assert_eq!(outcome.source, Source::NoOrigin);
    }

    #[test]
    fn an_unknown_permission_is_denied_and_never_prompts() {
        let o = localhost();
        let ctx = Context {
            origin: Some(&o),
            ..Default::default()
        };
        assert_eq!(
            resolve(&named("unknown", RequestKind::Request), &ctx).verdict,
            Verdict::Deny
        );
        let unmapped = resolve(&named("not-a-permission", RequestKind::Request), &ctx);
        assert_eq!(unmapped.verdict, Verdict::Deny);
        assert_eq!(unmapped.source, Source::Unmapped);
    }

    // These two were allowed before the policy ran and had no row in the per-site
    // panel: an allow nobody could see and nobody could revoke. They go through the
    // policy now; the clipboard is default-allowed there, protected media asks.
    #[test]
    fn clipboard_write_and_protected_media_go_through_the_policy_like_everything_else() {
        let cases = [
            (
                "clipboard-sanitized-write",
                PermissionId::ClipboardWrite,
                Verdict::Allow,
            ),
            (
                "clipboard-read",
                PermissionId::ClipboardRead,
                Verdict::Allow,
            ),
            ("mediaKeySystem", PermissionId::ProtectedMedia, Verdict::Ask),
        ];
        let o = localhost();
        for (name, id, verdict) in cases {
            let req = named(name, RequestKind::Request);
            assert_eq!(
                permission_ids(&req.name, &MediaDetails::default(), RequestKind::Request),
                Mapped::Ids(vec![id])
            );
            let bare = Context {
                origin: Some(&o),
                ..Default::default()
            };
            assert_eq!(resolve(&req, &bare).verdict, verdict, "{name}");
            // A project can still decide either way on purpose.
            let allow = [rule(any_port(), &[id], &[])];
            let ctx = Context {
                origin: Some(&o),
                rules: &allow,
                ..Default::default()
            };
            assert_eq!(resolve(&req, &ctx).verdict, Verdict::Allow, "{name}");
            let deny = [rule(any_port(), &[], &[id])];
            let ctx = Context {
                origin: Some(&o),
                rules: &deny,
                ..Default::default()
            };
            assert_eq!(resolve(&req, &ctx).verdict, Verdict::Deny, "{name}");
        }
    }

    #[test]
    fn only_an_unmodellable_permission_is_answered_without_the_policy() {
        let names: Vec<&str> = FIXED_VERDICTS.iter().map(|(n, _)| *n).collect();
        assert_eq!(names, ["unknown"]);
        assert_eq!(FIXED_VERDICTS[0].1, Verdict::Deny);
    }

    // -- the store ---------------------------------------------------------

    #[test]
    fn the_panel_lists_every_permission_with_where_its_answer_came_from() {
        let rules = [rule(any_port(), &[PermissionId::Geolocation], &[])];
        let stored: PartitionAnswers = BTreeMap::from([(
            "http://localhost:3000".to_owned(),
            BTreeMap::from([(PermissionId::Camera, Answer::Deny)]),
        )]);
        let o = localhost();
        let ctx = Context {
            origin: Some(&o),
            stored: Some(&stored),
            rules: &rules,
            ..Default::default()
        };
        let rows = site_settings(&ctx);
        assert_eq!(rows.len(), VELD_PERMISSIONS.len());
        let by_id = |id| *rows.iter().find(|r| r.id == id).unwrap();
        assert_eq!(
            by_id(PermissionId::Camera),
            SiteSetting {
                id: PermissionId::Camera,
                verdict: Verdict::Deny,
                source: Source::User
            }
        );
        assert_eq!(
            by_id(PermissionId::Geolocation),
            SiteSetting {
                id: PermissionId::Geolocation,
                verdict: Verdict::Allow,
                source: Source::Config
            }
        );
        assert_eq!(
            by_id(PermissionId::Notifications),
            SiteSetting {
                id: PermissionId::Notifications,
                verdict: Verdict::Ask,
                source: Source::Default
            }
        );
    }

    #[test]
    fn setting_an_answer_back_to_default_leaves_no_trace() {
        let o = localhost();
        let mut store = Store::new();
        store = set_answer(
            &store,
            "persist:veld-otter",
            Some(&o),
            PermissionId::Camera,
            Some(Answer::Allow),
        );
        assert_eq!(
            store,
            Store::from([(
                "persist:veld-otter".to_owned(),
                BTreeMap::from([(
                    "http://localhost:3000".to_owned(),
                    BTreeMap::from([(PermissionId::Camera, Answer::Allow)]),
                )]),
            )])
        );
        store = set_answer(
            &store,
            "persist:veld-otter",
            Some(&o),
            PermissionId::Camera,
            None,
        );
        assert_eq!(
            store,
            Store::new(),
            "empty branches must be pruned, not left behind"
        );
        // The invoke spelling: any verdict but allow/deny is "default".
        store = set_answer_raw(&store, "p", Some(&o), "camera", "allow");
        store = set_answer_raw(&store, "p", Some(&o), "camera", "default");
        assert_eq!(store, Store::new());
    }

    #[test]
    fn an_unknown_permission_id_cannot_be_written_into_the_store() {
        let o = localhost();
        let store = set_answer_raw(
            &Store::new(),
            "persist:veld-otter",
            Some(&o),
            "root-access",
            "allow",
        );
        assert_eq!(store, Store::new());
    }

    #[test]
    fn clearing_a_session_forgets_what_that_session_was_allowed() {
        let o = localhost();
        let mut store = set_answer(
            &Store::new(),
            "persist:veld-otter",
            Some(&o),
            PermissionId::Camera,
            Some(Answer::Allow),
        );
        store = set_answer(
            &store,
            "persist:veld-fox",
            Some(&o),
            PermissionId::Camera,
            Some(Answer::Allow),
        );
        let after = forget_partition(&store, "persist:veld-otter");
        assert_eq!(after.keys().collect::<Vec<_>>(), ["persist:veld-fox"]);
    }

    #[test]
    fn a_corrupted_store_loads_as_empty_rather_than_as_permissive() {
        assert_eq!(sanitize_store(&Value::Null), Store::new());
        assert_eq!(sanitize_store(&json!("nope")), Store::new());
        assert_eq!(sanitize_store(&json!([1, 2])), Store::new());
        let cleaned = sanitize_store(&json!({
            "persist:veld-otter": {
                "http://localhost:3000": { "camera": "allow", "microphone": "maybe", "root-access": "allow" },
                "not an origin": { "camera": "allow" },
            },
            "bad": "shape",
        }));
        assert_eq!(
            cleaned,
            Store::from([(
                "persist:veld-otter".to_owned(),
                BTreeMap::from([(
                    "http://localhost:3000".to_owned(),
                    BTreeMap::from([(PermissionId::Camera, Answer::Allow)]),
                )]),
            )])
        );
    }

    fn store_of(entries: &[(&str, &str, PermissionId, Answer)]) -> Store {
        let mut store = Store::new();
        for (partition, origin, id, answer) in entries {
            store
                .entry((*partition).to_owned())
                .or_default()
                .entry((*origin).to_owned())
                .or_default()
                .insert(*id, *answer);
        }
        store
    }

    // This logic was wrong twice in review before anything could run it, because
    // it lived in the half no test can load. Both failures were fail-OPEN: first
    // clobbering another instance's answers, then resurrecting revoked ones.
    #[test]
    fn merge_for_write_keeps_another_instances_answers() {
        let on_disk = store_of(&[(
            "persist:veld-otter",
            "https://a.example",
            PermissionId::Camera,
            Answer::Allow,
        )]);
        let mine = store_of(&[(
            "persist:veld-otter",
            "https://b.example",
            PermissionId::Geolocation,
            Answer::Deny,
        )]);
        assert_eq!(
            merge_for_write(&on_disk, &mine, &Deletions::default()),
            store_of(&[
                (
                    "persist:veld-otter",
                    "https://a.example",
                    PermissionId::Camera,
                    Answer::Allow
                ),
                (
                    "persist:veld-otter",
                    "https://b.example",
                    PermissionId::Geolocation,
                    Answer::Deny
                ),
            ])
        );
    }

    #[test]
    fn this_process_wins_for_an_answer_both_hold() {
        let on_disk = store_of(&[(
            "p",
            "https://a.example",
            PermissionId::Camera,
            Answer::Allow,
        )]);
        let mine = store_of(&[("p", "https://a.example", PermissionId::Camera, Answer::Deny)]);
        let merged = merge_for_write(&on_disk, &mine, &Deletions::default());
        assert_eq!(
            merged["p"]["https://a.example"][&PermissionId::Camera],
            Answer::Deny
        );
    }

    #[test]
    fn a_revoked_answer_stays_revoked_instead_of_coming_back_off_disk() {
        // The panel's Default button. Without an explicit record the merge cannot
        // tell "deleted here" from "never seen here", and resolves it in favour of
        // the file.
        let on_disk = store_of(&[
            (
                "p",
                "https://a.example",
                PermissionId::Camera,
                Answer::Allow,
            ),
            (
                "p",
                "https://a.example",
                PermissionId::Microphone,
                Answer::Allow,
            ),
        ]);
        let mine = store_of(&[(
            "p",
            "https://a.example",
            PermissionId::Microphone,
            Answer::Allow,
        )]);
        let deletions = Deletions {
            revoked: BTreeSet::from([revocation_key(
                "p",
                "https://a.example",
                PermissionId::Camera,
            )]),
            ..Default::default()
        };
        let merged = merge_for_write(&on_disk, &mine, &deletions);
        assert_eq!(
            merged["p"]["https://a.example"],
            BTreeMap::from([(PermissionId::Microphone, Answer::Allow)])
        );
        // The caller's copy of the file is untouched (the JS had to copy before
        // deleting; here ownership forces it).
        assert!(on_disk["p"]["https://a.example"].contains_key(&PermissionId::Camera));
    }

    #[test]
    fn revoking_the_last_answer_prunes_the_origin_and_the_partition() {
        let on_disk = store_of(&[(
            "p",
            "https://a.example",
            PermissionId::Camera,
            Answer::Allow,
        )]);
        let deletions = Deletions {
            revoked: BTreeSet::from([revocation_key(
                "p",
                "https://a.example",
                PermissionId::Camera,
            )]),
            ..Default::default()
        };
        assert_eq!(
            merge_for_write(&on_disk, &Store::new(), &deletions),
            Store::new()
        );
    }

    #[test]
    fn a_cleared_session_is_not_resurrected_by_the_merge() {
        let on_disk = store_of(&[
            (
                "keep",
                "https://a.example",
                PermissionId::Camera,
                Answer::Allow,
            ),
            (
                "gone",
                "https://b.example",
                PermissionId::Camera,
                Answer::Allow,
            ),
        ]);
        let deletions = Deletions {
            cleared: BTreeSet::from(["gone".to_owned()]),
            ..Default::default()
        };
        let merged = merge_for_write(&on_disk, &Store::new(), &deletions);
        assert_eq!(merged.keys().collect::<Vec<_>>(), ["keep"]);
        // What this process recorded since the clear survives it.
        let mine = store_of(&[(
            "gone",
            "https://c.example",
            PermissionId::Camera,
            Answer::Deny,
        )]);
        let merged = merge_for_write(&on_disk, &mine, &deletions);
        assert_eq!(merged["gone"], mine["gone"]);
    }

    #[test]
    fn a_revocation_naming_something_absent_is_harmless() {
        // Two instances can revoke the same answer; the second finds nothing to delete.
        let deletions = Deletions {
            revoked: BTreeSet::from([revocation_key(
                "p",
                "https://a.example",
                PermissionId::Camera,
            )]),
            ..Default::default()
        };
        assert_eq!(
            merge_for_write(&Store::new(), &Store::new(), &deletions),
            Store::new()
        );
    }

    // -- additions with no JS test (new Rust surface), kept small ------------

    #[test]
    fn the_no_origin_clipboard_exemption_is_main_frame_only() {
        let req = named("clipboard-read", RequestKind::Request);
        let main = Context {
            main_frame: true,
            ..Default::default()
        };
        let out = resolve(&req, &main);
        assert_eq!(
            (out.verdict, out.source),
            (Verdict::Allow, Source::NoOriginClipboard)
        );
        let sub = Context {
            main_frame: false,
            ..Default::default()
        };
        assert_eq!(resolve(&req, &sub).verdict, Verdict::Deny);
        // Only the clipboard pair is exempt.
        let geo = named("geolocation", RequestKind::Request);
        assert_eq!(resolve(&geo, &main).verdict, Verdict::Deny);
    }

    #[test]
    fn local_origins_are_loopback_and_dot_localhost_only() {
        for url in [
            "http://localhost",
            "http://a.b.localhost:1",
            "http://127.0.0.1",
            "http://127.9.8.7:80",
            "http://[::1]:3000",
        ] {
            assert!(is_local_origin(&origin(url)), "{url}");
        }
        for url in [
            "https://example.com",
            "http://evillocalhost",
            "http://128.0.0.1",
            "http://localhost.evil.com",
        ] {
            assert!(!is_local_origin(&origin(url)), "{url}");
        }
        assert_eq!(
            trusted_origin_keys(["http://localhost:3000", "https://example.com", "nonsense"]),
            vec!["http://localhost:3000".to_owned()]
        );
    }

    #[test]
    fn display_media_needs_an_allow_and_a_user_gesture() {
        let trusted = ["http://localhost:3000".to_owned()];
        let o = localhost();
        let ctx = Context {
            origin: Some(&o),
            trusted_origins: &trusted,
            ..Default::default()
        };
        let gesture = DisplayMediaRequest {
            main_frame: true,
            user_gesture: true,
            audio_requested: true,
        };
        // The trusted default applies to the stated request, unlike the first pass (R90).
        assert_eq!(
            resolve_display_media(&gesture, &ctx),
            DisplayMediaGrant::Frame { audio: true }
        );
        let scripted = DisplayMediaRequest {
            user_gesture: false,
            ..gesture
        };
        assert_eq!(
            resolve_display_media(&scripted, &ctx),
            DisplayMediaGrant::None
        );
        let untrusted = Context {
            trusted_origins: &[],
            ..ctx
        };
        assert_eq!(
            resolve_display_media(&gesture, &untrusted),
            DisplayMediaGrant::None
        );
    }

    #[test]
    fn cef_media_masks_split_into_camera_microphone_and_screen() {
        let ids = |mask| subject_for_cef_media_access(mask);
        assert_eq!(
            ids(cef_media::DEVICE_VIDEO_CAPTURE | cef_media::DEVICE_AUDIO_CAPTURE).mapped,
            Mapped::Ids(vec![PermissionId::Camera, PermissionId::Microphone])
        );
        let screen = ids(cef_media::DESKTOP_VIDEO_CAPTURE | cef_media::DESKTOP_AUDIO_CAPTURE);
        assert_eq!(
            screen.mapped,
            Mapped::Ids(vec![PermissionId::DisplayCapture])
        );
        assert!(!screen.inferred, "CEF states what is captured");
        assert_eq!(ids(0).mapped, Mapped::Ids(vec![]));
        assert_eq!(ids(16).mapped, Mapped::Unmapped);
    }

    #[test]
    fn cef_permission_masks_map_known_bits_and_refuse_unknown_ones() {
        use cef_permission as p;
        assert_eq!(
            subject_for_cef_permission_types(
                p::CAMERA_STREAM | p::CAMERA_PAN_TILT_ZOOM | p::MIC_STREAM
            )
            .mapped,
            Mapped::Ids(vec![PermissionId::Camera, PermissionId::Microphone])
        );
        assert_eq!(
            subject_for_cef_permission_types(p::FILE_SYSTEM_ACCESS | p::NOTIFICATIONS).mapped,
            Mapped::Ids(vec![PermissionId::Notifications, PermissionId::FileSystem])
        );
        // One modelled and one unmodelled bit: the whole prompt is refused.
        assert_eq!(
            subject_for_cef_permission_types(p::GEOLOCATION | p::AR_SESSION).mapped,
            Mapped::Unmapped
        );
        assert_eq!(
            subject_for_cef_permission_types(0).mapped,
            Mapped::Ids(vec![])
        );
        let o = localhost();
        let ctx = Context {
            origin: Some(&o),
            ..Default::default()
        };
        assert_eq!(
            decide(&subject_for_cef_permission_types(p::GEOLOCATION), &ctx).verdict,
            Verdict::Ask
        );
        assert_eq!(
            decide(&subject_for_cef_permission_types(p::DISK_QUOTA), &ctx).source,
            Source::Unmapped
        );
    }

    #[test]
    fn prompts_are_owned_by_their_window_and_abandoned_means_unanswered() {
        let mut table = PromptTable::new();
        let a = table.open(1, "view-a", 0);
        let b = table.open(1, "view-b", 0);
        let c = table.open(2, "view-c", 0);
        assert_eq!((a, b, c), (1, 2, 3));
        // Another window cannot answer, or abandon, this one's prompt.
        assert_eq!(table.reply(2, a, "allow"), None);
        assert_eq!(table.abandon(2, a), None);
        assert_eq!(table.len(), 3);
        assert_eq!(table.reply(1, a, "allow"), Some(PromptAnswer::Allow));
        // Anything but "allow" is a deny.
        assert_eq!(table.reply(1, b, "nonsense"), Some(PromptAnswer::Deny));
        assert_eq!(table.reply(1, b, "allow"), None, "answered once");
        assert_eq!(PromptAnswer::Unanswered.remembered(), None);
        assert!(!PromptAnswer::Unanswered.granted());
        assert_eq!(table.abandon(2, c), Some(PromptAnswer::Unanswered));
        assert!(table.is_empty());
    }

    #[test]
    fn disposing_a_view_or_window_abandons_its_prompts_and_the_backstop_expires_the_rest() {
        let mut table = PromptTable::new();
        let a = table.open(1, "v1", 0);
        let _b = table.open(1, "v2", 0);
        let c = table.open(2, "v1", 0);
        assert_eq!(table.abandon_matching(1, Some("v1")), vec![a]);
        assert_eq!(table.len(), 2);
        assert!(table.expire_due(PROMPT_BACKSTOP_MS - 1).is_empty());
        assert_eq!(table.expire_due(PROMPT_BACKSTOP_MS).len(), 2);
        assert!(table.is_empty());
        let d = table.open(3, "v", 10);
        assert_eq!(table.abandon_matching(3, None), vec![d]);
        assert!(c < d, "request ids only grow");
    }
}
