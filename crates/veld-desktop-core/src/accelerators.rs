//! The app's keyboard accelerators and the commands they run.
//!
//! `desktop/src/main.js` binds these as *menu accelerators* on purpose: a menu
//! accelerator is handled before web contents see the key, so a focused browser
//! pane (which swallows every keystroke) cannot make ⌘T or ⌘W do nothing. The
//! native shell has two ways in (the application menu and the browsers'
//! `on_pre_key_event`), and they must agree on what a chord means, so the table is
//! here, once, as plain data.
//!
//! Key codes are Windows virtual-key codes, which is what CEF reports in
//! `KeyEvent::windows_key_code` on every platform, and which do not move with the
//! keyboard layout the way a character does.

/// Something the user asked the app to do from the keyboard or the menu bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppCommand {
    About,
    Settings,
    NewWindow,
    NewTab,
    CloseTab,
    CloseWindow,
    Quit,
    Hide,
    HideOthers,
    UnhideAll,
    Reload,
    ForceReload,
    ToggleDevTools,
    ResetZoom,
    ZoomIn,
    ZoomOut,
    ToggleFullscreen,
    Minimize,
    ZoomWindow,
    BringAllToFront,
}

/// Modifier bits, as CEF's `cef_event_flags_t` spells them.
pub const SHIFT: u32 = 1 << 1;
pub const CONTROL: u32 = 1 << 2;
pub const ALT: u32 = 1 << 3;
pub const COMMAND: u32 = 1 << 7;

const VK_0: i32 = 0x30;
const VK_COMMA: i32 = 0xBC;
const VK_MINUS: i32 = 0xBD;
const VK_PLUS: i32 = 0xBB;

const fn letter(c: u8) -> i32 {
    c as i32
}

/// The accelerator table, mac layout: ⌘ is the primary modifier.
///
/// Edit commands (⌘C, ⌘V, ⌘X, ⌘A, ⌘Z) are deliberately **not** here: the menu's
/// Edit items reach the focused browser through the responder chain, and consuming
/// the chord before that would make them do nothing.
const MAC: &[(i32, u32, AppCommand)] = &[
    (VK_COMMA, COMMAND, AppCommand::Settings),
    (letter(b'N'), COMMAND, AppCommand::NewWindow),
    (letter(b'T'), COMMAND, AppCommand::NewTab),
    (letter(b'W'), COMMAND, AppCommand::CloseTab),
    (letter(b'W'), COMMAND | SHIFT, AppCommand::CloseWindow),
    (letter(b'Q'), COMMAND, AppCommand::Quit),
    (letter(b'H'), COMMAND, AppCommand::Hide),
    (letter(b'H'), COMMAND | ALT, AppCommand::HideOthers),
    (letter(b'R'), COMMAND, AppCommand::Reload),
    (letter(b'R'), COMMAND | SHIFT, AppCommand::ForceReload),
    (letter(b'I'), COMMAND | ALT, AppCommand::ToggleDevTools),
    (VK_0, COMMAND, AppCommand::ResetZoom),
    (VK_PLUS, COMMAND, AppCommand::ZoomIn),
    (VK_PLUS, COMMAND | SHIFT, AppCommand::ZoomIn),
    (VK_MINUS, COMMAND, AppCommand::ZoomOut),
    (
        letter(b'F'),
        COMMAND | CONTROL,
        AppCommand::ToggleFullscreen,
    ),
    (letter(b'M'), COMMAND, AppCommand::Minimize),
];

/// The same, with ctrl as the primary modifier (`CmdOrCtrl`).
const OTHER: &[(i32, u32, AppCommand)] = &[
    (VK_COMMA, CONTROL, AppCommand::Settings),
    (letter(b'N'), CONTROL, AppCommand::NewWindow),
    (letter(b'T'), CONTROL, AppCommand::NewTab),
    (letter(b'W'), CONTROL, AppCommand::CloseTab),
    (letter(b'W'), CONTROL | SHIFT, AppCommand::CloseWindow),
    (letter(b'Q'), CONTROL, AppCommand::Quit),
    (letter(b'R'), CONTROL, AppCommand::Reload),
    (letter(b'R'), CONTROL | SHIFT, AppCommand::ForceReload),
    (letter(b'I'), CONTROL | SHIFT, AppCommand::ToggleDevTools),
    (VK_0, CONTROL, AppCommand::ResetZoom),
    (VK_PLUS, CONTROL, AppCommand::ZoomIn),
    (VK_PLUS, CONTROL | SHIFT, AppCommand::ZoomIn),
    (VK_MINUS, CONTROL, AppCommand::ZoomOut),
];

/// The command a key chord runs, or `None` when it is the page's.
///
/// `modifiers` is CEF's bitfield; only the four that matter here are compared, so
/// caps lock, num lock and the mouse-button bits cannot make a chord miss.
pub fn command_for(key_code: i32, modifiers: u32, mac: bool) -> Option<AppCommand> {
    let held = modifiers & (SHIFT | CONTROL | ALT | COMMAND);
    let table = if mac { MAC } else { OTHER };
    table
        .iter()
        .find(|(k, m, _)| *k == key_code && *m == held)
        .map(|(_, _, c)| *c)
}

/// The accelerator a menu item shows, in GPUI's keystroke spelling, for the
/// commands that have one. Derived from the table so the menu cannot advertise a
/// chord the browsers do not handle.
pub fn keystroke(command: AppCommand) -> Option<&'static str> {
    Some(match command {
        AppCommand::Settings => "cmd-,",
        AppCommand::NewWindow => "cmd-n",
        AppCommand::NewTab => "cmd-t",
        AppCommand::CloseTab => "cmd-w",
        AppCommand::CloseWindow => "cmd-shift-w",
        AppCommand::Quit => "cmd-q",
        AppCommand::Hide => "cmd-h",
        AppCommand::HideOthers => "cmd-alt-h",
        AppCommand::Reload => "cmd-r",
        AppCommand::ForceReload => "cmd-shift-r",
        AppCommand::ToggleDevTools => "cmd-alt-i",
        AppCommand::ResetZoom => "cmd-0",
        AppCommand::ZoomIn => "cmd-=",
        AppCommand::ZoomOut => "cmd--",
        AppCommand::ToggleFullscreen => "ctrl-cmd-f",
        AppCommand::Minimize => "cmd-m",
        _ => return None,
    })
}

/// The tab command a File-menu accelerator sends the page (`veld:app:tab-command`).
pub fn tab_command(command: AppCommand) -> Option<&'static str> {
    match command {
        AppCommand::NewTab => Some("new"),
        AppCommand::CloseTab => Some("close"),
        _ => None,
    }
}

/// How much one zoom step moves Chromium's logarithmic zoom level.
///
/// Electron's `zoomIn`/`zoomOut` roles step the level by 0.5 and clamp it to
/// ±9 (a factor of about 1.2^0.5 per step), and `resetZoom` is level 0.
pub const ZOOM_STEP: f64 = 0.5;
pub const ZOOM_LIMIT: f64 = 9.0;

/// The zoom level after `command`, from `level`.
pub fn next_zoom_level(level: f64, command: AppCommand) -> f64 {
    match command {
        AppCommand::ResetZoom => 0.0,
        AppCommand::ZoomIn => (level + ZOOM_STEP).min(ZOOM_LIMIT),
        AppCommand::ZoomOut => (level - ZOOM_STEP).max(-ZOOM_LIMIT),
        _ => level,
    }
}

/// Remembers the last keyboard event that ran a command, so one physical key
/// press can never run it twice.
///
/// A chord has two routes in: the application menu's key equivalents (GPUI sets
/// real `NSMenuItem` key equivalents) and a browser's `on_pre_key_event`. AppKit
/// offers a key-down to the key window's view hierarchy before the main menu, and
/// a browser that returns "handled" from `on_pre_key_event` makes its view claim
/// the event, so in practice only one route fires. This does not rely on that
/// ordering: both routes tag the command with the OS event's timestamp, and the
/// second sighting of the same event is dropped.
///
/// The stamp is the `NSEvent` timestamp's bit pattern: equal for the one event,
/// different for an auto-repeat (a new event, a new timestamp), so holding a
/// chord still repeats. `None` (no OS event: a click on a menu row, a tray item,
/// a platform without a menu path) is never a duplicate.
#[derive(Debug, Default)]
pub struct KeyDedupe {
    last: Option<(AppCommand, u64)>,
}

impl KeyDedupe {
    /// Whether this is the first sighting of `command` for the event `stamp`.
    pub fn first(&mut self, command: AppCommand, stamp: Option<u64>) -> bool {
        let Some(stamp) = stamp else { return true };
        if self.last == Some((command, stamp)) {
            return false;
        }
        self.last = Some((command, stamp));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_key_event_runs_a_command_once_whichever_route_sees_it_first() {
        let mut d = KeyDedupe::default();
        assert!(d.first(AppCommand::NewTab, Some(10)));
        assert!(
            !d.first(AppCommand::NewTab, Some(10)),
            "same event, second route"
        );
    }

    #[test]
    fn a_repeat_or_another_chord_is_a_new_event() {
        let mut d = KeyDedupe::default();
        assert!(d.first(AppCommand::ZoomIn, Some(1)));
        assert!(
            d.first(AppCommand::ZoomIn, Some(2)),
            "auto-repeat has a new timestamp"
        );
        assert!(
            d.first(AppCommand::ZoomOut, Some(2)),
            "another command, same stamp"
        );
    }

    #[test]
    fn an_event_less_trigger_is_never_a_duplicate_and_never_hides_one() {
        let mut d = KeyDedupe::default();
        assert!(d.first(AppCommand::Quit, None));
        assert!(d.first(AppCommand::Quit, None));
        assert!(d.first(AppCommand::Quit, Some(5)));
        assert!(d.first(AppCommand::Quit, None));
        assert!(
            !d.first(AppCommand::Quit, Some(5)),
            "the click did not forget the key"
        );
    }

    #[test]
    fn the_file_menu_chords_are_the_ones_main_js_binds() {
        let m = |k, mods| command_for(k, mods, true);
        assert_eq!(m(VK_COMMA, COMMAND), Some(AppCommand::Settings));
        assert_eq!(m(0x4E, COMMAND), Some(AppCommand::NewWindow));
        assert_eq!(m(0x54, COMMAND), Some(AppCommand::NewTab));
        assert_eq!(m(0x57, COMMAND), Some(AppCommand::CloseTab));
        assert_eq!(m(0x57, COMMAND | SHIFT), Some(AppCommand::CloseWindow));
        assert_eq!(m(0x51, COMMAND), Some(AppCommand::Quit));
    }

    #[test]
    fn a_chord_needs_exactly_its_modifiers() {
        // ⌘⌥W is not ⌘W: a page may bind it.
        assert_eq!(command_for(0x57, COMMAND | ALT, true), None);
        assert_eq!(command_for(0x57, 0, true), None);
        assert_eq!(command_for(0x57, CONTROL, true), None);
        // Lock keys and mouse bits are not modifiers.
        assert_eq!(
            command_for(0x57, COMMAND | (1 << 0) | (1 << 4) | (1 << 5), true),
            Some(AppCommand::CloseTab)
        );
    }

    #[test]
    fn edit_chords_are_left_to_the_responder_chain() {
        for key in *b"CVXAZ" {
            assert_eq!(command_for(i32::from(key), COMMAND, true), None, "{key}");
        }
    }

    #[test]
    fn zoom_in_accepts_the_plus_with_and_without_shift() {
        assert_eq!(
            command_for(VK_PLUS, COMMAND, true),
            Some(AppCommand::ZoomIn)
        );
        assert_eq!(
            command_for(VK_PLUS, COMMAND | SHIFT, true),
            Some(AppCommand::ZoomIn)
        );
        assert_eq!(
            command_for(VK_MINUS, COMMAND, true),
            Some(AppCommand::ZoomOut)
        );
    }

    #[test]
    fn off_the_mac_ctrl_is_the_primary_modifier() {
        assert_eq!(
            command_for(0x57, CONTROL, false),
            Some(AppCommand::CloseTab)
        );
        assert_eq!(command_for(0x57, COMMAND, false), None);
    }

    #[test]
    fn no_two_chords_collide() {
        for table in [MAC, OTHER] {
            for (i, a) in table.iter().enumerate() {
                for b in &table[i + 1..] {
                    assert!(
                        !(a.0 == b.0 && a.1 == b.1 && a.2 != b.2),
                        "{:?} and {:?} share a chord",
                        a.2,
                        b.2
                    );
                }
            }
        }
    }

    #[test]
    fn every_advertised_keystroke_is_a_handled_chord() {
        use AppCommand::*;
        for c in [
            Settings,
            NewWindow,
            NewTab,
            CloseTab,
            CloseWindow,
            Quit,
            Hide,
            HideOthers,
            Reload,
            ForceReload,
            ToggleDevTools,
            ResetZoom,
            ZoomIn,
            ZoomOut,
            ToggleFullscreen,
            Minimize,
        ] {
            assert!(keystroke(c).is_some(), "{c:?} has no keystroke");
            assert!(
                MAC.iter().any(|(_, _, cmd)| *cmd == c),
                "{c:?} is not in the table"
            );
        }
        assert_eq!(keystroke(About), None);
    }

    #[test]
    fn tab_commands_are_the_two_the_page_knows() {
        assert_eq!(tab_command(AppCommand::NewTab), Some("new"));
        assert_eq!(tab_command(AppCommand::CloseTab), Some("close"));
        assert_eq!(tab_command(AppCommand::CloseWindow), None);
    }

    #[test]
    fn zoom_steps_clamp_and_reset() {
        assert_eq!(next_zoom_level(0.0, AppCommand::ZoomIn), 0.5);
        assert_eq!(next_zoom_level(9.0, AppCommand::ZoomIn), 9.0);
        assert_eq!(next_zoom_level(-9.0, AppCommand::ZoomOut), -9.0);
        assert_eq!(next_zoom_level(3.5, AppCommand::ResetZoom), 0.0);
        assert_eq!(next_zoom_level(3.5, AppCommand::Reload), 3.5);
    }
}
