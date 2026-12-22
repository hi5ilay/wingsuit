//! What is on screen, as short numbered lines a small model can follow.

use anyhow::{Context, Result, bail, ensure};
use uiautomation::patterns::{UIExpandCollapsePattern, UIInvokePattern, UISelectionItemPattern, UITogglePattern};
use uiautomation::types::{ControlType, ExpandCollapseState, Handle, TreeScope, UIProperty};
use uiautomation::{UIAutomation, UIElement};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, PWSTR};

use super::{input, is_single};
use crate::action::{Action, ClickKind, clip};
use crate::apps::normalize;
use crate::safety::{Element, Target};

/// Enough for a busy page, small enough to read quickly on a home GPU.
const MAX_LINES: usize = 90;
const MAX_NAME_CHARS: usize = 80;
const FOCUS_ATTEMPTS: u32 = 2;
const FOCUS_CHECKS: u32 = 10;
const FOCUS_INTERVAL: std::time::Duration = std::time::Duration::from_millis(40);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    pub handle: isize,
    title: String,
    process: String,
}

struct Seen {
    element: UIElement,
    info: Element,
    /// Middle of the control, in screen pixels.
    center: (i32, i32),
}

pub struct Screen {
    automation: UIAutomation,
    seen: Vec<Seen>,
    window: Option<Window>,
}

impl Screen {
    pub fn new() -> Result<Self> {
        Ok(Self { automation: UIAutomation::new().context("Could not start Windows UI Automation")?, seen: Vec::new(), window: None })
    }

    pub fn list_windows(&self) -> String {
        let lines: Vec<String> = windows().iter().map(|w| format!("- {} ({})", clip(&w.title, MAX_NAME_CHARS), w.process)).collect();
        if lines.is_empty() { "No windows are open.".into() } else { format!("<screen>\n{}\n</screen>", lines.join("\n")) }
    }

    pub fn read(&mut self) -> Result<String> {
        self.seen.clear();
        let window = windows().into_iter().next().context("no windows are open")?;
        let root = self.automation.element_from_handle(Handle::from(window.handle))?;
        let cache = self.automation.create_cache_request()?;
        for property in [UIProperty::Name, UIProperty::ControlType, UIProperty::BoundingRectangle, UIProperty::IsEnabled,
            UIProperty::IsOffscreen, UIProperty::IsPassword, UIProperty::ValueValue, UIProperty::HasKeyboardFocus] {
            cache.add_property(property)?;
        }
        let elements = root.find_all_build_cache(TreeScope::Descendants, &self.automation.get_control_view_condition()?, &cache)?;
        let mut lines = Vec::new();
        let mut hidden = 0;
        for element in elements {
            let Some((line, info, center)) = describe(&element) else { continue };
            if lines.last().is_some_and(|last: &String| last.ends_with(&line)) {
                continue;
            }
            if lines.len() >= MAX_LINES {
                hidden += 1;
                continue;
            }
            if is_clickable(&info.role) {
                self.seen.push(Seen { element, info, center });
                lines.push(format!("[{}] {line}", self.seen.len()));
            } else {
                lines.push(line);
            }
        }
        let more = if hidden > 0 { format!("\n({hidden} more items; scroll to see them)") } else { String::new() };
        let empty = if lines.is_empty() { "(this app does not describe its controls; use keyboard shortcuts)" } else { "" };
        let text = format!("<screen>\nWindow: {} ({})\n{}{empty}{more}\n</screen>", clip(&window.title, MAX_NAME_CHARS), window.process, lines.join("\n"));
        self.window = Some(window);
        Ok(text)
    }

    fn get(&self, id: u32) -> Result<&Seen> {
        (id as usize).checked_sub(1).and_then(|i| self.seen.get(i)).with_context(|| format!("there is no item {id} on the latest screen"))
    }

    pub fn target(&self, action: &Action) -> Target {
        // Judge by what will receive the input now, not by an old reading. If the
        // window cannot come forward, performing the action fails as well.
        let needs_focus = matches!(action, Action::TypeText { .. }) || matches!(action, Action::PressKeys { keys } if !input::is_global(keys));
        if needs_focus && self.ensure_front().is_ok() {
            std::thread::sleep(FOCUS_INTERVAL);
        }
        let window = windows().into_iter().next();
        let element = match action {
            Action::Click { id, .. } | Action::TypeText { id: Some(id), .. } => self.get(*id).ok().map(|s| s.info.clone()),
            Action::TypeText { .. } | Action::PressKeys { .. } => self.focused(),
            _ => None,
        };
        let (handle, process, title) = window.map(|w| (w.handle, w.process, w.title)).unwrap_or_default();
        Target { handle, process, window: title, element }
    }

    fn focused(&self) -> Option<Element> {
        let element = self.automation.get_focused_element().ok()?;
        if element.get_process_id().ok()? == std::process::id() {
            return None;
        }
        Some(Element {
            name: element.get_name().unwrap_or_default(),
            role: element.get_control_type().map(|c| format!("{c:?}")).unwrap_or_default(),
            is_password: element.is_password().unwrap_or(false),
        })
    }

    pub fn password_has_focus(&self) -> bool {
        self.focused().is_some_and(|e| e.is_password)
    }

    /// Refuse to act on a control that has turned into something else.
    fn still_there(&self, id: u32) -> Result<&Seen> {
        let seen = self.get(id)?;
        let now = seen.element.get_name().context("that item is gone; call read_screen")?;
        ensure!(now == seen.info.name, "the screen changed; call read_screen");
        Ok(seen)
    }

    pub fn click(&self, id: u32, kind: ClickKind) -> Result<()> {
        let seen = self.still_there(id)?;
        if is_single(kind) && activate(&seen.element) {
            return Ok(());
        }
        self.ensure_front()?;
        let (x, y) = seen.center;
        ensure!(self.owns_point(x, y), "something is covering that item");
        input::click_at(x, y, kind == ClickKind::Right, if kind == ClickKind::Double { 2 } else { 1 })
    }

    pub fn focus_element(&self, id: u32) -> Result<()> {
        self.still_there(id)?;
        self.ensure_front()?;
        let seen = self.get(id)?;
        let is_password = seen.element.is_password().unwrap_or(seen.info.is_password);
        ensure!(!is_password, "that is a password field; the user must type passwords");
        if !seen.element.try_focus() {
            let (x, y) = seen.center;
            ensure!(self.owns_point(x, y), "something is covering that field");
            input::click_at(x, y, false, 1)?;
        }
        // Focus arrives a moment later, and typing before that lands in the old field.
        for _ in 0..FOCUS_CHECKS {
            if seen.element.has_keyboard_focus().unwrap_or(false) {
                return Ok(());
            }
            std::thread::sleep(FOCUS_INTERVAL);
        }
        bail!("that field did not take the keyboard")
    }

    pub fn scroll(&self, notches: i32) -> Result<()> {
        self.ensure_front()?;
        let window = windows().into_iter().next().context("no windows are open")?;
        let mut rect = RECT::default();
        unsafe { GetWindowRect(hwnd(window.handle), &mut rect)? };
        input::wheel_at((rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2, notches)
    }

    fn owns_point(&self, x: i32, y: i32) -> bool {
        let at = unsafe { GetAncestor(WindowFromPoint(windows::Win32::Foundation::POINT { x, y }), GA_ROOT) };
        process_of(at).is_some_and(|(_, pid)| pid != std::process::id())
            && self.window.as_ref().is_some_and(|w| process_of(hwnd(w.handle)).map(|p| p.1) == process_of(at).map(|p| p.1))
    }

    /// Put the target window in front and prove it, so keys never land elsewhere.
    pub fn ensure_front(&self) -> Result<()> {
        let window = windows().into_iter().next().context("no windows are open")?;
        if let Some(read) = &self.window {
            let same_app = read.handle == window.handle || read.process == window.process;
            ensure!(same_app, "another window came to the front ({}); call read_screen", window.process);
        }
        bring_to_front(window.handle)
    }

    pub fn focus_matching(&mut self, wanted: &str) -> Result<()> {
        let wanted = wanted.to_lowercase();
        let found = windows().into_iter().find(|w| w.title.to_lowercase().contains(&wanted) || w.process.to_lowercase().contains(&wanted));
        let Some(window) = found else { bail!("no open window matches “{wanted}”") };
        bring_to_front(window.handle)?;
        self.window = Some(window);
        Ok(())
    }
}

fn bring_to_front(handle: isize) -> Result<()> {
    let window = hwnd(handle);
    unsafe {
        if IsIconic(window).as_bool() {
            let _ = ShowWindow(window, SW_RESTORE);
        }
        if GetForegroundWindow() == window {
            return Ok(());
        }
        // Windows sometimes refuses the first request while the user is active.
        for _ in 0..FOCUS_ATTEMPTS {
            input::tap_alt()?;
            let _ = SetForegroundWindow(window);
            for _ in 0..FOCUS_CHECKS {
                if GetForegroundWindow() == window {
                    return Ok(());
                }
                std::thread::sleep(FOCUS_INTERVAL);
            }
        }
    }
    bail!("Windows would not bring that window to the front")
}

pub fn foreground() -> isize {
    unsafe { GetForegroundWindow() }.0 as isize
}

/// Use the control's own action. Returns false when it has none.
fn activate(element: &UIElement) -> bool {
    // Invoking a file in Explorer opens it, and one click should only select.
    let is_item = matches!(element.get_control_type(), Ok(ControlType::ListItem | ControlType::DataItem));
    if is_item && let Ok(pattern) = element.get_pattern::<UISelectionItemPattern>() {
        return pattern.select().is_ok();
    }
    if let Ok(pattern) = element.get_pattern::<UIInvokePattern>() {
        return pattern.invoke().is_ok();
    }
    if let Ok(pattern) = element.get_pattern::<UITogglePattern>() {
        return pattern.toggle().is_ok();
    }
    if let Ok(pattern) = element.get_pattern::<UISelectionItemPattern>() {
        return pattern.select().is_ok();
    }
    if let Ok(pattern) = element.get_pattern::<UIExpandCollapsePattern>() {
        let is_open = pattern.get_state().is_ok_and(|s| s == ExpandCollapseState::Expanded);
        return if is_open { pattern.collapse() } else { pattern.expand() }.is_ok();
    }
    false
}

fn describe(element: &UIElement) -> Option<(String, Element, (i32, i32))> {
    let kind = element.get_cached_control_type().ok()?;
    let rect = element.get_cached_bounding_rectangle().ok()?;
    if element.is_cached_offscreen().unwrap_or(true) || rect.get_width() <= 1 || rect.get_height() <= 1 {
        return None;
    }
    let role = format!("{kind:?}");
    // The safety check needs the whole name; the model gets a short one.
    let full_name = element.get_cached_name().unwrap_or_default();
    let name = clip(&full_name, MAX_NAME_CHARS);
    let is_field = matches!(kind, ControlType::Edit | ControlType::ComboBox | ControlType::Document);
    let is_readable = matches!(kind, ControlType::Text) && !name.is_empty();
    if !(is_readable || is_clickable(&role) && (is_field || !name.is_empty() || kind == ControlType::Button)) {
        return None;
    }
    let is_password = element.is_cached_password().unwrap_or(false);
    let value = if is_password {
        " (password, user must type it)".to_owned()
    } else if is_field {
        element.get_cached_property_value(UIProperty::ValueValue).and_then(|v| v.get_string()).ok()
            .filter(|v| !v.trim().is_empty()).map(|v| format!(" = \"{}\"", clip(&v, MAX_NAME_CHARS))).unwrap_or_default()
    } else { String::new() };
    let state = match (element.is_cached_enabled().unwrap_or(true), element.has_cached_keyboard_focus().unwrap_or(false)) {
        (false, _) => " (disabled)",
        (_, true) => " (focused)",
        _ => "",
    };
    let line = if is_readable { name.clone() } else { format!("{role} \"{name}\"{value}{state}") };
    let center = ((rect.get_left() + rect.get_right()) / 2, (rect.get_top() + rect.get_bottom()) / 2);
    Some((line, Element { name: full_name, role, is_password }, center))
}

fn is_clickable(role: &str) -> bool {
    matches!(role, "Button" | "Edit" | "ComboBox" | "CheckBox" | "RadioButton" | "Hyperlink" | "ListItem" | "MenuItem" | "TabItem"
        | "TreeItem" | "SplitButton" | "Document" | "Slider" | "DataItem")
}

pub fn open_windows() -> Vec<Window> {
    windows()
}

/// The app's window: one that carries its name and is new, or is now in front.
pub fn window_of(app: &str, before: &[Window]) -> Option<isize> {
    let now = windows();
    let is_new = |w: &Window| !before.iter().any(|b| b.handle == w.handle);
    now.iter().enumerate().find(|(place, w)| belongs_to(w, app) && (*place == 0 || is_new(w))).map(|(_, w)| w.handle)
}

fn belongs_to(window: &Window, app: &str) -> bool {
    let app = normalize(app);
    let (title, process) = (normalize(&window.title), normalize(&window.process));
    let first_word = app.split(' ').next().unwrap_or_default();
    !app.is_empty() && (title.contains(&app) || app == process || (process.len() > 2 && (process == first_word || app.replace(' ', "").contains(&process))))
}

fn hwnd(handle: isize) -> HWND {
    HWND(handle as *mut _)
}

/// Visible top-level windows, front to back, without Wingsuit or shell furniture.
fn windows() -> Vec<Window> {
    unsafe extern "system" fn collect(window: HWND, list: LPARAM) -> BOOL {
        // Safety: `list` points at the Vec below, which outlives EnumWindows.
        let list = unsafe { &mut *(list.0 as *mut Vec<Window>) };
        if let Some(found) = inspect(window) {
            list.push(found);
        }
        true.into()
    }
    let mut found: Vec<Window> = Vec::new();
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&raw mut found as isize)) };
    found
}

fn inspect(window: HWND) -> Option<Window> {
    unsafe {
        if !IsWindowVisible(window).as_bool() || IsIconic(window).as_bool() {
            return None;
        }
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE) as u32;
        if style & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0 {
            return None;
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(window, DWMWA_CLOAKED, (&raw mut cloaked).cast(), size_of::<u32>() as u32);
        let mut buffer = [0u16; 512];
        let length = GetWindowTextW(window, &mut buffer) as usize;
        if cloaked != 0 || length == 0 {
            return None;
        }
        let title = String::from_utf16_lossy(&buffer[..length]);
        let (process, pid) = process_of(window)?;
        let is_desktop = title == "Program Manager" && process.eq_ignore_ascii_case("explorer");
        (pid != std::process::id() && !is_desktop).then(|| Window { handle: window.0 as isize, title, process })
    }
}

/// Process name without ".exe", and its id.
pub fn process_of(window: HWND) -> Option<(String, u32)> {
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(window, Some(&mut pid));
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = [0u16; 1024];
        let mut length = buffer.len() as u32;
        let named = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut length);
        let _ = CloseHandle(process);
        named.ok()?;
        let path = String::from_utf16_lossy(&buffer[..length as usize]);
        Some((std::path::Path::new(&path).file_stem()?.to_string_lossy().into_owned(), pid))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_an_apps_own_window() {
        let window = |title: &str, process: &str| Window { handle: 1, title: title.into(), process: process.into() };
        assert!(belongs_to(&window("מחשבון", "ApplicationFrameHost"), "מחשבון"));
        assert!(belongs_to(&window("Some Song", "Spotify"), "Spotify"));
        assert!(belongs_to(&window("New Tab", "chrome"), "Google Chrome"));
        assert!(!belongs_to(&window("Inbox", "chrome"), "Spotify"));
        assert!(!belongs_to(&window("Steam", "steamwebhelper"), "מחשבון"));
    }
}
