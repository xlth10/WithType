#![allow(dead_code)]
#[path = "../../../../src-tauri/src/delivery/policy.rs"]
pub(crate) mod policy;
#[path = "../../../../src-tauri/src/delivery/selection.rs"]
pub(crate) mod selection_context;
mod delivery { pub(crate) use crate::{policy, selection_context as selection}; }
#[path = "../../../../src-tauri/src/card_position.rs"]
mod card_position;
#[path = "../../../../src-tauri/src/uia.rs"]
mod uia;
use std::{io::{self, BufRead, Write}, time::{Duration, Instant}};
use serde_json::json;

fn main() {
    let mut field = None;
    let mut selection = None;
    let mut witness = None;
    let mut content = None;
    for line in io::stdin().lock().lines().map_while(Result::ok) {
        let value = if line == "capture" || line == "selection" {
            selection = None;
            field = None;
            let (native, pid) = unsafe {
                use windows_sys::Win32::UI::WindowsAndMessaging::*;
                let foreground = GetForegroundWindow();
                let mut pid = 0;
                let tid = GetWindowThreadProcessId(foreground, &mut pid);
                let mut info: GUITHREADINFO = std::mem::zeroed();
                info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
                let native = if GetGUIThreadInfo(tid, &mut info) != 0 && !info.hwndFocus.is_null() {
                    info.hwndFocus
                } else { foreground };
                (native as isize, pid)
            };
            match uia::FocusedField::capture_from(Some(native), Some(pid), Instant::now() + Duration::from_secs(2)) {
                Ok(f) => {
                    if line == "selection" {
                        let result = f.read_selection(Instant::now() + Duration::from_secs(2));
                        field = Some(f);
                        println!("{}", serde_json::to_string(&result).unwrap());
                        io::stdout().flush().unwrap();
                        continue;
                    }
                    selection = f.selection_range();
                    witness = f.witness(256);
                    content = if witness.is_none() { f.read() } else { None };
                    let value = json!({"focusSource":f.focus_source,"textSource":f.text_source,
                        "focused":f.is_focused(),"editability":format!("{:?}",f.editability()),
                        "selection":selection.is_some(),"witness":witness.is_some(),
                        "readLen":f.read().map(|v|v.encode_utf16().count()),
                        "beforeLen":witness.as_ref().map(|w|w.before.len()),
                        "afterLen":witness.as_ref().map(|w|w.after.len())});
                    field = Some(f);
                    value
                },
                Err(e) if line == "selection" => serde_json::to_value(selection_context::SelectionContext::from_reason(e.reason)).unwrap(),
                Err(e) => json!({"reason":e.reason,"hresult":e.hresult})
            }
        } else if let Some(text) = line.strip_prefix("confirm:") {
            let confirmed = field.as_ref().zip(witness.as_ref()).is_some_and(|(f, before)| {
                f.witness(text.encode_utf16().count() + 256).is_some_and(|now| before.confirms(&now, text))
            });
            json!({"confirmed":confirmed})
        } else if line == "selection-check" || line == "selection-timeout" {
            serde_json::to_value(field.as_ref().unwrap().read_selection(if line == "selection-timeout" {
                Instant::now()
            } else { Instant::now() + Duration::from_secs(2) })).unwrap()
        } else if let Some(f) = &field {
            let now = f.witness(256);
            json!({"focused":f.is_focused(),"editability":format!("{:?}",f.editability()),
                "sameSelection":selection.as_ref().map(|s|f.selection_matches(s)),
                "sameWitness":witness==now,
                "sameContent":if witness.is_some() { witness==now } else { content.is_some() && content==f.read() },
                "beforeLen":now.as_ref().map(|w|w.before.len()),
                "afterLen":now.as_ref().map(|w|w.after.len())})
        } else { json!({"error":"no capture"}) };
        println!("{}", value);
        io::stdout().flush().unwrap();
    }
    drop(selection);
    drop(field);
}
