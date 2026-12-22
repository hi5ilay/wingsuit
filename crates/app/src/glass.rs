//! Window glass: blur from Windows behind the window, refraction inside it.

use dioxus::desktop::tao::platform::windows::WindowExtWindows;
use dioxus::desktop::tao::window::Window;
use dioxus::desktop::{LogicalPosition, LogicalSize};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{
    DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
};
use windows::Win32::UI::Controls::MARGINS;

pub const FULL: LogicalSize<f64> = LogicalSize::new(1040.0, 720.0);
const PILL: LogicalSize<f64> = LogicalSize::new(520.0, 96.0);
const PILL_ASKING: LogicalSize<f64> = LogicalSize::new(520.0, 300.0);
const PILL_GAP: f64 = 64.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Shape { Full, Pill, PillAsking }

/// Bends what is behind an element at its rim, like a thick piece of glass.
/// Red moves pixels sideways, blue moves them up and down, grey leaves them.
pub const LENS: &str = r##"<svg width="0" height="0" aria-hidden="true"><filter id="lens" primitiveUnits="objectBoundingBox" x="0" y="0" width="1" height="1" color-interpolation-filters="sRGB">
<feImage x="0" y="0" width="1" height="1" preserveAspectRatio="none" result="map" href="data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg' width='200' height='100' viewBox='0 0 200 100' preserveAspectRatio='none'><defs><linearGradient id='x'><stop offset='0' stop-color='%23f00'/><stop offset='1' stop-color='%23000'/></linearGradient><linearGradient id='y' x2='0' y2='1'><stop offset='0' stop-color='%2300f'/><stop offset='1' stop-color='%23000'/></linearGradient><filter id='b'><feGaussianBlur stdDeviation='7'/></filter></defs><rect width='200' height='100' fill='%23000'/><rect width='200' height='100' fill='url(%23x)'/><rect width='200' height='100' fill='url(%23y)' style='mix-blend-mode:screen'/><rect x='10' y='10' width='180' height='80' rx='30' fill='%23800080' filter='url(%23b)'/></svg>"/>
<feDisplacementMap in="SourceGraphic" in2="map" scale="0.12" xChannelSelector="R" yChannelSelector="B"/></filter></svg>"##;

/// Older Windows versions lack some of these; the window then stays plainly tinted.
pub fn apply(window: &Window) {
    let handle = HWND(window.hwnd() as *mut _);
    let set = |attribute, value: i32| unsafe {
        let _ = DwmSetWindowAttribute(handle, attribute, (&raw const value).cast(), size_of::<i32>() as u32);
    };
    let everywhere = MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 };
    let _ = unsafe { DwmExtendFrameIntoClientArea(handle, &everywhere) };
    set(DWMWA_USE_IMMERSIVE_DARK_MODE, 1);
    set(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND.0);
    set(DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_TRANSIENTWINDOW.0);
}

/// Shrink to a pill at the bottom of the screen, or grow back to the centre.
pub fn resize(window: &Window, shape: Shape) {
    let size = match shape { Shape::Full => FULL, Shape::Pill => PILL, Shape::PillAsking => PILL_ASKING };
    let is_pill = shape != Shape::Full;
    window.set_always_on_top(is_pill);
    if window.inner_size().to_logical::<f64>(window.scale_factor()) == size {
        return;
    }
    window.set_inner_size(size);
    let Some(monitor) = window.current_monitor() else { return };
    let scale = monitor.scale_factor();
    let (screen, origin) = (monitor.size().to_logical::<f64>(scale), monitor.position().to_logical::<f64>(scale));
    let y = if is_pill { screen.height - size.height - PILL_GAP } else { (screen.height - size.height) / 2.0 };
    window.set_outer_position(LogicalPosition::new(origin.x + (screen.width - size.width) / 2.0, origin.y + y.max(0.0)));
}
