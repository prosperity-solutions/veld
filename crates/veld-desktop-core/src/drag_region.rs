//! `-webkit-app-region` hit testing, for a window that has no title bar.
//!
//! The main window draws its own top bar, so the page marks the parts of it that
//! move the window (`-webkit-app-region: drag`) and the controls inside them that
//! must stay clickable (`no-drag`). CEF reports the result as a list of rectangles
//! and the shell has to answer one question with it, on every mouse-down: does
//! this point start a window drag.

/// A `-webkit-app-region` rectangle, in the page's DIP relative to the browser's
/// top-left corner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Region {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub draggable: bool,
}

/// Whether the point (`x`, `y`, top-left origin) is on a draggable part of the page.
///
/// **The last rectangle that contains the point decides.** Chromium builds the set
/// by adding each draggable rectangle and subtracting each non-draggable one in
/// document order, so a `no-drag` button inside a `drag` bar punches a hole in it
/// and a `drag` area painted over a `no-drag` one wins again. Right and bottom
/// edges are exclusive, as they are for a pixel.
pub fn is_draggable(regions: &[Region], x: f64, y: f64) -> bool {
    regions
        .iter()
        .rev()
        .find(|r| {
            x >= f64::from(r.x)
                && x < f64::from(r.x) + f64::from(r.width)
                && y >= f64::from(r.y)
                && y < f64::from(r.y) + f64::from(r.height)
        })
        .is_some_and(|r| r.draggable)
}

/// What a double-click on a title bar does, which is the **user's** setting
/// (System Settings, Desktop & Dock) and not the app's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DoubleClickAction {
    /// Zoom the window to fill the screen (macOS calls it Maximize or Fill).
    Zoom,
    Minimize,
    /// The user turned the gesture off.
    Nothing,
}

/// The action for the value of `AppleActionOnDoubleClick` in the global defaults
/// domain. The key is absent on a Mac that never touched the setting, and the
/// default there is to zoom.
pub fn double_click_action(preference: Option<&str>) -> DoubleClickAction {
    match preference {
        Some("Minimize") => DoubleClickAction::Minimize,
        Some("None") => DoubleClickAction::Nothing,
        _ => DoubleClickAction::Zoom,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn region(x: i32, y: i32, width: i32, height: i32, draggable: bool) -> Region {
        Region {
            x,
            y,
            width,
            height,
            draggable,
        }
    }

    #[test]
    fn a_point_outside_every_region_is_not_a_drag() {
        assert!(!is_draggable(&[], 5.0, 5.0));
        assert!(!is_draggable(&[region(0, 0, 100, 40, true)], 5.0, 50.0));
    }

    #[test]
    fn a_no_drag_control_punches_a_hole_in_the_bar() {
        let regions = [region(0, 0, 400, 40, true), region(300, 5, 60, 30, false)];
        assert!(is_draggable(&regions, 10.0, 10.0));
        assert!(!is_draggable(&regions, 310.0, 10.0));
        assert!(is_draggable(&regions, 370.0, 10.0));
    }

    #[test]
    fn the_last_region_wins_where_they_overlap() {
        let regions = [region(0, 0, 100, 100, false), region(0, 0, 50, 50, true)];
        assert!(is_draggable(&regions, 10.0, 10.0));
        assert!(!is_draggable(&regions, 60.0, 60.0));
    }

    #[test]
    fn the_far_edges_are_exclusive() {
        let regions = [region(10, 10, 20, 20, true)];
        assert!(is_draggable(&regions, 10.0, 10.0));
        assert!(is_draggable(&regions, 29.9, 29.9));
        assert!(!is_draggable(&regions, 30.0, 20.0));
        assert!(!is_draggable(&regions, 20.0, 30.0));
    }

    #[test]
    fn the_double_click_preference_is_the_users() {
        assert_eq!(double_click_action(None), DoubleClickAction::Zoom);
        assert_eq!(
            double_click_action(Some("Maximize")),
            DoubleClickAction::Zoom
        );
        assert_eq!(double_click_action(Some("Fill")), DoubleClickAction::Zoom);
        assert_eq!(
            double_click_action(Some("Minimize")),
            DoubleClickAction::Minimize
        );
        assert_eq!(
            double_click_action(Some("None")),
            DoubleClickAction::Nothing
        );
    }
}
