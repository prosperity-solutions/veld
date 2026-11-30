//! The CEF side of the bridge transports. Thin glue around `super`, which holds
//! every decision.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use cef::wrapper::message_router::{BrowserSideCallback, BrowserSideHandler, MessageRouterConfig};
use cef::*;
use serde_json::Value;

use super::{
    Call, Dispatch, Reply, Request as BridgeRequest, SyncCall, authorise, channels, parse_request,
    sync_name,
};
use crate::registry::{self, IdeBrowser};

/// The one table every window's browser answers from.
pub fn dispatch() -> &'static Arc<Dispatch> {
    static TABLE: OnceLock<Arc<Dispatch>> = OnceLock::new();
    TABLE.get_or_init(|| Arc::new(channels::default_dispatch()))
}

/// The router configuration. Browser and renderer side must be given the same
/// one (the names of the JS functions and the message names derive from it).
pub fn router_config() -> MessageRouterConfig {
    MessageRouterConfig::default()
}

/// Authorise and parse a `cefQuery`. `Err` carries the failure code and the
/// message the page's promise rejects with.
fn admit(
    browser: Option<Browser>,
    frame: Option<Frame>,
    request: &str,
) -> Result<(IdeBrowser, BridgeRequest), (i32, String)> {
    let (Some(browser), Some(frame)) = (browser, frame) else {
        return Err((400, "no browser".into()));
    };
    let frame_url = CefString::from(&frame.url()).to_string();
    let ide = authorise(
        registry::ide_browser(browser.identifier()),
        frame.is_main() == 1,
        &frame_url,
    )
    .map_err(|denied| {
        // Logged, not explained to the page: which check failed is information for
        // whoever is probing, not for the caller.
        eprintln!("[veld] bridge request refused ({denied:?}) from {frame_url}");
        (403, "forbidden".to_owned())
    })?;
    let req = parse_request(request).ok_or((400, "malformed request".to_owned()))?;
    Ok((ide, req))
}

/// The router's query handler: the `ipcMain.handle` of this shell.
pub struct BridgeHandler;

impl BrowserSideHandler for BridgeHandler {
    fn on_query_str(
        &self,
        browser: Option<Browser>,
        frame: Option<Frame>,
        _query_id: i64,
        request: &str,
        _persistent: bool,
        callback: Arc<Mutex<dyn BrowserSideCallback>>,
    ) -> bool {
        // Handled in every case: returning `false` would hand the query on to
        // other handlers (there are none) and then cancel it, which reads in the
        // page as an unexplained failure rather than the refusal it is.
        let (ide, req) = match admit(browser, frame, request) {
            Ok(admitted) => admitted,
            Err((code, message)) => {
                if let Ok(callback) = callback.lock() {
                    callback.failure(code, &message);
                }
                return true;
            }
        };
        // The answer, whenever it comes: a handler may hold this until a later
        // event (a drop waiting on its ack).
        let reply: Reply = Box::new(move |outcome| {
            if let Ok(callback) = callback.lock() {
                match outcome {
                    Ok(value) => callback.success_str(&value.to_string()),
                    Err(message) => callback.failure(500, &message),
                }
            }
        });
        let call = Call {
            window_id: ide.window_id,
            payload: &req.payload,
        };
        if let Err(reply) = dispatch().invoke_async(&req.channel, &call, reply) {
            // Electron's wording, which a page may match on.
            reply(Err(format!("No handler registered for '{}'", req.channel)));
        }
        true
    }
}

// ---------------------------------------------------------------------------
// Synchronous reads
// ---------------------------------------------------------------------------

// Serves a fixed JSON body. A resource handler's methods run off the UI thread,
// so everything it holds is shared and immutable apart from the read cursor.
wrap_resource_handler! {
    struct JsonResource {
        body: Arc<Vec<u8>>,
        cursor: Arc<AtomicUsize>,
    }

    impl ResourceHandler {
        fn open(
            &self,
            _request: Option<&mut Request>,
            handle_request: Option<&mut i32>,
            _callback: Option<&mut Callback>,
        ) -> i32 {
            // Handled synchronously: there is nothing to wait for.
            if let Some(handle) = handle_request {
                *handle = 1;
            }
            1
        }

        fn response_headers(
            &self,
            response: Option<&mut Response>,
            response_length: Option<&mut i64>,
            _redirect_url: Option<&mut CefString>,
        ) {
            if let Some(response) = response {
                response.set_status(200);
                response.set_status_text(Some(&CefString::from("OK")));
                response.set_mime_type(Some(&CefString::from("application/json")));
                // Shell state at this instant, never a thing to reuse: a cached
                // seed or zoom is exactly the staleness this transport exists to
                // avoid.
                response.set_header_by_name(
                    Some(&CefString::from("Cache-Control")),
                    Some(&CefString::from("no-store")),
                    1,
                );
            }
            if let Some(length) = response_length {
                *length = self.body.len() as i64;
            }
        }

        #[allow(clippy::not_unsafe_ptr_arg_deref)]
        fn read(
            &self,
            data_out: *mut u8,
            bytes_to_read: i32,
            bytes_read: Option<&mut i32>,
            _callback: Option<&mut ResourceReadCallback>,
        ) -> i32 {
            let Some(bytes_read) = bytes_read else { return 0 };
            let start = self.cursor.load(Ordering::Relaxed).min(self.body.len());
            let n = (self.body.len() - start).min(bytes_to_read.max(0) as usize);
            if n > 0 {
                // SAFETY: CEF hands `data_out` as a buffer of `bytes_to_read`
                // bytes, and `n <= bytes_to_read`; `start + n <= body.len()`.
                unsafe { std::ptr::copy_nonoverlapping(self.body.as_ptr().add(start), data_out, n) };
                self.cursor.store(start + n, Ordering::Relaxed);
            }
            *bytes_read = n as i32;
            i32::from(n > 0)
        }
    }
}

wrap_resource_request_handler! {
    struct SyncReadHandler {
        body: Arc<Vec<u8>>,
    }

    impl ResourceRequestHandler {
        fn resource_handler(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _request: Option<&mut Request>,
        ) -> Option<ResourceHandler> {
            Some(JsonResource::new(self.body.clone(), Arc::new(AtomicUsize::new(0))))
        }
    }
}

/// The handler for `request`, if it is a synchronous read `bridge.js` makes.
///
/// Intercepts **only** the main frame of a registered `/ide` browser, at the
/// daemon's origin, for a name in the table. Everything else returns `None` and
/// goes to the daemon as usual, so on any other page (or any other browser) the
/// path is just the daemon's 404.
pub fn sync_read_handler(
    browser: &Browser,
    frame: &Frame,
    request: &Request,
) -> Option<ResourceRequestHandler> {
    if frame.is_main() != 1 {
        return None;
    }
    let browser_id = browser.identifier();
    let ide = registry::ide_browser(browser_id)?;
    let url = CefString::from(&request.url()).to_string();
    let name = sync_name(&url, &ide.origin)?;
    let value = dispatch().sync_value(
        &name,
        &SyncCall {
            window_id: ide.window_id,
            browser_id,
        },
    )?;
    Some(SyncReadHandler::new(Arc::new(
        value.to_string().into_bytes(),
    )))
}

// ---------------------------------------------------------------------------
// Push
// ---------------------------------------------------------------------------

/// The process message the browser sends to push to a page.
pub const PUSH_MESSAGE: &str = "veld:push";

/// `webContents.send(channel, payload)`: tell the `/ide` page in `browser`.
///
/// A message to the renderer process, which hands it to the listeners
/// `bridge.js` registered in the main frame. A browser that is not a registered
/// `/ide` browser is never pushed to: it has no listeners, and the payload is
/// shell state.
pub fn push(browser: &Browser, channel: &str, payload: &Value) {
    if registry::ide_browser(browser.identifier()).is_none() {
        return;
    }
    let Some(frame) = browser.main_frame() else {
        return;
    };
    let Some(mut message) = process_message_create(Some(&CefString::from(PUSH_MESSAGE))) else {
        return;
    };
    let Some(args) = message.argument_list() else {
        return;
    };
    args.set_string(0, Some(&CefString::from(channel)));
    // No payload is the empty string, which `bridge.js` turns into `undefined`
    // (a nudge such as `veld:window:adopt`), as `webContents.send` with no
    // argument did.
    let body = if payload.is_null() {
        String::new()
    } else {
        payload.to_string()
    };
    args.set_string(1, Some(&CefString::from(body.as_str())));
    frame.send_process_message(ProcessId::RENDERER, Some(&mut message));
}
