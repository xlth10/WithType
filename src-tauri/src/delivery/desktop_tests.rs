//! Interactive native fixture: never captures or injects into a user's window.
use super::*;
use std::io::{self, BufRead, Write};

#[test]
#[ignore = "requires the isolated windows-input fixture and desktop clipboard backup"]
fn desktop_input_fixture() {
    let mut target: Option<Target> = None;
    let mut sent = false;
    for line in io::stdin().lock().lines().map_while(Result::ok) {
        if line == "quit" { break; }
        let now = focus().expect("fixture must have focus");
        let mut title = [0u16; 256];
        let len = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetWindowTextW(now.window as _, title.as_mut_ptr(), title.len() as i32) };
        assert!(String::from_utf16_lossy(&title[..len.max(0) as usize]).contains("WithType input regression fixture"));
        let value = match line.as_str() {
            "capture" => {
                let created = Instant::now();
                let t = Target::capture(unsafe { GetClipboardSequenceNumber() }, Some(now), created, created + CAPTURE_BUDGET, false, true);
                let value = serde_json::json!({ "reason": t.capture.reason, "canWait": t.can_wait(), "terminal": format!("{:?}", t.terminal) });
                target = Some(t);
                sent = false;
                value
            },
            "validate" => serde_json::json!({ "reason": target.as_mut().unwrap().validate().err() }),
            "resume" | "paste" => {
                let t = target.as_mut().unwrap();
                let action = policy::pending_action(false, false, true, t.validate(), modifiers_pressed());
                if action == policy::PendingAction::Deliver && !sent {
                    let flag = AtomicBool::new(false);
                    write_clipboard("00123-中文", now.window as _, None, &flag, None).unwrap();
                    assert!(same_focus(t.focus));
                    let events = send_paste(t.terminal.unwrap_or(policy::PasteKeys::CtrlV));
                    sent = true;
                    serde_json::json!({ "action": "sent", "events": events })
                } else {
                    serde_json::json!({ "action": format!("{:?}", action), "alreadySent": sent })
                }
            },
            "contains" => {
                let f = FocusedField::capture().expect("fixture UIA");
                serde_json::json!({ "containsFixture": f.read().is_some_and(|text| text.contains("00123-中文")) })
            },
            _ => panic!("unknown fixture command"),
        };
        println!("INPUT_FIXTURE {}", value);
        io::stdout().flush().unwrap();
    }
}
