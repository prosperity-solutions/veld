//! SIGTERM as a quit request.
//!
//! `veld self update` stops the running app with a polite Apple Event and then,
//! if that was not enough, SIGTERM (app spec R58). The default action would end
//! the process on the spot, skipping `cef::shutdown()` and with it the DOMStorage
//! flush that keeps the /ide layouts, and the `windows.json` write. So the signal
//! only raises a flag; the shell's 50 ms tick sees it and runs the same quit path
//! as Cmd+Q. Nothing else is safe to do in a handler: an atomic store is
//! async-signal-safe, taking a lock, allocating or touching GPUI is not.

use std::sync::atomic::{AtomicBool, Ordering};

static TERM_REQUESTED: AtomicBool = AtomicBool::new(false);

extern "C" fn on_term(_signal: libc::c_int) {
    TERM_REQUESTED.store(true, Ordering::SeqCst);
}

/// Route SIGTERM to the flag. Called once, from the browser process, before the
/// loop starts; the CEF subprocesses never call it and keep the default.
pub fn install() {
    // SAFETY: `sigaction` with a zeroed struct, an empty mask and a handler that
    // only performs an atomic store. SA_RESTART keeps interrupted syscalls in the
    // CEF and GPUI threads from surfacing as spurious errors.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = on_term as *const () as usize;
        action.sa_flags = libc::SA_RESTART;
        libc::sigemptyset(&mut action.sa_mask);
        libc::sigaction(libc::SIGTERM, &action, std::ptr::null_mut());
    }
}

/// Whether SIGTERM arrived since the last call. The flag clears, so one signal
/// is one quit request (the quit path is idempotent anyway).
pub fn take_term() -> bool {
    TERM_REQUESTED.swap(false, Ordering::SeqCst)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sigterm_sets_the_flag_instead_of_ending_the_process() {
        install();
        assert!(!take_term());
        // SAFETY: raising a signal at ourselves; the handler installed above
        // makes it harmless, which is exactly what is under test.
        unsafe { libc::raise(libc::SIGTERM) };
        assert!(take_term());
        assert!(!take_term(), "the flag clears once taken");
    }
}
