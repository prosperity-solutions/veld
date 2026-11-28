//! What an `/ide` browser may navigate to, open, and save.
//!
//! Pure decisions here, CEF handlers in `client.rs`. The bridge is only as safe
//! as the page that holds it: a browser that has been navigated to some other
//! site must not keep `window.veldDesktop`, and a link inside /ide must not
//! replace the app with a web page. Both are answered by the same rule, and the
//! bridge's origin check (`bridge::authorise`) is the second lock behind it.

use std::path::{Path, PathBuf};

use url::Url;

use crate::bridge::origin_of;

/// What to do with a main-frame navigation of an `/ide` browser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Let it happen.
    Allow,
    /// Cancel it. With a URL, hand that to the OS (the user's own browser or mail
    /// client) instead.
    Cancel { open_externally: Option<String> },
}

/// Judge a main-frame navigation.
///
/// Allowed: the daemon origin's `/ide` (what the shell loads, and what a reload
/// or the page's own `location.assign` reaches), and the exact URLs the shell
/// itself loaded (`shell_loaded`: the waiting page's `data:` URL, which has no
/// origin to compare). **Not** "anything on the daemon's origin" as Electron
/// allowed: the daemon serves more than /ide (its own dashboard, API
/// responses), and none of it should ever run with the bridge.
///
/// Fails closed: a target that does not parse is cancelled, never let through.
pub fn judge_navigation(target: &str, daemon_origin: &str, shell_loaded: &[String]) -> Verdict {
    if shell_loaded.iter().any(|allowed| allowed == target) {
        return Verdict::Allow;
    }
    if let Ok(url) = Url::parse(target)
        && origin_of(target).as_deref() == Some(daemon_origin)
        && (url.path() == "/ide" || url.path().starts_with("/ide/"))
    {
        return Verdict::Allow;
    }
    Verdict::Cancel {
        open_externally: external_url(target),
    }
}

/// `target` if it may be handed to the OS: `http`, `https` and `mailto` only.
///
/// A deliberate narrowing of Electron's `shell.openExternal(anything)`: a page
/// (or a link a page was handed) naming `file:`, `javascript:` or an
/// app-registered scheme should not get the OS to act on it.
pub fn external_url(target: &str) -> Option<String> {
    let url = Url::parse(target).ok()?;
    matches!(url.scheme(), "http" | "https" | "mailto").then(|| url.to_string())
}

/// Hand `url` to the OS. Detached and best-effort: the caller has already
/// cancelled the in-app navigation, and failing to open a link is not an error
/// the page can do anything about.
pub fn open_externally(url: &str) {
    #[cfg(target_os = "macos")]
    let program = "open";
    #[cfg(not(target_os = "macos"))]
    let program = "xdg-open";
    if let Err(err) = std::process::Command::new(program).arg(url).spawn() {
        eprintln!("[veld] cannot open {url} externally: {err}");
    }
}

/// Where to save a download: the directory, the server's suggested name reduced
/// to a plain file name, and a ` (n)` before the extension if that is taken.
///
/// The name is server-controlled, so only its last path component survives
/// (`../../.zshrc` saves as `.zshrc` *in the Downloads folder*, never above it),
/// and an empty or dot-only name becomes `download`. An existing file is never
/// overwritten.
pub fn download_target(dir: &Path, suggested: &str, exists: impl Fn(&Path) -> bool) -> PathBuf {
    let base = suggested
        .rsplit(['/', '\\'])
        .next()
        .map(str::trim)
        .filter(|n| !n.is_empty() && *n != "." && *n != "..")
        .unwrap_or("download");
    let first = dir.join(base);
    if !exists(&first) {
        return first;
    }
    let (stem, ext) = match base.rfind('.') {
        Some(dot) if dot > 0 => (&base[..dot], &base[dot..]),
        _ => (base, ""),
    };
    (1..)
        .map(|n| dir.join(format!("{stem} ({n}){ext}")))
        .find(|candidate| !exists(candidate))
        .expect("an unbounded range always yields a free name")
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORIGIN: &str = "http://127.0.0.1:19899";

    fn judge(target: &str) -> Verdict {
        judge_navigation(
            target,
            ORIGIN,
            &["data:text/html;charset=utf-8,waiting".to_owned()],
        )
    }

    #[test]
    fn the_ide_page_and_the_shells_own_pages_may_load() {
        assert_eq!(
            judge("http://127.0.0.1:19899/ide?shell=electron"),
            Verdict::Allow
        );
        assert_eq!(judge("http://127.0.0.1:19899/ide"), Verdict::Allow);
        assert_eq!(judge("http://127.0.0.1:19899/ide/"), Verdict::Allow);
        assert_eq!(
            judge("data:text/html;charset=utf-8,waiting"),
            Verdict::Allow
        );
    }

    #[test]
    fn nothing_else_on_the_daemon_may_carry_the_bridge() {
        for url in [
            "http://127.0.0.1:19899/",
            "http://127.0.0.1:19899/api/health",
            "http://127.0.0.1:19899/ideas",
            "http://127.0.0.1:19899/dashboard",
        ] {
            assert!(matches!(judge(url), Verdict::Cancel { .. }), "{url}");
        }
    }

    #[test]
    fn another_site_is_cancelled_and_opened_in_the_users_browser() {
        assert_eq!(
            judge("https://example.com/docs"),
            Verdict::Cancel {
                open_externally: Some("https://example.com/docs".into())
            }
        );
        assert_eq!(
            judge("mailto:a@example.com"),
            Verdict::Cancel {
                open_externally: Some("mailto:a@example.com".into())
            }
        );
    }

    #[test]
    fn other_schemes_are_cancelled_and_not_opened_at_all() {
        for url in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,<script>1</script>",
            "veld://session/abc",
            "",
            "not a url",
        ] {
            assert_eq!(
                judge(url),
                Verdict::Cancel {
                    open_externally: None
                },
                "{url:?}"
            );
        }
    }

    #[test]
    fn a_lookalike_origin_is_another_site() {
        assert!(matches!(
            judge("http://127.0.0.1.evil.test:19899/ide"),
            Verdict::Cancel {
                open_externally: Some(_)
            }
        ));
        assert!(matches!(
            judge("https://127.0.0.1:19899/ide"),
            Verdict::Cancel { .. }
        ));
    }

    #[test]
    fn download_names_are_kept_inside_the_downloads_folder() {
        let dir = Path::new("/home/u/Downloads");
        let free = |_: &Path| false;
        assert_eq!(
            download_target(dir, "report.pdf", free),
            dir.join("report.pdf")
        );
        assert_eq!(
            download_target(dir, "../../.zshrc", free),
            dir.join(".zshrc")
        );
        assert_eq!(download_target(dir, "a\\b\\c.txt", free), dir.join("c.txt"));
        for empty in ["", "   ", ".", "..", "a/"] {
            assert_eq!(
                download_target(dir, empty, free),
                dir.join("download"),
                "{empty:?}"
            );
        }
    }

    #[test]
    fn a_download_never_overwrites() {
        let dir = Path::new("/d");
        let taken =
            |p: &Path| [Path::new("/d/a.tar.gz"), Path::new("/d/a.tar (1).gz")].contains(&p);
        assert_eq!(
            download_target(dir, "a.tar.gz", taken),
            dir.join("a.tar (2).gz")
        );
        let dotfile = |p: &Path| p == Path::new("/d/.env");
        assert_eq!(download_target(dir, ".env", dotfile), dir.join(".env (1)"));
    }
}
