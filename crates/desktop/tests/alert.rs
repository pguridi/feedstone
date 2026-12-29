//! The keys of the questions, read from real alerts that are never shown. On macOS only, and on the main
//! thread: see `Cargo.toml`.
#![allow(unsafe_code)]

mod common;

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    let test = macos::only_the_button_that_says_yes_is_a_yes;
    common::run_on_main_thread("only_the_button_that_says_yes_is_a_yes", test);
}

#[cfg(target_os = "macos")]
mod macos {
    use feedstone_desktop::{Question, alert_of};
    use objc2::{MainThreadMarker, rc::Retained};
    use objc2_app_kit::{
        NSApplication, NSApplicationActivationPolicy, NSButton, NSButtonType, NSEvent,
        NSEventModifierFlags, NSEventType,
    };
    use objc2_foundation::{NSPoint, NSString};

    pub fn only_the_button_that_says_yes_is_a_yes() {
        let main = MainThreadMarker::new().unwrap();
        // No icon in the Dock, and the keyboard stays with whoever uses this computer.
        let app = NSApplication::sharedApplication(main);
        app.setActivationPolicy(NSApplicationActivationPolicy::Prohibited);
        let host = "192.168.0.1".to_owned();
        let questions = [
            (
                Question::AllowAddress { host, port: 80 },
                ["Allow", "Permitir", "Permitir"],
            ),
            (
                Question::ExportPrivate { count: 2 },
                ["Include", "Incluir", "Incluir"],
            ),
            (
                Question::ConnectServer {
                    address: "http://nas.local/".to_owned(),
                    is_encrypted: false,
                },
                ["Connect", "Conectar", "Conectar"],
            ),
        ];
        let cancel = ["Cancel", "Cancelar", "Cancelar"];
        for (question, yes) in questions {
            for (n, language) in ["en", "es", "pt"].into_iter().enumerate() {
                // Return, Enter of the number pad, Escape, space, and the letters of the buttons.
                for key in ["\r", "\u{3}", "\u{1b}", " ", "a", "c", "i", "p", "y", "s"] {
                    let case = format!("{question:?} in {language}, key {key:?}");
                    let alert = alert_of(&question, language, main);
                    // As right before it is shown, which could give the buttons other keys.
                    alert.layout();
                    let buttons = alert.buttons().to_vec();
                    let holds_up = alert.window().preventsApplicationTerminationWhenModal();
                    assert!(!holds_up, "{case}: the user could not log out");
                    let titles: Vec<_> = buttons.iter().map(|b| b.title().to_string()).collect();
                    assert_eq!(titles, [cancel[n], yes[n]], "{case}");
                    let pressed = pressed_by(&alert.window(), &buttons, key);
                    let is_no = ["\r", "\u{3}", "\u{1b}"].contains(&key);
                    assert_eq!(pressed, [is_no, false], "{case}");
                }
            }
        }
    }

    /// Which of the buttons a key presses. They stay down here instead of answering.
    fn pressed_by(
        window: &objc2_app_kit::NSWindow,
        buttons: &[Retained<NSButton>],
        key: &str,
    ) -> Vec<bool> {
        for button in buttons {
            button.setButtonType(NSButtonType::PushOnPushOff);
            // SAFETY: No action is always valid.
            unsafe { button.setAction(None) };
        }
        let key = NSString::from_str(key);
        let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            NSEventType::KeyDown,
            NSPoint::ZERO,
            NSEventModifierFlags::empty(),
            0.0,
            window.windowNumber(),
            None,
            &key,
            &key,
            false,
            0,
        );
        window.performKeyEquivalent(&event.unwrap());
        buttons.iter().map(|button| button.state() != 0).collect()
    }
}
