//! GPUI's Windows backend captures the mouse on button down. A release
//! outside the window still arrives at the source, in source-local pixels.
#![allow(unsafe_code)]

use super::{App, Destination, Pixels, Point, Window};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::num::NonZeroIsize;
use windows_sys::Win32::{
    Foundation::POINT,
    Graphics::Gdi::ClientToScreen,
    UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, GetWindowThreadProcessId, WindowFromPoint},
};

fn hwnd(window: &Window) -> Option<NonZeroIsize> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd),
        _ => None,
    }
}

fn physical(position: Point<Pixels>, scale: f32) -> POINT {
    POINT {
        x: (f32::from(position.x) * scale).round() as i32,
        y: (f32::from(position.y) * scale).round() as i32,
    }
}

fn hit(source: NonZeroIsize, mut point: POINT) -> Option<(NonZeroIsize, u32)> {
    let mut pid = 0;
    // SAFETY: HWNDs are opaque OS identifiers, never dereferenced here.
    // The POINT and u32 out parameters live through these synchronous calls.
    // The OS retains neither pointer. A failed lookup cancels the drop.
    unsafe {
        if ClientToScreen(source.get() as _, &mut point) == 0 {
            return None;
        }
        let top = GetAncestor(WindowFromPoint(point), GA_ROOT);
        if top.is_null() || GetWindowThreadProcessId(top, &mut pid) == 0 {
            return None;
        }
        Some((NonZeroIsize::new(top as isize)?, pid))
    }
}

pub(super) fn destination(
    window: &Window,
    position: Point<Pixels>,
    cx: &mut App,
) -> Option<Destination> {
    let source = hwnd(window)?;
    let (target, pid) = hit(source, physical(position, window.scale_factor()))?;
    if target == source {
        return None;
    }
    if pid != std::process::id() {
        // No session data is ever offered to the window under the cursor.
        return Some(Destination::Outside);
    }
    // Keep only the GPUI handle past this event. An unknown app window,
    // or one which closes before the move, must never trigger a detach.
    let current = window.window_handle().window_id();
    cx.windows()
        .into_iter()
        .find(|handle| {
            handle.window_id() != current
                && handle
                    .update(cx, |_, other, _| hwnd(other) == Some(target))
                    .unwrap_or(false)
        })
        .map(Destination::Window)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, px};

    #[test]
    fn signed_mouse_coordinates_round_trip_at_fractional_scale() {
        let p = physical(point(px(-101. / 1.5), px(1201. / 1.5)), 1.5);
        assert_eq!((p.x, p.y), (-101, 1201));
    }

    #[test]
    fn off_screen_release_cannot_trigger_a_detach() {
        // SAFETY: This returns a borrowed opaque handle, with no arguments
        // or ownership transfer. Do not retain it or close the desktop.
        let desktop = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetDesktopWindow() };
        let source = NonZeroIsize::new(desktop as isize).unwrap();
        // A visible window at a particular screen coordinate isn't
        // guaranteed on a non-interactive Windows desktop.
        let outside = POINT {
            x: -1_000_000,
            y: -1_000_000,
        };
        assert_eq!(hit(source, outside), None);
    }
}
