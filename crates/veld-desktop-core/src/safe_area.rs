//! The safe-area inset payload, as `Emulation.setSafeAreaInsetsOverride` wants it.
//!
//! A module of its own for one function, because that function is the only *pure*
//! part of the safe-area feature's shell half and it is the part a plausible
//! refactor breaks silently. The rule below ("send all eight fields, every time,
//! with each `Max` mirroring its inset") reads like redundancy someone would tidy
//! away. Here it has a test. The rest of the CDP state machine (the attach
//! accounting, the off-path revoke, the detach bookkeeping) genuinely needs a
//! running view and was verified by measurement against Electron 43 instead.

use std::collections::BTreeMap;

/// The gutters of an emulated device, in CSS pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SafeAreaInsets {
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    pub left: f64,
}

/// Build the `insets` argument for a set of gutters, or the reset for `None`.
///
/// **All eight fields whenever there are any, never a subset.** Measured on
/// Electron 43: each call *replaces* the whole set rather than merging into it, so
/// sending `{top: 59}` alone leaves the other three at zero, and a call carrying
/// only an unrecognised key resets all four, because the unknown key is dropped
/// and the replacement still happens. There is therefore no partial update to be
/// had, and "off" is a call with an empty set rather than an omitted one.
///
/// **Each `Max` mirrors its inset.** `env(safe-area-max-inset-*)` is the inset's
/// value with dynamic browser UI fully retracted, so on a real device it can only
/// be greater than or equal to the inset. An emulated viewport has no retracting
/// UI, which makes the inset already its own maximum. Omitting the `Max` fields
/// reports `0px` for a maximum while the inset itself reads `59px`, a combination
/// no handset can produce, and one that a page taking
/// `max(env(safe-area-inset-top), env(safe-area-max-inset-top))` reads as zero
/// headroom. Storing a second set of four numbers instead would buy exactly one
/// new expressible state, `max < inset`, which no hardware produces.
///
/// The keys are the protocol's own camelCase names, so the map serialises
/// straight into the CDP `insets` parameter.
pub fn safe_area_payload(insets: Option<SafeAreaInsets>) -> BTreeMap<&'static str, f64> {
    let Some(i) = insets else {
        return BTreeMap::new();
    };
    BTreeMap::from([
        ("top", i.top),
        ("topMax", i.top),
        ("right", i.right),
        ("rightMax", i.right),
        ("bottom", i.bottom),
        ("bottomMax", i.bottom),
        ("left", i.left),
        ("leftMax", i.left),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn insets(top: f64, right: f64, bottom: f64, left: f64) -> SafeAreaInsets {
        SafeAreaInsets {
            top,
            right,
            bottom,
            left,
        }
    }

    #[test]
    fn safe_area_payload_sends_all_eight_fields_with_each_max_mirroring_its_inset() {
        // The whole set, every time: CDP replaces rather than merges, so a subset is a
        // silent reset of whatever it omits. And the `Max` variables must be set, or a
        // page reads a maximum of 0 under an inset of 59, a state no device can be in.
        let p = safe_area_payload(Some(insets(59.0, 0.0, 34.0, 0.0)));
        assert_eq!(
            p,
            BTreeMap::from([
                ("top", 59.0),
                ("topMax", 59.0),
                ("right", 0.0),
                ("rightMax", 0.0),
                ("bottom", 34.0),
                ("bottomMax", 34.0),
                ("left", 0.0),
                ("leftMax", 0.0),
            ])
        );
        // Landscape, where the sides carry the sensor housing.
        let p = safe_area_payload(Some(insets(0.0, 59.0, 21.0, 59.0)));
        assert_eq!(
            p,
            BTreeMap::from([
                ("top", 0.0),
                ("topMax", 0.0),
                ("right", 59.0),
                ("rightMax", 59.0),
                ("bottom", 21.0),
                ("bottomMax", 21.0),
                ("left", 59.0),
                ("leftMax", 59.0),
            ])
        );
        // Eight keys, not four, and not nine.
        let p = safe_area_payload(Some(insets(1.0, 2.0, 3.0, 4.0)));
        assert_eq!(p.len(), 8);
        for side in ["top", "right", "bottom", "left"] {
            assert_eq!(
                p[format!("{side}Max").as_str()],
                p[side],
                "{side}Max must mirror {side}"
            );
        }
    }

    #[test]
    fn safe_area_payload_off_value_is_an_empty_set_which_is_the_protocols_own_reset() {
        // Not an omitted `insets`: CDP rejects the command outright without it
        // (measured: "Invalid parameters"), which would throw instead of clearing.
        assert!(safe_area_payload(None).is_empty());
    }
}
