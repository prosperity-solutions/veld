//! The operating-system-specific half of attaching CEF browsers to GPUI windows.
//!
//! Both implementations expose the same small surface (`Parent`,
//! `parent_from_window`, `content_size`, `child_window_info`, `set_child_frame`,
//! `detach_child`, `stop_app_loop`, `close_all_windows`, `prepare_process`, and for
//! browser panes `place_child`, `set_child_visible` and `set_child_radius`) so
//! nothing outside this directory is conditional on the OS.

#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
pub use mac::*;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::*;
