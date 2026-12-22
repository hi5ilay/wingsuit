//! Notices when the user grabs the mouse or presses Esc twice, and stops the task.
//!
//! The hooks exist only while a task runs. They look at real mouse travel and at
//! the Esc key, and keep nothing. The mouse counts only once Wingsuit is using it,
//! so people can keep working, or reach for "Yes", without stopping the task.

use std::cell::RefCell;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use tokio_util::sync::CancellationToken;
use windows::Win32::Foundation::{LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::WindowsAndMessaging::*;

const GRAB_DISTANCE: f64 = 220.0;
const GRAB_WINDOW: Duration = Duration::from_millis(600);
const DOUBLE_ESC: Duration = Duration::from_millis(500);
/// Time to let go of the mouse after starting a task or answering a question.
const SETTLE: Duration = Duration::from_millis(1000);

thread_local! {
    static WATCH: RefCell<Option<Watch>> = const { RefCell::new(None) };
}

struct Watch {
    cancel: CancellationToken,
    mouse_from: MouseFrom,
    gesture: Gesture,
}

/// When mouse travel starts to count. `None` means it does not.
type MouseFrom = Arc<Mutex<Option<Instant>>>;

/// Pure decision logic, kept apart from the hooks so it can be tested.
#[derive(Default)]
struct Gesture {
    last: Option<(i32, i32)>,
    travelled: f64,
    since: Option<Instant>,
    last_esc: Option<Instant>,
}

impl Gesture {
    /// Real movement adds up; a bump of the desk does not reach the limit.
    fn moved(&mut self, x: i32, y: i32, now: Instant) -> bool {
        if self.since.is_none_or(|t| now.duration_since(t) > GRAB_WINDOW) {
            self.since = Some(now);
            self.travelled = 0.0;
        } else if let Some((px, py)) = self.last {
            self.travelled += f64::from(x - px).hypot(f64::from(y - py));
        }
        self.last = Some((x, y));
        self.travelled > GRAB_DISTANCE
    }

    /// Wingsuit's own cursor jumps must not count as the user's travel.
    fn jumped(&mut self) {
        self.last = None;
        self.since = None;
    }

    fn esc(&mut self, now: Instant) -> bool {
        let is_double = self.last_esc.is_some_and(|t| now.duration_since(t) < DOUBLE_ESC);
        self.last_esc = Some(now);
        is_double
    }
}

/// Watches until dropped.
pub struct Takeover {
    thread_id: u32,
    mouse_from: MouseFrom,
}

impl Takeover {
    pub fn watch(cancel: CancellationToken) -> Result<Self> {
        let (ready, started) = std::sync::mpsc::channel();
        let mouse_from = MouseFrom::default();
        let shared = mouse_from.clone();
        std::thread::Builder::new().name("wingsuit-takeover".into()).spawn(move || {
            WATCH.set(Some(Watch { cancel, mouse_from: shared, gesture: Gesture::default() }));
            let hooks = unsafe {
                [SetWindowsHookExW(WH_MOUSE_LL, Some(on_mouse), None, 0), SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), None, 0)]
            };
            let _ = ready.send(if hooks.iter().all(Result::is_ok) { Some(unsafe { GetCurrentThreadId() }) } else { None });
            let mut message = MSG::default();
            // Hooks are delivered through this loop, which ends on WM_QUIT.
            while hooks.iter().all(Result::is_ok) && unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {}
            for hook in hooks.into_iter().flatten() {
                let _ = unsafe { UnhookWindowsHookEx(hook) };
            }
        })?;
        let thread_id = started.recv().ok().flatten().context("Could not watch for you taking over")?;
        Ok(Self { thread_id, mouse_from })
    }

    /// Wingsuit is using the mouse and keyboard, so a grab means "stop".
    pub fn mouse_counts(&self) {
        let mut from = self.mouse_from.lock().unwrap_or_else(PoisonError::into_inner);
        from.get_or_insert_with(|| Instant::now() + SETTLE);
    }

    /// The user needs the mouse, for example to answer a question.
    pub fn mouse_is_free(&self) {
        *self.mouse_from.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

impl Drop for Takeover {
    fn drop(&mut self) {
        let _ = unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
    }
}

fn mouse_counts_at(from: Option<Instant>, now: Instant) -> bool {
    from.is_some_and(|from| now >= from)
}

fn with_watch(decide: impl FnOnce(&mut Gesture) -> bool) {
    WATCH.with_borrow_mut(|watch| {
        if let Some(watch) = watch && decide(&mut watch.gesture) {
            watch.cancel.cancel();
        }
    });
}

unsafe extern "system" fn on_mouse(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code >= 0 && message.0 as u32 == WM_MOUSEMOVE {
        // Safety: Windows passes a valid MSLLHOOKSTRUCT for this hook.
        let event = unsafe { &*(data.0 as *const MSLLHOOKSTRUCT) };
        let POINT { x, y } = event.pt;
        if event.flags & LLMHF_INJECTED == 0 {
            let now = Instant::now();
            let counts = WATCH.with_borrow(|w| {
                w.as_ref().is_some_and(|w| mouse_counts_at(*w.mouse_from.lock().unwrap_or_else(PoisonError::into_inner), now))
            });
            with_watch(|gesture| if counts { gesture.moved(x, y, now) } else { gesture.jumped(); false });
        } else {
            with_watch(|gesture| { gesture.jumped(); false });
        }
    }
    unsafe { CallNextHookEx(None, code, message, data) }
}

unsafe extern "system" fn on_key(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code >= 0 && message.0 as u32 == WM_KEYUP {
        // Safety: Windows passes a valid KBDLLHOOKSTRUCT for this hook.
        let event = unsafe { &*(data.0 as *const KBDLLHOOKSTRUCT) };
        if event.vkCode == u32::from(VK_ESCAPE.0) && !event.flags.contains(LLKHF_INJECTED) {
            with_watch(|gesture| gesture.esc(Instant::now()));
        }
    }
    unsafe { CallNextHookEx(None, code, message, data) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_nudge_is_ignored_but_a_grab_stops() {
        let start = Instant::now();
        let mut gesture = Gesture::default();
        assert!(!gesture.moved(0, 0, start));
        assert!(!gesture.moved(20, 0, start + Duration::from_millis(50)));
        assert!(gesture.moved(300, 0, start + Duration::from_millis(100)));
    }

    #[test]
    fn the_mouse_is_free_until_wingsuit_uses_it() {
        let now = Instant::now();
        assert!(!mouse_counts_at(None, now));
        assert!(!mouse_counts_at(Some(now + SETTLE), now));
        assert!(mouse_counts_at(Some(now + SETTLE), now + SETTLE));
    }

    #[test]
    fn slow_drift_never_adds_up() {
        let start = Instant::now();
        let mut gesture = Gesture::default();
        assert!((0..50).all(|i| !gesture.moved(i * 50, 0, start + Duration::from_secs(i as u64))));
    }

    #[test]
    fn our_own_cursor_jumps_do_not_count() {
        let start = Instant::now();
        let mut gesture = Gesture::default();
        gesture.moved(0, 0, start);
        gesture.jumped();
        assert!(!gesture.moved(1500, 900, start + Duration::from_millis(20)));
    }

    #[test]
    fn esc_must_be_pressed_twice_quickly() {
        let start = Instant::now();
        let mut gesture = Gesture::default();
        assert!(!gesture.esc(start));
        assert!(!gesture.esc(start + Duration::from_secs(2)));
        assert!(gesture.esc(start + Duration::from_millis(2300)));
    }
}
