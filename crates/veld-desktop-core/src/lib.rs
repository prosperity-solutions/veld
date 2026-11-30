//! The pure half of Veld Desktop's native shell (`crates/veld-desktop`).
//!
//! Everything here is policy and state with no GUI, no Chromium and no I/O beyond
//! the files the shell persists, ported from the Electron shell's testable
//! modules (`desktop/src/*.js`). It lives in its own crate — and in the root
//! workspace — because the app crate pulls GPUI and the Chromium Embedded
//! Framework, a download and a set of system libraries the CLI's build and
//! `cargo test --workspace` must not pay for. Keeping the rules here means
//! they are tested on every CI run, on every platform, without either.

pub mod accelerators;
pub mod base_background;
pub mod browser_menu;
pub mod browser_pane;
pub mod dock_badge;
pub mod drag_region;
pub mod focus_steal;
pub mod permissions;
pub mod safe_area;
pub mod session_links;
pub mod skew_notice;
pub mod tray_menu;
pub mod tray_visibility;
pub mod update_policy;
pub mod validate;
pub mod waiting_screen;
pub mod window_set;
pub mod window_state;
