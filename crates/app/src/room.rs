//! Where the first window goes on Windows. Left to itself it gets its full size wherever the next one
//! belongs, and the field to write in ends up behind the taskbar on a small screen.

use windows::Win32::Foundation::RECT;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForSystem, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETWORKAREA, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};

/// The left and top, and the width and height, for a window that wants to be `wanted` points.
pub fn place(wanted: (f32, f32)) -> Option<((i32, i32), (u32, u32))> {
    let mut free = RECT::default();
    // SAFETY: the one pointer is to `free`, which is what this asks for. Rune says the same about the
    // screens when it starts, and the second time changes nothing.
    let scale = unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let into = Some((&raw mut free).cast());
        SystemParametersInfoW(SPI_GETWORKAREA, 0, into, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0))
            .ok()?;
        GetDpiForSystem() as f32 / 96.0
    };
    Some(within(free, scale, wanted))
}

/// In the middle of what is free, with some of the desktop around it.
fn within(free: RECT, scale: f32, wanted: (f32, f32)) -> ((i32, i32), (u32, u32)) {
    let edge = (16.0 * scale) as i32;
    let side = |from: i32, to: i32, wanted: f32| {
        let size = ((wanted * scale) as i32).min(to - from - 2 * edge).max(1);
        (from + (to - from - size) / 2, size as u32)
    };
    let (left, width) = side(free.left, free.right, wanted.0);
    let (top, height) = side(free.top, free.bottom, wanted.1);
    ((left, top), (width, height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_fits_over_the_taskbar() {
        let free = RECT { left: 0, top: 0, right: 1920, bottom: 1020 };
        assert_eq!(within(free, 1.0, (1080.0, 760.0)), ((420, 130), (1080, 760)));
        // A laptop that shows everything half as large again.
        assert_eq!(within(free, 1.5, (1080.0, 760.0)), ((150, 24), (1620, 972)));
        // The taskbar on the left.
        let free = RECT { left: 100, top: 0, right: 1366, bottom: 768 };
        assert_eq!(within(free, 1.0, (1080.0, 760.0)), ((193, 16), (1080, 736)));
    }
}
