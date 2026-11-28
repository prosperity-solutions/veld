//! The page Veld Desktop shows while the daemon is unreachable.
//!
//! GUI-free on purpose: the part worth testing here is which of three things a
//! person is told, and that is a decision over an elapsed time and a filesystem
//! probe, neither of which needs a renderer to evaluate. The Electron shell
//! produced an HTML string; this port produces the same page as structured data
//! ([`WaitingPage`]: a lead line, paragraphs with inline code spans, and
//! copyable commands) and the native app draws it itself.
//!
//! **Why there are three pages and not one.** The single page this replaces told
//! everybody the same thing ("install veld, then run setup") from the first
//! second the daemon did not answer. That is right exactly once, on a fresh
//! machine, and wrong in the case that actually happens most: veld updates,
//! restarts the daemon, the app reopens a second later, and a working install is
//! told to go and install itself. The instruction is not just noise there, it is
//! alarming, and a user who follows it re-runs an installer over a machine that
//! was mid-update.
//!
//! So the screen asks a question before it gives advice: is the veld CLI on this
//! machine at all?
//!
//!  - **No binary.** Nothing is coming. Say so at once, with the commands: this
//!    is the first-impression case the original screen was written for, and
//!    making it wait would be a regression. It keeps the old screen's `veld
//!    self doctor` line too, and that is not decoration: the probe only knows the
//!    three directories `install.sh` prefers, and `install.sh` will happily
//!    install elsewhere (`VELD_INSTALL_DIR`, or an existing veld found anywhere
//!    and updated in place). Somebody in that position reads "no binary" wrongly,
//!    so the page must still hand them the command that tells them the truth.
//!  - **A binary, and it has been seconds.** Something is starting, or something
//!    just restarted. Say that, name no commands, and wait.
//!  - **A binary, and it has been a minute.** Now it is a fault worth debugging,
//!    and the advice is different from the fresh-machine advice: the daemon agent
//!    may never have been installed (`veld self setup unprivileged`), or it is
//!    installed and unhealthy (`veld self doctor`). Neither of those is "install
//!    veld", which is the line that made the old screen wrong.

use std::io;
use std::path::Path;

/// How long a machine that *has* veld is given before the screen starts
/// diagnosing, in milliseconds.
///
/// Sized for the case it exists for rather than for impatience: a `veld self
/// update` restarts the daemon and the helper and then relaunches the app, and
/// the app can win that race by a wide margin. A minute is comfortably longer
/// than that sequence takes and still short enough that somebody staring at a
/// genuinely broken install is not left with a spinner and no next step.
pub const STALL_AFTER_MS: u64 = 60_000;

/// How often the daemon is probed again while the waiting page is up.
///
/// Escalation counts **attempts times this tick, not wall-clock time**: a
/// sleeping laptop must not jump straight to the stall page on wake.
pub const TICK_MS: u64 = 2000;

/// The commands, spelled out rather than linked, so they can be selected and
/// copied.
pub const INSTALL_COMMAND: &str = "curl -fsSL https://veld.oss.life.li/get | bash";
pub const SETUP_COMMAND: &str = "veld self setup unprivileged";
const DOCTOR_COMMAND: &str = "veld self doctor";

/// The wordmark drawn above every page: [`WORDMARK_TEXT`] followed by
/// [`WORDMARK_DOT`] in the accent colour.
pub const WORDMARK_TEXT: &str = "veld";
pub const WORDMARK_DOT: &str = ".";

/// Colours of the page (the design handoff's dark tokens), as `0xRRGGBB`.
pub mod colors {
    pub const BACKGROUND: u32 = 0x0d0e10;
    pub const TEXT: u32 = 0x98a0a9;
    /// The wordmark and the lead line.
    pub const LEAD: u32 = 0xe7e9ec;
    /// Secondary lines.
    pub const QUIET: u32 = 0x6b737c;
    pub const CODE_BACKGROUND: u32 = 0x1a1d21;
    pub const CODE_BORDER: u32 = 0x2a2e35;
    /// The wordmark dot's colour. The design token is OKLCH and has no hex
    /// literal in the source of truth, so the renderer converts it.
    pub const ACCENT_OKLCH: &str = "oklch(0.74 0.14 158)";
}

/// Which of the three pages to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitingStage {
    NotInstalled,
    Starting,
    Stalled,
}

/// The candidate locations of the veld CLI, in the order `install.sh` prefers
/// them, so the screen names the binary the installer last wrote.
///
/// Mirrors `cliCandidatePaths` in the update policy.
pub fn cli_candidate_paths(home: &str) -> [String; 3] {
    [
        "/usr/local/bin/veld".to_owned(),
        "/opt/homebrew/bin/veld".to_owned(),
        format!("{home}/.local/bin/veld"),
    ]
}

/// Whether `path` is a regular file with an execute bit set.
///
/// The production probe for [`installed_cli_path`]. Any I/O error (a missing or
/// unreadable directory) is an error the caller treats as "not an install".
#[cfg(unix)]
pub fn is_executable_file(path: &str) -> io::Result<bool> {
    use std::os::unix::fs::PermissionsExt;
    let meta = std::fs::metadata(Path::new(path))?;
    Ok(meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

/// Whether `path` is a regular file (there is no execute bit to test here).
#[cfg(not(unix))]
pub fn is_executable_file(path: &str) -> io::Result<bool> {
    Ok(std::fs::metadata(Path::new(path))?.is_file())
}

/// The veld CLI on this machine, or `None`.
///
/// Existence and the execute bit only, deliberately *not* the
/// `--version`-and-check-the-output probe the updater runs. The two are asking
/// different questions: the updater is about to *run* the thing it found and has
/// to know it is veld, whereas this only wants to know whether the user has an
/// install that could be starting up. Spawning three processes to render a
/// waiting screen would be the wrong trade, and the worst case here is a page
/// that says "you have veld" to somebody who has some other program called veld.
///
/// **This can say `None` about a machine that has veld.** `install.sh` honours
/// `VELD_INSTALL_DIR` and updates an existing binary wherever it finds one, so a
/// veld outside these three directories is legitimate and invisible here. That is
/// why the [`WaitingStage::NotInstalled`] page keeps a `veld self doctor` line
/// rather than only offering the installer: the failure mode of guessing wrong
/// has to be a redundant instruction, never a dead end.
///
/// `is_executable` is injected so this stays testable without a filesystem. A
/// probe that errors is skipped: an unreadable directory is not an install, and
/// it must keep the loop going rather than take down the one screen a user sees
/// when nothing else works.
pub fn installed_cli_path(
    home: &str,
    mut is_executable: impl FnMut(&str) -> io::Result<bool>,
) -> Option<String> {
    cli_candidate_paths(home)
        .into_iter()
        .find(|candidate| matches!(is_executable(candidate), Ok(true)))
}

/// Which of the three pages to show.
///
/// `cli_path` decides first and elapsed time only breaks the tie, which is the
/// ordering that matters: a machine with no veld gets its instructions
/// immediately, and the wait applies only to the machine that has something to
/// wait for. An empty path counts as none.
pub fn waiting_stage(cli_path: Option<&str>, elapsed_ms: u64) -> WaitingStage {
    waiting_stage_after(cli_path, elapsed_ms, STALL_AFTER_MS)
}

/// [`waiting_stage`] with an explicit stall threshold.
pub fn waiting_stage_after(
    cli_path: Option<&str>,
    elapsed_ms: u64,
    stall_after_ms: u64,
) -> WaitingStage {
    if cli_path.is_none_or(str::is_empty) {
        return WaitingStage::NotInstalled;
    }
    if elapsed_ms >= stall_after_ms {
        WaitingStage::Stalled
    } else {
        WaitingStage::Starting
    }
}

/// A run of text inside a paragraph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Span {
    Text(String),
    /// Inline monospace.
    Code(String),
}

/// How prominent a paragraph is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// The headline.
    Lead,
    Normal,
    Quiet,
}

/// One block of the page, in reading order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Paragraph {
        tone: Tone,
        spans: Vec<Span>,
    },
    /// A command the user is meant to select and copy: user-selectable text that
    /// is not part of the window's drag region.
    Command(String),
}

/// The content of one waiting page.
///
/// Spans carry raw text. The Electron page interpolated `cli_path` and the base
/// URL into markup and so had to escape them; a native renderer draws the text
/// as is, so there is nothing to escape and nothing to inject into.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitingPage {
    pub stage: WaitingStage,
    pub blocks: Vec<Block>,
}

impl WaitingPage {
    /// The page flattened to plain text, one block per line, for tests and for
    /// accessibility labels.
    pub fn plain_text(&self) -> String {
        self.blocks
            .iter()
            .map(|block| match block {
                Block::Paragraph { spans, .. } => spans
                    .iter()
                    .map(|span| match span {
                        Span::Text(t) | Span::Code(t) => t.as_str(),
                    })
                    .collect::<String>(),
                Block::Command(c) => c.clone(),
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Every command block, in order.
    pub fn commands(&self) -> Vec<&str> {
        self.blocks
            .iter()
            .filter_map(|b| match b {
                Block::Command(c) => Some(c.as_str()),
                Block::Paragraph { .. } => None,
            })
            .collect()
    }
}

fn text(tone: Tone, s: &str) -> Block {
    Block::Paragraph {
        tone,
        spans: vec![Span::Text(s.to_owned())],
    }
}

fn spans(tone: Tone, spans: Vec<Span>) -> Block {
    Block::Paragraph { tone, spans }
}

fn t(s: &str) -> Span {
    Span::Text(s.to_owned())
}

fn code(s: &str) -> Span {
    Span::Code(s.to_owned())
}

/// The content of the waiting page for `stage`.
///
/// `cli_path` and `base_url` only appear on the stall page; an empty `base_url`
/// is left out of the sentence rather than rendered as an empty code span.
pub fn waiting_page(stage: WaitingStage, cli_path: Option<&str>, base_url: &str) -> WaitingPage {
    let blocks = match stage {
        // No commands, and no "waiting for the daemon" framing either: the user does
        // not have a daemon problem yet, they have an app that opened early. Naming
        // the update is what makes the sentence land, because that is what they
        // just did.
        WaitingStage::Starting => vec![
            text(Tone::Lead, "Starting Veld…"),
            text(
                Tone::Normal,
                "If you just updated, the daemon is restarting. This takes a moment.",
            ),
            text(Tone::Quiet, "Hang tight — the window opens by itself."),
        ],
        // The fault page. Both commands are here because the two failures look
        // identical from the app's side: an install that never ran setup has no
        // daemon agent, and one that did has an agent that is not answering.
        // The CLI found here can be older than this app (a .dmg install, an app-only
        // update), and a pre-17 CLI answers `veld self …` with clap's bare
        // "unrecognized subcommand" (no crumb), so the old spelling is named too
        // (#423). Not on the other pages: those are a fresh install, which is new.
        WaitingStage::Stalled => {
            let mut blocks = vec![text(Tone::Lead, "The veld daemon still isn't answering.")];
            if let Some(path) = cli_path.filter(|p| !p.is_empty()) {
                let mut s = vec![
                    t("veld is installed at "),
                    code(path),
                    t(", but nothing is answering"),
                ];
                if !base_url.is_empty() {
                    s.push(t(" at "));
                    s.push(code(base_url));
                }
                s.push(t("."));
                blocks.push(spans(Tone::Normal, s));
            }
            blocks.extend([
                text(
                    Tone::Normal,
                    "If you've never run setup, this is the step that installs the daemon agent:",
                ),
                Block::Command(SETUP_COMMAND.to_owned()),
                text(Tone::Normal, "Otherwise, this says what's wrong:"),
                Block::Command(DOCTOR_COMMAND.to_owned()),
                // pre-#423: the old spelling, on purpose.
                spans(
                    Tone::Quiet,
                    vec![
                        t("On a veld older than 17, leave out "),
                        code("self"),
                        t(": "),
                        code("veld setup unprivileged"),
                        t(", "),
                        code("veld doctor"),
                        t("."),
                    ],
                ),
                text(Tone::Quiet, "Still retrying automatically."),
            ]);
            blocks
        }
        WaitingStage::NotInstalled => vec![
            text(Tone::Lead, "Waiting for the veld daemon…"),
            text(
                Tone::Normal,
                "On a fresh machine, install veld and set it up — no sudo needed:",
            ),
            Block::Command(INSTALL_COMMAND.to_owned()),
            Block::Command(SETUP_COMMAND.to_owned()),
            spans(
                Tone::Normal,
                vec![
                    t("Already have veld somewhere else? "),
                    code(DOCTOR_COMMAND),
                    t(" says what's wrong."),
                ],
            ),
            text(Tone::Quiet, "Retrying automatically."),
        ],
    };
    WaitingPage { stage, blocks }
}

/// Text into HTML: `&`, `<`, `>` and `"`, exactly the four `esc` in
/// `desktop/src/waitingScreen.js` escapes (not `'`, which neither side needs
/// inside the contexts the page puts text in).
fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

/// The part of the page before the body: doctype, favicon, styles and the
/// wordmark. Byte for byte what `waitingHtml` writes.
///
/// The `-webkit-app-region:drag` on `body` is what lets a window with no title
/// bar be moved by its waiting page; `code.cmd` opts out so the commands can be
/// selected and copied. Both only mean anything to a shell that honours
/// draggable regions.
const HTML_HEAD: &str = r#"<!doctype html><html><head><meta charset="utf-8"><title>Veld</title>
<link rel="icon" href="data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 48 48'><path d='M40 0H8C3.58 0 0 3.58 0 8V40C0 44.42 3.58 48 8 48H40C44.42 48 48 44.42 48 40V8C48 3.58 44.42 0 40 0Z' fill='%230A0A0B'/><path d='M21.2 36L12 12H16.4L23.7 31.8H23.8L31.1 12H35.5L26.3 36H21.2Z' fill='white'/><path d='M32.5 37C33.8807 37 35 35.8807 35 34.5C35 33.1193 33.8807 32 32.5 32C31.1193 32 30 33.1193 30 34.5C30 35.8807 31.1193 37 32.5 37Z' fill='%23C4F56A'/></svg>">
<style>
  body{margin:0;height:100vh;display:flex;flex-direction:column;align-items:center;justify-content:center;gap:14px;
       background:#0d0e10;color:#98a0a9;font:13px/1.6 system-ui,sans-serif;-webkit-app-region:drag}
  .wm{font-weight:700;font-size:22px;color:#e7e9ec}.wm i{color:oklch(0.74 0.14 158);font-style:normal}
  code{font-family:ui-monospace,monospace;background:#1a1d21;border:1px solid #2a2e35;border-radius:6px;padding:2px 7px}
  code.cmd{-webkit-user-select:text;user-select:text;-webkit-app-region:no-drag;color:#e7e9ec}
  p{max-width:420px;text-align:center;margin:0}
  p.lead{color:#e7e9ec}
  p.quiet{color:#6b737c}
</style></head><body>
  <div class="wm">veld<i>.</i></div>"#;

/// The same page as [`waiting_page`], as the self-contained HTML document the
/// Electron shell produced (`waitingHtml`), for the native shell to load as a
/// `data:` URL into its content browser.
///
/// **Reproduces the JS output byte for byte**, whitespace and one HTML comment
/// included (tests compare against output generated by the JS), so the two shells
/// show the same page and the Electron one can be retired without anyone having
/// to re-review the copy. It is rendered from the structured page rather than
/// written out a second time, so the wording has one source.
///
/// Two quirks of the JS are kept on purpose: the stall page leaves an empty,
/// two-space line where "veld is installed at …" would be when no CLI is known
/// (`${where}` interpolated to nothing), and the legacy-spelling paragraph is
/// followed by the `pre-#423` comment.
pub fn render_html(stage: WaitingStage, cli_path: Option<&str>, base_url: &str) -> String {
    let page = waiting_page(stage, cli_path, base_url);
    let mut out = String::from(HTML_HEAD);
    for (i, block) in page.blocks.iter().enumerate() {
        out.push_str("\n  ");
        match block {
            Block::Command(c) => {
                out.push_str(&format!(r#"<p><code class="cmd">{}</code></p>"#, esc(c)));
            }
            Block::Paragraph { tone, spans } => {
                let class = match tone {
                    Tone::Lead => r#" class="lead""#,
                    Tone::Quiet => r#" class="quiet""#,
                    Tone::Normal => "",
                };
                out.push_str(&format!("<p{class}>"));
                for span in spans {
                    match span {
                        Span::Text(t) => out.push_str(&esc(t)),
                        Span::Code(c) => out.push_str(&format!("<code>{}</code>", esc(c))),
                    }
                }
                out.push_str("</p>");
                let legacy_spelling = matches!(
                    spans.first(),
                    Some(Span::Text(t)) if t.starts_with("On a veld older than 17")
                );
                if legacy_spelling {
                    out.push_str("<!-- pre-#423: the old spelling, on purpose -->");
                }
            }
        }
        // `${where}` is a line of its own in the JS template and renders blank when
        // there is no CLI path.
        if i == 0 && stage == WaitingStage::Stalled && cli_path.is_none_or(str::is_empty) {
            out.push_str("\n  ");
        }
    }
    out.push_str("\n</body></html>");
    out
}

/// The retry loop's state: how many probes have failed, and what is on screen.
///
/// The shell owns the timer and the HTTP probe; this owns the decisions.
///
/// 1. When the first probe fails, build a tracker and show [`Self::page_to_show`].
/// 2. Every [`TICK_MS`], call [`Self::tick`], probe again, and if the daemon
///    still does not answer show [`Self::page_to_show`] again.
/// 3. Call [`Self::mark_shown`] only **after** the page actually loaded, so a
///    failed load is retried on the next tick rather than remembered as shown.
///
/// The "already showing this" check exists so an unchanged page is not reloaded
/// every two seconds, which would restart it and lose the user's text selection.
#[derive(Debug, Clone, Default)]
pub struct WaitingTracker {
    attempts: u32,
    shown: Option<WaitingPage>,
}

impl WaitingTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Elapsed time as the escalation sees it: attempts times the tick, never
    /// a wall clock.
    pub fn elapsed_ms(&self) -> u64 {
        u64::from(self.attempts) * TICK_MS
    }

    /// Record one more failed probe.
    pub fn tick(&mut self) {
        self.attempts += 1;
    }

    /// The page to put on screen now, or `None` when it is the one already there.
    pub fn page_to_show(&self, cli_path: Option<&str>, base_url: &str) -> Option<WaitingPage> {
        let stage = waiting_stage(cli_path, self.elapsed_ms());
        let page = waiting_page(stage, cli_path, base_url);
        (self.shown.as_ref() != Some(&page)).then_some(page)
    }

    /// Remember `page` as on screen, once its load has succeeded.
    pub fn mark_shown(&mut self, page: WaitingPage) {
        self.shown = Some(page);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: &str = "/Users/nobody";

    /// A probe that says yes to exactly the listed paths.
    fn has<'a>(paths: &'a [&'a str]) -> impl FnMut(&str) -> io::Result<bool> + 'a {
        move |p| Ok(paths.contains(&p))
    }

    fn lower(page: &WaitingPage) -> String {
        page.plain_text().to_lowercase()
    }

    #[test]
    fn a_machine_with_no_veld_is_told_how_to_get_it_immediately() {
        // The first-impression case the original screen was written for. Making it
        // wait would be a regression: nothing is starting, so there is nothing to
        // stay tuned for.
        assert_eq!(installed_cli_path(HOME, |_| Ok(false)), None);
        assert_eq!(waiting_stage(None, 0), WaitingStage::NotInstalled);
        assert_eq!(waiting_stage(None, 10 * 60_000), WaitingStage::NotInstalled);

        let page = waiting_page(WaitingStage::NotInstalled, None, "");
        let commands = page.commands();
        assert!(commands.contains(&INSTALL_COMMAND));
        assert!(commands.contains(&SETUP_COMMAND));
    }

    #[test]
    fn a_machine_that_has_veld_is_not_told_to_install_veld() {
        // The bug this module exists for: the app reopens a second after `veld self
        // update` restarted the daemon, and a working install is told to install
        // itself.
        let cli = "/opt/homebrew/bin/veld";
        assert_eq!(waiting_stage(Some(cli), 0), WaitingStage::Starting);
        assert_eq!(
            waiting_stage(Some(cli), STALL_AFTER_MS - 1),
            WaitingStage::Starting
        );

        let text = waiting_page(WaitingStage::Starting, Some(cli), "").plain_text();
        assert!(text.contains("Starting Veld"));
        assert!(text.contains("just updated"));
        assert!(!text.contains(INSTALL_COMMAND));
        assert!(!text.contains(SETUP_COMMAND));
        assert!(!text.contains("veld self doctor"));
    }

    #[test]
    fn a_minute_later_the_same_machine_gets_something_to_debug_with() {
        let cli = "/usr/local/bin/veld";
        assert_eq!(
            waiting_stage(Some(cli), STALL_AFTER_MS),
            WaitingStage::Stalled
        );

        let page = waiting_page(WaitingStage::Stalled, Some(cli), "http://127.0.0.1:19899");
        let text = page.plain_text();
        // Both commands, because the two failures are indistinguishable from here: an
        // install that never ran setup has no daemon agent, one that did has an
        // unhealthy one.
        assert!(text.contains(SETUP_COMMAND));
        assert!(text.contains("veld self doctor"));
        // The CLI found can predate the app, and a pre-17 one has no `self`.
        assert!(text.contains("veld setup unprivileged")); // pre-#423 spelling, on purpose
        assert!(text.contains(cli));
        assert!(text.contains("127.0.0.1:19899"));
        // Still never the installer: this machine demonstrably has veld.
        assert!(!text.contains(INSTALL_COMMAND));
    }

    #[test]
    fn the_stall_page_works_without_a_base_url_to_name() {
        let page = waiting_page(WaitingStage::Stalled, Some("/usr/local/bin/veld"), "");
        assert!(page.plain_text().contains("veld self doctor"));
        // The markup version asserted it never rendered an empty `at <code></code>`;
        // the structured equivalent is no empty code span and no dangling " at ".
        for block in &page.blocks {
            if let Block::Paragraph { spans, .. } = block {
                for span in spans {
                    assert_ne!(span, &Span::Code(String::new()));
                    assert_ne!(span, &Span::Text(" at ".to_owned()));
                }
            }
        }
    }

    #[test]
    fn the_cli_probe_follows_the_installers_own_order() {
        // Same order as `cli_candidate_paths`, which is the order `install.sh`
        // prefers, so the screen names the binary the installer last wrote.
        let local = format!("{HOME}/.local/bin/veld");
        assert_eq!(
            installed_cli_path(HOME, has(&["/opt/homebrew/bin/veld", &local])),
            Some("/opt/homebrew/bin/veld".to_owned())
        );
        assert_eq!(
            installed_cli_path(HOME, has(&[&local])),
            Some(local.clone())
        );
    }

    #[test]
    fn a_probe_that_throws_is_not_an_install() {
        // An unreadable directory must keep the loop going rather than take down the
        // one screen a user sees when nothing else works.
        let found = installed_cli_path(HOME, |p| {
            if p == "/usr/local/bin/veld" {
                return Err(io::Error::from(io::ErrorKind::PermissionDenied));
            }
            Ok(p == "/opt/homebrew/bin/veld")
        });
        assert_eq!(found, Some("/opt/homebrew/bin/veld".to_owned()));
    }

    #[test]
    fn a_path_is_carried_verbatim_rather_than_interpreted() {
        // The HTML version escaped `<script>` into `&lt;script&gt;`. There is no
        // markup here, so the equivalent guarantee is that a hostile path reaches the
        // renderer as one inert code span, byte for byte.
        let hostile = r#"/tmp/<script>alert("x")</script>/veld"#;
        let page = waiting_page(WaitingStage::Stalled, Some(hostile), "");
        let in_code = page.blocks.iter().any(|b| match b {
            Block::Paragraph { spans, .. } => spans.contains(&Span::Code(hostile.to_owned())),
            Block::Command(_) => false,
        });
        assert!(in_code);
        assert!(page.commands().iter().all(|c| !c.contains("<script>")));
    }

    #[test]
    fn every_page_carries_the_wordmark_and_says_it_is_still_trying() {
        // The wordmark is drawn by the renderer from the constants, not by a block.
        assert_eq!(format!("{WORDMARK_TEXT}{WORDMARK_DOT}"), "veld.");
        for stage in [
            WaitingStage::NotInstalled,
            WaitingStage::Starting,
            WaitingStage::Stalled,
        ] {
            let page = waiting_page(stage, Some("/usr/local/bin/veld"), "");
            assert!(!page.blocks.is_empty(), "{stage:?}");
            let text = lower(&page);
            assert!(
                text.contains("retrying") || text.contains("opens by itself"),
                "{stage:?}"
            );
        }
    }

    #[test]
    fn the_stage_follows_attempts_times_tick_and_stalls_at_the_thirtieth() {
        // Escalation counts attempts, not wall-clock time: a sleeping laptop must
        // not jump to the stall page on wake.
        let cli = Some("/usr/local/bin/veld");
        let mut tracker = WaitingTracker::new();
        assert_eq!(tracker.elapsed_ms(), 0);
        for _ in 0..29 {
            tracker.tick();
        }
        assert_eq!(tracker.elapsed_ms(), 58_000);
        assert_eq!(
            tracker.page_to_show(cli, "").unwrap().stage,
            WaitingStage::Starting
        );
        tracker.tick();
        assert_eq!(tracker.elapsed_ms(), STALL_AFTER_MS);
        assert_eq!(
            tracker.page_to_show(cli, "").unwrap().stage,
            WaitingStage::Stalled
        );
    }

    /// Output of `waitingHtml` in `desktop/src/waitingScreen.js`, written to disk by
    /// running the JS itself (see the fixtures directory). The native shell loads
    /// this HTML as a `data:` URL, so it has to be the same page.
    fn golden(name: &str) -> &'static str {
        match name {
            "starting" => include_str!("../tests/fixtures/waiting/starting.html"),
            "not-installed" => include_str!("../tests/fixtures/waiting/not-installed.html"),
            "stalled" => include_str!("../tests/fixtures/waiting/stalled.html"),
            "stalled-no-base" => include_str!("../tests/fixtures/waiting/stalled-no-base.html"),
            "stalled-no-cli" => include_str!("../tests/fixtures/waiting/stalled-no-cli.html"),
            "stalled-hostile" => include_str!("../tests/fixtures/waiting/stalled-hostile.html"),
            other => panic!("no fixture {other}"),
        }
    }

    #[test]
    fn the_html_is_the_electron_pages_html_byte_for_byte() {
        let base = "http://127.0.0.1:19899";
        assert_eq!(
            render_html(WaitingStage::Starting, Some("/usr/local/bin/veld"), base),
            golden("starting")
        );
        assert_eq!(
            render_html(WaitingStage::NotInstalled, None, base),
            golden("not-installed")
        );
        assert_eq!(
            render_html(WaitingStage::Stalled, Some("/opt/homebrew/bin/veld"), base),
            golden("stalled")
        );
        assert_eq!(
            render_html(WaitingStage::Stalled, Some("/opt/homebrew/bin/veld"), ""),
            golden("stalled-no-base")
        );
        // The blank `${where}` line: the quirk worth pinning.
        assert_eq!(
            render_html(WaitingStage::Stalled, None, base),
            golden("stalled-no-cli")
        );
        // And an empty path counts as none, like `cliPath ? … : ""`.
        assert_eq!(
            render_html(WaitingStage::Stalled, Some(""), base),
            golden("stalled-no-cli")
        );
        assert_eq!(
            render_html(
                WaitingStage::Stalled,
                Some(r#"/tmp/<script>alert("x")</script>/veld"#),
                "http://x/?a=1&b=\"<>",
            ),
            golden("stalled-hostile")
        );
    }

    #[test]
    fn a_hostile_path_never_reaches_the_markup_unescaped() {
        let html = render_html(
            WaitingStage::Stalled,
            Some(r#"/tmp/<script>alert("x")</script>/veld"#),
            "",
        );
        assert!(!html.contains("<script>"));
        assert!(html.contains("&lt;script&gt;"));
    }

    #[test]
    fn an_unchanged_page_is_not_reloaded_and_a_failed_load_is_retried() {
        let cli = Some("/usr/local/bin/veld");
        let mut tracker = WaitingTracker::new();
        let first = tracker.page_to_show(cli, "").expect("nothing shown yet");
        // The load failed, so it was never marked: the next tick offers it again.
        tracker.tick();
        let again = tracker.page_to_show(cli, "").expect("retried");
        assert_eq!(first, again);
        tracker.mark_shown(again);
        // Shown and unchanged: reloading would restart the page and lose the
        // user's text selection.
        tracker.tick();
        assert_eq!(tracker.page_to_show(cli, ""), None);
    }
}
