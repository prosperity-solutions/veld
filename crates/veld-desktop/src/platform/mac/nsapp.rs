//! Make GPUI's `NSApplication` the kind CEF requires, and take over quitting.
//!
//! Two things GPUI's AppKit classes do not do on their own, both found in the
//! spike that preceded this crate and both fatal if skipped:
//!
//!  1. **CefAppProtocol.** Chromium needs the application object to track whether
//!     it is inside `sendEvent:` (`isHandlingSendEvent`), through the
//!     `CrAppProtocol` / `CrAppControlProtocol` / `CefAppProtocol` protocols.
//!     Without them Chromium's own `NSApplication` assumptions assert. GPUI
//!     registers `GPUIApplication` (an `NSApplication` subclass) in a `#[ctor]`,
//!     so the methods and protocol conformances are added to that class at
//!     runtime, and `sharedApplication` is called on it once so that NSApp is
//!     already that class when `cef::initialize` looks. GPUI's own later call to
//!     `[GPUIApplication sharedApplication]` returns the same instance.
//!  2. **A quit that lets CEF shut down.** `terminate:` ends in `exit()`, and an
//!     exit without `cef::shutdown()` loses every browser's DOMStorage: the /ide
//!     layouts live in `localStorage`. `applicationShouldTerminate:` is added to
//!     GPUI's app delegate and answers `NSTerminateCancel`, turning every
//!     `terminate:` (the Dock's Quit, a logout, `cx.quit()`) into our quit
//!     sequence, which closes the browsers, returns from `Application::run` and
//!     shuts CEF down in `main`.
use std::ffi::{CStr, c_char, c_void};
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

type Id = *mut c_void;
type Sel = *const c_void;
type Class = *mut c_void;
type Imp = unsafe extern "C" fn();

#[link(name = "objc")]
unsafe extern "C" {
    fn objc_getClass(name: *const c_char) -> Class;
    fn objc_getProtocol(name: *const c_char) -> *mut c_void;
    fn objc_allocateProtocol(name: *const c_char) -> *mut c_void;
    fn objc_registerProtocol(p: *mut c_void);
    fn objc_msgSend();
    fn protocol_addProtocol(p: *mut c_void, adopted: *mut c_void);
    fn protocol_addMethodDescription(
        p: *mut c_void,
        sel: Sel,
        types: *const c_char,
        required: bool,
        instance: bool,
    );
    fn class_addProtocol(cls: Class, p: *mut c_void) -> bool;
    fn class_addMethod(cls: Class, sel: Sel, imp: Imp, types: *const c_char) -> bool;
    fn class_getInstanceMethod(cls: Class, sel: Sel) -> *mut c_void;
    fn method_getImplementation(m: *mut c_void) -> Imp;
    fn sel_registerName(name: *const c_char) -> Sel;
}

// BOOL is `bool` ('B') on arm64 and `signed char` ('c') on x86_64.
#[cfg(target_arch = "aarch64")]
const T_IS_HANDLING: &CStr = c"B@:";
#[cfg(target_arch = "aarch64")]
const T_SET_HANDLING: &CStr = c"v@:B";
#[cfg(not(target_arch = "aarch64"))]
const T_IS_HANDLING: &CStr = c"c@:";
#[cfg(not(target_arch = "aarch64"))]
const T_SET_HANDLING: &CStr = c"v@:c";

static HANDLING_SEND_EVENT: AtomicBool = AtomicBool::new(false);
static ORIG_SEND_EVENT: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

extern "C" fn is_handling_send_event(_this: Id, _sel: Sel) -> bool {
    HANDLING_SEND_EVENT.load(Ordering::Relaxed)
}

extern "C" fn set_handling_send_event(_this: Id, _sel: Sel, v: bool) {
    HANDLING_SEND_EVENT.store(v, Ordering::Relaxed);
}

/// Wraps NSApplication's `sendEvent:` so `isHandlingSendEvent` is true while an
/// event is dispatched, restoring the previous value after (it nests).
extern "C" fn send_event(this: Id, sel: Sel, event: Id) {
    let was = HANDLING_SEND_EVENT.swap(true, Ordering::Relaxed);
    let orig = ORIG_SEND_EVENT.load(Ordering::Relaxed);
    // SAFETY: `orig` is NSApplication's own `sendEvent:` IMP, stored by
    // `install` before this method was added to the class, with this signature.
    unsafe {
        let orig: extern "C" fn(Id, Sel, Id) = std::mem::transmute(orig);
        orig(this, sel, event);
    }
    HANDLING_SEND_EVENT.store(was, Ordering::Relaxed);
}

/// `applicationShouldTerminate:` returning `NSTerminateCancel` (0), after asking
/// the shell to quit properly.
extern "C" fn should_terminate(_this: Id, _sel: Sel, _sender: Id) -> usize {
    crate::commands::send(crate::commands::Command::Quit);
    0
}

/// Find the protocol `name` or declare it (the CEF framework declares them once
/// it is loaded, so this normally just finds them).
unsafe fn protocol(
    name: &CStr,
    adopts: Option<*mut c_void>,
    methods: &[(&CStr, &CStr)],
) -> *mut c_void {
    // SAFETY: straight ObjC runtime calls on valid C strings; a freshly allocated
    // protocol is only mutated before it is registered.
    unsafe {
        let existing = objc_getProtocol(name.as_ptr());
        if !existing.is_null() {
            return existing;
        }
        let p = objc_allocateProtocol(name.as_ptr());
        assert!(!p.is_null(), "objc_allocateProtocol({name:?}) failed");
        if let Some(a) = adopts {
            protocol_addProtocol(p, a);
        }
        for (sel, types) in methods {
            protocol_addMethodDescription(
                p,
                sel_registerName(sel.as_ptr()),
                types.as_ptr(),
                true,
                true,
            );
        }
        objc_registerProtocol(p);
        p
    }
}

/// Must run after the CEF framework is loaded (so existing protocol objects are
/// reused) and before `cef::initialize` and `gpui::Application::new().run()`.
pub fn install() {
    // SAFETY: ObjC runtime calls on classes and selectors that exist (asserted);
    // each added method has the signature its type encoding declares.
    unsafe {
        let cls = objc_getClass(c"GPUIApplication".as_ptr());
        assert!(
            !cls.is_null(),
            "GPUIApplication not registered: gpui's #[ctor] build_classes did not run"
        );

        let sel_send = sel_registerName(c"sendEvent:".as_ptr());
        // GPUIApplication declares no methods of its own, so this resolves to
        // NSApplication's IMP.
        let m = class_getInstanceMethod(cls, sel_send);
        assert!(!m.is_null());
        ORIG_SEND_EVENT.store(
            method_getImplementation(m) as *mut c_void,
            Ordering::Relaxed,
        );

        let imp = |f: *const ()| std::mem::transmute::<*const (), Imp>(f);
        assert!(class_addMethod(
            cls,
            sel_send,
            imp(send_event as *const ()),
            c"v@:@".as_ptr()
        ));
        let sel_is = sel_registerName(c"isHandlingSendEvent".as_ptr());
        assert!(class_addMethod(
            cls,
            sel_is,
            imp(is_handling_send_event as *const ()),
            T_IS_HANDLING.as_ptr()
        ));
        let sel_set = sel_registerName(c"setHandlingSendEvent:".as_ptr());
        assert!(class_addMethod(
            cls,
            sel_set,
            imp(set_handling_send_event as *const ()),
            T_SET_HANDLING.as_ptr()
        ));

        let cr = protocol(
            c"CrAppProtocol",
            None,
            &[(c"isHandlingSendEvent", T_IS_HANDLING)],
        );
        let ctl = protocol(
            c"CrAppControlProtocol",
            Some(cr),
            &[(c"setHandlingSendEvent:", T_SET_HANDLING)],
        );
        let cef = protocol(c"CefAppProtocol", Some(ctl), &[]);
        // `class_addProtocol` returns false if already conformed; that is fine.
        class_addProtocol(cls, cr);
        class_addProtocol(cls, ctl);
        class_addProtocol(cls, cef);

        // Intercept `terminate:` (see the module comment). The delegate is a
        // separate class GPUI registers in the same #[ctor]; it has no
        // `applicationShouldTerminate:` of its own, so adding one cannot clash.
        let delegate = objc_getClass(c"GPUIApplicationDelegate".as_ptr());
        assert!(
            !delegate.is_null(),
            "GPUIApplicationDelegate not registered"
        );
        assert!(class_addMethod(
            delegate,
            sel_registerName(c"applicationShouldTerminate:".as_ptr()),
            imp(should_terminate as *const ()),
            c"Q@:@".as_ptr(),
        ));

        // Instantiate NSApp now, as GPUIApplication.
        let f: unsafe extern "C" fn() = objc_msgSend;
        let f: unsafe extern "C" fn(Class, Sel) -> Id = std::mem::transmute(f);
        let app = f(cls, sel_registerName(c"sharedApplication".as_ptr()));
        assert!(!app.is_null());

        // Verify: NSApp is-a GPUIApplication and conforms to CefAppProtocol.
        let isk: unsafe extern "C" fn() = objc_msgSend;
        let isk: unsafe extern "C" fn(Id, Sel, Class) -> bool = std::mem::transmute(isk);
        assert!(isk(app, sel_registerName(c"isKindOfClass:".as_ptr()), cls));
        let conf: unsafe extern "C" fn() = objc_msgSend;
        let conf: unsafe extern "C" fn(Id, Sel, *mut c_void) -> bool = std::mem::transmute(conf);
        assert!(conf(
            app,
            sel_registerName(c"conformsToProtocol:".as_ptr()),
            cef
        ));
    }
}
