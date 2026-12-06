use std::sync::atomic::{AtomicBool, Ordering};

use batterysight_core::model::DeviceKey;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{HICON, KillTimer, SetTimer};

use super::tray::{Action, NotifyArea, Shell};
use super::{DeviceView, NOTIFY_TIMER};
use crate::alerts::Alert;

pub const TEMP_ICON_ID: u32 = 900;

pub const TEMP_ICON_MS: u32 = 60_000;

const TITLE: &str = "Low battery";

const TEMP_TIP: &str = "BatterySight";

static TEMP_SHOWN: AtomicBool = AtomicBool::new(false);

struct TempIcon {
    icon: HICON,
    key: Option<DeviceKey>,
    text: Option<String>,
    tip: String,
    light: bool,
}

pub struct Notifier {
    shell: NotifyArea,

    temp: Option<TempIcon>,
}

impl Notifier {
    pub fn new(host: HWND) -> Notifier {
        Notifier {
            shell: NotifyArea { host },
            temp: None,
        }
    }

    pub fn show(
        &mut self,
        alerts: &[Alert],
        on: Option<u32>,
        view: Option<&DeviceView>,
        light: bool,
    ) {
        if show(
            &mut self.temp,
            &mut self.shell,
            &text(alerts),
            on,
            view,
            light,
        ) {
            let timer =
                unsafe { SetTimer(Some(self.shell.host), NOTIFY_TIMER, TEMP_ICON_MS, None) };

            if timer == 0 {
                self.remove();
                return;
            }
        }
        TEMP_SHOWN.store(self.temp.is_some(), Ordering::Relaxed);
    }

    pub fn remove(&mut self) {
        let _ = unsafe { KillTimer(Some(self.shell.host), NOTIFY_TIMER) };
        remove(&mut self.temp, &mut self.shell);
        TEMP_SHOWN.store(false, Ordering::Relaxed);
    }
}

pub fn delete_on_trip(host: HWND, explorer_answers: impl FnOnce() -> bool) {
    if TEMP_SHOWN.load(Ordering::Relaxed) && explorer_answers() {
        NotifyArea { host }.notify(Action::Delete, TEMP_ICON_ID, None);
    }
}

impl Drop for Notifier {
    fn drop(&mut self) {
        self.remove();
    }
}

fn text(alerts: &[Alert]) -> String {
    let lines: Vec<String> = alerts.iter().map(Alert::text).collect();
    lines.join("\n")
}

fn show(
    temp: &mut Option<TempIcon>,
    shell: &mut impl Shell,
    text: &str,
    on: Option<u32>,
    view: Option<&DeviceView>,
    light: bool,
) -> bool {
    if on.is_some_and(|id| shell.balloon(id, TITLE, text)) {
        return false;
    }
    let tip = view.map_or(TEMP_TIP, |v| v.tooltip.as_str());
    let key = view.map(|v| v.key.clone());
    let view_text = view.map(|v| v.text.clone());
    match temp {
        None => {
            let Some(icon) = shell.render(view, light) else {
                return false;
            };
            if !shell.notify(Action::Add, TEMP_ICON_ID, Some((icon, tip))) {
                shell.notify(Action::Delete, TEMP_ICON_ID, None);
                shell.destroy(icon);
                return false;
            }
            *temp = Some(TempIcon {
                icon,
                key,
                text: view_text,
                tip: tip.to_owned(),
                light,
            });
        }
        Some(existing)
            if existing.key != key
                || existing.text != view_text
                || existing.tip != tip
                || existing.light != light =>
        {
            if let Some(icon) = shell.render(view, light) {
                if shell.notify(Action::Modify, TEMP_ICON_ID, Some((icon, tip))) {
                    let old = existing.icon;
                    existing.icon = icon;
                    existing.key = key;
                    existing.text = view_text;
                    existing.tip = tip.to_owned();
                    existing.light = light;
                    shell.destroy(old);
                } else {
                    shell.destroy(icon);
                }
            }
        }
        Some(_) => {}
    }

    shell.balloon(TEMP_ICON_ID, TITLE, text);
    true
}

fn remove(temp: &mut Option<TempIcon>, shell: &mut impl Shell) {
    if let Some(existing) = temp.take() {
        shell.notify(Action::Delete, TEMP_ICON_ID, None);
        shell.destroy(existing.icon);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::tray::tests::{FakeShell, keyed};
    use batterysight_core::model::DeviceKey;

    fn alert(name: &str, percent: Option<u8>) -> Alert {
        Alert {
            key: DeviceKey(name.into()),
            name: name.into(),
            percent,
        }
    }

    #[test]
    fn one_line_per_alert() {
        let alerts = [alert("Mouse", Some(10)), alert("Keyboard", None)];
        assert_eq!(text(&alerts), "Mouse is at 10 %\nKeyboard is low");
    }

    #[test]
    fn a_device_icon_carries_the_balloon() {
        let mut shell = FakeShell::default();
        let mut temp = None;
        let view = keyed("M", "10%");
        assert!(!show(
            &mut temp,
            &mut shell,
            "M is at 10 %",
            Some(2),
            Some(&view),
            false
        ));
        assert_eq!(shell.balloons, [(2, "M is at 10 %".to_owned())]);
        assert!(shell.calls.is_empty());
        assert!(temp.is_none());
    }

    #[test]
    fn temporary_icon_is_added_once_and_removed() {
        let mut shell = FakeShell::default();
        let mut temp = None;
        let view = keyed("M", "10%");
        assert!(show(
            &mut temp,
            &mut shell,
            "first",
            None,
            Some(&view),
            false
        ));
        assert!(show(
            &mut temp,
            &mut shell,
            "second",
            None,
            Some(&view),
            false
        ));
        assert_eq!(
            shell.calls,
            [(Action::Add, TEMP_ICON_ID, Some("M — 10%".to_owned()))]
        );
        assert_eq!(
            shell.balloons,
            [
                (TEMP_ICON_ID, "first".to_owned()),
                (TEMP_ICON_ID, "second".to_owned())
            ]
        );
        remove(&mut temp, &mut shell);
        remove(&mut temp, &mut shell);
        assert_eq!(shell.calls[1..], [(Action::Delete, TEMP_ICON_ID, None)]);
        assert_eq!(shell.destroyed, [1]);
        assert!(temp.is_none());
    }

    #[test]
    fn refused_device_icon_falls_back_to_the_temporary_icon() {
        let mut shell = FakeShell {
            refused: vec![2],
            ..FakeShell::default()
        };
        let mut temp = None;
        assert!(show(&mut temp, &mut shell, "low", Some(2), None, false));
        assert_eq!(
            shell.calls,
            [(Action::Add, TEMP_ICON_ID, Some(TEMP_TIP.to_owned()))]
        );
        assert_eq!(shell.balloons, [(TEMP_ICON_ID, "low".to_owned())]);
    }

    #[test]
    fn refused_temporary_icon_leaves_nothing_behind() {
        let mut shell = FakeShell {
            refused: vec![TEMP_ICON_ID],
            ..FakeShell::default()
        };
        let mut temp = None;
        assert!(!show(&mut temp, &mut shell, "low", None, None, false));

        assert_eq!(
            shell.calls,
            [
                (Action::Add, TEMP_ICON_ID, Some(TEMP_TIP.to_owned())),
                (Action::Delete, TEMP_ICON_ID, None)
            ]
        );
        assert_eq!(shell.destroyed, [1]);
        assert!(temp.is_none());
    }

    #[test]
    fn temporary_icon_updates_when_alert_device_changes() {
        let mut shell = FakeShell::default();
        let mut temp = None;
        let mouse = keyed("Mouse", "10%");
        let headset = keyed("Headset", "15%");
        assert!(show(
            &mut temp,
            &mut shell,
            "Mouse is at 10 %",
            None,
            Some(&mouse),
            false
        ));
        assert!(show(
            &mut temp,
            &mut shell,
            "Headset is at 15 %",
            None,
            Some(&headset),
            false
        ));
        assert_eq!(
            shell.calls,
            [
                (Action::Add, TEMP_ICON_ID, Some("Mouse — 10%".to_owned())),
                (
                    Action::Modify,
                    TEMP_ICON_ID,
                    Some("Headset — 15%".to_owned()),
                ),
            ]
        );
        assert_eq!(shell.destroyed, [1]);
        remove(&mut temp, &mut shell);
        assert_eq!(shell.destroyed, [1, 2]);
        assert!(temp.is_none());
    }
}
