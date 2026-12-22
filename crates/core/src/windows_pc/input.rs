//! Keyboard and mouse input.

use anyhow::{Context, Result, ensure};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::SetCursorPos;

const WHEEL_NOTCH: i32 = 120;
/// Slow apps drop characters when a long text lands all at once.
const TYPE_CHUNK: usize = 24;
const TYPE_PAUSE: std::time::Duration = std::time::Duration::from_millis(8);

/// Stops between chunks once `may_continue` says no.
pub fn type_text(text: &str, may_continue: &dyn Fn() -> bool) -> Result<()> {
    let units: Vec<u16> = text.replace("\r\n", "\n").encode_utf16().collect();
    for chunk in units.chunks(TYPE_CHUNK) {
        ensure!(may_continue(), "typing stopped because the window changed or the user took over");
        let events: Vec<INPUT> = chunk.iter().flat_map(|unit| match unit {
            10 => [key(VK_RETURN, false), key(VK_RETURN, true)],
            9 => [key(VK_TAB, false), key(VK_TAB, true)],
            unit => [unicode(*unit, false), unicode(*unit, true)],
        }).collect();
        send(&events)?;
        std::thread::sleep(TYPE_PAUSE);
    }
    Ok(())
}

/// Press a combination such as `ctrl+shift+s`.
pub fn press(combo: &str) -> Result<()> {
    let keys = parse(combo)?;
    let down = keys.iter().map(|k| key(*k, false));
    let up = keys.iter().rev().map(|k| key(*k, true));
    send(&down.chain(up).collect::<Vec<_>>())
}

/// Tapping Alt lets a background process bring a window to the front.
pub fn tap_alt() -> Result<()> {
    send(&[key(VK_MENU, false), key(VK_MENU, true)])
}

pub fn is_global(combo: &str) -> bool {
    matches!(combo.trim().to_lowercase().as_str(), "playpause" | "nexttrack" | "prevtrack" | "volumeup" | "volumedown" | "mute")
}

pub fn click_at(x: i32, y: i32, right: bool, times: usize) -> Result<()> {
    unsafe { SetCursorPos(x, y)? };
    let (down, up) = if right { (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP) } else { (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP) };
    let events: Vec<INPUT> = (0..times).flat_map(|_| [mouse(down, 0), mouse(up, 0)]).collect();
    send(&events)
}

pub fn wheel_at(x: i32, y: i32, notches: i32) -> Result<()> {
    unsafe { SetCursorPos(x, y)? };
    send(&[mouse(MOUSEEVENTF_WHEEL, notches * WHEEL_NOTCH)])
}

fn send(events: &[INPUT]) -> Result<()> {
    let sent = unsafe { SendInput(events, size_of::<INPUT>() as i32) };
    ensure!(sent as usize == events.len(), "Windows blocked the input; the app may be running as administrator");
    Ok(())
}

fn key(code: VIRTUAL_KEY, up: bool) -> INPUT {
    let extended = matches!(code, VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_HOME | VK_END | VK_PRIOR | VK_NEXT | VK_INSERT | VK_DELETE | VK_LWIN);
    let flags = if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) } | if extended { KEYEVENTF_EXTENDEDKEY } else { KEYBD_EVENT_FLAGS(0) };
    keyboard(KEYBDINPUT { wVk: code, dwFlags: flags, ..Default::default() })
}

fn unicode(unit: u16, up: bool) -> INPUT {
    let flags = if up { KEYEVENTF_UNICODE | KEYEVENTF_KEYUP } else { KEYEVENTF_UNICODE };
    keyboard(KEYBDINPUT { wScan: unit, dwFlags: flags, ..Default::default() })
}

fn keyboard(ki: KEYBDINPUT) -> INPUT {
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } }
}

fn mouse(flags: MOUSE_EVENT_FLAGS, data: i32) -> INPUT {
    INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: flags, mouseData: data as u32, ..Default::default() } } }
}

fn parse(combo: &str) -> Result<Vec<VIRTUAL_KEY>> {
    // "ctrl++" means Ctrl and the plus key.
    let spelled = combo.trim().to_lowercase().replace("++", "+plus");
    spelled.split('+').map(|name| named(name.trim()).with_context(|| format!("unknown key “{name}” in {combo}"))).collect()
}

fn named(name: &str) -> Option<VIRTUAL_KEY> {
    let code = match name {
        "ctrl" | "control" => VK_CONTROL,
        "shift" => VK_SHIFT,
        "alt" => VK_MENU,
        "win" | "windows" | "super" | "cmd" => VK_LWIN,
        "enter" | "return" => VK_RETURN,
        "esc" | "escape" => VK_ESCAPE,
        "tab" => VK_TAB,
        "space" => VK_SPACE,
        "backspace" => VK_BACK,
        "delete" | "del" => VK_DELETE,
        "insert" => VK_INSERT,
        "home" => VK_HOME,
        "end" => VK_END,
        "pageup" | "pgup" => VK_PRIOR,
        "pagedown" | "pgdn" => VK_NEXT,
        "up" => VK_UP,
        "down" => VK_DOWN,
        "left" => VK_LEFT,
        "right" => VK_RIGHT,
        "plus" | "=" => VK_OEM_PLUS,
        "minus" | "-" => VK_OEM_MINUS,
        "," | "comma" => VK_OEM_COMMA,
        "." | "period" => VK_OEM_PERIOD,
        "/" | "slash" => VK_OEM_2,
        "playpause" => VK_MEDIA_PLAY_PAUSE,
        "nexttrack" => VK_MEDIA_NEXT_TRACK,
        "prevtrack" => VK_MEDIA_PREV_TRACK,
        "volumeup" => VK_VOLUME_UP,
        "volumedown" => VK_VOLUME_DOWN,
        "mute" => VK_VOLUME_MUTE,
        _ => return function_key(name).or_else(|| character(name)),
    };
    Some(code)
}

fn function_key(name: &str) -> Option<VIRTUAL_KEY> {
    let number: u16 = name.strip_prefix('f')?.parse().ok()?;
    (1..=24).contains(&number).then(|| VIRTUAL_KEY(VK_F1.0 + number - 1))
}

fn character(name: &str) -> Option<VIRTUAL_KEY> {
    let mut chars = name.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if c.is_ascii_alphanumeric() => Some(VIRTUAL_KEY(c.to_ascii_uppercase() as u16)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_shortcuts() {
        assert_eq!(parse("Ctrl+Shift+S").unwrap(), [VK_CONTROL, VK_SHIFT, VIRTUAL_KEY(u16::from(b'S'))]);
        assert_eq!(parse("alt+f4").unwrap(), [VK_MENU, VK_F4]);
        assert_eq!(parse("ctrl++").unwrap(), [VK_CONTROL, VK_OEM_PLUS]);
        assert_eq!(parse("f").unwrap(), [VIRTUAL_KEY(u16::from(b'F'))]);
    }

    #[test]
    fn rejects_unknown_keys() {
        for bad in ["ctrl+banana", "", "f99", "ctrl+"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }
}
