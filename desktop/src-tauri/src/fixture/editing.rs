// Scope all AppKit events and pasteboard use to this isolated host.
use cef::{ImplBrowser, ImplBrowserHost};
use objc2::{ClassType, MainThreadMarker, define_class, rc::Retained, sel};
use objc2_app_kit::{
    NSApplication, NSEvent, NSEventModifierFlags as Flags, NSEventType as Type, NSPasteboard,
    NSView,
};
use objc2_foundation::{NSObject, NSPoint, NSProcessInfo, NSString};
use std::sync::OnceLock;

static BOARD: OnceLock<String> = OnceLock::new();

define_class!(
    #[unsafe(super(NSObject))]
    struct PrivateBoard;

    impl PrivateBoard {
        #[unsafe(method_id(generalPasteboard))]
        fn board() -> Retained<NSPasteboard> {
            NSPasteboard::pasteboardWithName(&NSString::from_str(BOARD.get().unwrap()))
        }
    }
);

pub fn isolate() {
    if std::env::var_os("AI4LD_TEST_EDITING").is_none() {
        return;
    }
    BOARD
        .set(NSPasteboard::pasteboardWithUniqueName().name().to_string())
        .unwrap();
    // Same class method signature and return ownership. Install before CEF
    // starts, for this test process only. No save/restore of personal data.
    let selector = sel!(generalPasteboard);
    let general = NSPasteboard::class().class_method(selector).unwrap();
    let private = PrivateBoard::class().class_method(selector).unwrap();
    unsafe { general.set_implementation(private.implementation()) };
    assert_eq!(
        NSPasteboard::generalPasteboard().name().to_string(),
        *BOARD.get().unwrap()
    );
}

pub fn send(step: &str) {
    let app = NSApplication::sharedApplication(MainThreadMarker::new().unwrap());
    let window = app.keyWindow().unwrap();
    let number = window.windowNumber();
    let name = BOARD.get().unwrap();
    let board = NSPasteboard::generalPasteboard();
    assert_eq!(board.name().to_string(), *name);
    let now = || NSProcessInfo::processInfo().systemUptime();
    if let Some(click) = step.strip_prefix("click ") {
        let mut args = click.split_whitespace().map(|v| v.parse::<i32>().unwrap());
        let browser = cef::browser_host_get_browser_by_identifier(args.next().unwrap()).unwrap();
        let host = browser.host().unwrap();
        // Live CEF child on the UI thread; target through NSApplication hit testing.
        let view = unsafe { host.window_handle().cast::<NSView>().as_ref() }.unwrap();
        let x = args.next().unwrap() as f64;
        let y = args.next().unwrap() as f64;
        let pos = view.convertPoint_toView(
            NSPoint::new(
                x,
                if view.isFlipped() {
                    y
                } else {
                    view.bounds().size.height - y
                },
            ),
            None,
        );
        for count in 1..=args.next().unwrap() {
            for kind in [Type::LeftMouseDown, Type::LeftMouseUp] {
                let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                    kind, pos, Flags::empty(), now(), number, None, 1, count as isize, 1.0).unwrap();
                app.sendEvent(&event);
            }
        }
    } else if let Some(cmd) = step.strip_prefix("menu ") {
        let action = match cmd {
            "copy" => sel!(copy:),
            "paste" => sel!(paste:),
            _ => panic!(),
        };
        for menu in app
            .mainMenu()
            .unwrap()
            .itemArray()
            .iter()
            .filter_map(|item| item.submenu())
        {
            if let Some((i, item)) = menu
                .itemArray()
                .iter()
                .enumerate()
                .find(|(_, item)| item.action() == Some(action))
            {
                menu.update();
                eprintln!("{step} enabled {}", item.isEnabled());
                if item.isEnabled() {
                    menu.performActionForItemAtIndex(i as isize);
                }
                return;
            }
        }
        panic!("missing {step}");
    } else if step == "reset" {
        board.clearContents();
    } else if step == "check-empty" {
        assert!(board.types().is_none_or(|types| types.count() == 0));
    } else {
        let code = match step {
            "a" => 0,
            "c" => 8,
            "v" => 9,
            _ => panic!(),
        };
        let ch = NSString::from_str(step);
        for kind in [Type::KeyDown, Type::KeyUp] {
            let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
                kind, NSPoint::new(0.,0.), Flags::Command, now(), number, None, &ch, &ch, false, code).unwrap();
            app.sendEvent(&event);
        }
    }
    eprintln!(
        "event {step} first responder {:?} private changes {}",
        window.firstResponder().map(|r| r.class().name()),
        board.changeCount()
    );
}
