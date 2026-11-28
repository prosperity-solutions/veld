//! Pure decision logic for updating Veld Desktop, and for reporting the version
//! skew between the app and the daemon it is talking to.
//!
//! Ported from `desktop/src/updatePolicy.js` and the persistence and gate sequence
//! in `desktop/src/updater.js` (`readNudges`, `saveNudges`, `checkForUpdates`,
//! `offerUpdate`). Free of the updater's I/O on purpose: this is the part with
//! branches worth testing (which platforms can install an update in place, which
//! direction a version mismatch points, whether a release is worth a dialog right
//! now). **Time is always an input** (`now_ms`), never read here.
//!
//! Timestamps are `f64` milliseconds since the epoch, like the JS numbers they were:
//! `update-nudges.json` is a file anything can edit, and the shape-checking accepts
//! any finite number.
//!
//! **The capability strings are a two-language contract with the `veld` CLI.**
//! `veld self desktop status --json` (`crates/veld/src/commands/desktop.rs`)
//! advertises them and this module consumes them: [`FULL_UPDATE_HANDOFF`] and
//! [`CONSOLE_HANDOFF`]. Rename or mistype either side and nothing fails — the app
//! silently drops to the app-only route.

use std::ffi::OsString;
use std::io;
use std::path::Path;

use indexmap::IndexMap;
use serde::ser::{Serialize, SerializeMap, SerializeStruct, Serializer};
use serde_json::Value;

use crate::validate::{js_is_whitespace, js_trim};

/// Milliseconds since the epoch, as a JS number.
pub type Ms = f64;

/// The repository releases are published to.
pub const GITHUB_REPO: &str = "prosperity-solutions/veld";

/// Whether the macOS build carries a Developer ID signature (issue #167 §10).
///
/// A constant rather than a branch to delete, because "delete this line" was the
/// wrong instruction: [`update_mode`]'s catch-all also returns
/// [`UpdateMode::Download`], so removing the darwin case changes nothing and the
/// existing test still passes — a contributor doing exactly what the comment said
/// would ship no behaviour change and believe otherwise. Flipping this to `true` is
/// the whole switch, and both sides of it are tested.
///
/// Releases are now Developer ID signed and notarized (docs/macos-signing.md), but
/// that alone is not the criterion: Squirrel.Mac compares the update against the
/// *running* app's signature, and an install still running an older ad-hoc build
/// cannot match a Developer ID one. Flip it once signed releases are what people run.
pub const MACOS_SIGNED: bool = false;

/// How this build is allowed to apply an update.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateMode {
    /// An unpackaged run: there is no bundle to replace, and the updater refuses
    /// outright.
    Off,
    /// The update can be downloaded and applied by the app itself. Today that is the
    /// Linux AppImage only: it is a single file the runtime can swap, and `APPIMAGE`
    /// in the environment is how the running process knows it *is* one (a .deb
    /// install has no such variable, and nothing in it a process may replace without
    /// the package manager).
    Install,
    /// Check and tell the user, but hand the install to them. macOS lands here only
    /// with no CLI to delegate to, because Squirrel.Mac verifies that the replacement
    /// carries the same code signature as the running app, which an ad-hoc install
    /// cannot (issue #167 §10, [`MACOS_SIGNED`]); the .deb is here because its files
    /// belong to dpkg.
    Download,
    /// Hand the update to the veld CLI, which quits this app, replaces the bundle and
    /// reopens it. macOS only, and only when the CLI is actually present. It works
    /// where the app cannot replace *itself*: Squirrel.Mac accepts only a replacement
    /// carrying the running app's signature, which an ad-hoc build does not have —
    /// while the CLI installs the same release the installer does, with curl, which
    /// never sets `com.apple.quarantine`, so Gatekeeper is not consulted at all. It
    /// also keeps the app and the CLI on one version, which is the shape the release
    /// already promises.
    Cli,
}

impl UpdateMode {
    /// The mode's name as the JS spelled it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Install => "install",
            Self::Download => "download",
            Self::Cli => "cli",
        }
    }
}

/// What [`update_mode`] decides from.
#[derive(Debug, Clone, Copy)]
pub struct UpdateModeCtx<'a> {
    /// `process.platform`-style name: `darwin`, `linux`, anything else.
    pub platform: &'a str,
    /// Whether this is a packaged build.
    pub is_packaged: bool,
    /// The `APPIMAGE` environment variable; empty counts as unset.
    pub appimage: Option<&'a str>,
    /// Whether the macOS build is Developer ID signed; defaults to [`MACOS_SIGNED`].
    pub mac_signed: bool,
    /// The resolved veld CLI path, if one was found; empty counts as none.
    pub cli: Option<&'a str>,
}

impl<'a> UpdateModeCtx<'a> {
    /// A context with no `APPIMAGE`, no CLI, and [`MACOS_SIGNED`].
    pub fn new(platform: &'a str, is_packaged: bool) -> Self {
        Self {
            platform,
            is_packaged,
            appimage: None,
            mac_signed: MACOS_SIGNED,
            cli: None,
        }
    }
}

/// How this build is allowed to apply an update.
///
/// The macOS *self*-install half flips with [`MACOS_SIGNED`], once signing lands.
/// [`UpdateMode::Cli`] outranks it either way: same-version-as-the-CLI is worth more
/// than Squirrel's delta downloads, and it is the one route that works whether or not
/// the build is signed.
pub fn update_mode(ctx: &UpdateModeCtx<'_>) -> UpdateMode {
    if !ctx.is_packaged {
        return UpdateMode::Off;
    }
    let present = |v: Option<&str>| v.is_some_and(|s| !s.is_empty());
    match ctx.platform {
        "darwin" => {
            if present(ctx.cli) {
                UpdateMode::Cli
            } else if ctx.mac_signed {
                // Unsigned -> Squirrel.Mac rejects the swap after the download, so
                // there is nothing to gain by starting one.
                UpdateMode::Install
            } else {
                UpdateMode::Download
            }
        }
        "linux" if present(ctx.appimage) => UpdateMode::Install,
        _ => UpdateMode::Download,
    }
}

/// Why this build cannot apply an update itself — the sentence a
/// [`UpdateMode::Download`] has to justify itself with. Split out from
/// [`update_mode`] because the two platforms are download-only for unrelated reasons
/// and one string covering both is a falsehood on whichever platform it was not
/// written for.
pub fn download_only_reason(platform: &str) -> &'static str {
    match platform {
        "darwin" => "Veld Desktop isn't code-signed yet, so macOS won't let it replace itself.",
        "linux" => "This is a .deb install, so its files belong to your package manager.",
        _ => "This build can't replace itself.",
    }
}

/// `parseInt(part, 10)` with NaN read as 0: leading whitespace, an optional sign,
/// then the digits it can use.
fn parse_int_or_zero(part: &str) -> f64 {
    let rest = part.trim_start_matches(js_is_whitespace);
    let (negative, digits) = match rest.as_bytes().first() {
        Some(b'-') => (true, &rest[1..]),
        Some(b'+') => (false, &rest[1..]),
        _ => (false, rest),
    };
    let mut n = 0.0_f64;
    let mut any = false;
    for c in digits.chars() {
        let Some(d) = c.to_digit(10) else { break };
        n = n * 10.0 + f64::from(d);
        any = true;
    }
    match (any, negative) {
        (false, _) => 0.0,
        (true, true) => -n,
        (true, false) => n,
    }
}

/// Compare two `major.minor.patch` strings. Missing or non-numeric components count
/// as 0, following `veld_core::setup::is_newer` — the CLI's own comparison, against
/// the same GitHub releases, so "is there an update" answers the same way in the two
/// places a user might ask it.
///
/// The two agree on every version either side publishes, and only there: on a
/// component like `5-rc`, the leading 5 is taken here where Rust's `parse` rejects the
/// whole component and falls back to 0. Neither side tags a prerelease, so this stays
/// a difference in the parsers rather than in the answers — worth knowing before
/// anyone adds one.
pub fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    let parse = |v: &str| {
        let v = v.strip_prefix('v').unwrap_or(v);
        let mut out = [0.0_f64; 3];
        for (slot, part) in out.iter_mut().zip(v.split('.')) {
            *slot = parse_int_or_zero(part);
        }
        out
    };
    let (left, right) = (parse(a), parse(b));
    for (l, r) in left.iter().zip(&right) {
        if l < r {
            return std::cmp::Ordering::Less;
        }
        if l > r {
            return std::cmp::Ordering::Greater;
        }
    }
    std::cmp::Ordering::Equal
}

/// Which half of a release is the stale one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Behind {
    /// The daemon is older than the app.
    Daemon,
    /// The app is older than the daemon.
    App,
}

/// A detected app/daemon mismatch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionSkew {
    /// Which side is behind.
    pub behind: Behind,
    /// This app's version.
    pub app_version: String,
    /// The daemon's reported version.
    pub daemon_version: String,
}

/// Whether the app and the daemon are the mismatched halves of one release.
///
/// They ship from a single tag with a single version, so a difference means one of
/// the two updated and the other did not — and which one decides what the user has to
/// do: the app updates itself, the daemon updates through `veld update`. The UI the
/// shell renders comes from the *daemon*, so an old daemon is the one that actually
/// loses features; an old shell only misses the IPC a newer UI expects, which the UI
/// already feature-detects.
///
/// Returns `None` when they agree, when either version is unknown, or for an
/// unpackaged run — a dev build's version is `0.0.0` and would report skew against
/// every daemon.
///
/// `daemon_version` is a JSON value and only a string counts. It comes off the wire
/// from whatever answers `127.0.0.1:19899/api/health`, and a non-string would otherwise
/// become a "reported already" key that never equals the next poll's, so the
/// once-per-session guard stops guarding and the toast repeats every minute. A daemon
/// that cannot state its version has nothing to say here anyway.
pub fn version_skew(
    app_version: &str,
    daemon_version: &Value,
    is_packaged: bool,
) -> Option<VersionSkew> {
    if !is_packaged {
        return None;
    }
    let daemon_version = daemon_version.as_str()?;
    if app_version.is_empty() || daemon_version.is_empty() {
        return None;
    }
    let behind = match compare_versions(app_version, daemon_version) {
        std::cmp::Ordering::Equal => return None,
        std::cmp::Ordering::Greater => Behind::Daemon,
        std::cmp::Ordering::Less => Behind::App,
    };
    Some(VersionSkew {
        behind,
        app_version: app_version.to_owned(),
        daemon_version: daemon_version.to_owned(),
    })
}

/// One update-frequency tier.
///
/// "How often" turned out to be three separate questions that a single interval
/// answered badly. The app used to check every six hours and offer whatever it found,
/// which is why the complaint was never about the checking: a release train that
/// ships several times a day produced several dialogs a day, each one correct and each
/// one an interruption.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UpdateTier {
    /// How often the network check runs. Silent either way; this is the only knob
    /// that costs anything, and it is the *least* important of the four.
    pub check_interval_ms: Ms,
    /// How long a release has to have existed before it is worth interrupting
    /// somebody for. The point of waiting is that the release that follows a bad one
    /// lands within hours, so a tier that waits skips the dialog for both.
    pub min_release_age_ms: Ms,
    /// How many *seen* releases is enough to ask anyway, when the age gate has not
    /// opened yet. This is what stops a quiet tier from sitting out an entire week of
    /// releases — and on a train that ships several times a day it is the gate that
    /// actually fires, because the newest release is never old enough to clear
    /// `min_release_age_ms`. "Seen" is the honest word: see [`versions_ahead`] for why
    /// the true release count is not available.
    pub versions_ahead_override: usize,
    /// The floor between two prompts, whatever else is true. The one knob a user can
    /// predict from the label: "at most once a day".
    pub min_prompt_gap_ms: Ms,
}

const HOUR_MS: Ms = 60.0 * 60.0 * 1000.0;

/// How eagerly this machine wants to be told about a new release: one setting,
/// `desktop.updateFrequency`, with three answers.
///
/// The default is [`DEFAULT_UPDATE_FREQUENCY`], and it is deliberately quieter than
/// the behaviour it replaces on every axis that a person can perceive: the same
/// six-hour check, but a release has to be a day and a half old (or the fourth one
/// this app has seen) before it produces a dialog, and never more than one dialog a day.
///
/// **These names are half of a contract with Rust.** The other half is
/// `UPDATE_FREQUENCIES` in `crates/veld-core/src/db/settings_catalog.rs`, which is
/// what the settings dialog offers and what `settings.rs`'s validator accepts — so a
/// tier added *here* alone is unreachable from Settings, and a choice added *there*
/// alone is storable but falls back to `balanced` in this app forever. Nothing in the
/// type system sees across, so the `tier_names_match_the_settings_catalog` test reads
/// that file and compares. That test is the only thing standing between an ordinary
/// edit and a silently dead setting; do not delete it when adding a tier, fix it.
pub const UPDATE_TIERS: [(&str, UpdateTier); 3] = [
    // Every release, as soon as the check finds it. For someone who wants the newest
    // build — and accepts that "newest" and "settled" are different things.
    (
        "eager",
        UpdateTier {
            check_interval_ms: HOUR_MS,
            min_release_age_ms: 0.0,
            versions_ahead_override: 1,
            min_prompt_gap_ms: 0.0,
        },
    ),
    // The default. At most one prompt a day, for a release that has had a day and a
    // half to be superseded — or for a fourth release that has piled up behind the
    // gate, which is the case the age rule alone handles badly.
    (
        "balanced",
        UpdateTier {
            check_interval_ms: 6.0 * HOUR_MS,
            min_release_age_ms: 36.0 * HOUR_MS,
            versions_ahead_override: 4,
            min_prompt_gap_ms: 24.0 * HOUR_MS,
        },
    ),
    // For someone happy to run a version that is a few days old. Two days between
    // prompts, three days of ripening, and eight seen releases is the only thing that
    // shortcuts the *age* gate — nothing shortcuts the prompt gap.
    (
        "relaxed",
        UpdateTier {
            check_interval_ms: 12.0 * HOUR_MS,
            min_release_age_ms: 72.0 * HOUR_MS,
            versions_ahead_override: 8,
            min_prompt_gap_ms: 48.0 * HOUR_MS,
        },
    ),
];

/// The tier a machine that has never touched the setting is on.
pub const DEFAULT_UPDATE_FREQUENCY: &str = "balanced";

/// How long one release stays answered, before the automatic channel may raise it
/// again.
///
/// Two things used to do this job and neither did it properly. A session `Set`
/// suppressed a version until the process exited — which on macOS can be weeks — and a
/// persisted decline list suppressed it forever, because the feed only ever names the
/// *newest* release, so on a quiet week "the next version" never comes. A button
/// labelled *Later* meant "never again", and a review round found the `Set`
/// short-circuiting the expiry that was added to fix exactly that.
///
/// So there is one clock and it is persisted: you were asked about this version, at
/// this time. A week is long enough that answering actually buys quiet — the whole
/// point — and short enough that somebody who meant "not today" is asked again
/// eventually rather than never.
///
/// It covers *every* answer, not just a decline. Clicking Download and Install and
/// then having the install fail is the case a decline-only clock missed: on `eager`,
/// whose prompt gap is zero, nothing else would stop the next hourly check re-offering
/// the release that just failed to install.
///
/// Independent of the tier. The tier governs how often you are asked about releases in
/// general; this governs one release you have already answered about, and a `relaxed`
/// user who said Later has not asked to be *never* told again.
pub const REOFFER_AFTER_MS: Ms = 7.0 * 24.0 * HOUR_MS;

/// Whether a stored value names a tier this build has. Exact match on the three
/// names — a lookup that fell through to a generic object's inherited members would
/// accept `"constructor"` and read its interval as nothing, i.e. a check on every tick,
/// from a string nobody validated on the way in.
pub fn is_tier_name(name: &str) -> bool {
    tier_named(name).is_some()
}

/// The tier with exactly this name.
pub fn tier_named(name: &str) -> Option<&'static UpdateTier> {
    UPDATE_TIERS
        .iter()
        .find_map(|(n, tier)| (*n == name).then_some(tier))
}

/// The tier named by a stored setting value.
///
/// Anything unrecognised is the default, on purpose and in both directions: a *newer*
/// daemon could offer a tier this app has never heard of (the settings document is
/// shared across clients and outlives any one app build), and a garbled value must not
/// leave the updater with no schedule at all. The Rust side validates against the same
/// three names, so this path is reached by version skew rather than by a user typo.
pub fn update_tier(value: &Value) -> &'static UpdateTier {
    value
        .as_str()
        .and_then(tier_named)
        .or_else(|| tier_named(DEFAULT_UPDATE_FREQUENCY))
        .expect("the default tier exists")
}

/// The `desktop.updateFrequency` value in a `GET /api/settings` body.
///
/// Only a string that names a tier this build knows moves the answer off `fallback` —
/// which keeps a daemon that has never heard of the key (or one that is down, or sends
/// any JSON at all) from silently re-tiering the app.
pub fn update_frequency_from(body: &Value, fallback: &str) -> String {
    body.get("settings")
        .and_then(|s| s.get("desktop.updateFrequency"))
        .and_then(Value::as_str)
        .filter(|name| is_tier_name(name))
        .unwrap_or(fallback)
        .to_owned()
}

// ---------------------------------------------------------------------------
// Dates
// ---------------------------------------------------------------------------

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn is_leap(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

/// `Date.parse` for the ISO-8601 forms update feeds and `~/.veld` state use:
/// `YYYY[-MM[-DD]]`, optionally `T`/space then `HH:MM[:SS[.fff…]]`, optionally `Z` or
/// `±HH:MM`. Returns epoch milliseconds, or `None` where `Date.parse` gives NaN.
///
/// Two deliberate narrowings, both on the safe side for this module's uses (every
/// caller treats "unparseable" as "no information"): the legacy free-form formats
/// (`"Sep 4 2026"`) are not accepted, and a date-time with no offset is read as UTC
/// where `Date.parse` reads it as local time (a pure function has no local zone; the
/// feed and the CLI both write an offset or `Z`).
pub fn parse_date_ms(raw: &str) -> Option<Ms> {
    let b = raw.trim().as_bytes();
    let mut i = 0;
    let digits = |i: &mut usize, n: usize| -> Option<i64> {
        let slice = b.get(*i..*i + n)?;
        let mut v = 0_i64;
        for &c in slice {
            if !c.is_ascii_digit() {
                return None;
            }
            v = v * 10 + i64::from(c - b'0');
        }
        *i += n;
        Some(v)
    };
    let year = match b.first()? {
        b'+' | b'-' => {
            let negative = b[0] == b'-';
            i += 1;
            let y = digits(&mut i, 6)?;
            if negative && y == 0 {
                return None;
            }
            if negative { -y } else { y }
        }
        _ => digits(&mut i, 4)?,
    };
    let (mut month, mut day) = (1, 1);
    if b.get(i) == Some(&b'-') {
        i += 1;
        month = digits(&mut i, 2)?;
        if b.get(i) == Some(&b'-') {
            i += 1;
            day = digits(&mut i, 2)?;
        }
    }
    let dim = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(year) => 29,
        2 => 28,
        _ => return None,
    };
    if !(1..=dim).contains(&day) {
        return None;
    }
    let (mut hour, mut minute, mut second, mut millis) = (0, 0, 0, 0);
    let mut offset_minutes = 0;
    if matches!(b.get(i), Some(b'T' | b't' | b' ')) {
        i += 1;
        hour = digits(&mut i, 2)?;
        if b.get(i) != Some(&b':') {
            return None;
        }
        i += 1;
        minute = digits(&mut i, 2)?;
        if b.get(i) == Some(&b':') {
            i += 1;
            second = digits(&mut i, 2)?;
            if b.get(i) == Some(&b'.') {
                i += 1;
                let start = i;
                while b.get(i).is_some_and(u8::is_ascii_digit) {
                    i += 1;
                }
                if i == start {
                    return None;
                }
                // Milliseconds: the first three digits, padded; the rest is dropped.
                for k in 0..3 {
                    millis = millis * 10
                        + b.get(start + k)
                            .filter(|_| start + k < i)
                            .map_or(0, |c| i64::from(c - b'0'));
                }
            }
        }
        match b.get(i) {
            Some(b'Z' | b'z') => i += 1,
            Some(sign @ (b'+' | b'-')) => {
                let negative = *sign == b'-';
                i += 1;
                let oh = digits(&mut i, 2)?;
                if b.get(i) == Some(&b':') {
                    i += 1;
                }
                let om = digits(&mut i, 2)?;
                if oh > 23 || om > 59 {
                    return None;
                }
                offset_minutes = (oh * 60 + om) * if negative { -1 } else { 1 };
            }
            _ => {}
        }
        let end_of_day = hour == 24 && minute == 0 && second == 0 && millis == 0;
        if (hour > 23 && !end_of_day) || minute > 59 || second > 59 {
            return None;
        }
    }
    if i != b.len() {
        return None;
    }
    let days = days_from_civil(year, month, day);
    let ms = ((days * 24 + hour) * 60 + minute - offset_minutes) * 60_000 + second * 1000 + millis;
    Some(ms as f64)
}

/// How long the newest release has been available, in ms.
///
/// Two sources, and the older answer wins. `first_seen_at` is when *this* app first
/// recorded the version; `release_date` comes off the update feed. Taking the older of
/// the two is what makes the age gate survive a laptop that was shut for a week: on
/// `first_seen_at` alone, reopening the app would restart the ripening clock on a
/// release that has been out for days, and the user would be asked to wait all over
/// again.
///
/// **`release_date` is a *pack* time, not a publish time.** `app-builder-lib` stamps it
/// with `new Date()` while generating the feed, and `release.yml` creates the GitHub
/// release as a **draft** and flips it visible afterwards, so the gap between the two is
/// however long that takes; the workflow's own comments record a run where a release sat
/// as an invisible draft until the job was re-run. The matrix also builds
/// `latest-mac.yml` and `latest-linux.yml` in separate jobs, so the two platforms ripen
/// the same release on slightly different clocks.
///
/// Left as the older-wins rule anyway, deliberately: the error is bounded by the draft
/// delay (minutes, normally), it only ever makes a release look *riper*, and the worst
/// case is one prompt that could have waited — which is the behaviour every user had
/// before the tiers existed. Clamping it would need a publish time nothing in the feed
/// carries.
///
/// A `release_date` in the future is a publisher's clock, not a release from tomorrow,
/// so it is ignored rather than producing a negative age; likewise a future
/// `first_seen_at`. Nothing known at all is age zero — "not ripe", the quiet direction.
pub fn release_age_ms(release_date: Option<&str>, first_seen_at: Option<Ms>, now_ms: Ms) -> Ms {
    let published = release_date
        .and_then(parse_date_ms)
        .filter(|p| *p <= now_ms);
    let seen = first_seen_at.filter(|s| s.is_finite() && *s <= now_ms);
    match (published, seen) {
        (None, None) => 0.0,
        (Some(a), None) | (None, Some(a)) => now_ms - a,
        (Some(a), Some(b)) => now_ms - a.min(b),
    }
}

// ---------------------------------------------------------------------------
// Nudge state
// ---------------------------------------------------------------------------

/// A version -> timestamp map.
pub type VersionTimes = IndexMap<String, Ms>;

/// How many releases newer than the installed one this app has actually observed.
///
/// A **lower bound**, and deliberately not more than that. The feed names only the
/// newest release, so the true count is not available without a second request to a
/// second, rate-limited source — the one the handoff already goes out of its way not to
/// ask (see [`handoff_command`]'s `--target-version`). What is available for free is
/// the set of versions this app has seen go past on its own checks, which is exactly the
/// signal `versions_ahead_override` wants: it answers "have releases been piling up
/// while I stayed quiet", not "how many exist".
///
/// Versions at or below the running one are ignored rather than trusted, so a downgrade
/// or a re-install cannot inflate the count.
pub fn versions_ahead(seen: Option<&VersionTimes>, current_version: &str) -> usize {
    seen.map_or(0, |seen| {
        seen.keys()
            .filter(|v| compare_versions(v, current_version).is_gt())
            .count()
    })
}

/// Whether this version has been recorded in a `seen` map. Exact key lookup — and a
/// legitimately-recorded `0` (a clock at the epoch) is a sighting, not an absence, or
/// it would reset the ripening clock on every check.
pub fn already_seen(seen: Option<&VersionTimes>, version: &str) -> bool {
    seen.is_some_and(|seen| seen.contains_key(version))
}

/// Whether this exact version counts as already answered, within
/// [`REOFFER_AFTER_MS`].
pub fn already_answered(offered_at: Option<Ms>, now_ms: Ms) -> bool {
    already_answered_within(offered_at, now_ms, REOFFER_AFTER_MS)
}

/// [`already_answered`] with an explicit window.
///
/// Clock-tolerant in both directions, like [`report_is_fresh`] and for the same reason:
/// an `offered_at` in the future is a machine whose clock moved, and reading it as
/// "answered for the next thirty years" would silence the automatic channel for that
/// version permanently — the failure the expiry exists to prevent, arrived by another
/// road.
pub fn already_answered_within(offered_at: Option<Ms>, now_ms: Ms, max_age_ms: Ms) -> bool {
    offered_at.is_some_and(|at| at.is_finite() && (now_ms - at).abs() <= max_age_ms)
}

/// Why [`should_offer_update`] answered as it did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfferReason {
    /// A person clicked *Check for Updates…*.
    Manual,
    /// This version was answered within [`REOFFER_AFTER_MS`].
    Answered,
    /// The tier's prompt gap has not elapsed.
    TooSoon,
    /// The release is younger than the tier's minimum age.
    Ripening,
    /// The release has aged past the tier's minimum.
    Aged,
    /// Enough releases have piled up to stop waiting for the age gate.
    PiledUp,
}

impl OfferReason {
    /// The reason as the JS spelled it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Answered => "answered",
            Self::TooSoon => "too-soon",
            Self::Ripening => "ripening",
            Self::Aged => "aged",
            Self::PiledUp => "piled-up",
        }
    }
}

/// [`should_offer_update`]'s answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OfferDecision {
    /// Whether to show the dialog.
    pub offer: bool,
    /// Which gate decided.
    pub reason: OfferReason,
}

/// What [`should_offer_update`] decides from.
#[derive(Debug, Clone, Copy)]
pub struct OfferInput<'a> {
    /// The tier in force.
    pub tier: &'a UpdateTier,
    /// How long the newest release has been available, from [`release_age_ms`].
    pub age_ms: Ms,
    /// Seen releases ahead of the running one, from [`versions_ahead`].
    pub ahead: usize,
    /// When the automatic channel last prompted, if ever.
    pub last_prompted_at: Option<Ms>,
    /// When this version was last answered, if ever.
    pub offered_at: Option<Ms>,
    /// Whether a person asked.
    pub manual: bool,
    /// The current time.
    pub now_ms: Ms,
}

/// Whether an available release is worth a dialog right now.
///
/// The whole point of the tiers, in one place and with no I/O, so the awkward
/// combinations are tested rather than reasoned about. **Order matters**: a manual check
/// answers `true` before anything else is considered, because a person who clicked
/// *Check for Updates…* is owed an answer regardless of how quiet their tier is, and a
/// version answered within the last [`REOFFER_AFTER_MS`] is silent regardless of how
/// eager it is.
///
/// `ahead` overrides only the **age** gate, never `min_prompt_gap_ms`. A burst of
/// releases is a reason to stop waiting for the current one to settle; it is not a
/// reason to prompt twice in an hour, which is the behaviour being fixed.
pub fn should_offer_update(input: &OfferInput<'_>) -> OfferDecision {
    let decide = |offer, reason| OfferDecision { offer, reason };
    let tier = input.tier;
    if input.manual {
        return decide(true, OfferReason::Manual);
    }
    if already_answered(input.offered_at, input.now_ms) {
        return decide(false, OfferReason::Answered);
    }
    // One-sided, like [`update_in_progress`]'s phase check: a `last_prompted_at` in the
    // future is a clock that moved, and reading it as "the gap has not elapsed" would
    // silence the app until the timestamp catches up — days, on a machine whose clock
    // jumped. Treat it as "no recent prompt" instead.
    if let Some(at) = input.last_prompted_at {
        if at.is_finite() && at <= input.now_ms && input.now_ms - at < tier.min_prompt_gap_ms {
            return decide(false, OfferReason::TooSoon);
        }
    }
    if input.ahead >= tier.versions_ahead_override {
        return decide(true, OfferReason::PiledUp);
    }
    if input.age_ms < tier.min_release_age_ms {
        return decide(false, OfferReason::Ripening);
    }
    decide(true, OfferReason::Aged)
}

/// What this install has already been told about, across restarts.
///
/// Session memory was not enough once the tiers existed, and the gap is the whole
/// complaint: the in-memory `Set` this replaces died with the process, so a machine that
/// reopens Veld Desktop twice a day was asked about the same declined release twice a
/// day, and an "at most one prompt per day" promise made against in-memory state would
/// be a promise about uptime rather than about days. The `Set` is gone rather than kept
/// alongside: while both existed it ran *first* and never expired, which silently
/// defeated [`REOFFER_AFTER_MS`] for the whole life of a session — weeks, on a machine
/// nobody reboots.
///
/// Read once per process and pruned to the running version on that read (see
/// [`read_nudges`]); the in-memory copy is authoritative for the session. The file is
/// `<userData>/update-nudges.json`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NudgeState {
    /// When the automatic channel last prompted.
    pub last_prompted_at: Option<Ms>,
    /// When this app first saw each newer version go past on a check.
    pub seen: VersionTimes,
    /// When each version was last answered, by any button.
    pub offered_at: VersionTimes,
}

/// `Number` as `JSON.stringify` writes it: integral values without a fraction.
struct JsMs(Ms);

impl Serialize for JsMs {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if self.0.fract() == 0.0 && self.0.abs() < 9_007_199_254_740_991.0 {
            s.serialize_i64(self.0 as i64)
        } else {
            s.serialize_f64(self.0)
        }
    }
}

struct JsMsMap<'a>(&'a VersionTimes);

impl Serialize for JsMsMap<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut map = s.serialize_map(Some(self.0.len()))?;
        for (k, v) in self.0 {
            map.serialize_entry(k, &JsMs(*v))?;
        }
        map.end()
    }
}

impl Serialize for NudgeState {
    /// Same JSON shape as the Electron app wrote: `lastPromptedAt` (a number or
    /// `null`), `seen`, `offeredAt`, in that key order.
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut st = s.serialize_struct("NudgeState", 3)?;
        st.serialize_field("lastPromptedAt", &self.last_prompted_at.map(JsMs))?;
        st.serialize_field("seen", &JsMsMap(&self.seen))?;
        st.serialize_field("offeredAt", &JsMsMap(&self.offered_at))?;
        st.end()
    }
}

impl NudgeState {
    /// The file's contents: pretty JSON, two-space indent, trailing newline.
    pub fn to_json(&self) -> String {
        let mut text = serde_json::to_string_pretty(self).expect("nudge state always serialises");
        text.push('\n');
        text
    }

    /// Record that `version` went past on a check at `now_ms`. Returns whether it was
    /// new (so the caller should save).
    ///
    /// This is what starts a release's ripening clock and what [`versions_ahead`]
    /// counts, so it has to happen on the check that *declines* to prompt — that is the
    /// whole case it exists for.
    pub fn record_seen(&mut self, version: &str, now_ms: Ms) -> bool {
        if already_seen(Some(&self.seen), version) {
            return false;
        }
        self.seen.insert(version.to_owned(), now_ms);
        true
    }

    /// Record that the user was asked about `version`, for **every** answer, not only
    /// "Later". Two reasons. A dialog the user closes with the window button, or one
    /// that never returns because the app is quitting into an update, still has to
    /// count as asked — otherwise the next automatic check re-offers it. And clicking
    /// Download and Install is not a reason to ask again either: if that install
    /// fails, `eager`'s zero prompt gap would otherwise re-offer the same release an
    /// hour later, forever. Call it *before* showing the dialog, then save.
    pub fn record_offered(&mut self, version: &str, now_ms: Ms) {
        self.offered_at.insert(version.to_owned(), now_ms);
    }
}

/// Everything [`NudgeState::evaluate_check`] decides from.
#[derive(Debug, Clone, Copy)]
pub struct CheckInput<'a> {
    /// The tier in force.
    pub tier: &'a UpdateTier,
    /// The newest release the feed named.
    pub version: &'a str,
    /// The feed's `releaseDate` for it, if any.
    pub release_date: Option<&'a str>,
    /// The running version.
    pub current_version: &'a str,
    /// Whether a person clicked *Check for Updates…*.
    pub manual: bool,
    /// The current time.
    pub now_ms: Ms,
}

/// The result of running the gates for one check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckOutcome {
    /// Whether to show the offer dialog.
    pub decision: OfferDecision,
    /// Whether this check recorded a first sighting, so the state needs saving even
    /// when nothing is offered.
    pub seen_recorded: bool,
}

impl NudgeState {
    /// The gate sequence of `checkForUpdates` once a feed answer is in hand
    /// (`updater.js`, steps 6-8): record the sighting **before** deciding anything with
    /// it, ask [`should_offer_update`], and — only for the automatic channel — spend the
    /// prompt budget by stamping `last_prompted_at`.
    ///
    /// The tier's prompt gap is about the *automatic* channel, which is what the
    /// setting's help text promises. A manual check is the user asking, so it does not
    /// spend that budget — but it does count as having asked about this version, which
    /// is why [`NudgeState::record_offered`] is unconditional. The caller persists
    /// after `record_offered`, which is what also writes the new `last_prompted_at`.
    pub fn evaluate_check(&mut self, input: &CheckInput<'_>) -> CheckOutcome {
        let now = input.now_ms;
        let seen_recorded = self.record_seen(input.version, now);
        let decision = should_offer_update(&OfferInput {
            tier: input.tier,
            age_ms: release_age_ms(
                input.release_date,
                self.seen.get(input.version).copied(),
                now,
            ),
            ahead: versions_ahead(Some(&self.seen), input.current_version),
            last_prompted_at: self.last_prompted_at,
            offered_at: self.offered_at.get(input.version).copied(),
            manual: input.manual,
            now_ms: now,
        });
        if decision.offer && !input.manual {
            self.last_prompted_at = Some(now);
        }
        CheckOutcome {
            decision,
            seen_recorded,
        }
    }
}

/// The nudge state, with everything the running version has outgrown removed.
///
/// Read on every launch and written after every check, so without this the `seen` map
/// is append-only for the life of an install — a release train that ships daily would
/// leave hundreds of dead keys in a file whose only job is to answer two questions about
/// the *current* version. Dropping versions at or below the installed one is also what
/// keeps [`versions_ahead`] honest after an update: the four releases that finally
/// triggered the prompt must not still be counted against the release they installed.
///
/// Shape-checked rather than trusted: this file lives in the user's data directory where
/// anything can edit it, and a malformed one must degrade to "nothing known" rather than
/// to an updater that throws on every check. An array carries no timestamps, so it
/// cannot answer the expiry question and is dropped rather than half-honoured.
pub fn prune_update_state(state: &Value, current_version: &str) -> NudgeState {
    let timestamps = |source: Option<&Value>| -> VersionTimes {
        let Some(map) = source.and_then(Value::as_object) else {
            return VersionTimes::new();
        };
        map.iter()
            .filter(|(version, _)| compare_versions(version, current_version).is_gt())
            .filter_map(|(version, at)| Some((version.clone(), at.as_f64()?)))
            .collect()
    };
    NudgeState {
        last_prompted_at: state.get("lastPromptedAt").and_then(Value::as_f64),
        seen: timestamps(state.get("seen")),
        offered_at: timestamps(state.get("offeredAt")),
    }
}

/// Read the nudge state from `path` and prune it to `current_version`.
///
/// A missing, unreadable or malformed file is "nothing known" — the same direction
/// everything else in this module takes with persisted state, because the cost of
/// forgetting is one extra prompt and the cost of failing is an updater that never runs
/// again. A torn write parses as nothing, which here means every decline and the
/// one-prompt-a-day floor are gone: that is why [`save_nudges`] writes then renames.
pub fn read_nudges(path: &Path, current_version: &str) -> NudgeState {
    let parsed = std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .unwrap_or(Value::Null);
    prune_update_state(&parsed, current_version)
}

/// Persist the nudge state: create the parent directory, write `<path>.tmp`, rename it
/// over `path`.
///
/// Write-then-rename, like the other user-data files this sits beside (`windows.json`,
/// `permissions.json`) and for the same reason they give: a torn file parses as nothing,
/// which means every decline and the one-prompt-a-day floor are gone — the app starts
/// asking again, which is exactly the behaviour this file prevents.
///
/// Best-effort by contract: the caller logs a failure (`[veld] could not save update
/// nudge state`) and carries on. A write that fails costs the user a repeated prompt
/// after a restart, which is the thing this file is here to reduce — but it is not a
/// reason to refuse an update, and an unwritable data directory is a problem the update
/// dialog cannot fix. The in-memory copy stays authoritative for the session either way.
pub fn save_nudges(path: &Path, state: &NudgeState) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut tmp = OsString::from(path);
    tmp.push(".tmp");
    std::fs::write(&tmp, state.to_json())?;
    std::fs::rename(&tmp, path)
}

// ---------------------------------------------------------------------------
// Handoff reports and the running-update lock
// ---------------------------------------------------------------------------

/// How long a handoff report stays meaningful.
///
/// The whole exchange is seconds long: the CLI writes the outcome and the app is already
/// relaunching. Fifteen minutes is far longer than that and still short enough that
/// nothing ancient survives.
pub const REPORT_MAX_AGE_MS: Ms = 15.0 * 60.0 * 1000.0;

/// Whether a `desktop-update.json` describes the handoff this launch just came back
/// from, rather than one from some earlier day.
pub fn report_is_fresh(finished_at: &Value, now_ms: Ms) -> bool {
    report_is_fresh_within(finished_at, now_ms, REPORT_MAX_AGE_MS)
}

/// [`report_is_fresh`] with an explicit window.
///
/// There was no such check, and the failure it allows is not hypothetical: a report left
/// behind by a failed update sat in `~/.veld` for a day, and the next time the app
/// started — a *different* install, of a newer version — it read the file and announced
/// that "Veld Desktop 99.0.0 was not installed". Everything downstream of it was working
/// correctly; the report simply had no expiry.
///
/// Missing or unparseable timestamps count as stale. A report that cannot say when it was
/// written cannot claim to be about this launch, and staying quiet is the cheaper
/// mistake — the alternative is telling someone an update failed when nothing of the sort
/// just happened.
///
/// Clock skew is tolerated in both directions by the same margin: a timestamp slightly in
/// the future is a machine whose clock moved, not a lie.
pub fn report_is_fresh_within(finished_at: &Value, now_ms: Ms, max_age_ms: Ms) -> bool {
    finished_at
        .as_str()
        .and_then(parse_date_ms)
        .is_some_and(|written| (now_ms - written).abs() <= max_age_ms)
}

/// How long a lock holder may sit in one phase before it is written off.
///
/// Mirrors `PHASE_TIMEOUT` in `crates/veld-core/src/update_lock.rs`, and the duplication
/// is deliberate rather than a shared constant: the only thing the two copies must agree
/// on is "roughly half an hour". Reading a stale lock as live for a few minutes longer
/// than the CLI would costs a dialog, not correctness — `acquire` on the Rust side remains
/// the only thing that ever *acts* on staleness.
pub const UPDATE_PHASE_TIMEOUT_MS: Ms = 30.0 * 60.0 * 1000.0;

/// A live `veld update`, read from `~/.veld/update.lock/state.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateInProgress {
    /// The lock holder's process id.
    pub pid: u32,
    /// The phase it reports; `starting` when absent.
    pub phase: String,
    /// The release being installed, when it says.
    pub version: Option<String>,
    /// Who started it; `cli` when absent.
    pub origin: String,
}

/// Whether `~/.veld/update.lock/state.json` describes an update that is really running.
///
/// Two independent staleness conditions, same as the CLI's: the holder is gone, or it has
/// not changed phase in [`UPDATE_PHASE_TIMEOUT_MS`]. Both are needed — a liveness check
/// cannot see a run wedged at a `sudo` prompt, and a timeout cannot tell a crash from a
/// slow success.
///
/// `pid_alive` is injected so this stays testable without spawning processes; the caller
/// passes a `kill(pid, 0)` probe. The `pid` must be a positive integer (and fit a `u32`,
/// which every real pid does).
///
/// An unparseable or shapeless state file reads as "no update". The app quits itself on
/// the strength of this answer, so the burden of proof is on the file: garbage in
/// `~/.veld` must never make Veld Desktop unopenable. A missing or unparseable `phase_at`
/// cannot vouch for a live update — same direction as [`report_is_fresh`]. The staleness
/// check is one-sided, unlike [`report_is_fresh`]: a `phase_at` in the future is a clock
/// that moved, not evidence of abandonment, so only the past is checked.
pub fn update_in_progress(
    state: &Value,
    now_ms: Ms,
    pid_alive: impl Fn(u32) -> bool,
) -> Option<UpdateInProgress> {
    let obj = state.as_object()?;
    let pid = obj.get("pid")?.as_f64()?;
    if pid.fract() != 0.0 || pid <= 0.0 || pid > f64::from(u32::MAX) {
        return None;
    }
    let pid = pid as u32;
    if !pid_alive(pid) {
        return None;
    }
    let moved = obj
        .get("phase_at")
        .and_then(Value::as_str)
        .and_then(parse_date_ms)?;
    if now_ms - moved > UPDATE_PHASE_TIMEOUT_MS {
        return None;
    }
    let text = |key: &str, default: &str| {
        obj.get(key)
            .and_then(Value::as_str)
            .unwrap_or(default)
            .to_owned()
    };
    Some(UpdateInProgress {
        pid,
        phase: text("phase", "starting"),
        version: obj
            .get("version")
            .and_then(Value::as_str)
            .map(str::to_owned),
        origin: text("origin", "cli"),
    })
}

/// What to put in the "an update is running" dialog, for a given phase.
///
/// Kept beside the phase names rather than inlined at the dialog, because these strings
/// are the app's half of a vocabulary the CLI defines (`Phase` in
/// `crates/veld-core/src/update_lock.rs`; a test reads that file and checks every phase
/// has its own wording) — an unknown phase (an older app, a newer CLI) has to degrade to
/// something true rather than to nothing.
pub fn update_phase_label(phase: &str) -> &'static str {
    match phase {
        "starting" => "starting up",
        "waiting-for-app" => "waiting for Veld Desktop to quit",
        "checking" => "checking which release to install",
        "installing" => "downloading and installing",
        "restarting-services" => "restarting the daemon and helper",
        "updating-app" => "installing Veld Desktop",
        "finishing" => "finishing up",
        _ => "in progress",
    }
}

/// The page a user lands on to pick the right artifact for their machine. An absent or
/// empty version is the latest release.
pub fn release_page_url(version: Option<&str>) -> String {
    let tag = match version.filter(|v| !v.is_empty()) {
        Some(v) => format!("tag/v{}", v.strip_prefix('v').unwrap_or(v)),
        None => "latest".to_owned(),
    };
    format!("https://github.com/{GITHUB_REPO}/releases/{tag}")
}

/// Where to look for the veld CLI, in the order the app is willing to trust.
///
/// A GUI app has no usable PATH — a launchd-started one gets a bare service PATH — so
/// `which veld` is not a question that can be asked. These are the directories
/// `install.sh` writes to, in the order it prefers them, so the app resolves the same
/// binary the installer last wrote.
///
/// **This order is not a security boundary, and an earlier version of this comment
/// claimed it was.** The claim was that root-owned prefixes are probed before the
/// user-writable one — but on Apple Silicon `/opt/homebrew/bin` is
/// `drwxrwxr-x <user>:admin`, i.e. writable by the same user as `~/.local/bin`, and it is
/// ranked above it. More to the point, anything that can write a file into *any* of these
/// directories can already replace the real veld binary, so no ordering of them buys a
/// defence. What the order actually buys is agreement with `install.sh`: prefer a system
/// prefix, fall back to `$HOME`. Do not reintroduce a security argument here without
/// changing the mechanism.
pub fn cli_candidate_paths(home: &str) -> [String; 3] {
    [
        "/usr/local/bin/veld".to_owned(),
        "/opt/homebrew/bin/veld".to_owned(),
        format!("{home}/.local/bin/veld"),
    ]
}

/// Whether `veld --version` output came from the veld CLI.
///
/// Being executable and being named `veld` is not the same as being veld. Be precise
/// about what this buys, because the obvious reading is wrong: the check is performed
/// *by running the candidate*, so it cannot stop a bogus binary from executing — by the
/// time this sees any output, it has already run. What it stops is the second, worse
/// execution: without it, a wrong binary would be re-spawned **detached**, unbounded,
/// with the app quitting behind it. With it, a wrong binary gets one 2-second,
/// `PATH`-restricted, output-inspected run and is then discarded.
///
/// The CLI prints `veld <semver>` (clap's `--version`), so that is what this accepts —
/// `^veld\s+v?\d+\.\d+\.\d+`, case-insensitive, on the trimmed output — and nothing that
/// merely mentions the word.
pub fn looks_like_veld_cli(output: Option<&str>) -> bool {
    let Some(output) = output else { return false };
    let text = js_trim(output);
    let Some(head) = text.get(..4) else {
        return false;
    };
    if !head.eq_ignore_ascii_case("veld") {
        return false;
    }
    let rest = &text[4..];
    let after_space = rest.trim_start_matches(js_is_whitespace);
    if after_space.len() == rest.len() {
        return false;
    }
    let version = after_space.strip_prefix(['v', 'V']).unwrap_or(after_space);
    let mut bytes = version.bytes().peekable();
    for part in 0..3 {
        let mut any = false;
        while bytes.next_if(u8::is_ascii_digit).is_some() {
            any = true;
        }
        if !any {
            return false;
        }
        if part < 2 && bytes.next_if_eq(&b'.').is_none() {
            return false;
        }
    }
    true
}

/// The capability the CLI advertises when `veld update` can carry the whole release —
/// both halves — on the app's behalf.
pub const FULL_UPDATE_HANDOFF: &str = "full-update-handoff";

/// `veld update` understands `--console` — i.e. it can re-run itself in a terminal window
/// so the user can watch the update and `sudo` has somewhere to prompt.
///
/// Separate from [`FULL_UPDATE_HANDOFF`] because the two can genuinely differ: `veld
/// desktop update` moves the app half alone, so an app on the new release can be driving a
/// CLI on the old one, and that CLI advertises the full handoff (it has always had those
/// flags) while rejecting `--console` outright.
pub const CONSOLE_HANDOFF: &str = "console-handoff";

/// What the CLI said it can do, from `veld desktop status --json`.
///
/// Defensive to the point of pedantry because the parse happens on the path that decides
/// *which command to spawn with the app about to quit*: unparseable output, a missing key,
/// a `capabilities` that is a string rather than an array, or non-string members all
/// resolve to "advertises nothing", which selects the older command that every shipped CLI
/// understands. The failure mode being avoided is spawning `veld update --wait-pid` at a
/// CLI that rejects the flag, exits 2, and leaves the user with no window and no update.
pub fn capabilities_from(stdout: Option<&str>) -> Vec<String> {
    stdout
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
        .and_then(|parsed| parsed.get("capabilities")?.as_array().cloned())
        .map(|caps| {
            caps.iter()
                .filter_map(|c| c.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// The command that hands this app's update to the CLI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandoffCommand {
    /// The arguments to `veld`.
    pub args: Vec<String>,
    /// Whether this is the full-release route (CLI, daemon, helper and app).
    pub full: bool,
}

/// The command that hands this app's update to the CLI.
///
/// Two shapes, and which one is chosen is a compatibility question rather than a
/// preference:
///
/// - `veld update …` when the CLI advertises [`FULL_UPDATE_HANDOFF`]. This moves the CLI,
///   the daemon, the helper *and* the app from one release, which is what the user asked
///   for when they clicked a button offering them a new veld. The version travels as
///   `--target-version`, spelled differently from the older route's `--version` because
///   it means something different — "install this release" rather than "install this app
///   build" — and because an older CLI must reject it outright rather than half-understand
///   it.
/// - `veld desktop update --version …` otherwise. The app half only — the older CLI's
///   whole vocabulary — and `--version` is required there for exactly the loop the newer
///   path cannot have: an older CLI would otherwise reinstall its *own* version, relaunch,
///   be offered the newer one again, and never converge.
///
/// `--app-path` and `--wait-pid` are on both: which bundle to replace, and the process that
/// must be gone before anything touches it.
///
/// `--console` is a **separate** capability from the full route, and the separation is
/// load-bearing. `veld desktop update` moves the app half alone, so a new app can be
/// driving an old CLI — one that has always had `--wait-pid`/`--relaunch` and therefore
/// advertises `full-update-handoff`, but whose clap rejects `--console` with a usage error
/// and exit 2. The app has quit by then and no report is written, so the user would reopen
/// on the old version having been told nothing. With it, the CLI re-runs itself in a
/// terminal window rather than here — two things the detached-child route could not do:
/// show the user 1-4 minutes of progress after this app has quit, and give `sudo` a
/// terminal to ask for the password in (a privileged install restarts a root helper, and a
/// child with no controlling terminal only ever gets `sudo -n`). The CLI falls back to
/// running headless when no terminal can be opened, so this never makes an update fail that
/// would otherwise have worked.
///
/// The release the user was just offered travels from the feed that offered it. Without it
/// the CLI asks `api.github.com/…/releases/latest` — a second source, rate-limited per IP
/// and briefly out of step with the feed after a release — so a handoff could abort on a
/// 403 or install nothing and re-offer the same version forever.
///
/// Old spellings on purpose (#423): the CLI on disk may be older than this app and only
/// knows `update` / `desktop update`, not `self update`.
pub fn handoff_command(
    capabilities: &[String],
    version: &str,
    pid: u32,
    exec_path: &str,
) -> HandoffCommand {
    let has = |cap: &str| capabilities.iter().any(|c| c == cap);
    let full = has(FULL_UPDATE_HANDOFF);
    let mut args: Vec<String> = Vec::new();
    let mut push = |parts: &[&str]| args.extend(parts.iter().map(|s| (*s).to_owned()));
    if full {
        push(&["update"]);
        if has(CONSOLE_HANDOFF) {
            push(&["--console"]);
        }
        push(&["--target-version", version]);
    } else {
        push(&["desktop", "update", "--version", version]);
    }
    push(&[
        "--wait-pid",
        &pid.to_string(),
        "--relaunch",
        "--app-path",
        exec_path,
    ]);
    HandoffCommand { args, full }
}

/// The label on the button that does the thing.
///
/// Kept beside [`update_mode`] rather than in the dialog, because it is the same decision
/// wearing a different hat: each mode can do exactly one thing, and the label is a promise
/// about which. "Quit and Update veld" is reserved for the one route that moves the CLI
/// too — everything else says the app. `full` is meaningless without the CLI route, and
/// must not leak into it.
pub fn primary_action(via_cli: bool, can_install: bool, full: bool) -> &'static str {
    if via_cli {
        if full {
            "Quit and Update veld"
        } else {
            "Quit and Update"
        }
    } else if can_install {
        "Download and Install"
    } else {
        "Open Release Page"
    }
}

/// The offer dialog's headline.
///
/// Named for what is actually being offered. The feed's version is the *release*, and on
/// the path that installs the whole thing, calling it a Veld Desktop update undersells it
/// and leaves the user believing the CLI still needs a separate trip to a terminal.
pub fn offer_message(version: &str, full: bool) -> String {
    if full {
        format!("veld {version} is available.")
    } else {
        format!("Veld Desktop {version} is available.")
    }
}

/// The offer dialog's body, per mode.
///
/// Resolved before the dialog rather than inside the button handler: a prompt that says
/// "veld" and then updates the app alone is worse than one that never claimed to. The full
/// route says what actually happens, because it is unusual: the app closes *before* the
/// download, and something outside it does the work.
///
/// The settings hint is the knob, named at the moment somebody might want it — which is
/// while an update dialog is on screen, not while reading a settings list. Withheld on the
/// quietest tier (`relaxed`): offering to make it quieter is noise to the one person who
/// has already answered the question.
pub fn offer_detail(
    app_version: &str,
    mode: UpdateMode,
    full: bool,
    platform: &str,
    frequency: &str,
) -> String {
    let mut detail = match (mode, full) {
        (UpdateMode::Cli, true) => format!(
            "You're on {app_version}. Veld quits, the veld CLI installs the release — CLI, daemon and app together — and the app reopens.\n\nNothing in flight is lost: terminal sessions belong to the daemon and reattach with their scrollback."
        ),
        (UpdateMode::Cli, false) => format!(
            "You're on {app_version}. Veld quits, the veld CLI installs the app, and it reopens.\n\nThis veld CLI updates the app only — run `veld update` afterwards to move the rest of the release."
        ),
        (UpdateMode::Install, _) => format!(
            "You're on {app_version}. Downloading takes a moment; the app restarts to apply it."
        ),
        (UpdateMode::Download | UpdateMode::Off, _) => format!(
            "You're on {app_version}. {} The release page has the download.\n\nUpdate the veld CLI separately with `veld update`.",
            download_only_reason(platform)
        ),
    };
    if frequency != "relaxed" {
        detail
            .push_str("\n\nAsked too often? Settings → General → “How eagerly to offer updates”.");
    }
    detail
}

#[cfg(test)]
mod tests {
    //! Ported from `desktop/src/updatePolicy.test.js` (43 cases), plus extras for the
    //! date parser, the persisted nudge file and the gate sequence, which lived in
    //! `updater.js` and had no test.

    use std::cmp::Ordering;

    use serde_json::json;

    use super::*;

    const HOUR: Ms = 60.0 * 60.0 * 1000.0;

    fn at(iso: &str) -> Ms {
        parse_date_ms(iso).unwrap()
    }

    /// `Date.prototype.toISOString`.
    fn iso(ms: Ms) -> String {
        let ms = ms as i64;
        let days = ms.div_euclid(86_400_000);
        let rem = ms.rem_euclid(86_400_000);
        // Howard Hinnant's civil_from_days.
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = doy - (153 * mp + 2) / 5 + 1;
        let month = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = yoe + era * 400 + i64::from(month <= 2);
        format!(
            "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
            rem / 3_600_000,
            rem / 60_000 % 60,
            rem / 1000 % 60,
            rem % 1000
        )
    }

    fn now() -> Ms {
        at("2026-09-11T12:00:00Z")
    }

    /// A `phase_at` the staleness rule will accept, unless a test wants otherwise.
    fn live_state(over: Value) -> Value {
        let mut state = json!({
            "pid": 4242,
            "origin": "console",
            "version": "16.12.0",
            "phase": "installing",
            "phase_at": iso(now()),
        });
        for (k, v) in over.as_object().unwrap() {
            state[k] = v.clone();
        }
        state
    }

    fn mode(platform: &str, packaged: bool, f: impl FnOnce(&mut UpdateModeCtx)) -> UpdateMode {
        let mut ctx = UpdateModeCtx::new(platform, packaged);
        f(&mut ctx);
        update_mode(&ctx)
    }

    #[test]
    fn an_unpackaged_run_never_updates_itself() {
        for platform in ["darwin", "linux"] {
            assert_eq!(
                mode(platform, false, |c| c.appimage = Some("/x.AppImage")),
                UpdateMode::Off
            );
        }
    }

    #[test]
    fn macos_is_download_only_until_the_app_is_signed() {
        assert_eq!(mode("darwin", true, |_| {}), UpdateMode::Download);
        // The other side of the switch, so flipping MACOS_SIGNED is a change this suite
        // has already checked rather than one it silently accepts.
        assert_eq!(
            mode("darwin", true, |c| c.mac_signed = true),
            UpdateMode::Install
        );
        // Signing says nothing about Linux packaging.
        assert_eq!(
            mode("linux", true, |c| {
                c.appimage = None;
                c.mac_signed = true;
            }),
            UpdateMode::Download
        );
    }

    #[test]
    fn the_veld_cli_takes_the_macos_update_when_there_is_one_to_take_it() {
        let cli = Some("/Users/x/.local/bin/veld");
        assert_eq!(mode("darwin", true, |c| c.cli = cli), UpdateMode::Cli);
        // Outranks Squirrel even once the app is signed: the CLI is what keeps the app
        // and the CLI on one version, which is what the release promises.
        assert_eq!(
            mode("darwin", true, |c| {
                c.cli = cli;
                c.mac_signed = true;
            }),
            UpdateMode::Cli
        );
        // No CLI on the machine -> unchanged behaviour, both sides of the signing switch.
        assert_eq!(mode("darwin", true, |_| {}), UpdateMode::Download);
        assert_eq!(
            mode("darwin", true, |c| {
                c.cli = None;
                c.mac_signed = true;
            }),
            UpdateMode::Install
        );
        // An unpackaged run has no bundle to replace, CLI or not.
        assert_eq!(mode("darwin", false, |c| c.cli = cli), UpdateMode::Off);
        // macOS only: the Linux AppImage already replaces itself, and a .deb belongs to
        // the package manager whatever else is installed.
        assert_eq!(mode("linux", true, |c| c.cli = cli), UpdateMode::Download);
        assert_eq!(
            mode("linux", true, |c| {
                c.appimage = Some("/opt/Veld.AppImage");
                c.cli = cli;
            }),
            UpdateMode::Install
        );
    }

    #[test]
    fn only_an_appimage_can_install_in_place_on_linux() {
        assert_eq!(
            mode("linux", true, |c| c.appimage = Some("/opt/Veld.AppImage")),
            UpdateMode::Install
        );
        // A .deb install: the files belong to dpkg, and there is no APPIMAGE.
        assert_eq!(
            mode("linux", true, |c| c.appimage = None),
            UpdateMode::Download
        );
        assert_eq!(mode("linux", true, |_| {}), UpdateMode::Download);
    }

    #[test]
    fn download_only_says_why_per_platform() {
        // The two platforms are download-only for unrelated reasons; one string covering
        // both is wrong on whichever it wasn't written for.
        assert!(download_only_reason("darwin").contains("code-signed"));
        assert!(download_only_reason("linux").contains("package manager"));
        assert!(!download_only_reason("linux").contains("code-signed"));
        assert!(!download_only_reason("freebsd").is_empty());
    }

    #[test]
    fn compare_versions_orders_major_minor_and_patch() {
        assert_eq!(compare_versions("12.4.0", "12.3.9"), Ordering::Greater);
        assert_eq!(compare_versions("2.0.0", "12.0.0"), Ordering::Less);
        assert_eq!(compare_versions("12.4.0", "12.4.0"), Ordering::Equal);
        assert_eq!(compare_versions("12.4.1", "12.4.0"), Ordering::Greater);
    }

    #[test]
    fn compare_versions_tolerates_a_v_prefix_short_and_junk_versions() {
        assert_eq!(compare_versions("v12.4.0", "12.4.0"), Ordering::Equal);
        assert_eq!(compare_versions("12.4", "12.4.0"), Ordering::Equal);
        assert_eq!(compare_versions("", "0.0.0"), Ordering::Equal);
        // A prerelease suffix parses as its numeric prefix — which is where this stops
        // matching the CLI's `is_newer` (Rust rejects the whole component and reads 0).
        // Pinned rather than asserted-as-parity, since neither side ever publishes one;
        // see the note on `compare_versions`.
        assert_eq!(compare_versions("12.4.0-rc.1", "12.4.0"), Ordering::Equal);
        assert_eq!(compare_versions("12.4.5-rc.1", "12.4.5"), Ordering::Equal);
    }

    #[test]
    fn version_skew_names_the_half_that_is_behind() {
        assert_eq!(
            version_skew("12.5.0", &json!("12.4.0"), true),
            Some(VersionSkew {
                behind: Behind::Daemon,
                app_version: "12.5.0".into(),
                daemon_version: "12.4.0".into()
            })
        );
        assert_eq!(
            version_skew("12.4.0", &json!("12.5.0"), true),
            Some(VersionSkew {
                behind: Behind::App,
                app_version: "12.4.0".into(),
                daemon_version: "12.5.0".into()
            })
        );
    }

    #[test]
    fn version_skew_stays_quiet_when_it_cannot_mean_anything() {
        // Matching versions.
        assert_eq!(version_skew("12.4.0", &json!("12.4.0"), true), None);
        // A dev build is 0.0.0 and would otherwise report skew against every daemon.
        assert_eq!(version_skew("0.0.0", &json!("12.4.0"), false), None);
        // A daemon too old to report a version.
        assert_eq!(version_skew("12.4.0", &json!(null), true), None);
        // Anything that isn't a version string. Whatever answers /api/health is not
        // necessarily veld's daemon, and a non-string would otherwise become a key that
        // never matches the next poll's — re-notifying every minute forever.
        for junk in [json!({}), json!([]), json!(12), json!(true), json!(null)] {
            assert_eq!(
                version_skew("12.4.0", &junk, true),
                None,
                "daemonVersion {junk} must not report skew"
            );
        }
    }

    #[test]
    fn release_page_url_points_at_the_tag_or_at_latest_without_one() {
        assert_eq!(
            release_page_url(Some("12.5.0")),
            "https://github.com/prosperity-solutions/veld/releases/tag/v12.5.0"
        );
        assert_eq!(
            release_page_url(Some("v12.5.0")),
            "https://github.com/prosperity-solutions/veld/releases/tag/v12.5.0"
        );
        assert_eq!(
            release_page_url(None),
            "https://github.com/prosperity-solutions/veld/releases/latest"
        );
    }

    #[test]
    fn cli_candidates_are_the_installers_own_directories_system_prefix_first() {
        // Scoped deliberately. An earlier version of this test asserted the order was a
        // *trust* boundary — "the user-writable candidate must be last" — which is false:
        // /opt/homebrew/bin is drwxrwxr-x <user>:admin on Apple Silicon and ranks above
        // ~/.local/bin, and anything able to write to any of these can replace the real
        // veld anyway. What the order genuinely pins is agreement with install.sh, so
        // that the app resolves the binary the installer wrote.
        assert_eq!(
            cli_candidate_paths("/Users/x"),
            [
                "/usr/local/bin/veld",
                "/opt/homebrew/bin/veld",
                "/Users/x/.local/bin/veld"
            ]
        );
    }

    #[test]
    fn looks_like_veld_cli_accepts_the_clis_own_version_and_nothing_looser() {
        // What `veld --version` actually prints (clap).
        assert!(looks_like_veld_cli(Some("veld 16.6.0")));
        assert!(looks_like_veld_cli(Some("  veld 16.6.0\n")));
        assert!(looks_like_veld_cli(Some("veld v16.6.0")));

        // The point of the check: being executable and being named `veld` is not the same
        // as being veld, and this is the only thing standing between the two.
        assert!(!looks_like_veld_cli(Some("veld")));
        assert!(!looks_like_veld_cli(Some("veldctl 1.2.3")));
        assert!(!looks_like_veld_cli(Some("this is not veld 1.2.3")));
        assert!(!looks_like_veld_cli(Some("bash: veld: command not found")));
        assert!(!looks_like_veld_cli(Some("")));
        // Anything that is not output at all. (Non-string JSON cannot reach this typed
        // entry point; the process output is a string or absent.)
        assert!(!looks_like_veld_cli(None));
        // The regex's own edges.
        assert!(looks_like_veld_cli(Some("VELD V1.2.3-extra")));
        assert!(!looks_like_veld_cli(Some("veld 1.2")));
        assert!(!looks_like_veld_cli(Some("veld1.2.3")));
    }

    #[test]
    fn a_handoff_report_expires_so_yesterdays_failure_is_not_announced_today() {
        let now = at("2026-08-07T05:00:00Z");
        let fresh = |v: Value| report_is_fresh(&v, now);

        // The report the app just came back from.
        assert!(
            fresh(json!("2026-08-07T04:59:55Z")),
            "a report written five seconds ago is this launch's"
        );

        // The bug this exists for, with the real values off the machine it happened on: a
        // failed 99.0.0 handoff left a report in ~/.veld, and the next launch — a
        // different install, a day later, running 16.7.0 — announced it.
        assert!(
            !fresh(json!("2026-08-06T14:45:59.044305+00:00")),
            "a report from the previous day must never be announced"
        );

        // Boundaries.
        assert!(fresh(json!("2026-08-07T04:46:00Z")));
        assert!(!fresh(json!("2026-08-07T04:44:00Z")));

        // Clock skew is tolerated the same amount in both directions: a stamp slightly in
        // the future is a machine whose clock moved, not a lie.
        assert!(fresh(json!("2026-08-07T05:05:00Z")));
        assert!(!fresh(json!("2026-09-01T00:00:00Z")));

        // A report that cannot say when it was written cannot claim to be about this
        // launch. Staying quiet is the cheaper mistake.
        for junk in [
            json!(null),
            json!(""),
            json!("not a date"),
            json!(12),
            json!({}),
            json!([]),
        ] {
            assert!(
                !fresh(junk.clone()),
                "finished_at {junk} must not count as fresh"
            );
        }

        const { assert!(REPORT_MAX_AGE_MS > 0.0) };
    }

    #[test]
    fn a_cli_that_advertises_nothing_gets_the_app_only_command() {
        let exec = "/Applications/Veld.app/Contents/MacOS/Veld";

        // No capabilities key, unparseable output, a non-array, non-string members —
        // every one of these must land on the command an older CLI understands. The
        // failure being avoided is spawning `veld update --wait-pid` at a CLI that
        // rejects the flag, exits 2, and leaves the user with no window at all.
        for stdout in [
            None,
            Some(""),
            Some("not json"),
            Some("{}"),
            Some(r#"{"capabilities": "full-update-handoff"}"#),
            Some(r#"{"capabilities": null}"#),
            Some(r#"{"capabilities": [42, {"a": 1}]}"#),
        ] {
            let capabilities = capabilities_from(stdout);
            assert!(capabilities.is_empty(), "capabilities from {stdout:?}");
            let HandoffCommand { args, full } =
                handoff_command(&capabilities, "16.8.0", 4321, exec);
            assert!(!full);
            assert_eq!(
                args,
                [
                    "desktop",
                    "update",
                    // Required on this path and only this path: without it an older CLI
                    // reinstalls its own version, relaunches, is offered the newer one
                    // again, and never converges.
                    "--version",
                    "16.8.0",
                    "--wait-pid",
                    "4321",
                    "--relaunch",
                    "--app-path",
                    exec
                ]
            );
        }
    }

    #[test]
    fn a_cli_that_advertises_the_handoff_updates_the_whole_release() {
        let stdout = json!({
            "installed": true,
            "version": "16.7.1",
            "capabilities": [FULL_UPDATE_HANDOFF, CONSOLE_HANDOFF, "some-future-thing"],
        })
        .to_string();
        let capabilities = capabilities_from(Some(&stdout));
        assert_eq!(
            capabilities,
            [FULL_UPDATE_HANDOFF, CONSOLE_HANDOFF, "some-future-thing"]
        );

        let exec = "/Users/x/Applications/Veld.app/Contents/MacOS/Veld";
        let HandoffCommand { args, full } = handoff_command(&capabilities, "16.8.0", 99, exec);
        assert!(full);
        assert_eq!(
            args,
            [
                "update",
                // The reason this route is worth having at all now: the CLI re-runs itself
                // in a terminal window, so the user sees the 1-4 minutes after this app
                // quits, and `sudo` has somewhere to ask for the password a privileged
                // install needs.
                "--console",
                // The release the app was offered, from the feed that offered it. Without
                // it the CLI asks api.github.com — a second source, rate-limited per IP and
                // briefly out of step with the feed after a release.
                "--target-version",
                "16.8.0",
                "--wait-pid",
                "99",
                "--relaunch",
                "--app-path",
                exec
            ]
        );
        // Spelled differently from the app-only route's `--version` on purpose: the two
        // mean different things ("install this release" vs "install this app build"), and
        // a CLI old enough to know only the latter must reject this outright rather than
        // half-understand it.
        assert!(!args.iter().any(|a| a == "--version"));
    }

    #[test]
    fn the_button_never_promises_more_than_the_mode_can_deliver() {
        // Only the full handoff may name the CLI: every other route moves the app alone,
        // and a label that says "veld" would be a claim nothing behind it honours.
        assert_eq!(primary_action(true, false, true), "Quit and Update veld");
        assert_eq!(primary_action(true, false, false), "Quit and Update");
        assert_eq!(primary_action(false, true, false), "Download and Install");
        assert_eq!(primary_action(false, false, false), "Open Release Page");
        // `full` is meaningless without the CLI route, and must not leak into it.
        assert_eq!(primary_action(false, true, true), "Download and Install");
    }

    #[test]
    fn a_live_update_stops_the_app_from_opening_over_it() {
        let running = update_in_progress(&live_state(json!({})), now(), |_| true);
        assert_eq!(
            running,
            Some(UpdateInProgress {
                pid: 4242,
                phase: "installing".into(),
                version: Some("16.12.0".into()),
                origin: "console".into(),
            })
        );
    }

    #[test]
    fn both_staleness_conditions_free_the_app_and_neither_alone_is_enough() {
        let now = now();
        // Dead holder, timestamp fresh — only the liveness check can catch this.
        assert_eq!(
            update_in_progress(&live_state(json!({})), now, |_| false),
            None
        );
        // Live holder, timestamp old — the wedged-at-a-sudo-prompt case, which a liveness
        // check cannot see at all.
        assert_eq!(
            update_in_progress(
                &live_state(json!({"phase_at": iso(now - UPDATE_PHASE_TIMEOUT_MS - 1000.0)})),
                now,
                |_| true
            ),
            None
        );
        // Neither: still running.
        assert!(
            update_in_progress(
                &live_state(json!({"phase_at": iso(now - UPDATE_PHASE_TIMEOUT_MS + 60_000.0)})),
                now,
                |_| true
            )
            .is_some()
        );
    }

    #[test]
    fn a_clock_that_moved_forwards_is_not_read_as_abandonment() {
        let now = now();
        assert!(
            update_in_progress(
                &live_state(json!({"phase_at": iso(now + 2.0 * HOUR)})),
                now,
                |_| true
            )
            .is_some()
        );
    }

    #[test]
    fn garbage_in_veld_never_makes_the_app_unopenable() {
        // Every one of these must read as "no update": the consequence of this answer is
        // that Veld Desktop opens, and a malformed file must not be able to lock a user
        // out of their app.
        let ok_time = iso(now());
        for state in [
            json!(null),
            json!("nope"),
            json!(42),
            json!({}),
            json!({"pid": "4242", "phase_at": ok_time}),
            json!({"pid": 0, "phase_at": ok_time}),
            json!({"pid": -1, "phase_at": ok_time}),
            json!({"pid": 4242}),
            json!({"pid": 4242, "phase_at": "not a date"}),
        ] {
            assert_eq!(update_in_progress(&state, now(), |_| true), None, "{state}");
        }
    }

    #[test]
    fn an_unknown_phase_from_a_newer_cli_still_says_something_true() {
        // The app and the CLI ship together, but a user can end up with a newer CLI and an
        // older app for exactly the minutes this dialog exists to cover.
        assert_eq!(
            update_phase_label("something-invented-later"),
            "in progress"
        );
        assert_eq!(
            update_phase_label("restarting-services"),
            "restarting the daemon and helper"
        );
    }

    /// Every `Phase::Name => "wire-name"` between the two markers of `update_lock.rs`.
    fn phases_in_update_lock(source: &str) -> Vec<String> {
        let start = source.find("impl Phase {").expect("impl Phase");
        let end = source.find("/// One human clause").expect("end marker");
        let block = &source[start..end];
        let mut phases = Vec::new();
        for (at, _) in block.match_indices("Phase::") {
            let rest = &block[at + "Phase::".len()..];
            let rest = rest.trim_start_matches(|c: char| c.is_alphanumeric() || c == '_');
            let Some(rest) = rest.trim_start().strip_prefix("=>") else {
                continue;
            };
            let Some(rest) = rest.trim_start().strip_prefix('"') else {
                continue;
            };
            let name = &rest[..rest.find('"').unwrap_or(0)];
            if !name.is_empty() && name.chars().all(|c| c.is_ascii_lowercase() || c == '-') {
                phases.push(name.to_owned());
            }
        }
        phases
    }

    #[test]
    fn every_phase_the_rust_side_can_write_has_its_own_wording_here() {
        // **Read out of `update_lock.rs` rather than restated.** A hand-copied list makes
        // this test a claim it cannot hold: the first version of it enumerated six phases,
        // silently omitted `starting` — which `acquire` writes on every single update — and
        // passed. A seventh variant added in Rust would have shipped green too. This is the
        // drift gate, in the shape `install_script_contract.rs` uses for the same reason.
        let rust = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../veld-core/src/update_lock.rs"
        ))
        .unwrap();
        let phases = phases_in_update_lock(&rust);

        assert!(
            phases.len() >= 7,
            "found only {} phases — did the parse break?",
            phases.len()
        );
        assert!(
            phases.iter().any(|p| p == "starting"),
            "the phase `acquire` writes must be in the list"
        );
        // `unknown` is Rust's `#[serde(other)]` catch-all — the variant an OLD binary
        // produces when it reads a NEW one's state file. Falling through to the default
        // wording is the correct answer for it and the only honest one, so it is exempted
        // by name rather than by loosening the rule for everything else.
        assert!(
            phases.iter().any(|p| p == "unknown"),
            "the serde catch-all must still exist"
        );
        for phase in phases.iter().filter(|p| *p != "unknown") {
            assert_ne!(
                update_phase_label(phase),
                "in progress",
                "Phase::…\"{phase}\" falls through to the default label"
            );
        }
    }

    #[test]
    fn an_old_cli_is_never_handed_console() {
        // The skew is real, not theoretical: `veld desktop update` moves the app half
        // *alone*, so a new app can be driving an old CLI. That CLI advertises
        // full-update-handoff — it has always had those flags — but its clap rejects
        // `--console` with a usage error and exit 2, after this app has already quit and
        // with no report written. The user would reopen on the old version having been
        // told nothing.
        let HandoffCommand { args, full } = handoff_command(
            &[FULL_UPDATE_HANDOFF.to_owned()],
            "16.12.0",
            99,
            "/Applications/Veld.app/Contents/MacOS/Veld",
        );
        assert!(full, "the full route is still taken");
        assert!(!args.iter().any(|a| a == "--console"));
        assert_eq!(args[..2], ["update", "--target-version"]);
    }

    #[test]
    fn a_cli_that_advertises_console_handoff_gets_the_terminal_window() {
        let HandoffCommand { args, .. } = handoff_command(
            &[FULL_UPDATE_HANDOFF.to_owned(), CONSOLE_HANDOFF.to_owned()],
            "16.12.0",
            99,
            "/Applications/Veld.app/Contents/MacOS/Veld",
        );
        assert_eq!(args[..2], ["update", "--console"]);
    }

    #[test]
    fn console_handoff_alone_never_invents_the_full_route() {
        // The two capabilities are independent, and `--console` is only ever a modifier on
        // `veld update`. A CLI too old for the full handoff must still get `veld desktop
        // update`, with no stray flag on it.
        let HandoffCommand { args, full } = handoff_command(
            &[CONSOLE_HANDOFF.to_owned()],
            "16.12.0",
            99,
            "/Applications/Veld.app/Contents/MacOS/Veld",
        );
        assert!(!full);
        assert!(!args.iter().any(|a| a == "--console"));
        assert_eq!(args[..2], ["desktop", "update"]);
    }

    // -----------------------------------------------------------------------
    // Update frequency tiers
    // -----------------------------------------------------------------------

    fn tier(name: &str) -> &'static UpdateTier {
        tier_named(name).unwrap()
    }

    #[test]
    fn the_default_tier_is_quieter_than_the_behaviour_it_replaces() {
        // The whole point of the change, asserted rather than described: same check
        // interval, but a release has to ripen and a day has to pass between prompts. A
        // regression that made the default prompt eagerly would otherwise be invisible —
        // every individual dialog still looks correct.
        let before = tier("balanced");
        assert_eq!(DEFAULT_UPDATE_FREQUENCY, "balanced");
        assert_eq!(before.check_interval_ms, 6.0 * HOUR);
        assert!(before.min_release_age_ms > 0.0);
        assert!(before.min_prompt_gap_ms >= 24.0 * HOUR);
        assert_eq!(tier("eager").min_release_age_ms, 0.0);
        assert_eq!(tier("eager").min_prompt_gap_ms, 0.0);
        // Each tier is strictly quieter than the one above it on every axis a person can
        // perceive, so the labels stay true in both directions.
        type Axis = (&'static str, fn(&UpdateTier) -> f64);
        let axes: [Axis; 3] = [
            ("minReleaseAgeMs", |t| t.min_release_age_ms),
            ("minPromptGapMs", |t| t.min_prompt_gap_ms),
            ("versionsAheadOverride", |t| {
                t.versions_ahead_override as f64
            }),
        ];
        for (axis, get) in axes {
            assert!(get(tier("eager")) <= get(tier("balanced")), "{axis}");
            assert!(get(tier("balanced")) <= get(tier("relaxed")), "{axis}");
        }
    }

    #[test]
    fn an_unknown_tier_name_is_the_default_in_both_directions() {
        // A newer daemon can offer a tier this app has never heard of, and a garbled value
        // must not leave the updater with no schedule at all.
        assert_eq!(update_tier(&json!("relaxed")), tier("relaxed"));
        assert_eq!(update_tier(&json!("glacial")), tier("balanced"));
        assert_eq!(update_tier(&json!(null)), tier("balanced"));
        assert_eq!(update_tier(&json!(7)), tier("balanced"));
        // Not `Object.prototype`'s, either: a stored "constructor" must not resolve.
        assert_eq!(update_tier(&json!("constructor")), tier("balanced"));
    }

    #[test]
    fn update_frequency_from_only_moves_off_the_fallback_for_a_tier_it_knows() {
        let from = |body: Value, fallback: &str| update_frequency_from(&body, fallback);
        assert_eq!(
            from(
                json!({"settings": {"desktop.updateFrequency": "eager"}}),
                "balanced"
            ),
            "eager"
        );
        assert_eq!(from(json!({"settings": {}}), "relaxed"), "relaxed");
        assert_eq!(from(json!(null), "relaxed"), "relaxed");
        assert_eq!(
            from(
                json!({"settings": {"desktop.updateFrequency": 3}}),
                "balanced"
            ),
            "balanced"
        );
        // An older app against a newer daemon: keep what we had rather than guessing.
        assert_eq!(
            from(
                json!({"settings": {"desktop.updateFrequency": "nightly"}}),
                "relaxed"
            ),
            "relaxed"
        );
    }

    #[test]
    fn a_releases_age_survives_a_laptop_that_was_shut() {
        // `first_seen_at` alone would restart the ripening clock every time the app
        // reopens, so a release that has been out for a week would be treated as new.
        let age = release_age_ms(Some("2026-09-04T12:00:00Z"), Some(now()), now());
        assert_eq!(age, 7.0 * 24.0 * HOUR);
    }

    #[test]
    fn a_release_with_no_usable_date_falls_back_to_when_it_was_first_seen() {
        let seen = Some(now() - 5.0 * HOUR);
        assert_eq!(release_age_ms(None, seen, now()), 5.0 * HOUR);
        assert_eq!(release_age_ms(Some("not a date"), seen, now()), 5.0 * HOUR);
        // A publisher's clock ahead of ours is not a release from tomorrow, and must never
        // produce a negative age that reads as "ripe".
        assert_eq!(
            release_age_ms(Some("2026-09-12T12:00:00Z"), seen, now()),
            5.0 * HOUR
        );
        // Nothing known at all is age zero, i.e. "not ripe" — the quiet direction.
        assert_eq!(release_age_ms(None, None, now()), 0.0);
    }

    fn times(entries: &[(&str, Ms)]) -> VersionTimes {
        entries.iter().map(|(v, t)| ((*v).to_owned(), *t)).collect()
    }

    #[test]
    fn versions_ahead_counts_only_what_the_running_version_has_not_caught_up_with() {
        let seen = times(&[
            ("16.70.0", 1.0),
            ("16.71.0", 2.0),
            ("16.72.0", 3.0),
            ("16.73.0", 4.0),
        ]);
        assert_eq!(versions_ahead(Some(&seen), "16.71.0"), 2);
        assert_eq!(versions_ahead(Some(&seen), "16.73.0"), 0);
        assert_eq!(versions_ahead(None, "16.71.0"), 0);
    }

    fn offer(tier: &UpdateTier, age_ms: Ms, ahead: usize) -> OfferInput<'_> {
        OfferInput {
            tier,
            age_ms,
            ahead,
            last_prompted_at: None,
            offered_at: None,
            manual: false,
            now_ms: now(),
        }
    }

    fn decision(offer: bool, reason: OfferReason) -> OfferDecision {
        OfferDecision { offer, reason }
    }

    #[test]
    fn the_default_tier_waits_for_a_release_to_settle_then_offers_it() {
        let t = tier("balanced");
        assert_eq!(
            should_offer_update(&offer(t, 6.0 * HOUR, 1)),
            decision(false, OfferReason::Ripening)
        );
        assert_eq!(
            should_offer_update(&offer(t, 40.0 * HOUR, 1)),
            decision(true, OfferReason::Aged)
        );
    }

    #[test]
    fn releases_piling_up_shortcut_the_age_gate_but_never_the_prompt_gap() {
        // The distinction the tiers turn on: a burst is a reason to stop waiting for the
        // current release to settle, not a reason to prompt twice in an hour.
        let t = tier("balanced");
        assert_eq!(
            should_offer_update(&offer(t, HOUR, 4)),
            decision(true, OfferReason::PiledUp)
        );
        assert_eq!(
            should_offer_update(&OfferInput {
                last_prompted_at: Some(now() - 2.0 * HOUR),
                ..offer(t, HOUR, 40)
            }),
            decision(false, OfferReason::TooSoon)
        );
    }

    #[test]
    fn a_manual_check_is_answered_whatever_the_tier_says() {
        // Clicking Check for Updates… is the one input that outranks every gate, including
        // a decline — asking again is the whole point of clicking it.
        assert_eq!(
            should_offer_update(&OfferInput {
                offered_at: Some(now()),
                last_prompted_at: Some(now() - 60_000.0),
                manual: true,
                ..offer(tier("relaxed"), 0.0, 0)
            }),
            decision(true, OfferReason::Manual)
        );
    }

    #[test]
    fn an_answered_release_stays_quiet_for_the_automatic_check() {
        assert_eq!(
            should_offer_update(&OfferInput {
                offered_at: Some(now() - HOUR),
                ..offer(tier("eager"), 99.0 * HOUR, 9)
            }),
            decision(false, OfferReason::Answered)
        );
    }

    #[test]
    fn later_means_later_not_never() {
        // The feed only ever names the newest release, so an answer that never expired
        // would mean an automatic check never raises that version again — on a quiet week,
        // never at all, from a button labelled Later.
        let t = tier("balanced");
        let answered = |offered_at| {
            should_offer_update(&OfferInput {
                offered_at: Some(offered_at),
                ..offer(t, 99.0 * HOUR, 1)
            })
            .offer
        };
        assert!(!answered(now() - REOFFER_AFTER_MS + HOUR));
        assert!(answered(now() - REOFFER_AFTER_MS - HOUR));
    }

    #[test]
    fn an_answer_timestamped_in_the_future_does_not_silence_the_app_forever() {
        // Same clock tolerance as `report_is_fresh`, and here it matters more: an
        // `offered_at` years ahead would mute that version permanently, which is the exact
        // failure the expiry was added to prevent.
        assert!(!already_answered(Some(now() + 30.0 * 24.0 * HOUR), now()));
        assert!(already_answered(Some(now() + HOUR), now()));
        assert!(!already_answered(None, now()));
        // (`offeredAt: "yesterday"` is unrepresentable in a typed `Option<f64>`; the
        // persisted-file path drops non-numbers in `prune_update_state`.)
        assert!(!already_answered(Some(f64::NAN), now()));
    }

    /// The `Choice` values declared in `settings_catalog.rs` for one `NAME: &[Choice]`.
    fn catalog_choices(source: &str, name: &str) -> Vec<String> {
        let marker = format!("{name}: &[Choice] = &[");
        let start = source
            .find(&marker)
            .unwrap_or_else(|| panic!("{name} not found — did it move or get renamed?"))
            + marker.len();
        let block = &source[start..start + source[start..].find("];").unwrap()];
        block
            .match_indices("choice(\"")
            .map(|(at, m)| {
                let rest = &block[at + m.len()..];
                rest[..rest.find('"').unwrap()].to_owned()
            })
            .collect()
    }

    /// Whether `settings.rs` declares `SettingKey::<key>, Value::from("<value>")`.
    fn declares_default(source: &str, key: &str, value: &str) -> bool {
        let needle = format!("SettingKey::{key},");
        let want = format!("Value::from(\"{value}\")");
        source
            .match_indices(&needle)
            .any(|(at, m)| source[at + m.len()..].trim_start().starts_with(&want))
    }

    #[test]
    fn the_tier_names_match_the_settings_catalog() {
        // The one thing tying `UPDATE_TIERS` to `UPDATE_FREQUENCIES` in
        // `crates/veld-core/src/db/settings_catalog.rs`. Neither language can see the
        // other, and both halves fail silently on their own: a tier added only here is
        // unreachable from Settings because the Rust validator rejects the value, and a
        // choice added only there is offered, stored, and then read by this app as
        // `balanced` forever. Same shape as the schema/example drift gate elsewhere in
        // this repo — a test, because there is no compiler that can do it.
        let db = concat!(env!("CARGO_MANIFEST_DIR"), "/../veld-core/src/db");
        let catalog = std::fs::read_to_string(format!("{db}/settings_catalog.rs")).unwrap();
        let values = catalog_choices(&catalog, "UPDATE_FREQUENCIES");
        let ours: Vec<&str> = UPDATE_TIERS.iter().map(|(n, _)| *n).collect();
        assert_eq!(values, ours);
        // The stored default has to be one of them, in both languages.
        assert!(values.iter().any(|v| v == DEFAULT_UPDATE_FREQUENCY));
        let settings = std::fs::read_to_string(format!("{db}/settings.rs")).unwrap();
        assert!(declares_default(
            &settings,
            "DesktopUpdateFrequency",
            DEFAULT_UPDATE_FREQUENCY
        ));
    }

    #[test]
    fn a_version_map_never_answers_for_a_key_it_does_not_have() {
        // `constructor` and `toString` are present on every JS object literal, and these
        // maps are keyed by strings from a JSON file and an update feed. A truthy lookup
        // would read such a version as already seen and hand back a function as its
        // timestamp. The exact-key map cannot, and this pins it.
        let seen = prune_update_state(&json!({"seen": {"16.73.0": 5}}), "16.72.0").seen;
        assert!(already_seen(Some(&seen), "16.73.0"));
        assert!(!already_seen(Some(&seen), "constructor"));
        assert!(!already_seen(Some(&seen), "__proto__"));
        // A recorded epoch timestamp is a real sighting, not an absent one.
        assert!(already_seen(Some(&times(&[("16.73.0", 0.0)])), "16.73.0"));
    }

    #[test]
    fn a_clock_that_jumped_backwards_does_not_silence_the_app_for_days() {
        // One-sided, like `update_in_progress`'s phase check. A `last_prompted_at` in the
        // future read as "the gap has not elapsed" would mute updates until the timestamp
        // caught up.
        assert_eq!(
            should_offer_update(&OfferInput {
                last_prompted_at: Some(now() + 30.0 * 24.0 * HOUR),
                ..offer(tier("balanced"), 99.0 * HOUR, 1)
            }),
            decision(true, OfferReason::Aged)
        );
    }

    #[test]
    fn the_eager_tier_offers_a_release_the_moment_it_is_seen() {
        assert_eq!(
            should_offer_update(&offer(tier("eager"), 0.0, 1)),
            decision(true, OfferReason::PiledUp)
        );
    }

    #[test]
    fn nudge_state_is_pruned_to_the_running_version() {
        // Without this the `seen` map is append-only for the life of an install — and,
        // worse — the four releases that triggered a prompt would still be counted against
        // the release they installed.
        let state = prune_update_state(
            &json!({
                "lastPromptedAt": 1234,
                "seen": {"16.70.0": 1, "16.72.0": 2, "16.73.0": 3},
                "offeredAt": {"16.70.0": 9, "16.73.0": 10},
            }),
            "16.72.0",
        );
        assert_eq!(state.last_prompted_at, Some(1234.0));
        assert_eq!(state.seen, times(&[("16.73.0", 3.0)]));
        assert_eq!(state.offered_at, times(&[("16.73.0", 10.0)]));
    }

    #[test]
    fn a_malformed_nudge_file_degrades_to_nothing_known() {
        // It lives in the user's data directory where anything can edit it, and an updater
        // that fails on every check is a worse outcome than one extra prompt.
        for state in [
            json!(null),
            json!("nonsense"),
            json!({"seen": [], "offeredAt": "16.73.0"}),
            // An array carries no timestamps, so it cannot answer the expiry question and
            // is dropped rather than half-honoured.
            json!({"offeredAt": ["16.73.0"]}),
            json!({"lastPromptedAt": "soon", "seen": {"16.73.0": "yes"}}),
        ] {
            assert_eq!(
                prune_update_state(&state, "16.72.0"),
                NudgeState::default(),
                "{state}"
            );
        }
    }

    // -----------------------------------------------------------------------
    // Beyond the JS suite
    // -----------------------------------------------------------------------

    #[test]
    fn parse_date_ms_reads_the_iso_forms_the_feeds_write() {
        assert_eq!(parse_date_ms("1970-01-01T00:00:00Z"), Some(0.0));
        assert_eq!(
            parse_date_ms("2026-09-11"),
            Some(at("2026-09-11T00:00:00Z"))
        );
        assert_eq!(
            parse_date_ms("2026-08-06T14:45:59.044305+00:00"),
            parse_date_ms("2026-08-06T14:45:59.044Z")
        );
        assert_eq!(
            parse_date_ms("2026-09-11T14:00:00+02:00"),
            parse_date_ms("2026-09-11T12:00:00Z")
        );
        assert_eq!(
            parse_date_ms("2026-09-11T12:00Z"),
            parse_date_ms("2026-09-11T12:00:00Z")
        );
        // A leap day, and one that does not exist.
        assert!(parse_date_ms("2028-02-29T00:00:00Z").is_some());
        for bad in [
            "",
            "not a date",
            "2026-13-01",
            "2026-02-30",
            "2026-09-11T25:00:00Z",
            "2026-09-11T12:60:00Z",
            "2026-09-11T12:00:00Zjunk",
            "2026-09-11T12",
        ] {
            assert_eq!(parse_date_ms(bad), None, "{bad}");
        }
        assert_eq!(
            iso(at("2026-09-11T12:34:56.789Z")),
            "2026-09-11T12:34:56.789Z"
        );
    }

    #[test]
    fn nudge_state_is_persisted_in_the_electron_apps_shape() {
        let state = NudgeState {
            last_prompted_at: Some(1_790_000_000_000.0),
            seen: times(&[("16.90.0", 1_790_000_000_000.0)]),
            offered_at: times(&[("16.90.0", 1_790_000_000_000.0)]),
        };
        // Pretty JSON, two-space indent, trailing newline, whole-number timestamps, and
        // the keys in the order the Electron app wrote them.
        assert_eq!(
            state.to_json(),
            "{\n  \"lastPromptedAt\": 1790000000000,\n  \"seen\": {\n    \"16.90.0\": 1790000000000\n  },\n  \"offeredAt\": {\n    \"16.90.0\": 1790000000000\n  }\n}\n"
        );
        assert_eq!(
            NudgeState::default().to_json(),
            "{\n  \"lastPromptedAt\": null,\n  \"seen\": {},\n  \"offeredAt\": {}\n}\n"
        );
    }

    #[test]
    fn nudges_round_trip_through_a_file_and_a_torn_file_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested/update-nudges.json");
        let state = NudgeState {
            last_prompted_at: Some(1234.0),
            seen: times(&[("16.73.0", 3.0)]),
            offered_at: times(&[("16.73.0", 10.0)]),
        };
        save_nudges(&path, &state).unwrap();
        assert!(
            !path.with_extension("json.tmp").exists(),
            "the temp file is renamed away"
        );
        assert_eq!(read_nudges(&path, "16.72.0"), state);
        // Read prunes to the running version.
        assert_eq!(read_nudges(&path, "16.73.0").seen, VersionTimes::new());

        // A torn write, a missing file and a file of the wrong shape are all "nothing known".
        std::fs::write(&path, "{\"lastPromptedAt\": 12").unwrap();
        assert_eq!(read_nudges(&path, "16.72.0"), NudgeState::default());
        assert_eq!(
            read_nudges(&dir.path().join("absent.json"), "16.72.0"),
            NudgeState::default()
        );
    }

    #[test]
    fn the_check_sequence_records_a_sighting_before_it_decides_and_spends_the_prompt_budget() {
        let t = tier("balanced");
        let mut state = NudgeState::default();
        let input = |manual, now_ms| CheckInput {
            tier: t,
            version: "16.73.0",
            release_date: None,
            current_version: "16.72.0",
            manual,
            now_ms,
        };

        // First sighting: recorded, but a brand-new release is still ripening.
        let first = state.evaluate_check(&input(false, now()));
        assert_eq!(first.decision, decision(false, OfferReason::Ripening));
        assert!(first.seen_recorded);
        assert_eq!(state.seen.get("16.73.0"), Some(&now()));
        assert_eq!(state.last_prompted_at, None);

        // Two days later it has aged: offered, and the automatic channel spends its budget.
        let later = now() + 48.0 * HOUR;
        let second = state.evaluate_check(&input(false, later));
        assert_eq!(second.decision, decision(true, OfferReason::Aged));
        assert!(!second.seen_recorded, "the sighting is only recorded once");
        assert_eq!(state.last_prompted_at, Some(later));

        // The caller records the answer before showing the dialog; now it stays quiet.
        state.record_offered("16.73.0", later);
        let third = state.evaluate_check(&input(false, later + HOUR));
        assert_eq!(third.decision, decision(false, OfferReason::Answered));

        // A manual check is answered, and does not spend the prompt budget.
        let before = state.last_prompted_at;
        let manual = state.evaluate_check(&input(true, later + 2.0 * HOUR));
        assert_eq!(manual.decision, decision(true, OfferReason::Manual));
        assert_eq!(state.last_prompted_at, before);
    }

    #[test]
    fn the_offer_dialog_says_what_the_mode_will_actually_do() {
        assert_eq!(offer_message("16.8.0", true), "veld 16.8.0 is available.");
        assert_eq!(
            offer_message("16.8.0", false),
            "Veld Desktop 16.8.0 is available."
        );

        let hint = "Asked too often? Settings → General → “How eagerly to offer updates”.";
        let full = offer_detail("16.7.0", UpdateMode::Cli, true, "darwin", "balanced");
        assert!(
            full.starts_with("You're on 16.7.0. Veld quits, the veld CLI installs the release")
        );
        assert!(full.contains("Nothing in flight is lost"));
        assert!(full.ends_with(hint));
        let app_only = offer_detail("16.7.0", UpdateMode::Cli, false, "darwin", "relaxed");
        assert!(
            app_only.contains("This veld CLI updates the app only — run `veld update` afterwards")
        );
        assert!(
            !app_only.contains("Asked too often?"),
            "withheld on the quietest tier"
        );
        let install = offer_detail("16.7.0", UpdateMode::Install, false, "linux", "eager");
        assert!(install.starts_with("You're on 16.7.0. Downloading takes a moment;"));
        let download = offer_detail("16.7.0", UpdateMode::Download, false, "darwin", "relaxed");
        assert_eq!(
            download,
            "You're on 16.7.0. Veld Desktop isn't code-signed yet, so macOS won't let it replace itself. The release page has the download.\n\nUpdate the veld CLI separately with `veld update`."
        );
    }

    #[test]
    fn update_mode_names_match_the_js_spelling() {
        let names: Vec<_> = [
            UpdateMode::Off,
            UpdateMode::Install,
            UpdateMode::Download,
            UpdateMode::Cli,
        ]
        .into_iter()
        .map(UpdateMode::as_str)
        .collect();
        assert_eq!(names, ["off", "install", "download", "cli"]);
        assert_eq!(OfferReason::PiledUp.as_str(), "piled-up");
        assert_eq!(OfferReason::TooSoon.as_str(), "too-soon");
    }
}
