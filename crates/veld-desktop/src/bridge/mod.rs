//! The browser-process half of `window.veldDesktop`.
//!
//! Three transports carry the page's calls (the page side is `bridge.js`):
//!
//!  - **invoke** (`ipcRenderer.invoke`): `cefQuery`, routed by CEF's message
//!    router into [`cef::BridgeHandler`], which authorises the request and looks
//!    the channel up in a [`Dispatch`] table.
//!  - **sync reads** (`ipcRenderer.sendSync`): a synchronous XHR the browser
//!    process answers from shell state, see [`sync_value`] and `cef.rs`.
//!  - **push** (`webContents.send`): a process message the renderer hands to the
//!    listeners `bridge.js` registered, see [`cef::push`].
//!
//! **Everything that decides is in this file and is pure**: who may call
//! ([`authorise`]), what a channel is ([`Dispatch`]), what a synchronous read
//! answers ([`sync_value`]). The CEF glue is thin on purpose, because this is the
//! trust boundary of the app and the half that can be tested without a browser.

pub mod cef;
pub mod channels;

use std::collections::HashMap;

use serde_json::Value;
use url::Url;

use crate::registry::{self, IdeBrowser};

/// Where the synchronous reads are served. Under a prefix the daemon has no
/// reason to ever use, and answered only for registered `/ide` browsers, so on
/// any other browser (or any other page) it is the daemon's ordinary 404.
pub const SYNC_PREFIX: &str = "/__veld_desktop/sync/";

/// The origin of `url` as the JS `URL` class writes it, or `None` for an opaque
/// origin (`data:`, `about:blank`, `file:`).
///
/// Opaque is `None` rather than the string `"null"` because two opaque origins
/// are not the same origin, and a comparison of two `"null"`s would say they are:
/// the failure that matters here (a `data:` page passing as the daemon) must be
/// impossible to write.
pub fn origin_of(url: &str) -> Option<String> {
    let origin = Url::parse(url).ok()?.origin();
    origin.is_tuple().then(|| origin.ascii_serialization())
}

/// Why a bridge request was refused. Only ever logged and answered as a
/// failure; the page is told nothing about *which* check failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Denied {
    /// Not a browser the shell registered as `/ide`.
    UnknownBrowser,
    /// Not the main frame. A subframe (an iframe pane, an ad) never gets the
    /// bridge; the injection gate already withholds `cefQuery` from it, and this
    /// is the second lock on the same door.
    NotMainFrame,
    /// The frame is not at the daemon's origin: the browser was navigated away
    /// (a guard failure) or the page is some other site.
    WrongOrigin,
}

/// Authorise one request: the browser must be a registered `/ide` browser, the
/// request must come from its main frame, and that frame must be at the daemon's
/// origin. All three, every time, with no caching: a frame can navigate between
/// two requests.
///
/// Returns the registration, which carries the window the answer is about.
pub fn authorise(
    registered: Option<IdeBrowser>,
    is_main_frame: bool,
    frame_url: &str,
) -> Result<IdeBrowser, Denied> {
    let ide = registered.ok_or(Denied::UnknownBrowser)?;
    if !is_main_frame {
        return Err(Denied::NotMainFrame);
    }
    match origin_of(frame_url) {
        Some(origin) if origin == ide.origin => Ok(ide),
        _ => Err(Denied::WrongOrigin),
    }
}

/// One accepted `invoke`.
pub struct Call<'a> {
    /// The window of the browser that asked. From the registry, never from the
    /// payload: a page does not get to name a window.
    pub window_id: u64,
    pub payload: &'a Value,
}

/// A channel handler. `Err` rejects the page's promise; handlers answer bad
/// *input* with a value (`false`, `{opened:false,…}`) as the Electron ones did,
/// and keep `Err` for a shell fault.
pub type Handler = Box<dyn Fn(&Call<'_>) -> Result<Value, String> + Send + Sync>;

/// The answer to one `invoke`, given exactly once.
///
/// **Not `Send`**, on purpose: a handler that cannot answer yet (a drop waiting
/// two seconds for the receiving window's ack) parks it until a later UI-thread
/// event, and nothing about an answer may leave that thread.
pub type Reply = Box<dyn FnOnce(Result<Value, String>)>;

/// A channel handler that answers when it is ready rather than when it returns.
pub type AsyncHandler = Box<dyn Fn(&Call<'_>, Reply) + Send + Sync>;

/// One synchronous read.
pub struct SyncCall {
    pub window_id: u64,
    pub browser_id: i32,
}

/// A synchronous read; `None` answers 404.
pub type SyncHandler = Box<dyn Fn(&SyncCall) -> Option<Value> + Send + Sync>;

/// The channel table: the one place that says what a page can reach.
///
/// Keyed by the exact channel name. A name that is not here is refused, so the
/// table, not the page, is the list of capabilities (the property the Electron
/// preload got from `ipcMain.handle` only knowing what was registered).
#[derive(Default)]
pub struct Dispatch {
    invoke: HashMap<&'static str, Handler>,
    deferred: HashMap<&'static str, AsyncHandler>,
    sync: HashMap<&'static str, SyncHandler>,
}

impl Dispatch {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register (or replace) an `invoke` handler. Replacing is how a later
    /// builder swaps a documented stub for a real handler without touching the
    /// transport.
    pub fn register(
        &mut self,
        channel: &'static str,
        handler: impl Fn(&Call<'_>) -> Result<Value, String> + Send + Sync + 'static,
    ) {
        self.deferred.remove(channel);
        self.invoke.insert(channel, Box::new(handler));
    }

    /// Register (or replace) a channel whose answer may come later than the
    /// handler returns. The handler owns the [`Reply`] and must give it exactly one
    /// answer; one that never does leaves the page's promise pending for good.
    pub fn register_async(
        &mut self,
        channel: &'static str,
        handler: impl Fn(&Call<'_>, Reply) + Send + Sync + 'static,
    ) {
        self.invoke.remove(channel);
        self.deferred.insert(channel, Box::new(handler));
    }

    /// Register (or replace) a synchronous read.
    pub fn register_sync(
        &mut self,
        name: &'static str,
        handler: impl Fn(&SyncCall) -> Option<Value> + Send + Sync + 'static,
    ) {
        self.sync.insert(name, Box::new(handler));
    }

    /// Run a plain `channel`, or `None` if it is not in the table (or is a
    /// deferred one, which can only be run through [`Dispatch::invoke_async`]).
    pub fn invoke(&self, channel: &str, call: &Call<'_>) -> Option<Result<Value, String>> {
        self.invoke.get(channel).map(|handler| handler(call))
    }

    /// Run any `channel`, answering through `reply`. Hands the reply back when the
    /// channel is not in the table, so the caller can fail it.
    pub fn invoke_async(&self, channel: &str, call: &Call<'_>, reply: Reply) -> Result<(), Reply> {
        if let Some(handler) = self.deferred.get(channel) {
            handler(call, reply);
            return Ok(());
        }
        match self.invoke.get(channel) {
            Some(handler) => {
                reply(handler(call));
                Ok(())
            }
            None => Err(reply),
        }
    }

    /// Answer a synchronous read, or `None` for an unknown name or a handler that
    /// has nothing to say.
    pub fn sync_value(&self, name: &str, call: &SyncCall) -> Option<Value> {
        self.sync.get(name).and_then(|handler| handler(call))
    }

    /// Every registered `invoke` channel, sorted. For tests and diagnostics.
    pub fn channels(&self) -> Vec<&'static str> {
        let mut names: Vec<_> = self
            .invoke
            .keys()
            .chain(self.deferred.keys())
            .copied()
            .collect();
        names.sort_unstable();
        names
    }
}

/// The request `bridge.js` sends through `cefQuery`.
#[derive(Debug, PartialEq)]
pub struct Request {
    pub channel: String,
    pub payload: Value,
}

/// Parse a `cefQuery` request body. Anything that is not `{channel: string,
/// payload?: any}` is rejected; extra keys are ignored.
pub fn parse_request(raw: &str) -> Option<Request> {
    let mut value: Value = serde_json::from_str(raw).ok()?;
    let channel = value.get("channel")?.as_str()?.to_owned();
    let payload = value
        .get_mut("payload")
        .map(Value::take)
        .unwrap_or(Value::Null);
    Some(Request { channel, payload })
}

/// The window id a registered browser is in, for callers that only have the id.
pub fn window_of(browser_id: i32) -> Option<u64> {
    registry::ide_browser(browser_id).map(|b| b.window_id)
}

/// If `url` is a synchronous-read request for the daemon's origin, its name.
///
/// The origin is compared as well as the path: the XHR the bridge makes is
/// same-origin by construction, so a request for this path at any other origin
/// is not from the bridge. The name is one plain segment; `Url` has already
/// resolved any `..`, so a path trick cannot reach a name it should not.
pub fn sync_name(url: &str, daemon_origin: &str) -> Option<String> {
    if origin_of(url).as_deref() != Some(daemon_origin) {
        return None;
    }
    let parsed = Url::parse(url).ok()?;
    let name = parsed.path().strip_prefix(SYNC_PREFIX)?;
    (!name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        .then(|| name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ORIGIN: &str = "http://127.0.0.1:19899";

    fn ide() -> IdeBrowser {
        IdeBrowser {
            window_id: 3,
            origin: ORIGIN.into(),
        }
    }

    #[test]
    fn origins_compare_the_way_the_js_url_class_does() {
        assert_eq!(
            origin_of("http://127.0.0.1:19899/ide?x=1").as_deref(),
            Some(ORIGIN)
        );
        // Default ports are dropped and hosts lowercased, like `new URL(...).origin`.
        assert_eq!(
            origin_of("HTTP://Example.com:80/a").as_deref(),
            Some("http://example.com")
        );
        // An opaque origin is None, so two of them can never compare equal.
        assert_eq!(origin_of("data:text/html,hi"), None);
        assert_eq!(origin_of("about:blank"), None);
        assert_eq!(origin_of("not a url"), None);
    }

    #[test]
    fn a_request_from_the_daemons_main_frame_is_authorised() {
        let got = authorise(
            Some(ide()),
            true,
            "http://127.0.0.1:19899/ide?shell=electron",
        );
        assert_eq!(got, Ok(ide()));
    }

    #[test]
    fn every_one_of_the_three_checks_refuses_on_its_own() {
        assert_eq!(
            authorise(None, true, "http://127.0.0.1:19899/ide"),
            Err(Denied::UnknownBrowser)
        );
        assert_eq!(
            authorise(Some(ide()), false, "http://127.0.0.1:19899/ide"),
            Err(Denied::NotMainFrame)
        );
        assert_eq!(
            authorise(Some(ide()), true, "http://127.0.0.1:19900/ide"),
            Err(Denied::WrongOrigin)
        );
        assert_eq!(
            authorise(Some(ide()), true, "https://127.0.0.1:19899/ide"),
            Err(Denied::WrongOrigin)
        );
        // The waiting page is a `data:` URL: it must not pass for the daemon.
        assert_eq!(
            authorise(Some(ide()), true, "data:text/html,<p>x</p>"),
            Err(Denied::WrongOrigin)
        );
        assert_eq!(authorise(Some(ide()), true, ""), Err(Denied::WrongOrigin));
    }

    #[test]
    fn a_lookalike_host_is_a_different_origin() {
        for url in [
            "http://127.0.0.1:19899.evil.test/ide",
            "http://127.0.0.1:19899@evil.test/ide",
            "http://evil.test/ide#http://127.0.0.1:19899",
        ] {
            assert_eq!(
                authorise(Some(ide()), true, url),
                Err(Denied::WrongOrigin),
                "{url}"
            );
        }
    }

    #[test]
    fn the_table_is_the_list_of_capabilities() {
        let mut d = Dispatch::new();
        d.register("veld:test:echo", |call| Ok(call.payload.clone()));
        let payload = json!({"a": 1});
        let call = Call {
            window_id: 1,
            payload: &payload,
        };
        assert_eq!(d.invoke("veld:test:echo", &call), Some(Ok(payload.clone())));
        assert!(d.invoke("veld:test:other", &call).is_none());
        // Replacing a handler is how a stub becomes real.
        d.register("veld:test:echo", |_| Ok(json!("replaced")));
        assert_eq!(
            d.invoke("veld:test:echo", &call),
            Some(Ok(json!("replaced")))
        );
    }

    #[test]
    fn a_deferred_channel_answers_when_it_is_ready() {
        use std::cell::RefCell;
        use std::rc::Rc;
        let mut d = Dispatch::new();
        d.register_async("veld:test:later", |call, reply| {
            // The handler may keep the reply; this one answers at once.
            reply(Ok(call.payload.clone()));
        });
        d.register("veld:test:now", |_| Ok(json!(1)));
        let payload = json!("p");
        let call = Call {
            window_id: 1,
            payload: &payload,
        };
        let got: Rc<RefCell<Vec<Result<Value, String>>>> = Rc::default();
        let sink = got.clone();
        let ran = d.invoke_async(
            "veld:test:later",
            &call,
            Box::new(move |r| sink.borrow_mut().push(r)),
        );
        assert!(ran.is_ok());
        let sink = got.clone();
        let ran = d.invoke_async(
            "veld:test:now",
            &call,
            Box::new(move |r| sink.borrow_mut().push(r)),
        );
        assert!(ran.is_ok());
        // A name that is not in the table hands the reply back to be failed.
        assert!(
            d.invoke_async("veld:test:none", &call, Box::new(|_| ()))
                .is_err()
        );
        assert_eq!(*got.borrow(), vec![Ok(json!("p")), Ok(json!(1))]);
        // A plain `invoke` does not run a deferred channel, but lists it.
        assert!(d.invoke("veld:test:later", &call).is_none());
        assert_eq!(d.channels(), ["veld:test:later", "veld:test:now"]);
    }

    #[test]
    fn requests_parse_strictly() {
        assert_eq!(
            parse_request(r#"{"channel":"veld:window:close","payload":null}"#),
            Some(Request {
                channel: "veld:window:close".into(),
                payload: Value::Null
            })
        );
        assert_eq!(
            parse_request(r#"{"channel":"c","payload":{"x":[1]}}"#)
                .unwrap()
                .payload,
            json!({"x": [1]})
        );
        // A missing payload is null, as `invoke(channel)` sends.
        assert_eq!(
            parse_request(r#"{"channel":"c"}"#).unwrap().payload,
            Value::Null
        );
        for bad in [
            "",
            "null",
            "[]",
            r#"{"payload":1}"#,
            r#"{"channel":7}"#,
            "{",
        ] {
            assert_eq!(parse_request(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_sync_request_names_itself_only_at_the_daemons_origin() {
        let u = |p: &str| format!("{ORIGIN}{SYNC_PREFIX}{p}");
        assert_eq!(sync_name(&u("seed"), ORIGIN).as_deref(), Some("seed"));
        assert_eq!(
            sync_name(&u("dragged-paths"), ORIGIN).as_deref(),
            Some("dragged-paths")
        );
        assert_eq!(
            sync_name(&format!("{}?x=1", u("zoom")), ORIGIN).as_deref(),
            Some("zoom")
        );
        assert_eq!(
            sync_name("http://evil.test/__veld_desktop/sync/seed", ORIGIN),
            None
        );
        assert_eq!(sync_name(&format!("{ORIGIN}/ide"), ORIGIN), None);
        // No path tricks: the name is one plain segment.
        assert_eq!(sync_name(&u("a/b"), ORIGIN), None);
        assert_eq!(sync_name(&u("../seed"), ORIGIN), None);
        assert_eq!(sync_name(&u(""), ORIGIN), None);
    }
}
