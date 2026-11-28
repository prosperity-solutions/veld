//! The colour a web view paints where the guest document paints nothing.
//!
//! A module of its own for one expression: this rule is a two-branch conditional
//! that reads like an inconsistency somebody would tidy into a single constant.
//! Both branches are load-bearing, and tidying either one away is a visible bug
//! that only shows up in a packaged app.
//!
//! Two demands pull in opposite directions:
//!
//! **Before anything has committed** the view is an empty rectangle, and it should
//! be the app's own theme surface. The engine's default white is a flash in a dark
//! app, on every view create and every navigation to a slow page, and that flash
//! is where an embedded view stops looking embedded.
//!
//! **Once a page has committed**, white. A document that declares no background
//! of its own is *transparent*, so this colour is what the reader actually sees
//! behind the text, and the UA stylesheet colours that text black, because the
//! engine's own base background there is white. Painting a dark theme surface
//! underneath instead gave a plain no-CSS page black text on a near-black
//! background: unreadable, and shown by no real browser.
//!
//! What this deliberately does **not** do is force a plain page dark to match the
//! app. That looks better (auto-dark, or injecting `color-scheme: light dark`),
//! but it means the pane rendering something the developer's real browser does
//! not, which is the one thing a preview pane must not do. The choice was put to
//! the maintainer as exactly that trade and this is the answer: be faithful.
//!
//! Two residues, stated so the next reader does not treat either as a bug.
//!
//! **One paint.** A page slow to *render* (committed, not yet painted) now flashes
//! white in a dark app, where before it flashed nothing. That window is one paint,
//! against the whole of a load before.
//!
//! **The emulated screen's corners, permanently.** The border-radius clip on the
//! native view shows, in the corners it clips away, the DOM element behind it:
//! `.browser-device-frame`, painted `--term-bg` in `styles.css`. So on a dark
//! theme a committed plain page is now light with dark corner notches, where
//! before both sides were the surface and the seam was invisible.
//!
//! That seam is **not new**, and this is why it is documented rather than chased:
//! any page whose own background is not the theme surface already had it, since a
//! white-styled page has shown dark corners on a dark theme for as long as device
//! emulation has existed. This change only moves *plain* pages from one side of
//! it to the other. Making the frame white to match would fix them and break
//! every dark-styled page, which currently matches; the only real fix is sampling
//! the committed page's own background, which is a different feature. Do not
//! "fix" this by coupling the frame's colour to the commit signal.
//!
//! The "has committed" fact is the browser-view entry's `frame_ready` flag. It is
//! the same flag device emulation gates on (enabling device emulation on a view
//! with no frame crashes the app), reused rather than restated, and reset when
//! the renderer dies, correctly, since a dead renderer is an empty rectangle
//! again. Both features want exactly "has a main frame ever committed since the
//! last renderer death", so the sharing is deliberate; a future change to that
//! flag's meaning has to answer to both.

/// The colour painted behind a committed page.
pub const COMMITTED_BACKGROUND: &str = "#ffffff";

/// The state [`base_background`] reads off a browser-view entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaseBackgroundEntry {
    /// The app's theme surface, a CSS hex colour.
    pub surface: String,
    /// Whether a main frame has committed since the last renderer death.
    pub frame_ready: bool,
}

/// The CSS hex colour to paint under the view.
pub fn base_background(entry: &BaseBackgroundEntry) -> &str {
    if entry.frame_ready {
        COMMITTED_BACKGROUND
    } else {
        &entry.surface
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DARK: &str = "#0d0d0f";

    fn entry(surface: &str, frame_ready: bool) -> BaseBackgroundEntry {
        BaseBackgroundEntry {
            surface: surface.to_owned(),
            frame_ready,
        }
    }

    #[test]
    fn base_background_paints_the_apps_surface_until_a_page_has_committed() {
        // The no-flash rule this module has always had: an empty view is an empty
        // rectangle, and the engine's default white is a flash in a dark app.
        assert_eq!(base_background(&entry(DARK, false)), DARK);
    }

    #[test]
    fn base_background_paints_white_once_a_page_has_committed() {
        // Not the surface, and this is the whole point of the two branches: a document
        // that declares no background is transparent, so this colour is what shows
        // behind the text, and the UA stylesheet makes that text black. The surface
        // here gave a plain no-CSS page black-on-near-black.
        assert_eq!(base_background(&entry(DARK, true)), "#ffffff");
    }

    #[test]
    fn base_background_answers_on_the_flag_alone_for_one_unchanging_surface() {
        // The two branches above with everything else held still, which is what makes
        // them branches and not two readings of `surface`. A regression that dropped
        // `frame_ready` and returned `surface` unconditionally passes each test above
        // in isolation; it cannot pass this one.
        let light = base_background(&entry(DARK, true)).to_owned();
        let dark = base_background(&entry(DARK, false)).to_owned();
        assert_ne!(light, dark);
    }

    #[test]
    fn base_background_is_why_a_light_app_never_showed_the_bug() {
        // Recorded because it is the first thing a reader wonders. In a light app the
        // surface *is* white, so both branches agree and the unreadable-text bug was
        // invisible: it only ever reproduced on a dark theme. Nothing here changes
        // for a light app, which is the blast radius of this whole change.
        assert_eq!(base_background(&entry("#ffffff", true)), "#ffffff");
        assert_eq!(base_background(&entry("#ffffff", false)), "#ffffff");
    }
}
