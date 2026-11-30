//! Veld's native desktop shell: GPUI windows around Chromium Embedded Framework
//! browsers, replacing the Electron shell.
//!
//! Two binaries share this library. `veld-desktop` is the browser process (GPUI
//! owns its main thread; CEF is pumped from it, see `pump`). `veld-desktop-helper`
//! is every CEF subprocess (renderer, GPU, ...); the renderer one is where the
//! page bridge is injected, which is why both build the same CEF `App`.

pub mod app;
pub mod bridge;
pub mod cef_host;
pub mod client;
pub mod commands;
pub mod daemon;
pub mod guard;
pub mod native;
pub mod panes;
pub mod platform;
pub mod pump;
pub mod registry;
pub mod render;
pub mod shell;
pub mod signals;
pub mod windows;

use std::path::PathBuf;
use std::sync::atomic::Ordering;

use cef::*;
use gpui::Application;

/// What the command line asked for.
struct Args {
    /// `--selftest [url]`: the URL to load instead of the daemon, if any given.
    selftest: Option<String>,
    /// `--selftest-pane <url>`: also create one browser pane on that page, through
    /// the same code path the bridge uses.
    selftest_pane: Option<String>,
}

fn parse_args() -> Args {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // The URL is the first non-flag argument; flags (`--use-mock-keychain`, ...)
    // are CEF's and may sit on either side of it.
    // The pane's URL is the value of its flag, so it is not mistaken for the
    // self-test's own page (the first other non-flag argument).
    let pane_at = args.iter().position(|a| a == "--selftest-pane");
    let selftest_pane = pane_at.and_then(|i| args.get(i + 1)).cloned();
    let selftest = args.iter().any(|a| a == "--selftest").then(|| {
        args.iter()
            .enumerate()
            .find(|(i, a)| !a.starts_with('-') && pane_at.is_none_or(|p| *i != p + 1))
            .map(|(_, a)| a.clone())
            .unwrap_or_else(|| "about:blank".to_owned())
    });
    Args {
        selftest,
        selftest_pane,
    }
}

/// Whether this binary runs from inside an app bundle, which is what "packaged"
/// means here: a packaged app owns the `main` layout slot and a persistent data
/// directory, a development run gets neither so it never touches the installed
/// app's state.
fn packaged() -> bool {
    std::env::current_exe()
        .map(|p| p.to_string_lossy().contains(".app/Contents/MacOS/"))
        .unwrap_or(false)
}

fn data_dir() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support/Veld Native")
    } else {
        home.join(".config/veld-native")
    }
}

/// The browser process's `main`. Returns the exit code.
pub fn run_browser_process() -> i32 {
    let args = parse_args();
    let selftest = args.selftest.is_some();
    cef_host::SELFTEST.store(selftest, Ordering::SeqCst);

    // The framework must be loaded before any `cef::` call.
    #[cfg(target_os = "macos")]
    let loader = {
        let loader = library_loader::LibraryLoader::new(
            &std::env::current_exe().expect("current_exe"),
            false,
        );
        assert!(loader.load(), "cannot load Chromium Embedded Framework");
        loader
    };
    let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);

    // NSApp has to conform to CefAppProtocol before CEF initialises and before GPUI
    // creates the application.
    platform::prepare_process();

    // Both queues exist before `initialize`: CEF may ask for pump work from any
    // thread before GPUI's executor runs, and the requests wait in them.
    let pump_requests = pump::install();
    let (command_tx, command_rx) = futures::channel::mpsc::unbounded();
    commands::install(command_tx);

    let cef_args = cef::args::Args::new();
    let mut app = cef_host::new_app();
    let code = execute_process(
        Some(cef_args.as_main_args()),
        Some(&mut app),
        std::ptr::null_mut(),
    );
    if code >= 0 {
        return code;
    }
    // Browser process only: from here on SIGTERM is a quit request, not a kill.
    signals::install();

    // A self-test must not touch, or be blocked by, a real profile.
    let temp_profile = (selftest || !packaged())
        .then(|| std::env::temp_dir().join(format!("veld-native-{}", std::process::id())));
    let root = temp_profile.clone().unwrap_or_else(data_dir);
    let _ = std::fs::create_dir_all(&root);

    let settings = Settings {
        // The shell, not CEF's own loop, drives the pump.
        external_message_pump: 1,
        // Chromium's sandbox is on everywhere. On Linux it is the user-namespace
        // sandbox; `VELD_DESKTOP_NO_SANDBOX=1` is the development-only escape hatch.
        #[cfg(target_os = "linux")]
        no_sandbox: i32::from(platform::no_sandbox()),
        #[cfg(not(target_os = "linux"))]
        no_sandbox: 0,
        // CEF re-executes this binary for its GPU/renderer/utility processes.
        #[cfg(target_os = "linux")]
        browser_subprocess_path: platform::browser_subprocess_path()
            .map(|p| p.to_string_lossy().as_ref().into())
            .unwrap_or_default(),
        root_cache_path: root.to_string_lossy().as_ref().into(),
        cache_path: root.to_string_lossy().as_ref().into(),
        log_file: root.join("cef.log").to_string_lossy().as_ref().into(),
        log_severity: LogSeverity::WARNING,
        ..Default::default()
    };
    let init = initialize(
        Some(cef_args.as_main_args()),
        Some(&settings),
        Some(&mut app),
        std::ptr::null_mut(),
    );
    if init != 1 {
        // 0 with no error is a second instance having handed its launch to the
        // first through CEF's process singleton: nothing to do here.
        return 0;
    }

    let base_url = daemon::base_url();
    let cfg = shell::Config {
        origin: bridge::origin_of(&base_url).unwrap_or_default(),
        base_url,
        slot_base: if packaged() {
            "main".to_owned()
        } else {
            format!("dev-{}", std::process::id())
        },
        // The self-test writes nothing: not even into its throwaway profile.
        state_file: (!selftest).then(|| root.join("windows.json")),
        packaged: packaged(),
        selftest: args.selftest,
        profile_root: root.clone(),
        selftest_pane: args.selftest_pane,
    };

    let application = Application::new();
    application.on_reopen(shell::reopen);
    // `veld://session/<id>`: the OS hands it over here, on a cold start before any
    // window exists (the app holds it until the first windows are open) and on a
    // warm one. Registering the scheme with the OS is the bundle's job, and a
    // development run never does it.
    application.on_open_urls(|urls| {
        for url in &urls {
            app::receive_link(url);
        }
    });
    application.run(move |cx| {
        shell::start(cx, cfg, pump_requests, command_rx);
    });

    // `Application::run` has returned because the quit sequence stopped the loop.
    platform::close_all_windows();
    let t0 = std::time::Instant::now();
    while t0.elapsed() < std::time::Duration::from_millis(500) {
        do_message_loop_work();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    shutdown();
    pump::mark_shut_down();
    if let Some(dir) = temp_profile {
        let _ = std::fs::remove_dir_all(dir);
    }
    #[cfg(target_os = "macos")]
    drop(loader);
    if selftest {
        println!("QUIT clean");
        if shell::SELFTEST_FAILED.load(Ordering::SeqCst) {
            return 1;
        }
    }
    0
}

/// A CEF subprocess's `main`. Returns never.
pub fn run_helper_process() {
    let args = cef::args::Args::new();
    #[cfg(target_os = "macos")]
    let _sandbox = {
        let mut sandbox = cef::sandbox::Sandbox::new();
        sandbox.initialize(args.as_main_args());
        sandbox
    };
    // The helper lives at X.app/Contents/Frameworks/<name> Helper*.app/Contents/MacOS;
    // `true` makes the loader look three levels up for the framework.
    #[cfg(target_os = "macos")]
    let loader = {
        let loader = library_loader::LibraryLoader::new(
            &std::env::current_exe().expect("current_exe"),
            true,
        );
        assert!(loader.load(), "cannot load Chromium Embedded Framework");
        loader
    };
    let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);

    let mut app = cef_host::new_app();
    let code = execute_process(
        Some(args.as_main_args()),
        Some(&mut app),
        std::ptr::null_mut(),
    );
    // Unloading the framework before a clean exit is pointless and has crashed.
    #[cfg(target_os = "macos")]
    std::mem::forget(loader);
    std::process::exit(code.max(0));
}
