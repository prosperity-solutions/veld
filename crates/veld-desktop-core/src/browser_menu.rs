//! What a right-click inside a browser pane offers, as data.
//!
//! Ported from `desktop/src/browserMenu.js`. The module is renderer-agnostic: it
//! returns the ordered item list and the action each item maps to, and the app
//! renders that through CEF's context-menu model (`CefMenuModel`). Nothing here
//! knows about CEF, GPUI or the clipboard.
//!
//! **Native, not DOM, and that is the whole design.** A native browser view paints
//! over every piece of app UI regardless of z-index, so drawing this menu in the
//! IDE would mean capturing the page to a still, hiding the live view, drawing
//! over the freeze, and putting the view back on dismiss. That is an acceptable
//! price for an address-bar dropdown that stays open while you type. It is the
//! wrong price for a context menu: the gesture is "click, read, click", the page
//! would visibly freeze and thaw around it, and a menu at the pointer is the one
//! surface where a frame of stutter is the whole experience. An OS menu costs none
//! of that, arrives at the pointer for free, and is what this pane is pretending
//! to be anyway.
//!
//! **No accelerators and no roles, deliberately.** The items carry no accelerator
//! hint, so there is no field for one. Two traps, both natural: a role-style
//! command (`copy`) acts on whatever holds the *keyboard*, and a right-click does
//! not reliably move it (click into a terminal pane, right-click a link in the
//! pane beside it, and a role copies the terminal's selection), so every command
//! is addressed to *this* pane's browser by id; and registering an accelerator
//! just to print "Cmd+C" beside *Copy* can also register the key with the system,
//! a second, quieter way to take a key away from the guest page. The labels carry
//! no accelerators on purpose.
//!
//! **Two things Chromium reports that this menu deliberately does not use**, both
//! recorded because the omission otherwise reads as an oversight:
//!
//!   * **Spellcheck.** Text fields may underline misspellings, and the engine
//!     reports the misspelled word and suggestions. Offering them means suggestion
//!     rows plus *Add to Dictionary*, which is a feature with its own surface, not
//!     a row. It is a real gap, named as a follow-up rather than pretended away.
//!   * **Everything a download would do**: *Save Link As*, *Save Image As*,
//!     *Print*. A pane is for looking at a dev server, and a shell that starts
//!     writing files out of arbitrary web content is a different trust
//!     conversation than this menu is having.

/// Whether `c` is invisible or reordering, i.e. must never reach the clipboard in
/// an address.
///
/// Everything invisible or reordering, and the list is exhaustive of what the
/// class contains rather than a summary of it: C0 controls, `DEL` and the C1
/// controls, the soft hyphen, the Arabic letter mark, the Hangul Choseong and
/// Jungseong fillers, the Mongolian vowel separator, the zero-width and joiner
/// family (including the left- and right-to-left marks), LINE and PARAGRAPH
/// SEPARATOR, the bidi embedding and override controls, the word joiner and the
/// invisible math operators, the bidi isolates, the Hangul filler, the BOM, the
/// interlinear annotation marks, the halfwidth Hangul filler, and the astral
/// musical format controls.
///
/// **Why an allow-list of *visibility* rather than of characters.** The user
/// clicked *Copy Email Address* and will paste the result trusting it is the
/// address they saw. A `mailto:` is page-controlled, and the URL's path hands it
/// over still percent-encoded, so `mailto:a%0Ab@example.com` is inert until it is
/// percent-decoded into a real newline, and `mailto:%E2%80%AEmoc.elpmaxe@a`
/// unwraps into an address that *renders* backwards. Trimming runs first and
/// strips these only at the ends; an interior one is what this class is for.
///
/// Deliberately not a printable-ASCII test: an internationalised address
/// (`üser@exämple.de`, `田中@example.jp`) is legal under SMTPUTF8, and refusing one
/// would be a bug of its own. What is refused is invisibility, not non-ASCII.
///
/// Every range here was reproduced leaking through an earlier, narrower version of
/// this class (U+2028, U+2029, U+061C, U+180E, U+3164 and U+FFF9 all reached the
/// clipboard before a review round caught them). Widen it rather than trusting
/// that the obvious ones are the only ones.
fn is_unsafe_in_address(c: char) -> bool {
    matches!(
        u32::from(c),
        0x0000..=0x001f
            | 0x007f..=0x009f
            | 0x00ad
            | 0x061c
            | 0x115f
            | 0x1160
            | 0x180e
            | 0x200b..=0x200f
            | 0x2028
            | 0x2029
            | 0x202a..=0x202e
            | 0x2060..=0x2064
            | 0x2066..=0x2069
            | 0x3164
            | 0xfeff
            | 0xfff9..=0xfffb
            | 0xffa0
            | 0x1d173..=0x1d17a
    )
}

/// RFC 5321's ceiling: a 64-**octet** local part, `@`, and a 255-octet domain.
///
/// Measured in UTF-8 bytes, not characters. The two agree only on ASCII: a
/// 310-character CJK address is **935 octets** and would pass a character-count
/// check three times over, which is what an earlier version of this did.
const MAX_ADDRESS_OCTETS: usize = 320;

/// JavaScript's `String.prototype.trim` whitespace, which is not Rust's.
///
/// JS counts U+FEFF (the BOM) as whitespace and does not count U+0085 or U+180E;
/// Rust's `str::trim` is the reverse on the first two. The difference is
/// load-bearing here: a leading BOM is *cleaned* (what is left is a perfectly good
/// address), while a leading U+200B, which is not whitespace to either, is
/// refused by the invisibility guard. U+0085 stays untrimmed so the guard refuses
/// it, as it did in the JS.
fn is_js_whitespace(c: char) -> bool {
    matches!(
        c,
        '\u{0009}'..='\u{000d}'
            | '\u{0020}'
            | '\u{00a0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}'
            | '\u{feff}'
    )
}

fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_whitespace)
}

/// `decodeURIComponent`: `None` where JS throws.
///
/// A `%` not followed by two hex digits is an error, and so is a byte sequence
/// that is not valid UTF-8 once decoded.
fn decode_uri_component(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hi = bytes.get(i + 1).and_then(|b| (*b as char).to_digit(16))?;
            let lo = bytes.get(i + 2).and_then(|b| (*b as char).to_digit(16))?;
            out.push((hi * 16 + lo) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The address inside a `mailto:` link, or `None` when it carries none, or when
/// what it carries is not safe to hand over as an address.
///
/// Copying `mailto:someone@example.com?subject=Hi` verbatim is technically the
/// link's address and is never what the user wanted: the point of the gesture is
/// to get an address into a To: field. Percent-decoded, because a `mailto:` in the
/// wild encodes the local part (`first%2Blast@example.com`).
///
/// **Rejected rather than repaired.** An address with a newline in it is not an
/// address with a typo. And rejecting is the clean answer here rather than merely
/// the safe one, because `None` makes the builder fall back to *Copy Link
/// Address*, which copies the engine's own still-encoded link URL, where a
/// smuggled `%0A` stays visibly `%0A` and inert. The user loses nothing but the
/// convenience.
///
/// A `mailto:?subject=x` has a recipient list of nothing, which is a real thing
/// pages emit for "compose a mail to yourself" widgets. That returns `None` too.
pub fn mailto_address(raw: &str) -> Option<String> {
    let url = url::Url::parse(raw).ok()?;
    if url.scheme() != "mailto" {
        return None;
    }
    // A malformed escape (`%zz`) cannot be decoded. The raw recipient list is
    // still closer to an address than the whole `mailto:` URL is, and it goes
    // through the same two checks below, so nothing skips the guard.
    let decoded = decode_uri_component(url.path());
    let address = js_trim(decoded.as_deref().unwrap_or(url.path()));
    if address.is_empty() || address.len() > MAX_ADDRESS_OCTETS {
        return None;
    }
    if address.chars().any(is_unsafe_in_address) {
        return None;
    }
    Some(address.to_owned())
}

/// Whether this link is one the shell will open in a pane: `http` or `https`.
///
/// Must never be wider than the shell's own navigation gate (`safeUrl`). The two
/// are independent scheme allow-lists with nothing but agreement between them; if
/// a later edit widens this one (adding `mailto:` is the natural wrong move), the
/// menu grows an *Open Link in New Tab* that the dispatch then refuses, a row that
/// silently does nothing.
pub fn is_openable_link(raw: &str) -> bool {
    url::Url::parse(raw).is_ok_and(|u| matches!(u.scheme(), "http" | "https"))
}

/// The kind of element under the pointer (`ContextMenuParams.mediaType`).
///
/// `canvas`, `file` and `plugin` carry no source URL, so they fall through to
/// the page menu; see [`context_menu_items`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MediaType {
    #[default]
    None,
    Image,
    Video,
    Audio,
    Canvas,
    File,
    Plugin,
}

impl MediaType {
    /// What *Copy … Address* is called for each kind of element that has one.
    ///
    /// The source URL is populated for images, audio and video, so all three get
    /// the item and the label names what the user right-clicked. `canvas`, `file`
    /// and `plugin` are the remaining values and carry no source URL, so they
    /// fall through to the page menu: a canvas has bytes the engine could copy,
    /// but nothing here can confirm what it reports for `hasImageContents`, so it
    /// is left alone rather than guessed at. (The JS used a prototype-free map so
    /// an outside string like `"toString"` could not resolve to a function; a
    /// closed enum removes that class of bug.)
    fn address_label(self) -> Option<&'static str> {
        match self {
            Self::Image => Some("Copy Image Address"),
            Self::Video => Some("Copy Video Address"),
            Self::Audio => Some("Copy Audio Address"),
            Self::None | Self::Canvas | Self::File | Self::Plugin => None,
        }
    }
}

/// `ContextMenuParams.editFlags`. Each flag is `Option<bool>`: `None` is "the
/// engine did not say", and the two polarities below treat it differently.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EditFlags {
    pub can_undo: Option<bool>,
    pub can_redo: Option<bool>,
    pub can_cut: Option<bool>,
    pub can_copy: Option<bool>,
    pub can_paste: Option<bool>,
    pub can_select_all: Option<bool>,
}

/// What the engine reports about the right-click. An empty string is "none", as
/// in the JS.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ContextMenuParams {
    pub link_url: String,
    pub src_url: String,
    pub media_type: MediaType,
    pub selection_text: String,
    pub is_editable: bool,
    /// `hasImageContents`; `None` reads as "has contents" (only an explicit
    /// `false` greys *Copy Image*).
    pub has_image_contents: Option<bool>,
    pub edit_flags: EditFlags,
}

/// What the pane can do right now, independent of where the click landed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MenuCaps {
    pub can_go_back: bool,
    pub can_go_forward: bool,
    /// Whether DevTools exists at all. Stated as a capability rather than
    /// hardcoded in the builder so this module stays a description of the menu
    /// rather than of the engine.
    pub can_inspect: bool,
}

/// Every id [`context_menu_items`] can emit.
///
/// The JS kept a separate `MENU_IDS` list and grepped the dispatch's source text
/// to keep the two in step. Here the id *is* the enum, [`MenuId::action`] is an
/// exhaustive `match`, and a new id that is not dispatched does not compile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MenuId {
    OpenLink,
    CopyLink,
    CopyEmail,
    CopyImage,
    CopyMediaAddress,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
    Back,
    Forward,
    Reload,
    Inspect,
}

/// `MENU_IDS`: every id, in the JS list's order.
pub const MENU_IDS: [MenuId; 15] = [
    MenuId::OpenLink,
    MenuId::CopyLink,
    MenuId::CopyEmail,
    MenuId::CopyImage,
    MenuId::CopyMediaAddress,
    MenuId::Undo,
    MenuId::Redo,
    MenuId::Cut,
    MenuId::Copy,
    MenuId::Paste,
    MenuId::SelectAll,
    MenuId::Back,
    MenuId::Forward,
    MenuId::Reload,
    MenuId::Inspect,
];

impl MenuId {
    /// The id's string spelling, identical to the Electron shell's.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OpenLink => "open-link",
            Self::CopyLink => "copy-link",
            Self::CopyEmail => "copy-email",
            Self::CopyImage => "copy-image",
            Self::CopyMediaAddress => "copy-media-address",
            Self::Undo => "undo",
            Self::Redo => "redo",
            Self::Cut => "cut",
            Self::Copy => "copy",
            Self::Paste => "paste",
            Self::SelectAll => "select-all",
            Self::Back => "back",
            Self::Forward => "forward",
            Self::Reload => "reload",
            Self::Inspect => "inspect",
        }
    }

    /// What choosing this item does.
    pub fn action(self) -> MenuAction {
        match self {
            Self::OpenLink => MenuAction::OpenLinkInNewTab,
            Self::CopyLink => MenuAction::CopyText(TextSource::LinkUrl),
            Self::CopyEmail => MenuAction::CopyText(TextSource::EmailAddress),
            Self::CopyImage => MenuAction::CopyImageBitmap,
            Self::CopyMediaAddress => MenuAction::CopyText(TextSource::SrcUrl),
            Self::Undo => MenuAction::Edit(EditCommand::Undo),
            Self::Redo => MenuAction::Edit(EditCommand::Redo),
            Self::Cut => MenuAction::Edit(EditCommand::Cut),
            Self::Copy => MenuAction::Edit(EditCommand::Copy),
            Self::Paste => MenuAction::Edit(EditCommand::Paste),
            Self::SelectAll => MenuAction::Edit(EditCommand::SelectAll),
            Self::Back => MenuAction::Navigate(NavCommand::Back),
            Self::Forward => MenuAction::Navigate(NavCommand::Forward),
            Self::Reload => MenuAction::Navigate(NavCommand::Reload),
            Self::Inspect => MenuAction::InspectElement,
        }
    }
}

/// Which captured string a copy item puts on the clipboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextSource {
    /// The link's raw URL. **Not** filtered by the navigation gate: this is text
    /// going to the clipboard, not a navigation, and a `tel:` or `sms:` is exactly
    /// the kind of link somebody right-clicks to copy.
    LinkUrl,
    /// [`mailto_address`] of the link, falling back to the raw link. The *same*
    /// derivation the builder ran, so the guard there is the only way this string
    /// reaches the clipboard. The fallback is unreachable by construction
    /// (`copy-email` is emitted only where it was already `Some`) and is
    /// belt-and-braces for a future caller.
    EmailAddress,
    /// The element's source URL: one id for an image, a video and an audio
    /// element, only the label differs.
    SrcUrl,
}

/// A page-editing command, sent to *this* pane's browser.
///
/// `Copy` is the engine's copy command, never the selection text written to the
/// clipboard by hand: the engine truncates the reported selection for a long
/// selection, so writing it would silently copy a prefix of what the user
/// highlighted, and the editing command also carries the selection's HTML flavour,
/// which is what pasting a link-bearing paragraph into a rich editor needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditCommand {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavCommand {
    Back,
    Forward,
    Reload,
}

/// What a menu item does, as data for the shell to perform.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuAction {
    /// Ask the host to open the link in a new tab on this pane's session: the
    /// same channel a `target=_blank` takes, so a middle-click, a `window.open`
    /// and this item all land in one place. The shell **re-validates** the URL
    /// with its navigation gate rather than trusting the menu, because the menu
    /// builder is not a trust boundary.
    OpenLinkInNewTab,
    /// Put text on the clipboard; see [`clipboard_text`].
    CopyText(TextSource),
    /// The image's *bytes* (a real bitmap, which is what pasting into a chat or a
    /// document wants), addressed by the right-click point captured when the menu
    /// was built.
    CopyImageBitmap,
    Edit(EditCommand),
    Navigate(NavCommand),
    /// **Open DevTools explicitly, and detached, before inspecting** (when none is
    /// open): inspect-element on its own opens whatever dock state the engine last
    /// saved, and a docked inspector inside an embedded view's own box is the
    /// failure the pane's DevTools button already avoids by detaching. Then
    /// inspect at the captured click point.
    InspectElement,
}

/// The string a [`MenuAction::CopyText`] puts on the clipboard, from the params
/// captured when the menu was built.
pub fn clipboard_text(source: TextSource, params: &ContextMenuParams) -> String {
    match source {
        TextSource::LinkUrl => params.link_url.clone(),
        TextSource::EmailAddress => {
            mailto_address(&params.link_url).unwrap_or_else(|| params.link_url.clone())
        }
        TextSource::SrcUrl => params.src_url.clone(),
    }
}

/// One selectable row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MenuItem {
    pub id: MenuId,
    pub label: &'static str,
    /// Greyed rather than absent where a menu's shape should stay fixed.
    pub enabled: bool,
}

/// A row or a divider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuEntry {
    Item(MenuItem),
    Separator,
}

impl MenuEntry {
    /// The item's id, or `None` for a separator.
    pub fn id(&self) -> Option<MenuId> {
        match self {
            Self::Item(item) => Some(item.id),
            Self::Separator => None,
        }
    }
}

fn item(id: MenuId, label: &'static str, enabled: bool) -> MenuEntry {
    MenuEntry::Item(MenuItem { id, label, enabled })
}

/// The menu for one `context-menu` event, as items and separators.
///
/// **The target wins; navigation is the fallback.** Chrome's page menu carries
/// Back/Forward/Reload and Chrome's *link* menu carries neither, and that is not
/// an oversight to correct: a menu raised on a link is answering "what about this
/// link", and four items you did not aim at push the one you did further from the
/// pointer. So the nav group appears only when nothing else was under the cursor.
///
/// **The rule has three named exceptions, and they are exceptions rather than
/// bugs.** A `canvas`, a `file` and a `plugin` target all *were* under the cursor
/// and still get the page menu, because none of them carries a source URL and so
/// there is no address item to offer. A canvas does have bytes the engine could
/// copy; whether it reports `hasImageContents` for one is not something that could
/// be observed while this was written, and an unverifiable branch is worse than a
/// named gap. The tests pin all three, so the fall-through is a decision the tests
/// hold rather than an accident.
///
/// `None` for either argument is tolerated (an unreadable report from the engine
/// must still yield a usable menu, never a right-click that raises none).
pub fn context_menu_items(
    params: Option<&ContextMenuParams>,
    caps: Option<&MenuCaps>,
) -> Vec<MenuEntry> {
    let default_params = ContextMenuParams::default();
    let p = params.unwrap_or(&default_params);
    let c = caps.copied().unwrap_or_default();
    let flags = p.edit_flags;
    let mut items: Vec<MenuEntry> = Vec::new();

    let link = !p.link_url.is_empty();
    let email = link && mailto_address(&p.link_url).is_some();
    let media_label = p
        .media_type
        .address_label()
        .filter(|_| !p.src_url.is_empty());
    let selection = !js_trim(&p.selection_text).is_empty();

    if link {
        if is_openable_link(&p.link_url) {
            items.push(item(MenuId::OpenLink, "Open Link in New Tab", true));
        }
        items.push(if email {
            item(MenuId::CopyEmail, "Copy Email Address", true)
        } else {
            item(MenuId::CopyLink, "Copy Link Address", true)
        });
    }

    if let Some(label) = media_label {
        if !items.is_empty() {
            items.push(MenuEntry::Separator);
        }
        // Only an image has bytes this menu can put on the clipboard: there is no
        // video equivalent. So audio and video get the address item alone.
        if p.media_type == MediaType::Image {
            // *Copy Image* and *Copy Image Address* are not the same question, and
            // the engine answers them separately. The source URL is an address,
            // which a broken `<img>` still has; `hasImageContents` is whether
            // there are decoded bytes. Copying the address of an image that failed
            // to load is useful (that is how you find out *what* failed), so only
            // the bitmap item is greyed.
            items.push(item(
                MenuId::CopyImage,
                "Copy Image",
                p.has_image_contents != Some(false),
            ));
        }
        items.push(item(MenuId::CopyMediaAddress, label, true));
    }

    if p.is_editable {
        if !items.is_empty() {
            items.push(MenuEntry::Separator);
        }
        // Greyed rather than absent, because a text field's menu is a fixed shape
        // everywhere else: an item that comes and goes with the selection makes
        // Paste land at a different height each time you open it. Undo/Redo are
        // part of that shape (Chrome, Safari and Firefox all open a text field's
        // menu with them), so leaving them out would have made the rule above
        // false.
        //
        // **Two polarities, and the difference is deliberate.** `== Some(true)`
        // means a missing flag reads as "the field cannot do this", which is the
        // safe direction for an action that changes the page. `!= Some(false)` on
        // Select All means it survives a report with no edit flags at all, because
        // selecting is harmless and an inert Select All is worse than an
        // optimistic one.
        items.push(item(MenuId::Undo, "Undo", flags.can_undo == Some(true)));
        items.push(item(MenuId::Redo, "Redo", flags.can_redo == Some(true)));
        items.push(MenuEntry::Separator);
        items.push(item(MenuId::Cut, "Cut", flags.can_cut == Some(true)));
        items.push(item(MenuId::Copy, "Copy", flags.can_copy == Some(true)));
        items.push(item(MenuId::Paste, "Paste", flags.can_paste == Some(true)));
        items.push(MenuEntry::Separator);
        items.push(item(
            MenuId::SelectAll,
            "Select All",
            flags.can_select_all != Some(false),
        ));
    } else if selection {
        if !items.is_empty() {
            items.push(MenuEntry::Separator);
        }
        // Enabled outright, not from `can_copy`: outside an editable field the
        // engine does not always populate the edit flags, and there is
        // demonstrably a selection (the selection text is what got us into this
        // branch). Whitespace is not a selection: a click between two words
        // reports a newline or a space, and *Copy* on it appears to do nothing.
        items.push(item(MenuId::Copy, "Copy", true));
    }

    if items.is_empty() {
        items.push(item(MenuId::Back, "Back", c.can_go_back));
        items.push(item(MenuId::Forward, "Forward", c.can_go_forward));
        items.push(item(MenuId::Reload, "Reload", true));
        items.push(MenuEntry::Separator);
        items.push(item(
            MenuId::SelectAll,
            "Select All",
            flags.can_select_all != Some(false),
        ));
    }

    if c.can_inspect {
        // No trailing separator without an item behind it: a menu whose last row
        // is a divider is a menu with a missing item.
        items.push(MenuEntry::Separator);
        items.push(item(MenuId::Inspect, "Inspect Element", true));
    }

    items
}

// ---------------------------------------------------------------------------
// Tests: ported from desktop/src/browserMenu.test.js
//
// 33 JS tests -> 31 here. Not portable, and why:
//   * "the drift gate would actually fail if a case went missing": a meta-test of
//     a source-text grep that no longer exists (the dispatch is an exhaustive
//     `match` on `MenuId`, checked by the compiler).
//   * "isOpenableLink never promises a link safeUrl will refuse": needs the
//     shell's `safe_url` (validate.rs, owned elsewhere); to be added there as a
//     cross-module test against `is_openable_link`.
// The sweep half of "every id the builder can emit is dispatched" is kept below.
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// Item ids in order, with separators as `"-"`, which is what the shape assertions read.
    fn shape(items: &[MenuEntry]) -> Vec<&'static str> {
        items
            .iter()
            .map(|e| match e {
                MenuEntry::Item(i) => i.id.as_str(),
                MenuEntry::Separator => "-",
            })
            .collect()
    }

    /// The row with this id, if any.
    fn row(items: &[MenuEntry], id: MenuId) -> Option<MenuItem> {
        items.iter().find_map(|e| match e {
            MenuEntry::Item(i) if i.id == id => Some(*i),
            _ => None,
        })
    }

    fn enabled(items: &[MenuEntry], id: MenuId) -> bool {
        row(items, id)
            .unwrap_or_else(|| panic!("no {id:?} row"))
            .enabled
    }

    const CAPS: MenuCaps = MenuCaps {
        can_go_back: false,
        can_go_forward: false,
        can_inspect: true,
    };

    const PAGE_MENU: [&str; 7] = [
        "back",
        "forward",
        "reload",
        "-",
        "select-all",
        "-",
        "inspect",
    ];

    fn menu(params: &ContextMenuParams) -> Vec<MenuEntry> {
        context_menu_items(Some(params), Some(&CAPS))
    }

    fn link(url: &str) -> ContextMenuParams {
        ContextMenuParams {
            link_url: url.into(),
            ..Default::default()
        }
    }

    fn media(kind: MediaType, src: &str) -> ContextMenuParams {
        ContextMenuParams {
            media_type: kind,
            src_url: src.into(),
            ..Default::default()
        }
    }

    fn editable(flags: EditFlags) -> ContextMenuParams {
        ContextMenuParams {
            is_editable: true,
            edit_flags: flags,
            ..Default::default()
        }
    }

    #[test]
    fn an_empty_page_offers_navigation_and_nothing_that_needs_a_target() {
        let params = ContextMenuParams {
            edit_flags: EditFlags {
                can_select_all: Some(true),
                ..Default::default()
            },
            ..Default::default()
        };
        let items = menu(&params);
        assert_eq!(shape(&items), PAGE_MENU);
        // Both disabled: a first page load has no history either way, and the items
        // are shown greyed rather than omitted so the menu keeps one shape.
        assert!(!enabled(&items, MenuId::Back));
        assert!(!enabled(&items, MenuId::Forward));
        assert!(enabled(&items, MenuId::Reload));
    }

    #[test]
    fn history_enables_the_items_it_exists_for() {
        let caps = MenuCaps {
            can_go_back: true,
            can_go_forward: true,
            ..CAPS
        };
        let items = context_menu_items(Some(&ContextMenuParams::default()), Some(&caps));
        assert!(enabled(&items, MenuId::Back));
        assert!(enabled(&items, MenuId::Forward));
    }

    #[test]
    fn an_http_link_offers_opening_and_copying_and_drops_the_nav_group() {
        // The target wins: a menu raised on a link answers about the link, so
        // Back/Forward/Reload are not in it: pushing the item you aimed at four rows
        // further from the pointer is the cost this rule avoids.
        let items = menu(&link("https://example.com/a?b=c#d"));
        assert_eq!(shape(&items), ["open-link", "copy-link", "-", "inspect"]);
    }

    #[test]
    fn a_mailto_link_copies_the_address_not_the_url_and_is_not_openable() {
        let items = menu(&link("mailto:someone@example.com?subject=Hi"));
        // No `open-link`: the shell refuses every non-http(s) scheme, so offering it
        // would be an item that does nothing.
        assert_eq!(shape(&items), ["copy-email", "-", "inspect"]);
    }

    #[test]
    fn a_mailto_with_no_recipient_falls_back_to_copying_the_link() {
        // Real pages emit this for "compose a message" widgets. A *Copy Email
        // Address* here would copy an empty string.
        let items = menu(&link("mailto:?subject=Feedback"));
        assert_eq!(shape(&items), ["copy-link", "-", "inspect"]);
    }

    #[test]
    fn a_tel_link_is_copyable_but_not_openable() {
        let items = menu(&link("tel:+41791234567"));
        assert_eq!(shape(&items), ["copy-link", "-", "inspect"]);
    }

    #[test]
    fn an_image_offers_its_bytes_and_its_address() {
        let params = ContextMenuParams {
            has_image_contents: Some(true),
            ..media(MediaType::Image, "https://example.com/logo.png")
        };
        let items = menu(&params);
        assert_eq!(
            shape(&items),
            ["copy-image", "copy-media-address", "-", "inspect"]
        );
        assert!(enabled(&items, MenuId::CopyImage));
    }

    #[test]
    fn an_image_that_failed_to_load_keeps_its_address_and_greys_its_bytes() {
        // How you find out *what* failed is by copying the address, so that item
        // stays live; there is nothing on the clipboard to put for the other one.
        let params = ContextMenuParams {
            has_image_contents: Some(false),
            ..media(MediaType::Image, "https://example.com/gone.png")
        };
        let items = menu(&params);
        assert_eq!(
            shape(&items),
            ["copy-image", "copy-media-address", "-", "inspect"]
        );
        assert!(!enabled(&items, MenuId::CopyImage));
        assert!(enabled(&items, MenuId::CopyMediaAddress));
    }

    #[test]
    fn a_linked_image_offers_both_groups_separated() {
        let params = ContextMenuParams {
            link_url: "https://example.com/article".into(),
            ..media(MediaType::Image, "https://example.com/hero.png")
        };
        assert_eq!(
            shape(&menu(&params)),
            [
                "open-link",
                "copy-link",
                "-",
                "copy-image",
                "copy-media-address",
                "-",
                "inspect"
            ]
        );
    }

    #[test]
    fn a_media_element_with_no_source_is_not_a_media_target() {
        // An `<img>` whose URL failed to resolve still reports `mediaType: "image"`;
        // with no source URL there is nothing for either item to act on.
        assert_eq!(shape(&menu(&media(MediaType::Image, ""))), PAGE_MENU);
        for kind in [MediaType::Video, MediaType::Audio] {
            assert_eq!(shape(&menu(&media(kind, ""))), PAGE_MENU, "{kind:?}");
        }
    }

    #[test]
    fn a_video_or_an_audio_element_offers_its_address_and_no_bitmap_item() {
        // There is no video equivalent of copying the bitmap, so only an image gets
        // the bytes item, but the engine populates the source URL for all three,
        // and "copy that address" was the stated use case. Before this, a
        // right-click on a `<video>` fell through to the *page* menu, which looks
        // like it worked and answers a question nobody asked.
        let video = menu(&media(MediaType::Video, "https://x/v.mp4"));
        assert_eq!(shape(&video), ["copy-media-address", "-", "inspect"]);
        assert_eq!(
            row(&video, MenuId::CopyMediaAddress).unwrap().label,
            "Copy Video Address"
        );

        let audio = menu(&media(MediaType::Audio, "https://x/a.mp3"));
        assert_eq!(shape(&audio), ["copy-media-address", "-", "inspect"]);
        assert_eq!(
            row(&audio, MenuId::CopyMediaAddress).unwrap().label,
            "Copy Audio Address"
        );
    }

    #[test]
    fn canvas_file_and_plugin_targets_fall_through_to_the_page_menu() {
        // Deliberate, not forgotten: none carries a source URL, and a canvas's
        // `hasImageContents` is not something this run could confirm. Even a
        // (spurious) source URL does not turn them into media targets.
        for kind in [MediaType::Canvas, MediaType::File, MediaType::Plugin] {
            assert_eq!(shape(&menu(&media(kind, ""))), PAGE_MENU, "{kind:?}");
            assert_eq!(
                shape(&menu(&media(kind, "https://x/y"))),
                PAGE_MENU,
                "{kind:?}"
            );
        }
    }

    #[test]
    fn a_selection_offers_copy_only() {
        let items = menu(&ContextMenuParams {
            selection_text: "the marked words".into(),
            ..Default::default()
        });
        assert_eq!(shape(&items), ["copy", "-", "inspect"]);
        assert!(enabled(&items, MenuId::Copy));
    }

    #[test]
    fn whitespace_is_not_a_selection() {
        // A click that lands between two words reports a selection of a newline or
        // a space. *Copy* on it is an item that appears to do nothing.
        let items = menu(&ContextMenuParams {
            selection_text: "  \n ".into(),
            ..Default::default()
        });
        assert_eq!(shape(&items), PAGE_MENU);
    }

    #[test]
    fn a_text_field_keeps_one_shape_greying_what_it_cannot_do() {
        let empty = menu(&editable(EditFlags {
            can_cut: Some(false),
            can_copy: Some(false),
            can_paste: Some(true),
            ..Default::default()
        }));
        assert_eq!(
            shape(&empty),
            [
                "undo",
                "redo",
                "-",
                "cut",
                "copy",
                "paste",
                "-",
                "select-all",
                "-",
                "inspect"
            ]
        );
        assert!(!enabled(&empty, MenuId::Cut));
        assert!(!enabled(&empty, MenuId::Copy));
        assert!(enabled(&empty, MenuId::Paste));

        let selected = menu(&ContextMenuParams {
            selection_text: "typed".into(),
            ..editable(EditFlags {
                can_cut: Some(true),
                can_copy: Some(true),
                can_paste: Some(true),
                ..Default::default()
            })
        });
        // Same rows, same order: only the enablement moves.
        assert_eq!(shape(&selected), shape(&empty));
        assert!(enabled(&selected, MenuId::Cut));
    }

    #[test]
    fn a_read_only_field_still_offers_copy_rather_than_cut() {
        // `readonly`/`disabled` inputs report `isEditable: false`, so they take the
        // selection branch and never show a Cut that the engine would refuse.
        let items = menu(&ContextMenuParams {
            is_editable: false,
            selection_text: "read only".into(),
            ..Default::default()
        });
        assert_eq!(shape(&items), ["copy", "-", "inspect"]);
    }

    #[test]
    fn a_link_inside_a_text_field_shows_the_link_items_above_the_edit_items() {
        let params = ContextMenuParams {
            link_url: "https://example.com/".into(),
            ..editable(EditFlags {
                can_cut: Some(true),
                can_copy: Some(true),
                can_paste: Some(true),
                ..Default::default()
            })
        };
        assert_eq!(
            shape(&menu(&params)),
            [
                "open-link",
                "copy-link",
                "-",
                "undo",
                "redo",
                "-",
                "cut",
                "copy",
                "paste",
                "-",
                "select-all",
                "-",
                "inspect"
            ]
        );
    }

    #[test]
    fn without_devtools_the_menu_ends_at_its_last_real_item() {
        // No trailing separator: a menu whose last row is a divider is a menu with a
        // missing item, and that is what a naive unconditional push would render.
        let no_inspect = MenuCaps::default();
        let selection = ContextMenuParams {
            selection_text: "x".into(),
            ..Default::default()
        };
        let items = context_menu_items(Some(&selection), Some(&no_inspect));
        assert_eq!(shape(&items), ["copy"]);
        let page = context_menu_items(Some(&ContextMenuParams::default()), Some(&no_inspect));
        assert_eq!(
            shape(&page),
            ["back", "forward", "reload", "-", "select-all"]
        );
    }

    #[test]
    fn no_params_at_all_still_produces_a_usable_menu() {
        // Defence in depth: the builder is handed the engine's report, and a shape
        // it did not expect must not fail inside a native event handler.
        let bare = ["back", "forward", "reload", "-", "select-all"];
        assert_eq!(
            shape(&context_menu_items(None, Some(&MenuCaps::default()))),
            bare
        );
        assert_eq!(shape(&context_menu_items(None, None)), bare);
    }

    #[test]
    fn mailto_address_decodes_the_local_part_and_drops_the_query() {
        assert_eq!(
            mailto_address("mailto:someone@example.com").as_deref(),
            Some("someone@example.com")
        );
        assert_eq!(
            mailto_address("mailto:someone@example.com?subject=Hi&body=There").as_deref(),
            Some("someone@example.com")
        );
        // A `+` alias is routinely percent-encoded in a `mailto:`, and the point of
        // the item is to get something pasteable into a To: field.
        assert_eq!(
            mailto_address("mailto:first%2Blast@example.com").as_deref(),
            Some("first+last@example.com")
        );
        assert_eq!(
            mailto_address("mailto:a@b.com,c@d.com").as_deref(),
            Some("a@b.com,c@d.com")
        );
    }

    #[test]
    fn mailto_address_refuses_everything_that_is_not_a_mailto_with_a_recipient() {
        for raw in [
            "mailto:",
            "mailto:?subject=x",
            "mailto:%20",
            "https://example.com/",
            "not a url",
            "",
        ] {
            assert_eq!(mailto_address(raw), None, "{raw:?}");
        }
    }

    #[test]
    fn mailto_address_survives_a_malformed_escape_rather_than_failing() {
        // `decodeURIComponent("%zz")` throws. Inside a menu handler that would be a
        // right-click that raises no menu at all.
        assert_eq!(
            mailto_address("mailto:a%zz@example.com").as_deref(),
            Some("a%zz@example.com")
        );
    }

    #[test]
    fn is_openable_link_allows_only_what_the_shell_will_navigate_to() {
        for raw in ["http://example.com/", "https://example.com/"] {
            assert!(is_openable_link(raw), "{raw}");
        }
        for raw in [
            "mailto:a@b.com",
            "tel:+41791234567",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "data:text/html,hi",
            "/relative",
            "",
        ] {
            assert!(!is_openable_link(raw), "{raw:?}");
        }
    }

    #[test]
    fn a_javascript_link_is_copyable_but_never_offered_for_opening() {
        // Copying is text into the clipboard, which is what every browser does here.
        // Opening is a navigation, and the scheme filter is the gate for those.
        let items = menu(&link("javascript:alert(1)"));
        assert_eq!(shape(&items), ["copy-link", "-", "inspect"]);
    }

    #[test]
    fn a_text_field_opens_with_undo_and_redo_greyed_to_the_fields_own_flags() {
        // Chrome, Safari and Firefox all lead a text field's menu with these, so the
        // "fixed shape" rule the module claims is only true if they are here.
        let items = menu(&editable(EditFlags {
            can_undo: Some(true),
            can_redo: Some(false),
            can_paste: Some(true),
            ..Default::default()
        }));
        assert!(enabled(&items, MenuId::Undo));
        assert!(!enabled(&items, MenuId::Redo));
        // A field with no flags at all greys both rather than offering an Undo that
        // would throw away the page's state on a guess.
        let bare = menu(&editable(EditFlags::default()));
        assert!(!enabled(&bare, MenuId::Undo));
        assert!(!enabled(&bare, MenuId::Redo));
        // Select All is the deliberate exception to that polarity: harmless, so it
        // survives a report carrying no edit flags.
        assert!(enabled(&bare, MenuId::SelectAll));
    }

    #[test]
    fn mailto_address_refuses_an_address_carrying_anything_invisible() {
        // All reproduced against the JS before the guard existed: a page can
        // pre-encode them, and percent-decoding is what unwraps them into the real
        // codepoint on its way to the clipboard.
        let cases = [
            ("mailto:a%0Ab@example.com", "interior newline"),
            ("mailto:a%0Db@example.com", "interior CR"),
            ("mailto:%E2%80%AEmoc.elpmaxe@a", "RTL override"),
            ("mailto:a%E2%80%8Bb@example.com", "zero-width space"),
            ("mailto:a%00b@example.com", "NUL"),
            ("mailto:a%C2%ADb@example.com", "soft hyphen"),
            ("mailto:a%EF%BB%BFb@example.com", "interior BOM"),
        ];
        for (raw, why) in cases {
            assert_eq!(mailto_address(raw), None, "{why}");
        }
    }

    #[test]
    fn trim_runs_before_the_guard_so_a_leading_bom_is_cleaned_rather_than_refused() {
        // Deliberate ordering, asserted because it is surprising: JS `trim()` counts
        // U+FEFF as whitespace, so a *leading* or trailing BOM is stripped and what
        // is left is a perfectly good address: refusing it would cost the user the
        // item for no gain. U+200B is **not** whitespace to `trim()`, so a leading
        // zero-width space is refused instead of cleaned. Interior is refused either
        // way, which is the case the guard exists for.
        assert_eq!(
            mailto_address("mailto:%EF%BB%BFa@example.com").as_deref(),
            Some("a@example.com")
        );
        assert_eq!(
            mailto_address("mailto:%20%20a@example.com").as_deref(),
            Some("a@example.com")
        );
        assert_eq!(mailto_address("mailto:%E2%80%8Ba@example.com"), None);
    }

    #[test]
    fn a_rejected_address_falls_back_to_copy_link_address_which_is_inert() {
        // The fallback is the point of rejecting rather than stripping: the user
        // still gets something, and what they get is the engine's own link URL
        // where the smuggled codepoint is still percent-encoded and therefore
        // visible.
        let items = menu(&link("mailto:a%0Ab@example.com"));
        assert_eq!(shape(&items), ["copy-link", "-", "inspect"]);
    }

    #[test]
    fn mailto_address_bounds_the_length_at_rfc_5321s_ceiling() {
        let local = "a".repeat(64);
        let domain = format!("{}.example.com", "b".repeat(59));
        let ok = format!("{local}@{domain}");
        assert_eq!(
            mailto_address(&format!("mailto:{ok}")).as_deref(),
            Some(ok.as_str())
        );
        assert_eq!(
            mailto_address(&format!("mailto:{}@example.com", "a".repeat(5000))),
            None
        );
        // Octets, not characters: 120 three-byte characters is 360 octets.
        let cjk = "\u{7530}".repeat(120);
        assert_eq!(mailto_address(&format!("mailto:{cjk}@example.jp")), None);
    }

    #[test]
    fn mailto_address_still_accepts_an_internationalised_address() {
        // The guard rejects invisibility, not non-ASCII: a printable-ASCII test
        // would have been wrong here, because SMTPUTF8 addresses are legal and
        // refusing one would be a bug of its own.
        assert_eq!(
            mailto_address("mailto:%C3%BCser@ex%C3%A4mple.de").as_deref(),
            Some("üser@exämple.de")
        );
        assert_eq!(
            mailto_address("mailto:%E7%94%B0%E4%B8%AD@example.jp").as_deref(),
            Some("田中@example.jp")
        );
    }

    #[test]
    fn every_id_the_builder_can_emit_is_a_menu_id_and_the_sweep_reaches_every_id() {
        // The drift gate's other half. In the JS this also grepped the dispatch's
        // source; here `MenuId::action` is an exhaustive match, so the dispatch
        // half is enforced by the compiler and what remains is that the sweep is
        // not vacuous: every branch of the builder is exercised and together they
        // emit exactly `MENU_IDS`.
        let flags = EditFlags {
            can_cut: Some(true),
            can_copy: Some(true),
            can_paste: Some(true),
            ..Default::default()
        };
        let every_shape = [
            ContextMenuParams::default(),
            link("https://example.com/"),
            link("mailto:a@b.com"),
            link("tel:+1"),
            media(MediaType::Image, "https://x/i.png"),
            media(MediaType::Video, "https://x/v.mp4"),
            media(MediaType::Audio, "https://x/a.mp3"),
            ContextMenuParams {
                selection_text: "x".into(),
                ..Default::default()
            },
            editable(flags),
        ];
        let mut seen = Vec::new();
        for params in &every_shape {
            for entry in menu(params) {
                if let Some(id) = entry.id() {
                    if !seen.contains(&id) {
                        seen.push(id);
                    }
                }
            }
        }
        for id in &seen {
            assert!(
                MENU_IDS.contains(id),
                "builder emits {id:?}, which is not in MENU_IDS"
            );
        }
        let names = |ids: &[MenuId]| {
            let mut v: Vec<&str> = ids.iter().map(|i| i.as_str()).collect();
            v.sort_unstable();
            v
        };
        assert_eq!(
            names(&seen),
            names(&MENU_IDS),
            "sweep did not cover every MENU_ID"
        );
    }

    // -- additions with no JS test (new Rust surface), kept small ------------

    #[test]
    fn every_item_maps_to_an_action_and_the_clipboard_text_follows_the_captured_params() {
        for id in MENU_IDS {
            // Exhaustiveness is the compiler's; this pins a few load-bearing ones.
            let _ = id.action();
        }
        assert_eq!(MenuId::Copy.action(), MenuAction::Edit(EditCommand::Copy));
        assert_eq!(MenuId::Inspect.action(), MenuAction::InspectElement);
        let params = ContextMenuParams {
            link_url: "mailto:someone@example.com?subject=Hi".into(),
            src_url: "https://x/i.png".into(),
            ..Default::default()
        };
        assert_eq!(
            clipboard_text(TextSource::EmailAddress, &params),
            "someone@example.com"
        );
        assert_eq!(
            clipboard_text(TextSource::LinkUrl, &params),
            params.link_url
        );
        assert_eq!(
            clipboard_text(TextSource::SrcUrl, &params),
            "https://x/i.png"
        );
        // The fallback when the address is not safe: the raw, still-encoded link.
        let bad = link("mailto:a%0Ab@example.com");
        assert_eq!(
            clipboard_text(TextSource::EmailAddress, &bad),
            "mailto:a%0Ab@example.com"
        );
    }
}
