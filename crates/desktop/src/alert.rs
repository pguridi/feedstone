//! A question over the main window of macOS, where the safe answer is the default.
//!
//! The dialog plugin cannot do it with two buttons. The first one gets Return, and Escape works only
//! for a button that is called "Cancel" in English.
//!
//! The only file with `unsafe` code, for what AppKit takes without types: the window that Tauri gives
//! as a bare pointer, and what a button does.
#![allow(unsafe_code)]

use std::sync::mpsc;

use block2::RcBlock;
use objc2::{MainThreadMarker, rc::Retained, sel};
use objc2_app_kit::{
    NSAccessibility, NSAlert, NSAlertSecondButtonReturn, NSAlertStyle, NSButton, NSModalResponse,
    NSWindow,
};
use objc2_foundation::NSString;
use tauri::{Runtime, WebviewWindow};

use crate::dialogs::Shown;

const RETURN: &str = "\r";
const ESCAPE: &str = "\u{1b}";

/// Waits for the answer, so not to be called on the main thread. Only the button that says yes is a
/// yes: not another answer, nor a window that goes away or was never there.
pub fn ask<R: Runtime>(window: &WebviewWindow<R>, shown: Shown) -> bool {
    let (send, answer) = mpsc::channel();
    let over = window.clone();
    let begun = window.run_on_main_thread(move || {
        let Some(main) = MainThreadMarker::new() else {
            return;
        };
        let Ok(window) = over.ns_window() else {
            return;
        };
        // SAFETY: Tauri gives the `NSWindow` of a window that is open. It is asked on the main thread,
        // where windows are closed, so the window is there until it is retained here.
        let Some(window) = (unsafe { Retained::retain(window.cast::<NSWindow>()) }) else {
            return;
        };
        let alert = alert(&shown, main);
        let shown = alert.clone();
        let answered = RcBlock::new(move |response| {
            // The alert has to stay until its answer is here.
            let _ = &shown;
            let _ = send.send(is_yes(response));
        });
        alert.beginSheetModalForWindow_completionHandler(&window, Some(&answered));
    });
    // An error is that nobody can answer any more.
    begun.is_ok() && answer.recv().unwrap_or(false)
}

/// Only the second button, which `alert` adds as the one that says yes.
fn is_yes(response: NSModalResponse) -> bool {
    response == NSAlertSecondButtonReturn
}

/// The alert of a question, not shown yet.
pub fn alert(shown: &Shown, main: MainThreadMarker) -> Retained<NSAlert> {
    let alert = NSAlert::new(main);
    alert.setAlertStyle(NSAlertStyle::Warning);
    alert.setMessageText(&NSString::from_str(&shown.title));
    alert.setInformativeText(&NSString::from_str(&shown.text));
    // The first one is the default, and looks like it.
    let no = alert.addButtonWithTitle(&NSString::from_str(&shown.no));
    let yes = alert.addButtonWithTitle(&NSString::from_str(&shown.yes));
    no.setKeyEquivalent(&NSString::from_str(RETURN));
    yes.setKeyEquivalent(&NSString::from_str(""));

    // A button has one key only, so Escape needs another one, which nobody sees and which presses the
    // first.
    let escape = NSButton::new(main);
    escape.setKeyEquivalent(&NSString::from_str(ESCAPE));
    escape.setTransparent(true);
    escape.setRefusesFirstResponder(true);
    escape.setAccessibilityElement(false);
    // SAFETY: `performClick:` is a method of every button and takes the sender. The target is not
    // retained, but both buttons live as long as the window of the alert.
    unsafe {
        escape.setTarget(Some(&no));
        escape.setAction(Some(sel!(performClick:)));
    }
    let window = alert.window();
    if let Some(content) = window.contentView() {
        content.addSubview(&escape);
    }
    window.setInitialFirstResponder(Some(&no));
    // Or an open question would hold up logging out. An app that ends has no yes: see `ask`.
    window.setPreventsApplicationTerminationWhenModal(false);
    alert
}

#[cfg(test)]
mod tests {
    use objc2_app_kit::{
        NSAlertFirstButtonReturn, NSAlertThirdButtonReturn, NSModalResponseAbort,
        NSModalResponseCancel, NSModalResponseContinue, NSModalResponseOK, NSModalResponseStop,
    };

    use super::*;

    #[test]
    fn only_the_second_button_is_a_yes() {
        assert!(is_yes(NSAlertSecondButtonReturn));
        for (no, what) in [
            (NSAlertFirstButtonReturn, "the button that says no"),
            (NSAlertThirdButtonReturn, "a button that is not there"),
            (NSModalResponseCancel, "closed"),
            (NSModalResponseStop, "ended by the system"),
            (NSModalResponseAbort, "ended with the app"),
            (NSModalResponseContinue, "still open"),
            (NSModalResponseOK, "the yes of other dialogs"),
            (NSModalResponse::MAX, "unknown"),
            (-1, "unknown"),
        ] {
            assert!(!is_yes(no), "{what}: {no}");
        }
    }
}
