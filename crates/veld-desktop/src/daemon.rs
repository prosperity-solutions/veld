//! Talking to the daemon: where it is, whether it answers, and the URL of /ide.

use std::time::Duration;

use url::form_urlencoded;
use veld_desktop_core::window_state::WindowKind;

/// The installed daemon's address. The default talks to the daemon directly, so
/// the app needs no Caddy and no helper.
pub const DEFAULT_BASE_URL: &str = "http://127.0.0.1:19899";

/// The daemon's base URL: `VELD_DESKTOP_URL` (a developer pointing the shell at
/// the vite dev server or a dev daemon) or the default. Never normalised, as in
/// the Electron shell, so what is compared as an origin and what is loaded are
/// the same string.
pub fn base_url() -> String {
    std::env::var("VELD_DESKTOP_URL")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| DEFAULT_BASE_URL.to_owned())
}

/// What a window is opened to show.
#[derive(Debug, Clone, Default)]
pub struct AppUrlSpec {
    pub detached: bool,
    pub repo_root: Option<String>,
    pub worktree_id: Option<u64>,
    /// Open the settings dialog on load (set when `⌘,` had no window to send
    /// to). Grants nothing: settings are a daemon-side document either way.
    pub settings: bool,
}

impl AppUrlSpec {
    pub fn for_kind(kind: WindowKind) -> Self {
        Self {
            detached: kind == WindowKind::Detached,
            ..Self::default()
        }
    }
}

/// The `/ide` URL for a window.
///
/// **`shell=electron`, not `native`**, although this is not Electron: released
/// daemons only know that value, and the UI's frameless top bar keys off it
/// (`shell.ts`). The shell's real identity is `veldDesktop.shell`, which the
/// bridge sets to `"native"` and which nothing in the URL can forge.
///
/// `chrome=none` is in the URL (it only hides UI and grants nothing, so a forged
/// one in a browser tab is a page with no top bar). The layout slot and window
/// kind are not: they name live PTY sessions, so only the bridge may carry them.
pub fn app_url(base: &str, spec: &AppUrlSpec) -> String {
    let mut params = form_urlencoded::Serializer::new(String::new());
    params.append_pair("shell", "electron");
    if spec.detached {
        params.append_pair("chrome", "none");
    }
    if let Some(repo) = spec.repo_root.as_deref().filter(|r| !r.is_empty()) {
        params.append_pair("repo", repo);
    }
    if let Some(id) = spec.worktree_id.filter(|id| *id != 0) {
        params.append_pair("wt", &id.to_string());
    }
    if spec.settings {
        params.append_pair("settings", "1");
    }
    format!("{base}/ide?{}", params.finish())
}

/// Whether the daemon answers `/api/health` with a 2xx.
///
/// Blocking, so callers run it off the UI thread. The status line decides, not
/// the body: a daemon that answers 200 and is slow to flush its body must not
/// bounce a healthy app back to the waiting screen.
pub fn reachable(base: &str) -> bool {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(2))
        .build();
    match agent.get(&format!("{base}/api/health")).call() {
        Ok(response) => (200..300).contains(&response.status()),
        Err(_) => false,
    }
}

/// `GET {base}{path}` as JSON, or `None` on any failure (unreachable, non-2xx,
/// not JSON). Blocking, so callers run it off the UI thread. Every caller treats
/// "no answer" as "keep what you had", which is why the reason is not kept.
pub fn get_json(base: &str, path: &str) -> Option<serde_json::Value> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(2))
        .build();
    let response = agent.get(&format!("{base}{path}")).call().ok()?;
    serde_json::from_reader(response.into_reader()).ok()
}

/// `POST {base}{path}` with a JSON body, answered as `(status, body)`. `None` when
/// the daemon could not be reached at all. Carries the header the daemon's
/// state-changing routes require. Blocking.
pub fn post_json(base: &str, path: &str, body: &serde_json::Value) -> Option<(u16, String)> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(5))
        .build();
    let request = agent
        .post(&format!("{base}{path}"))
        .set("x-veld-request", "1")
        .set("content-type", "application/json");
    match request.send_string(&body.to_string()) {
        Ok(response) => {
            let status = response.status();
            Some((status, response.into_string().unwrap_or_default()))
        }
        // A 4xx or 5xx is an answer (the 404 of an unknown session is one).
        Err(ureq::Error::Status(status, response)) => {
            Some((status, response.into_string().unwrap_or_default()))
        }
        Err(_) => None,
    }
}

/// `encodeURIComponent`, for building the waiting page's `data:` URL the way the
/// Electron shell did. Everything but `A-Z a-z 0-9 - _ . ! ~ * ' ( )` is escaped.
pub fn encode_uri_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for byte in s.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' => out.push(byte as char),
            b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// A `data:` URL for an HTML page, as `loadURL` was given in the Electron shell.
pub fn html_data_url(html: &str) -> String {
    format!(
        "data:text/html;charset=utf-8,{}",
        encode_uri_component(html)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_main_window_url_is_the_one_released_daemons_know() {
        assert_eq!(
            app_url(DEFAULT_BASE_URL, &AppUrlSpec::default()),
            "http://127.0.0.1:19899/ide?shell=electron"
        );
    }

    #[test]
    fn a_detached_window_hides_chrome_and_a_selection_rides_the_query() {
        let spec = AppUrlSpec {
            detached: true,
            repo_root: Some("/Users/me/my repo".into()),
            worktree_id: Some(7),
            settings: true,
        };
        assert_eq!(
            app_url("http://localhost:5199", &spec),
            "http://localhost:5199/ide?shell=electron&chrome=none&repo=%2FUsers%2Fme%2Fmy+repo&wt=7&settings=1"
        );
    }

    #[test]
    fn an_empty_repo_or_a_zero_worktree_is_left_out() {
        let spec = AppUrlSpec {
            repo_root: Some(String::new()),
            worktree_id: Some(0),
            ..AppUrlSpec::default()
        };
        assert_eq!(app_url("http://h", &spec), "http://h/ide?shell=electron");
    }

    #[test]
    fn uri_components_match_encodeuricomponent() {
        // Reference values from `encodeURIComponent` in node.
        assert_eq!(
            encode_uri_component("abc XYZ-_.!~*'()"),
            "abc%20XYZ-_.!~*'()"
        );
        assert_eq!(
            encode_uri_component("<p>a&b=c;d/e?f#g</p>"),
            "%3Cp%3Ea%26b%3Dc%3Bd%2Fe%3Ff%23g%3C%2Fp%3E"
        );
        assert_eq!(
            encode_uri_component("Starting Veld…"),
            "Starting%20Veld%E2%80%A6"
        );
        assert_eq!(encode_uri_component("\n\"%"), "%0A%22%25");
    }

    #[test]
    fn nothing_listening_is_not_reachable() {
        // Port 1 is reserved and never open on a developer machine.
        assert!(!reachable("http://127.0.0.1:1"));
    }
}
