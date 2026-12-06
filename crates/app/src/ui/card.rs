use std::time::Duration;

use batterysight_core::history;
use batterysight_core::model::{Charge, DeviceKey, DeviceState, Presence};
use batterysight_core::time::Ms;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST,
    MONITORINFO, MonitorFromRect,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, HWND_TOPMOST, MA_NOACTIVATE, SWP_HIDEWINDOW,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SetWindowPos, ULW_ALPHA,
    UpdateLayeredWindow, WM_MOUSEACTIVATE, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::w;

use super::widget::Hover;
use super::{CARD_CLASS, hinstance, level_text, render};

pub struct Card {
    owner: HWND,
    hwnd: Option<HWND>,
    shown: Option<DeviceKey>,
}

impl Card {
    pub fn new(owner: HWND) -> Card {
        Card {
            owner,
            hwnd: None,
            shown: None,
        }
    }

    pub fn shown(&self) -> Option<&DeviceKey> {
        self.shown.as_ref()
    }

    pub fn show(&mut self, hover: &Hover, lines: &[String], light: bool) {
        let painter = render::card(lines, hover.dpi, light);
        let (Some(painter), Some((monitor, work))) = (painter, monitor_of(&hover.bar)) else {
            self.hide();
            return;
        };
        let Some(hwnd) = self.window() else {
            return;
        };
        let size = painter.size();

        let gap = 4 * hover.dpi as i32 / 96;
        let at = place(size, hover.device, hover.bar, monitor, work, gap);
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };

        let painted = unsafe {
            UpdateLayeredWindow(
                hwnd,
                None,
                Some(&at),
                Some(&size),
                Some(painter.dc()),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
        };
        if painted.is_err() {
            self.hide();
            return;
        }

        let _ = unsafe {
            SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
        };
        self.shown = Some(hover.key.clone());
    }

    pub fn hide(&mut self) {
        if self.shown.take().is_none() {
            return;
        }
        if let Some(hwnd) = self.hwnd {
            let _ = unsafe {
                SetWindowPos(
                    hwnd,
                    None,
                    0,
                    0,
                    0,
                    0,
                    SWP_HIDEWINDOW | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                )
            };
        }
    }

    fn window(&mut self) -> Option<HWND> {
        if self.hwnd.is_none() {
            self.hwnd = unsafe {
                CreateWindowExW(
                    WS_EX_LAYERED
                        | WS_EX_TRANSPARENT
                        | WS_EX_TOOLWINDOW
                        | WS_EX_TOPMOST
                        | WS_EX_NOACTIVATE,
                    CARD_CLASS,
                    w!("BatterySight"),
                    WS_POPUP,
                    0,
                    0,
                    0,
                    0,
                    Some(self.owner),
                    None,
                    Some(hinstance()),
                    None,
                )
            }
            .ok();
        }
        self.hwnd
    }
}

impl Drop for Card {
    fn drop(&mut self) {
        if let Some(hwnd) = self.hwnd.take() {
            let _ = unsafe { DestroyWindow(hwnd) };
        }
    }
}

pub unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),

        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

pub fn card_text(state: &DeviceState, time_left: Option<Duration>, now: Ms) -> Vec<String> {
    let level = state.level.map_or_else(|| "?".to_owned(), level_text);
    let age = || age_text(now.saturating_sub(state.updated_ms));
    let mut status = match (state.presence, state.charge) {
        (Presence::Online, Charge::Charging) => "Charging".to_owned(),
        (Presence::Online, Charge::Full) => "Full".to_owned(),
        (Presence::Online, _) if state.reports_changes => "Connected".to_owned(),
        (Presence::Online, _) => age(),
        (Presence::Asleep, _) => format!("Asleep · {}", age()),
        (Presence::Offline, _) => format!("Disconnected · {}", age()),
    };
    let on_power = state.presence == Presence::Online
        && matches!(
            state.charge,
            Charge::Charging | Charge::Full | Charge::NotCharging
        );
    if let Some(left) = time_left.filter(|_| !on_power) {
        match history::left_hours(left) {
            0 => status.push_str(" · less than 1 h left"),
            hours => status.push_str(&format!(" · about {hours} h left")),
        }
    }
    vec![format!("{} · {level}", state.name), status]
}

fn age_text(ms: u64) -> String {
    match ms / 60_000 {
        0 => "just now".to_owned(),
        min @ 1..60 => format!("{min} min ago"),
        min @ 60..2880 => format!("{} h ago", min / 60),
        min => format!("{} days ago", min / (24 * 60)),
    }
}

fn place(size: SIZE, device: RECT, bar: RECT, monitor: RECT, work: RECT, gap: i32) -> POINT {
    let vertical = bar.bottom - bar.top > bar.right - bar.left;
    let (x, y) = if vertical {
        let at_left = bar.left + bar.right < monitor.left + monitor.right;
        let x = if at_left {
            bar.right + gap
        } else {
            bar.left - gap - size.cx
        };
        (x, (device.top + device.bottom) / 2 - size.cy / 2)
    } else {
        let at_top = bar.top + bar.bottom < monitor.top + monitor.bottom;
        let y = if at_top {
            bar.bottom + gap
        } else {
            bar.top - gap - size.cy
        };
        ((device.left + device.right) / 2 - size.cx / 2, y)
    };
    POINT {
        x: x.clamp(work.left, (work.right - size.cx).max(work.left)),
        y: y.clamp(work.top, (work.bottom - size.cy).max(work.top)),
    }
}

fn monitor_of(rect: &RECT) -> Option<(RECT, RECT)> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };

    unsafe {
        let monitor = MonitorFromRect(rect, MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(monitor, &mut info)
            .as_bool()
            .then_some((info.rcMonitor, info.rcWork))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use batterysight_core::model::{
        Charge, CoarseLevel, DeviceKey, DeviceKind, Level, Presence, Source, Verification, Via,
    };

    const MIN: u64 = 60_000;

    const NOW: Ms = 50 * 60 * MIN;

    fn state(presence: Presence, charge: Charge, updated_ms: Ms) -> DeviceState {
        DeviceState {
            key: DeviceKey("logi:4082:1".into()),
            name: "G305".into(),
            kind: DeviceKind::Mouse,
            via: Via::Receiver,
            level: Some(Level::Percent(80)),
            millivolts: None,
            charge,
            presence,
            updated_ms,
            source: Source::Query,
            verification: Verification::HardwareTested,
            poll_min_ms: None,
            reports_changes: false,
        }
    }

    #[test]
    fn card_text_awake_shows_age_and_time_left() {
        let s = state(Presence::Online, Charge::Discharging, NOW - 3 * MIN);
        let left = Some(Duration::from_secs(20 * 3600));
        assert_eq!(
            card_text(&s, left, NOW),
            ["G305 · 80%", "3 min ago · about 20 h left"]
        );
        let at = |ago, left| card_text(&s, left, s.updated_ms + ago)[1].clone();
        assert_eq!(at(59_000, left), "just now · about 20 h left");
        assert_eq!(at(125 * MIN, left), "2 h ago · about 20 h left");

        assert_eq!(at(3 * MIN, None), "3 min ago");
        assert_eq!(
            at(3 * MIN, Some(Duration::from_secs(20 * 60))),
            "3 min ago · less than 1 h left"
        );
    }

    #[test]
    fn card_text_asleep_shows_age() {
        let s = state(Presence::Asleep, Charge::Discharging, NOW - 12 * MIN);
        assert_eq!(
            card_text(&s, None, NOW),
            ["G305 · 80%", "Asleep · 12 min ago"]
        );
        let nine = Some(Duration::from_secs(9 * 3600));
        assert_eq!(
            card_text(&s, nine, NOW)[1],
            "Asleep · 12 min ago · about 9 h left"
        );
        let at = |ago| card_text(&s, None, s.updated_ms + ago)[1].clone();
        assert_eq!(at(3 * 24 * 60 * MIN), "Asleep · 3 days ago");
    }

    #[test]
    fn card_text_on_power_has_no_time_left() {
        let left = Some(Duration::from_secs(9 * 3600));
        let line = |charge| {
            card_text(&state(Presence::Online, charge, NOW - 3 * MIN), left, NOW)[1].clone()
        };
        assert_eq!(line(Charge::Charging), "Charging");
        assert_eq!(line(Charge::Full), "Full");

        assert_eq!(line(Charge::NotCharging), "3 min ago");
    }

    #[test]
    fn card_text_disconnected_shows_age() {
        let s = state(Presence::Offline, Charge::Discharging, NOW - 7 * MIN);
        assert_eq!(card_text(&s, None, NOW)[1], "Disconnected · 7 min ago");
    }

    fn reporting(presence: Presence, charge: Charge, updated_ms: Ms) -> DeviceState {
        DeviceState {
            reports_changes: true,
            ..state(presence, charge, updated_ms)
        }
    }

    #[test]
    fn card_text_reporting_device_shows_connected_and_time_left() {
        let s = reporting(Presence::Online, Charge::Discharging, NOW - 3 * 60 * MIN);
        let left = Some(Duration::from_secs(20 * 3600));
        assert_eq!(
            card_text(&s, left, NOW),
            ["G305 · 80%", "Connected · about 20 h left"]
        );
        assert_eq!(
            card_text(&s, Some(Duration::from_secs(20 * 60)), NOW)[1],
            "Connected · less than 1 h left"
        );
        assert_eq!(card_text(&s, None, NOW)[1], "Connected");
    }

    #[test]
    fn card_text_wake_only_mouse_keeps_its_age() {
        let s = state(Presence::Online, Charge::Discharging, NOW - 42 * MIN);
        assert!(!s.reports_changes);
        assert_eq!(card_text(&s, None, NOW)[1], "42 min ago");
        let left = Some(Duration::from_secs(5 * 3600));
        assert_eq!(card_text(&s, left, NOW)[1], "42 min ago · about 5 h left");
    }

    #[test]
    fn card_text_os_cached_bluetooth_shows_connected_not_its_age() {
        let s = DeviceState {
            key: DeviceKey("bt:00000000000000000000000000000001".into()),
            name: "Buds".into(),
            kind: DeviceKind::Headset,
            via: Via::Bluetooth,
            source: Source::Os,
            verification: Verification::SourceVerified,
            ..reporting(Presence::Online, Charge::Unknown, NOW - 49 * 60 * MIN)
        };
        assert_eq!(card_text(&s, None, NOW), ["Buds · 80%", "Connected"]);
    }

    #[test]
    fn card_text_reporting_device_keeps_other_statuses() {
        let left = Some(Duration::from_secs(9 * 3600));
        let line = |presence, charge| {
            card_text(&reporting(presence, charge, NOW - 12 * MIN), left, NOW)[1].clone()
        };
        assert_eq!(line(Presence::Online, Charge::Charging), "Charging");
        assert_eq!(line(Presence::Online, Charge::Full), "Full");

        assert_eq!(line(Presence::Online, Charge::NotCharging), "Connected");
        assert_eq!(
            line(Presence::Asleep, Charge::Discharging),
            "Asleep · 12 min ago · about 9 h left"
        );
        assert_eq!(
            card_text(
                &reporting(Presence::Offline, Charge::Charging, NOW - 7 * MIN),
                None,
                NOW
            )[1],
            "Disconnected · 7 min ago"
        );
    }

    #[test]
    fn card_text_levels() {
        let mut s = state(Presence::Online, Charge::Discharging, NOW);
        s.level = Some(Level::Coarse(CoarseLevel::Good));
        assert_eq!(card_text(&s, None, NOW)[0], "G305 · Good");
        s.level = None;
        assert_eq!(card_text(&s, None, NOW)[0], "G305 · ?");
    }

    #[test]
    fn card_sits_above_the_taskbar_within_the_work_area() {
        let rect = |left, top, right, bottom| RECT {
            left,
            top,
            right,
            bottom,
        };
        let size = SIZE { cx: 300, cy: 200 };

        let monitor = rect(1920, 0, 3840, 1080);
        let bar = rect(1920, 1032, 3840, 1080);
        let work = rect(1920, 0, 3840, 1032);

        let device = |x| rect(x - 20, 1032, x + 20, 1080);
        let at = |x| place(size, device(x), bar, monitor, work, 8);
        assert_eq!(at(3000), POINT { x: 2850, y: 824 });

        assert_eq!(at(3800), POINT { x: 3540, y: 824 });
        assert_eq!(at(1930), POINT { x: 1920, y: 824 });

        assert_eq!(
            place(size, device(3000), bar, monitor, monitor, 8),
            POINT { x: 2850, y: 824 }
        );

        let top = rect(1920, 0, 3840, 48);
        assert_eq!(
            place(
                size,
                rect(2980, 0, 3020, 48),
                top,
                monitor,
                rect(1920, 48, 3840, 1080),
                8
            ),
            POINT { x: 2850, y: 56 }
        );
    }

    #[test]
    fn card_sits_beside_a_vertical_taskbar_next_to_the_device() {
        let rect = |left, top, right, bottom| RECT {
            left,
            top,
            right,
            bottom,
        };
        let size = SIZE { cx: 300, cy: 200 };
        let monitor = rect(0, 0, 1920, 1080);

        let left = rect(0, 0, 48, 1080);
        let work = rect(48, 0, 1920, 1080);
        assert_eq!(
            place(size, rect(0, 500, 48, 540), left, monitor, work, 8),
            POINT { x: 56, y: 420 }
        );

        assert_eq!(
            place(size, rect(0, 1000, 48, 1060), left, monitor, work, 8),
            POINT { x: 56, y: 880 }
        );

        let right = rect(1872, 0, 1920, 1080);
        assert_eq!(
            place(
                size,
                rect(1872, 20, 1920, 60),
                right,
                monitor,
                rect(0, 0, 1872, 1080),
                8
            ),
            POINT { x: 1564, y: 0 }
        );
    }
}
