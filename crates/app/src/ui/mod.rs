mod card;
mod chart;
mod dwrite;
pub mod fallback;
mod history_window;
mod menu;
mod notify;
mod releases;
pub mod render;
#[cfg(test)]
mod screenshots;
mod tray;
pub mod watchdog;
mod widget;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::{Mutex, PoisonError, TryLockError};
use std::thread::LocalKey;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use batterysight_core::history::{self, Recorder, Sample};
use batterysight_core::model::{
    Charge, CoarseLevel, DeviceKey, DeviceKind, DeviceState, Level, Presence,
};
use batterysight_core::settings::{DisplayMode, Settings, Threshold};
use batterysight_core::time::Ms;
use batterysight_win::runtime::{self, RuntimeHandle};
use batterysight_win::store::Store;
use batterysight_win::trace::ui_line;
use windows::Win32::Foundation::{ERROR_SUCCESS, HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime;
use windows::Win32::UI::Shell::{NIN_SELECT, NINF_KEY};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetCursorPos, GetMessageW, IDC_ARROW, KillTimer, LoadCursorW, LoadIconW, MSG,
    PBT_APMRESUMEAUTOMATIC, PBT_APMSUSPEND, PostMessageW, PostQuitMessage, RegisterClassExW,
    RegisterWindowMessageW, SetTimer, TranslateMessage, WM_APP, WM_CLOSE, WM_CONTEXTMENU,
    WM_DISPLAYCHANGE, WM_ENDSESSION, WM_MOUSEMOVE, WM_POWERBROADCAST, WM_SETTINGCHANGE, WM_TIMER,
    WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use card::Card;
use fallback::{TrayReason, should_retry_widget};
use menu::{MenuCommand, Model};
use notify::Notifier;
use tray::Tray;
use widget::{Hover, Widgets};

use crate::alerts::Alerts;

const NIN_KEYSELECT: u32 = NIN_SELECT | NINF_KEY;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceView {
    pub key: DeviceKey,
    pub glyph: char,
    pub text: String,
    pub dimmed: bool,
    pub charging: bool,

    pub full: bool,
    pub low: bool,

    pub caption: Option<String>,

    pub tooltip: String,
}

impl DeviceView {
    fn looks_like(&self, other: &DeviceView) -> bool {
        (
            &self.key,
            self.glyph,
            &self.text,
            self.dimmed,
            self.charging,
            self.full,
            self.low,
            &self.caption,
        ) == (
            &other.key,
            other.glyph,
            &other.text,
            other.dimmed,
            other.charging,
            other.full,
            other.low,
            &other.caption,
        )
    }
}

struct Tips<'a> {
    kept: &'a HashMap<DeviceKey, Vec<Sample>>,

    now: Ms,

    unix_now: u64,
}

impl<'a> Tips<'a> {
    fn new(kept: &'a HashMap<DeviceKey, Vec<Sample>>) -> Tips<'a> {
        Tips {
            kept,
            now: tick_ms(),
            unix_now: unix_now_ms(),
        }
    }

    fn text(&self, s: &DeviceState) -> String {
        let samples = self.kept.get(&s.key).map_or(&[][..], Vec::as_slice);
        let left = history::time_left(samples, self.unix_now);
        card::card_text(s, left, self.now).join("\n")
    }
}

fn views(states: &[DeviceState], settings: &Settings, tips: Option<&Tips>) -> Vec<DeviceView> {
    let shown: Vec<&DeviceState> = settings
        .ordered(states)
        .into_iter()
        .filter(|s| !settings.hidden.contains(&s.key))
        .collect();
    let captions = captions_for(&shown);
    shown
        .iter()
        .zip(captions)
        .map(|(s, caption)| {
            let tooltip = tips.map(|t| t.text(s)).unwrap_or_default();
            view(s, settings.threshold(&s.key), caption, tooltip)
        })
        .collect()
}

fn captions_for(shown: &[&DeviceState]) -> Vec<Option<String>> {
    let words: Vec<Option<String>> = shown
        .iter()
        .map(|s| distinguishing_word(s, shown).map(str::to_uppercase))
        .collect();
    let mut captions: Vec<Option<String>> = words
        .iter()
        .map(|w| w.as_ref().map(|w| w.chars().take(3).collect()))
        .collect();
    for i in clashes(shown, &captions) {
        captions[i] = words[i].as_ref().map(|w| {
            let from = w.char_indices().rev().nth(2).map_or(0, |(at, _)| at);
            w[from..].to_owned()
        });
    }
    let clashing = clashes(shown, &captions);
    for &i in &clashing {
        let before = clashing
            .iter()
            .filter(|&&j| j < i && shown[j].kind == shown[i].kind)
            .count();
        captions[i] = Some((before + 1).to_string());
    }
    captions
}

fn clashes(shown: &[&DeviceState], captions: &[Option<String>]) -> Vec<usize> {
    (0..shown.len())
        .filter(|&i| {
            captions[i].is_some()
                && (0..shown.len())
                    .any(|j| j != i && shown[j].kind == shown[i].kind && captions[j] == captions[i])
        })
        .collect()
}

fn distinguishing_word<'a>(s: &'a DeviceState, shown: &[&DeviceState]) -> Option<&'a str> {
    fn longest<'a>(words: impl Iterator<Item = &'a str>) -> Option<&'a str> {
        words.reduce(|best, w| {
            if w.chars().count() > best.chars().count() {
                w
            } else {
                best
            }
        })
    }
    let others: Vec<&str> = shown
        .iter()
        .filter(|o| o.kind == s.kind && o.key != s.key)
        .map(|o| o.name.as_str())
        .collect();
    if others.is_empty() {
        return None;
    }
    let shared = |word: &str| {
        others.iter().any(|name| {
            name.split_whitespace()
                .any(|w| w.eq_ignore_ascii_case(word))
        })
    };
    let words = || s.name.split_whitespace();
    longest(words().filter(|w| !shared(w))).or_else(|| longest(words()))
}

fn view(
    s: &DeviceState,
    threshold: Threshold,
    caption: Option<String>,
    tooltip: String,
) -> DeviceView {
    let glyph = match s.kind {
        DeviceKind::Mouse => '\u{E962}',
        DeviceKind::Keyboard => '\u{E765}',
        DeviceKind::Headset => '\u{E7F6}',
        DeviceKind::Speaker => '\u{E7F5}',
        DeviceKind::Controller => render::CONTROLLER,
        DeviceKind::Other => '\u{E83F}',
    };
    let connected = s.presence != Presence::Offline;
    let low = connected
        && match (s.level, threshold) {
            (Some(Level::Percent(p)), Threshold::Percent(t)) => p <= t,

            (Some(Level::Coarse(c)), Threshold::Percent(_)) => c <= CoarseLevel::Low,
            _ => false,
        };
    let text = if connected {
        s.level.map_or_else(|| "?".to_owned(), level_text)
    } else {
        "×".to_owned()
    };
    DeviceView {
        key: s.key.clone(),
        glyph,
        text,
        dimmed: s.presence != Presence::Online,
        charging: connected && s.charge == Charge::Charging,
        full: connected && s.charge == Charge::Full,
        low,
        caption,
        tooltip,
    }
}

fn level_text(level: Level) -> String {
    match level {
        Level::Percent(p) => format!("{p}%"),
        Level::Coarse(c) => match c {
            CoarseLevel::Critical => "Critical",
            CoarseLevel::Low => "Low",
            CoarseLevel::Good => "Good",
            CoarseLevel::Full => "Full",
        }
        .to_owned(),
    }
}

fn label(s: &DeviceState) -> String {
    if s.presence == Presence::Offline {
        return format!("{} — disconnected", s.name);
    }
    let text = s.level.map_or_else(|| "?".to_owned(), level_text);
    let mut label = format!("{} — {text}", s.name);
    if s.charge == Charge::Charging {
        label.push_str(" charging");
    }
    label
}

const HOST_CLASS: PCWSTR = w!("BatterySightHost");
const WIDGET_CLASS: PCWSTR = w!("BatterySightWidget");
const HISTORY_CLASS: PCWSTR = w!("BatterySightHistory");
const CARD_CLASS: PCWSTR = w!("BatterySightCard");

const WM_APP_CHANGED: u32 = WM_APP + 1;

const WM_APP_LAYOUT: u32 = WM_APP + 2;

const WM_APP_PARTS: u32 = WM_APP + 3;

const WM_APP_TASKBAR_CREATED: u32 = WM_APP + 4;

const WM_APP_ENVIRONMENT: u32 = WM_APP + 5;

const WM_APP_AUTOSTART_FAILED: u32 = WM_APP + 6;

const WM_APP_CHECK_WIDGET: u32 = WM_APP + 7;

const WM_APP_EXIT: u32 = WM_APP + 8;

const WM_APP_MENU: u32 = WM_APP + 9;

const WM_APP_TRAY: u32 = WM_APP + 10;

const WM_APP_SELF_RETRY: u32 = WM_APP + 11;

const WM_APP_NOTIFY_DONE: u32 = WM_APP + 12;

const WM_APP_RESUMED: u32 = WM_APP + 13;

const WM_APP_SUSPENDING: u32 = WM_APP + 14;

const WM_APP_HOVER: u32 = WM_APP + 15;

const WM_APP_HOVER_DUE: u32 = WM_APP + 16;

const WM_APP_HOVER_END: u32 = WM_APP + 17;

const WM_APP_TIPS: u32 = WM_APP + 18;

pub(super) const WM_APP_PING: u32 = WM_APP + 19;

pub(super) const WM_APP_WIDGET_HIDDEN: u32 = WM_APP + 20;

pub(super) const WM_APP_WIDGET_SHOWN: u32 = WM_APP + 21;

const MAX_PENDING_SHOW_REARMS: u8 = 2;

const HEARTBEAT_TIMER: usize = 1;

const WIDGET_CHECK_TIMER: usize = 2;
const WIDGET_CHECK_MS: u32 = 5_000;

const SELF_RETRY_TIMER: usize = 3;

const NOTIFY_TIMER: usize = 4;

const HOVER_TIMER: usize = 5;

fn hover_delay() -> u32 {
    unsafe { GetDoubleClickTime() }
}

const DEBUG_STALL: Duration = Duration::from_secs(10);

static HOST: AtomicIsize = AtomicIsize::new(0);

static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

static DEBUG_STALL_ARMED: AtomicBool = AtomicBool::new(false);

static DEBUG_NO_ANCHOR_ARMED: AtomicBool = AtomicBool::new(false);

static STORE: Mutex<Option<Store>> = Mutex::new(None);

thread_local! {

    static UI: RefCell<Option<Ui>> = const { RefCell::new(None) };

    static LAYOUT_PENDING: Cell<bool> = const { Cell::new(false) };

    static HOVER_PENDING: Cell<bool> = const { Cell::new(false) };

    static TIPS_PENDING: Cell<bool> = const { Cell::new(false) };

    static ENV_PENDING: Cell<bool> = const { Cell::new(false) };

    static MENU_OPEN: Cell<bool> = const { Cell::new(false) };
}

pub struct Options {
    pub tray: Option<TrayReason>,

    pub watchdog_trips: u8,

    pub watchdog_detail: Option<watchdog::TripDetail>,

    pub debug_stall: bool,

    pub debug_no_anchor: bool,
}

pub fn run(options: &Options, store: Store, mut settings: Settings, samples: Vec<Sample>) -> i32 {
    watchdog::set_trips(options.watchdog_trips);
    *STORE.lock().unwrap_or_else(PoisonError::into_inner) = Some(store);
    DEBUG_STALL_ARMED.store(options.debug_stall, Ordering::Relaxed);
    DEBUG_NO_ANCHOR_ARMED.store(options.debug_no_anchor, Ordering::Relaxed);
    let Some(host) = create_host() else {
        stop_store();
        return 1;
    };

    let runtime = match runtime::start(Box::new(|| post(WM_APP_CHANGED))) {
        Ok(runtime) => runtime,
        Err(_) => {
            let _ = unsafe { DestroyWindow(host) };
            stop_store();
            return 1;
        }
    };

    runtime.set_intervals(settings.interval_gaps());

    dwrite::init();
    let light = light_theme();
    let states = read_snapshot(&runtime);
    let unix_now = unix_now_ms();
    let mut history = HashMap::new();
    history::add(&mut history, samples, unix_now);
    let history_read = ask_store(Store::history_loaded);
    if prune_names(
        &mut settings,
        &states,
        &history,
        history_read,
        settings_loaded(),
    ) {
        let pruned = settings.clone();
        with_store(|store| store.save_settings(pruned));
    }

    let plain = views(&states, &settings, None);
    let widgets = match options.tray {
        Some(reason) => Err(reason),
        None => Widgets::new(
            &plain,
            light,
            &settings.monitors,
            settings.widget_side,
            settings.widget_offset,
        )
        .map_err(|_| TrayReason::CreateFailed),
    };
    let (surface, tray_reason, views) = match widgets {
        Ok(widgets) if start_widget_checks(host) => (Surface::Widgets(widgets), None, plain),
        Ok(widgets) => {
            drop(widgets);
            fallback::trace(TrayReason::CreateFailed);
            let views = views(&states, &settings, Some(&Tips::new(&history)));
            let mut tray = Tray::new(host);
            tray.show(&views, light);
            (Surface::Tray(tray), Some(TrayReason::CreateFailed), views)
        }
        Err(reason) => {
            fallback::trace_with_detail(reason, options.watchdog_detail);
            let views = views(&states, &settings, Some(&Tips::new(&history)));
            let mut tray = Tray::new(host);
            tray.show(&views, light);
            (Surface::Tray(tray), Some(reason), views)
        }
    };
    let mut ui = Ui {
        host,
        runtime,
        settings,
        exe: std::env::current_exe().ok(),
        views,
        light,
        surface,
        tray_reason,
        self_retry: None,
        watchdog_attempts: 0,
        pending_show_wait: None,
        alerts: Alerts::default(),
        notifier: Notifier::new(host),
        history,
        recorder: Recorder::default(),
        card: Card::new(host),
        hover: None,
    };

    ui.session_break();
    ui.record(&states);
    ui.schedule_self_retry();
    UI.with(|cell| *cell.borrow_mut() = Some(ui));
    let mut msg = MSG::default();

    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
        watchdog::beat();

        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    stop_store();
    history_window::close();

    unsafe {
        let _ = KillTimer(Some(host), HEARTBEAT_TIMER);
        let _ = KillTimer(Some(host), WIDGET_CHECK_TIMER);
        let _ = KillTimer(Some(host), SELF_RETRY_TIMER);
        let _ = KillTimer(Some(host), NOTIFY_TIMER);
        let _ = KillTimer(Some(host), HOVER_TIMER);
        let _ = DestroyWindow(host);
    }
    dwrite::shutdown();
    0
}

enum Surface {
    Widgets(Widgets),
    Tray(Tray),
}

struct Ui {
    host: HWND,
    runtime: RuntimeHandle,

    settings: Settings,

    exe: Option<PathBuf>,

    views: Vec<DeviceView>,

    light: bool,
    surface: Surface,

    tray_reason: Option<TrayReason>,

    self_retry: Option<SelfRetry>,

    watchdog_attempts: u8,

    pending_show_wait: Option<((usize, usize), u8)>,

    alerts: Alerts,
    notifier: Notifier,

    history: HashMap<DeviceKey, Vec<Sample>>,
    recorder: Recorder,

    card: Card,

    hover: Option<Hover>,
}

struct SelfRetry {
    since: Instant,
    done: u8,
}

impl Ui {
    fn handle(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) {
        match msg {
            WM_APP_CHANGED => self.changed(),
            WM_APP_LAYOUT => {
                self.show();
                self.follow_hover(None);
            }
            WM_APP_PARTS => {
                if let Surface::Widgets(w) = &mut self.surface {
                    w.take_parts();
                }
                self.show();
                self.follow_hover(None);
            }
            WM_APP_TASKBAR_CREATED => {
                self.end_hover();

                self.notifier.remove();
                if self.retry_widget(true, false) {
                    return;
                }
                let result = match &mut self.surface {
                    Surface::Widgets(w) => w.taskbar_created(&self.views, self.light),
                    Surface::Tray(t) => {
                        t.readd(&self.views, self.light);
                        Ok(())
                    }
                };
                if result.is_err() {
                    self.fall_back_to_tray(TrayReason::CreateFailed);
                } else if matches!(self.surface, Surface::Widgets(_)) {
                    check_widget_later(self.host);
                }
            }
            WM_APP_ENVIRONMENT => {
                self.end_hover();
                self.light = light_theme();
                if self.retry_widget(true, false) {
                    return;
                }
                let result = match &mut self.surface {
                    Surface::Widgets(w) => w.environment_changed(&self.views, self.light),
                    Surface::Tray(t) => {
                        t.show(&self.views, self.light);
                        Ok(())
                    }
                };
                if result.is_err() {
                    self.fall_back_to_tray(TrayReason::CreateFailed);
                }
            }
            WM_APP_AUTOSTART_FAILED => {
                let wanted = wp.0 != 0;
                if self.settings.autostart == wanted {
                    self.settings.autostart = !wanted;
                    self.save();
                }
            }
            WM_APP_CHECK_WIDGET => {
                if let Surface::Widgets(w) = &mut self.surface {
                    if wp.0 != 0 {
                        if w.on_position_failed(wp.0, lp.0 as usize) && w.missing() {
                            self.fall_back_to_tray(TrayReason::NoAnchor);
                        }
                    } else if take_debug_no_anchor() {
                        self.pending_show_wait = None;
                        self.fall_back_to_tray(TrayReason::NoAnchor);
                    } else if w.missing() {
                        if let Some(key) = w.pending_show_key()
                            && should_rearm_pending_show(&mut self.pending_show_wait, key)
                        {
                            check_widget_later(self.host);
                        } else {
                            self.pending_show_wait = None;
                            self.fall_back_to_tray(TrayReason::NoAnchor);
                        }
                    } else {
                        self.pending_show_wait = None;
                        self.self_retry = None;
                    }
                } else if wp.0 == 0 {
                    self.retry_widget(false, false);
                }
            }
            WM_APP_SELF_RETRY if self.can_retry_widget() => {
                if !self.retry_widget(false, true) {
                    self.schedule_self_retry();
                }
            }
            WM_APP_NOTIFY_DONE => self.notifier.remove(),

            WM_APP_SUSPENDING | WM_APP_RESUMED => self.session_break(),
            WM_APP_HOVER => self.hover(),
            WM_APP_HOVER_DUE => self.hover_due(),
            WM_APP_HOVER_END => self.end_hover(),

            WM_APP_WIDGET_HIDDEN => {
                if let Surface::Widgets(w) = &mut self.surface {
                    w.on_hidden(wp.0);
                }
            }
            WM_APP_WIDGET_SHOWN => {
                if let Surface::Widgets(w) = &mut self.surface {
                    w.on_shown(wp.0);
                }
            }
            WM_APP_TIPS => self.update_views(&read_snapshot(&self.runtime)),
            _ => {}
        }
    }

    fn changed(&mut self) {
        let states = read_snapshot(&self.runtime);
        if names_need_saving(&mut self.settings, &states, settings_loaded()) {
            self.save();
        }
        self.record(&states);
        self.update_views(&states);
        self.follow_hover(Some(&states));
        let alerts = self.alerts.check(&states, &self.settings);
        let Some(first) = alerts.first() else {
            return;
        };

        let on = match &self.surface {
            Surface::Tray(t) => t.icon_id(&first.key),
            Surface::Widgets(_) => None,
        };
        let mut view = self.views.iter().find(|v| v.key == first.key).cloned();

        if let Some(v) = view.as_mut().filter(|v| v.tooltip.is_empty())
            && let Some(s) = states.iter().find(|s| s.key == v.key)
        {
            v.tooltip = Tips::new(&self.history).text(s);
        }
        self.notifier.show(&alerts, on, view.as_ref(), self.light);
    }

    fn record(&mut self, states: &[DeviceState]) {
        let now = unix_now_ms();
        let samples = self.recorder.observe(states, now);
        self.keep(samples, states, now);
    }

    fn session_break(&mut self) {
        let now = unix_now_ms();
        let samples = self.recorder.session_break(&self.history, now);
        self.keep(samples, &read_snapshot(&self.runtime), now);
    }

    fn keep(&mut self, samples: Vec<Sample>, states: &[DeviceState], now: u64) {
        if !samples.is_empty() {
            with_store(|store| {
                for s in &samples {
                    store.append_history(s.to_line());
                }
            });
            history::add(&mut self.history, samples.iter().cloned(), now);
        }
        if history_window::is_open() {
            let devices = history_window::devices(states, &self.settings, &self.history);
            history_window::update(devices, &samples);
        }
    }

    fn open_history(&self) {
        let states = read_snapshot(&self.runtime);
        let devices = history_window::devices(&states, &self.settings, &self.history);
        history_window::open(devices, &self.history);
    }

    fn update_views(&mut self, states: &[DeviceState]) {
        let views = self.views_of(states, matches!(self.surface, Surface::Tray(_)));
        if views == self.views {
            return;
        }
        let looks = views.len() != self.views.len()
            || views.iter().zip(&self.views).any(|(a, b)| !a.looks_like(b));
        self.views = views;
        match &mut self.surface {
            Surface::Widgets(_) if !looks => return,
            Surface::Widgets(w) => w.invalidate(),
            Surface::Tray(_) => {}
        }
        self.show();
    }

    fn views_of(&self, states: &[DeviceState], tips: bool) -> Vec<DeviceView> {
        let tips = tips.then(|| Tips::new(&self.history));
        views(states, &self.settings, tips.as_ref())
    }

    fn hover(&mut self) {
        let Some(hover) = self.hit() else {
            self.end_hover();
            return;
        };
        if self.hover.as_ref().is_some_and(|h| h.key == hover.key) {
            if self.card.shown().is_some() && self.hover.as_ref() != Some(&hover) {
                self.hover = Some(hover);
                self.show_card(&read_snapshot(&self.runtime));
            }
            return;
        }
        self.hover = Some(hover);
        if self.card.shown().is_some() {
            self.show_card(&read_snapshot(&self.runtime));
        } else {
            unsafe { SetTimer(Some(self.host), HOVER_TIMER, hover_delay(), None) };
        }
    }

    fn follow_hover(&mut self, fresh: Option<&[DeviceState]>) {
        if self.hover.is_none() {
            return;
        }
        let Some(hover) = self.hit() else {
            self.end_hover();
            return;
        };
        let moved = self.hover.as_ref() != Some(&hover);
        if self.card.shown().is_none() || (fresh.is_none() && !moved) {
            return;
        }
        self.hover = Some(hover);
        match fresh {
            Some(states) => self.show_card(states),
            None => self.show_card(&read_snapshot(&self.runtime)),
        }
    }

    fn hover_due(&mut self) {
        let Some(hover) = self.hit() else {
            self.end_hover();
            return;
        };
        if self.hover.as_ref().is_some_and(|h| h.key == hover.key) {
            self.hover = Some(hover);
            self.show_card(&read_snapshot(&self.runtime));
        }
    }

    fn hit(&self) -> Option<Hover> {
        let Surface::Widgets(w) = &self.surface else {
            return None;
        };
        if MENU_OPEN.get() {
            return None;
        }
        let mut at = POINT::default();

        unsafe { GetCursorPos(&mut at) }.ok()?;
        w.hit(at)
    }

    fn show_card(&mut self, states: &[DeviceState]) {
        let Some(hover) = &self.hover else {
            return;
        };
        let shown = self.views.iter().any(|v| v.key == hover.key);
        let Some(state) = states.iter().find(|s| shown && s.key == hover.key) else {
            self.end_hover();
            return;
        };
        let samples = self.history.get(&hover.key).map_or(&[][..], Vec::as_slice);
        let left = history::time_left(samples, unix_now_ms());
        let lines = card::card_text(state, left, tick_ms());
        self.card.show(hover, &lines, self.light);
        if self.card.shown().is_none() {
            self.hover = None;
        }
    }

    fn end_hover(&mut self) {
        let _ = unsafe { KillTimer(Some(self.host), HOVER_TIMER) };
        self.hover = None;
        self.card.hide();
    }

    fn set_surface(&mut self, surface: Surface) {
        self.end_hover();
        self.notifier.remove();
        self.pending_show_wait = None;
        self.surface = surface;
    }

    fn show(&mut self) {
        let result = match &mut self.surface {
            Surface::Widgets(w) => w.layout(
                &self.views,
                self.light,
                &self.settings.monitors,
                self.settings.widget_side,
                self.settings.widget_offset,
            ),
            Surface::Tray(t) => {
                t.show(&self.views, self.light);
                Ok(())
            }
        };
        if result.is_err() {
            self.fall_back_to_tray(TrayReason::CreateFailed);
        }
    }

    fn fall_back_to_tray(&mut self, reason: TrayReason) {
        self.tray_reason = Some(reason);
        self.sync_watchdog_attempts();

        unsafe {
            let _ = KillTimer(Some(self.host), WIDGET_CHECK_TIMER);
        }

        self.views = self.views_of(&read_snapshot(&self.runtime), true);
        let mut tray = Tray::new(self.host);
        tray.show(&self.views, self.light);

        self.set_surface(Surface::Tray(tray));

        watchdog::arm(false);
        unsafe {
            let _ = KillTimer(Some(self.host), HEARTBEAT_TIMER);
        }

        fallback::trace(reason);
        self.schedule_self_retry();
    }

    fn sync_watchdog_attempts(&mut self) {
        if watchdog::trips() == 0 && self.tray_reason != Some(TrayReason::Watchdog) {
            self.watchdog_attempts = 0;
        }
    }

    fn watchdog_guarded(&self) -> bool {
        self.tray_reason == Some(TrayReason::Watchdog) || watchdog::trips() > 0
    }

    fn can_retry_widget(&self) -> bool {
        if self.settings.display != DisplayMode::Widget {
            return false;
        }
        let Some(reason) = self.tray_reason else {
            return false;
        };
        if self.watchdog_guarded() {
            should_retry_widget(reason, watchdog::trips())
                && fallback::has_retry_budget(
                    TrayReason::Watchdog,
                    watchdog::trips(),
                    self.watchdog_attempts,
                )
        } else {
            should_retry_widget(reason, watchdog::trips())
        }
    }

    fn schedule_self_retry(&mut self) {
        self.sync_watchdog_attempts();
        if !self.tray_reason.is_some_and(|reason| {
            self.settings.display == DisplayMode::Widget
                && should_retry_widget(reason, watchdog::trips())
        }) {
            return;
        }
        let guarded = self.watchdog_guarded();
        let initial_done = if guarded { self.watchdog_attempts } else { 0 };
        let s = self.self_retry.get_or_insert_with(|| SelfRetry {
            since: Instant::now(),
            done: initial_done,
        });
        if guarded {
            s.done = self.watchdog_attempts;
        }
        if fallback::next_self_retry(s.done).is_none() {
            return;
        }
        if guarded && watchdog::fullscreen_app_active() {
            s.since = Instant::now();
            unsafe {
                SetTimer(
                    Some(self.host),
                    SELF_RETRY_TIMER,
                    fallback::FULLSCREEN_WAIT_MS,
                    None,
                )
            };
            return;
        }
        let elapsed = u64::try_from(s.since.elapsed().as_millis()).unwrap_or(u64::MAX);
        if let Some(delay) = fallback::self_retry_delay(s.done, elapsed) {
            unsafe { SetTimer(Some(self.host), SELF_RETRY_TIMER, delay, None) };
        }
    }

    fn retry_widget(&mut self, again_later: bool, from_timer: bool) -> bool {
        self.sync_watchdog_attempts();
        if !self.can_retry_widget() {
            return false;
        }
        let guarded = self.watchdog_guarded();
        if guarded {
            let s = self.self_retry.get_or_insert_with(|| SelfRetry {
                since: Instant::now(),
                done: self.watchdog_attempts,
            });
            if !fallback::has_retry_budget(
                TrayReason::Watchdog,
                watchdog::trips(),
                self.watchdog_attempts,
            ) {
                return false;
            }
            if watchdog::fullscreen_app_active() {
                s.since = Instant::now();
                unsafe {
                    SetTimer(
                        Some(self.host),
                        SELF_RETRY_TIMER,
                        fallback::FULLSCREEN_WAIT_MS,
                        None,
                    )
                };
                return false;
            }
            self.watchdog_attempts = self.watchdog_attempts.saturating_add(1);
            s.done = self.watchdog_attempts;
        } else if from_timer {
            let s = self.self_retry.get_or_insert_with(|| SelfRetry {
                since: Instant::now(),
                done: 0,
            });
            s.done = s.done.saturating_add(1);
        }

        if !arm_watchdog_for_restore() {
            return false;
        }
        let widgets = if widget::primary_anchor_ready() {
            Widgets::new(
                &self.views,
                self.light,
                &self.settings.monitors,
                self.settings.widget_side,
                self.settings.widget_offset,
            )
            .ok()
            .filter(Widgets::shown)
        } else {
            None
        };
        let Some(widgets) = widgets else {
            watchdog::arm(false);
            if again_later && self.can_retry_widget() {
                check_widget_later(self.host);
            }
            return false;
        };

        if !start_widget_checks(self.host) {
            drop(widgets);
            watchdog::arm(false);
            return false;
        }
        let _ = unsafe { KillTimer(Some(self.host), SELF_RETRY_TIMER) };
        self.tray_reason = None;
        self.self_retry = None;

        self.set_surface(Surface::Widgets(widgets));
        true
    }

    fn choose_widget(&mut self) {
        watchdog::set_trips(0);
        self.watchdog_attempts = 0;
        if matches!(self.surface, Surface::Widgets(_)) {
            return;
        }

        let _ = unsafe { KillTimer(Some(self.host), SELF_RETRY_TIMER) };
        self.self_retry = None;
        if !arm_watchdog_for_restore() {
            self.tray_reason = Some(TrayReason::CreateFailed);
            fallback::trace(TrayReason::CreateFailed);
            self.schedule_self_retry();
            return;
        }
        match Widgets::new(
            &self.views,
            self.light,
            &self.settings.monitors,
            self.settings.widget_side,
            self.settings.widget_offset,
        ) {
            Ok(widgets) if start_widget_checks(self.host) => {
                self.tray_reason = None;

                self.set_surface(Surface::Widgets(widgets));
            }
            Ok(widgets) => {
                drop(widgets);
                watchdog::arm(false);
                self.tray_reason = Some(TrayReason::CreateFailed);
                fallback::trace(TrayReason::CreateFailed);
                self.schedule_self_retry();
            }
            Err(_) => {
                watchdog::arm(false);
                self.tray_reason = Some(TrayReason::CreateFailed);
                fallback::trace(TrayReason::CreateFailed);
                self.schedule_self_retry();
            }
        }
    }

    fn choose_tray(&mut self) {
        match self.surface {
            Surface::Widgets(_) => self.fall_back_to_tray(TrayReason::UserChoice),
            Surface::Tray(_) => {
                self.tray_reason = Some(TrayReason::UserChoice);
                self.self_retry = None;

                unsafe {
                    let _ = KillTimer(Some(self.host), SELF_RETRY_TIMER);
                    let _ = KillTimer(Some(self.host), WIDGET_CHECK_TIMER);
                }
            }
        }
    }

    fn apply(&mut self, command: MenuCommand) {
        match command {
            MenuCommand::Refresh => {
                self.runtime.refresh_now();
                return;
            }
            MenuCommand::History => {
                self.open_history();
                return;
            }
            MenuCommand::CheckLatestUpdate => {
                releases::open();
                return;
            }
            MenuCommand::Exit => {
                post(WM_APP_EXIT);
                return;
            }

            MenuCommand::Autostart(_) if self.exe.is_none() => return,
            _ => {}
        }
        let shown = self.shown_keys();
        let effective_side = self.effective_widget_side();
        let changed = menu::change(&mut self.settings, &command, &shown, effective_side);
        if changed {
            self.save();
        }
        match command {
            MenuCommand::ShowAs(DisplayMode::Widget) => self.choose_widget(),
            MenuCommand::ShowAs(DisplayMode::Tray) => self.choose_tray(),
            _ if !changed => {}
            MenuCommand::ToggleShown(_) | MenuCommand::MoveLeft(_) | MenuCommand::MoveRight(_) => {
                self.update_views(&read_snapshot(&self.runtime));
            }
            MenuCommand::Threshold(key, _) => {
                self.alerts.rearm(&key);
                self.update_views(&read_snapshot(&self.runtime));
            }

            MenuCommand::Interval(..) => self.runtime.set_intervals(self.settings.interval_gaps()),
            MenuCommand::ShowOn(_)
            | MenuCommand::WidgetSide(_)
            | MenuCommand::NudgeWidgetLeft
            | MenuCommand::NudgeWidgetRight
            | MenuCommand::ResetWidgetOffset => {
                if matches!(self.surface, Surface::Widgets(_)) {
                    self.show();
                    self.follow_hover(None);
                    if matches!(self.surface, Surface::Widgets(_)) {
                        check_widget_later(self.host);
                    }
                } else {
                    self.retry_widget(true, false);
                }
            }
            MenuCommand::Autostart(on) => {
                if let Some(exe) = self.exe.clone() {
                    with_store(|store| store.run(Box::new(move || write_autostart(&exe, on))));
                }
            }

            MenuCommand::History
            | MenuCommand::Refresh
            | MenuCommand::Exit
            | MenuCommand::CheckLatestUpdate => {}
        }
    }

    fn shown_keys(&self) -> Vec<DeviceKey> {
        self.views.iter().map(|v| v.key.clone()).collect()
    }

    fn save(&self) {
        let settings = self.settings.clone();
        with_store(|store| store.save_settings(settings));
    }

    fn exit(self) {
        watchdog::set_exiting();
        drop(self.card);
        drop(self.surface);
        drop(self.notifier);
        watchdog::arm(false);

        stop_store();
        history_window::close();
        self.runtime.stop();

        unsafe { PostQuitMessage(0) };
    }

    fn effective_widget_side(&self) -> batterysight_core::settings::WidgetSide {
        match &self.surface {
            Surface::Widgets(w) => w.effective_side(),
            Surface::Tray(_) => self.settings.widget_side,
        }
    }

    fn menu_model(&self) -> Model {
        Model::new(
            &read_snapshot(&self.runtime),
            &self.settings,
            &widget::monitors(),
            self.tray_reason,
            self.exe.is_some(),
            self.effective_widget_side(),
        )
    }
}

fn write_autostart(exe: &Path, on: bool) {
    if let Err(e) = crate::autostart::set(exe, on) {
        ui_line(&format!("autostart not changed: {e}"));
        post_with(WM_APP_AUTOSTART_FAILED, usize::from(on));
    }
}

fn with_store(f: impl FnOnce(&Store)) {
    let guard = match STORE.try_lock() {
        Ok(guard) => guard,
        Err(TryLockError::Poisoned(e)) => e.into_inner(),
        Err(TryLockError::WouldBlock) => return,
    };
    if let Some(store) = guard.as_ref() {
        f(store);
    }
}

fn ask_store(question: impl FnOnce(&Store) -> bool) -> bool {
    let mut answer = false;
    with_store(|store| answer = question(store));
    answer
}

fn settings_loaded() -> bool {
    ask_store(Store::settings_loaded)
}

fn names_need_saving(settings: &mut Settings, states: &[DeviceState], loaded: bool) -> bool {
    settings.remember_names(states) && loaded
}

fn prune_names(
    settings: &mut Settings,
    states: &[DeviceState],
    history: &HashMap<DeviceKey, Vec<Sample>>,
    history_read: bool,
    loaded: bool,
) -> bool {
    history_read
        && settings
            .forget_names(|key| history.contains_key(key) || states.iter().any(|s| &s.key == key))
        && loaded
}

pub fn stop_store() {
    let store = match STORE.try_lock() {
        Ok(mut guard) => guard.take(),
        Err(TryLockError::Poisoned(e)) => e.into_inner().take(),
        Err(TryLockError::WouldBlock) => None,
    };
    if let Some(store) = store {
        store.stop();
    }
}

fn read_snapshot(runtime: &RuntimeHandle) -> Vec<DeviceState> {
    runtime
        .snapshot
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

fn with_ui<R>(f: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    UI.with(|ui| ui.try_borrow_mut().ok()?.as_mut().map(f))
}

fn ui_busy() -> bool {
    UI.with(|ui| ui.try_borrow_mut().is_err())
}

fn post(msg: u32) {
    let _ = post_with(msg, 0);
}

fn try_post(msg: u32) -> bool {
    post_with(msg, 0)
}

fn host() -> HWND {
    HWND(HOST.load(Ordering::Relaxed) as *mut c_void)
}

fn post_with(msg: u32, wparam: usize) -> bool {
    post_pair(msg, wparam, 0)
}

pub(super) fn post_pair(msg: u32, wparam: usize, lparam: isize) -> bool {
    let host = host();
    !host.is_invalid()
        && unsafe { PostMessageW(Some(host), msg, WPARAM(wparam), LPARAM(lparam)) }.is_ok()
}

fn schedule_layout() {
    post_once(&LAYOUT_PENDING, WM_APP_LAYOUT);
}

fn schedule_hover() {
    post_once(&HOVER_PENDING, WM_APP_HOVER);
}

fn post_once(pending: &'static LocalKey<Cell<bool>>, msg: u32) {
    if !pending.replace(true) && !try_post(msg) {
        pending.set(false);
    }
}

fn clear_pending(msg: u32) {
    match msg {
        WM_APP_LAYOUT => LAYOUT_PENDING.set(false),
        WM_APP_ENVIRONMENT => ENV_PENDING.set(false),
        WM_APP_HOVER => HOVER_PENDING.set(false),
        WM_APP_TIPS => TIPS_PENDING.set(false),
        _ => {}
    }
}

fn check_widget_later(host: HWND) {
    unsafe { SetTimer(Some(host), WIDGET_CHECK_TIMER, WIDGET_CHECK_MS, None) };
}

fn should_rearm_pending_show(wait: &mut Option<((usize, usize), u8)>, key: (usize, usize)) -> bool {
    let count = match *wait {
        Some((prev, n)) if prev == key => n,
        _ => 0,
    };
    if count < MAX_PENDING_SHOW_REARMS {
        *wait = Some((key, count + 1));
        true
    } else {
        *wait = None;
        false
    }
}

fn arm_watchdog_for_restore() -> bool {
    watchdog::arm(true);
    if !watchdog::spawn() {
        watchdog::arm(false);
        return false;
    }
    true
}

fn start_widget_checks(host: HWND) -> bool {
    if !arm_watchdog_for_restore() {
        return false;
    }

    unsafe { SetTimer(Some(host), HEARTBEAT_TIMER, watchdog::INTERVAL_MS, None) };
    check_widget_later(host);
    true
}

fn take_debug_stall() -> bool {
    DEBUG_STALL_ARMED.swap(false, Ordering::Relaxed)
}

fn take_debug_no_anchor() -> bool {
    DEBUG_NO_ANCHOR_ARMED.swap(false, Ordering::Relaxed)
}

fn hinstance() -> HINSTANCE {
    unsafe { GetModuleHandleW(PCWSTR::null()) }
        .map_or_else(|_| HINSTANCE::default(), |m| HINSTANCE(m.0))
}

pub fn unix_now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

fn tick_ms() -> Ms {
    unsafe { GetTickCount64() }
}

fn create_host() -> Option<HWND> {
    let instance = hinstance();

    unsafe {
        let host_class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(host_proc),
            hInstance: instance,
            lpszClassName: HOST_CLASS,
            ..Default::default()
        };
        let widget_class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(widget::widget_proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: WIDGET_CLASS,
            ..Default::default()
        };
        let history_class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,

            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(history_window::window_proc),
            hInstance: instance,

            hIcon: LoadIconW(Some(instance), PCWSTR(1 as _)).unwrap_or_default(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: HISTORY_CLASS,
            ..Default::default()
        };
        let card_class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(card::window_proc),
            hInstance: instance,
            lpszClassName: CARD_CLASS,
            ..Default::default()
        };
        if RegisterClassExW(&host_class) == 0
            || RegisterClassExW(&widget_class) == 0
            || RegisterClassExW(&history_class) == 0
            || RegisterClassExW(&card_class) == 0
        {
            return None;
        }
        TASKBAR_CREATED.store(
            RegisterWindowMessageW(w!("TaskbarCreated")),
            Ordering::Relaxed,
        );
        let host = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            HOST_CLASS,
            w!("BatterySight"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )
        .ok()?;
        HOST.store(host.0 as isize, Ordering::Relaxed);
        Some(host)
    }
}

unsafe extern "system" fn host_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let taskbar_created = TASKBAR_CREATED.load(Ordering::Relaxed);
    match msg {
        WM_TIMER if wp.0 == WIDGET_CHECK_TIMER => {
            let _ = unsafe { KillTimer(Some(hwnd), WIDGET_CHECK_TIMER) };
            post(WM_APP_CHECK_WIDGET);
        }
        WM_TIMER if wp.0 == SELF_RETRY_TIMER => {
            let _ = unsafe { KillTimer(Some(hwnd), SELF_RETRY_TIMER) };
            post(WM_APP_SELF_RETRY);
        }
        WM_TIMER if wp.0 == NOTIFY_TIMER => {
            let _ = unsafe { KillTimer(Some(hwnd), NOTIFY_TIMER) };
            post(WM_APP_NOTIFY_DONE);
        }
        WM_TIMER if wp.0 == HOVER_TIMER => {
            let _ = unsafe { KillTimer(Some(hwnd), HOVER_TIMER) };
            post(WM_APP_HOVER_DUE);
        }
        WM_TIMER => watchdog::beat(),

        WM_SETTINGCHANGE | WM_DISPLAYCHANGE => post_once(&ENV_PENDING, WM_APP_ENVIRONMENT),
        WM_POWERBROADCAST => {
            match wp.0 as u32 {
                PBT_APMSUSPEND => post(WM_APP_SUSPENDING),
                PBT_APMRESUMEAUTOMATIC => post(WM_APP_RESUMED),
                _ => {}
            }
            return LRESULT(1);
        }
        _ if msg == taskbar_created && msg != 0 => post(WM_APP_TASKBAR_CREATED),
        WM_CLOSE => post(WM_APP_EXIT),
        WM_ENDSESSION if wp.0 != 0 => exit(),
        WM_APP_EXIT => exit(),
        WM_APP_MENU => menu(hwnd),
        WM_APP_TRAY => {
            let event = (lp.0 & 0xFFFF) as u32;
            if matches!(event, WM_CONTEXTMENU | NIN_SELECT | NIN_KEYSELECT) {
                post(WM_APP_MENU);
            } else if event == WM_MOUSEMOVE {
                post_once(&TIPS_PENDING, WM_APP_TIPS);
            }
        }
        WM_APP_PING => watchdog::beat(),
        WM_APP_CHANGED..=WM_APP_CHECK_WIDGET
        | WM_APP_SELF_RETRY
        | WM_APP_NOTIFY_DONE
        | WM_APP_RESUMED..=WM_APP_TIPS
        | WM_APP_WIDGET_HIDDEN
        | WM_APP_WIDGET_SHOWN => {
            if ui_busy() {
                if unsafe { PostMessageW(Some(hwnd), msg, wp, lp) }.is_err() {
                    clear_pending(msg);
                }
                return LRESULT(0);
            }
            clear_pending(msg);
            with_ui(|ui| ui.handle(msg, wp, lp));
        }

        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
    LRESULT(0)
}

fn exit() {
    if ui_busy() {
        post(WM_APP_EXIT);
        return;
    }
    if let Some(ui) = UI.with(|ui| ui.borrow_mut().take()) {
        ui.exit();
    }
}

fn menu(host: HWND) {
    if ui_busy() {
        post(WM_APP_MENU);
        return;
    }
    let Some(model) = with_ui(|ui| {
        ui.end_hover();
        ui.menu_model()
    }) else {
        return;
    };

    MENU_OPEN.set(true);
    let command = menu::track(&model, host);
    MENU_OPEN.set(false);
    if let Some(command) = command {
        with_ui(|ui| ui.apply(command));
    }
}

fn light_theme() -> bool {
    let mut value = 0u32;
    let mut size = size_of::<u32>() as u32;

    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("SystemUsesLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&mut size),
        )
    };
    status == ERROR_SUCCESS && value != 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use batterysight_core::model::{Source, Verification, Via};
    use batterysight_core::settings::Threshold;

    fn shown(states: &[DeviceState], settings: &Settings) -> Vec<DeviceView> {
        views(states, settings, None)
    }

    fn all(states: &[DeviceState]) -> Vec<DeviceView> {
        shown(states, &Settings::default())
    }

    fn state(name: &str, kind: DeviceKind, level: Option<Level>) -> DeviceState {
        DeviceState {
            key: DeviceKey(name.into()),
            name: name.into(),
            kind,
            via: Via::Receiver,
            level,
            millivolts: None,
            charge: Charge::Discharging,
            presence: Presence::Online,
            updated_ms: 0,
            source: Source::Query,
            verification: Verification::HardwareTested,
            poll_min_ms: None,
            reports_changes: false,
        }
    }

    fn percent(name: &str, p: u8) -> DeviceState {
        state(name, DeviceKind::Mouse, Some(Level::Percent(p)))
    }

    fn texts(v: &[DeviceView]) -> Vec<&str> {
        v.iter().map(|v| v.text.as_str()).collect()
    }

    #[test]
    fn views_follow_order_and_hide() {
        let states = [percent("A", 10), percent("B", 20), percent("C", 30)];
        let mut settings = Settings {
            order: vec![DeviceKey("C".into()), DeviceKey("A".into())],
            ..Settings::default()
        };

        assert_eq!(texts(&shown(&states, &settings)), ["30%", "10%", "20%"]);
        settings.set_hidden(&DeviceKey("A".into()), true);
        let v = shown(&states, &settings);
        assert_eq!(texts(&v), ["30%", "20%"]);
        assert_eq!(v[0].key, DeviceKey("C".into()));
    }

    #[test]
    fn low_uses_device_threshold() {
        let mut settings = Settings::default();
        settings.set_threshold(&DeviceKey("A".into()), Threshold::Percent(30));
        settings.set_threshold(&DeviceKey("B".into()), Threshold::Off);
        let v = shown(&[percent("A", 25), percent("B", 5)], &settings);
        assert!(v[0].low, "25 % at a 30 % threshold");
        assert!(!v[1].low, "Off is never low");

        let v = shown(&[percent("A", 25), percent("C", 15)], &Settings::default());
        assert!(!v[0].low);
        assert!(v[1].low);
    }

    #[test]
    fn coarse_low_and_critical_are_low() {
        let coarse =
            |name: &str, c: CoarseLevel| state(name, DeviceKind::Headset, Some(Level::Coarse(c)));
        let states = [
            coarse("C", CoarseLevel::Critical),
            coarse("L", CoarseLevel::Low),
            coarse("G", CoarseLevel::Good),
            coarse("F", CoarseLevel::Full),
        ];
        assert_eq!(
            all(&states).iter().map(|v| v.low).collect::<Vec<_>>(),
            [true, true, false, false]
        );

        let mut settings = Settings::default();
        settings.set_threshold(&DeviceKey("L".into()), Threshold::Off);
        let off = DeviceState {
            presence: Presence::Offline,
            ..coarse("C", CoarseLevel::Critical)
        };
        let v = shown(&[coarse("L", CoarseLevel::Low), off], &settings);
        assert!(!v[0].low && !v[1].low);
    }

    #[test]
    fn asleep_is_dimmed_and_keeps_text() {
        let s = DeviceState {
            presence: Presence::Asleep,
            ..percent("M", 40)
        };
        let v = all(&[s]);
        assert_eq!(v.len(), 1);
        assert!(v[0].dimmed);
        assert_eq!(v[0].text, "40%");
        assert!(!all(&[percent("M", 40)])[0].dimmed);
    }

    #[test]
    fn low_threshold_is_15() {
        let v = all(&[percent("A", 15), percent("B", 16), percent("C", 0)]);
        assert_eq!(
            v.iter().map(|v| v.low).collect::<Vec<_>>(),
            [true, false, true]
        );
    }

    #[test]
    fn offline_seen_device_shows_cross() {
        let off = DeviceState {
            presence: Presence::Offline,
            charge: Charge::Charging,
            ..percent("Off", 5)
        };
        let states = [percent("On", 60), off];
        let mut settings = Settings {
            order: vec![DeviceKey("Off".into())],
            ..Settings::default()
        };
        let v = shown(&states, &settings);
        assert_eq!(texts(&v), ["×", "60%"], "kept, in the user's order");
        assert!(v[0].dimmed);

        assert!(!v[0].low && !v[0].charging && !v[0].full);
        settings.set_hidden(&DeviceKey("Off".into()), true);
        assert_eq!(texts(&shown(&states, &settings)), ["60%"]);
    }

    #[test]
    fn full_when_charged_full_on_power() {
        let full = DeviceState {
            charge: Charge::Full,
            ..percent("M", 100)
        };
        let v = &all(&[full])[0];
        assert!(v.full);
        assert!(!v.charging);
        assert_eq!(v.text, "100%");
        assert!(!all(&[percent("M", 100)])[0].full);
    }

    fn captions(v: &[DeviceView]) -> Vec<Option<&str>> {
        v.iter().map(|v| v.caption.as_deref()).collect()
    }

    #[test]
    fn captions_only_for_same_kind() {
        let states = [
            percent("PRO X Superlight", 50),
            state("G915", DeviceKind::Keyboard, None),
            percent("G305", 60),
        ];
        let mut settings = Settings::default();
        assert_eq!(
            captions(&shown(&states, &settings)),
            [Some("SUP"), None, Some("G30")]
        );

        settings.set_hidden(&DeviceKey("G305".into()), true);
        assert_eq!(captions(&shown(&states, &settings)), [None, None]);

        let off = DeviceState {
            presence: Presence::Offline,
            ..percent("G305", 60)
        };
        let v = all(&[percent("PRO X Superlight", 50), off]);
        assert_eq!(captions(&v), [Some("SUP"), Some("G30")]);
    }

    #[test]
    fn caption_from_distinguishing_word() {
        let two = |a: &str, b: &str| {
            let v = all(&[percent(a, 50), percent(b, 50)]);
            [v[0].caption.clone(), v[1].caption.clone()].map(Option::unwrap)
        };

        assert_eq!(two("PRO X Superlight", "G305"), ["SUP", "G30"]);
        assert_eq!(two("MX Master 3S", "MX Anywhere 3"), ["MAS", "ANY"]);

        assert_eq!(two("G502 X PLUS", "g502 lightspeed"), ["PLU", "LIG"]);
        assert_eq!(two("G502 X PLUS", "G305"), ["G50", "G30"]);

        assert_eq!(two("PRO X Superlight", "PRO X Superlight 2"), ["SUP", "2"]);
    }

    #[test]
    fn equal_captions_fall_back_to_last_letters_then_ordinals() {
        let headset = |name: &str| state(name, DeviceKind::Headset, None);
        let v = all(&[headset("G733"), headset("G735"), percent("G305", 50)]);

        assert_eq!(captions(&v), [Some("733"), Some("735"), None]);

        let twin = DeviceState {
            key: DeviceKey("other".into()),
            ..percent("G305", 50)
        };
        let v = all(&[percent("G305", 50), percent("PRO X Superlight", 50), twin]);
        assert_eq!(captions(&v), [Some("1"), Some("SUP"), Some("2")]);
    }

    #[test]
    fn label_omits_verification_status() {
        let with = |verification| DeviceState {
            verification,
            ..percent("PRO X", 40)
        };
        for status in [
            Verification::HardwareTested,
            Verification::SourceVerified,
            Verification::CommunityTested,
            Verification::Generic,
        ] {
            assert_eq!(label(&with(status)), "PRO X — 40%");
        }
    }

    #[test]
    fn label_says_disconnected() {
        let off = DeviceState {
            presence: Presence::Offline,
            charge: Charge::Charging,
            ..percent("PRO X", 40)
        };
        assert_eq!(label(&off), "PRO X — disconnected");
    }

    #[test]
    fn charging_in_flag_and_label() {
        let s = DeviceState {
            charge: Charge::Charging,
            ..percent("M", 70)
        };
        assert!(all(std::slice::from_ref(&s))[0].charging);
        assert_eq!(label(&s), "M — 70% charging");
        assert!(!all(&[percent("M", 70)])[0].charging);
    }

    #[test]
    fn coarse_level_is_a_word_and_unknown_is_a_question_mark() {
        let k = state(
            "K",
            DeviceKind::Keyboard,
            Some(Level::Coarse(CoarseLevel::Good)),
        );
        let v = all(&[k.clone(), state("P", DeviceKind::Controller, None)]);
        assert_eq!(v[0].text, "Good");
        assert_eq!(label(&k), "K — Good");
        assert!(!v[0].low);
        assert_eq!(v[1].text, "?");
    }

    #[test]
    fn tooltip_is_the_card_text() {
        const HOUR: u64 = 3_600_000;

        const T: u64 = 1_795_478_400_000;
        let s = percent("M", 80);
        let sample = |at, p| Sample {
            at_unix_ms: at,
            key: s.key.clone(),
            level: Some(Level::Percent(p)),
            charge: Charge::Discharging,
            presence: Presence::Online,
            millivolts: None,
            source: Source::Query,
        };
        let mut kept = HashMap::new();
        kept.insert(
            s.key.clone(),
            vec![
                sample(T, 90),
                sample(T + HOUR, 85),
                sample(T + 2 * HOUR, 80),
            ],
        );
        let tips = Tips {
            kept: &kept,
            now: 5 * 60_000,
            unix_now: T + 2 * HOUR,
        };
        let one = std::slice::from_ref(&s);
        let v = views(one, &Settings::default(), Some(&tips));

        assert_eq!(v[0].tooltip, "M · 80%\n5 min ago · about 16 h left");

        assert_eq!(views(one, &Settings::default(), None)[0].tooltip, "");
    }

    #[test]
    fn a_tooltip_alone_does_not_change_the_look() {
        let a = &all(&[percent("M", 80)])[0];
        let b = DeviceView {
            tooltip: "other".into(),
            ..a.clone()
        };
        assert!(a.looks_like(&b));
        let c = DeviceView {
            text: "79%".into(),
            ..a.clone()
        };
        assert!(!a.looks_like(&c));
        let full = DeviceView {
            full: true,
            ..a.clone()
        };
        assert!(!a.looks_like(&full));
        let captioned = DeviceView {
            caption: Some("SUP".into()),
            ..a.clone()
        };
        assert!(!a.looks_like(&captioned));
    }

    #[test]
    fn glyph_by_kind() {
        let glyphs: Vec<char> = [
            DeviceKind::Mouse,
            DeviceKind::Keyboard,
            DeviceKind::Headset,
            DeviceKind::Speaker,
            DeviceKind::Controller,
            DeviceKind::Other,
        ]
        .into_iter()
        .map(|kind| all(&[state("D", kind, None)])[0].glyph)
        .collect();
        assert_eq!(
            glyphs,
            [
                '\u{E962}', '\u{E765}', '\u{E7F6}', '\u{E7F5}', '\u{E7FC}', '\u{E83F}'
            ]
        );
    }

    #[test]
    fn names_are_saved_automatically_only_from_a_loaded_file() {
        let s = percent("M", 80);
        let mut settings = Settings::default();

        assert!(!names_need_saving(
            &mut settings,
            std::slice::from_ref(&s),
            false
        ));
        assert_eq!(settings.names[&s.key], "M");
        let mut settings = Settings::default();
        assert!(names_need_saving(
            &mut settings,
            std::slice::from_ref(&s),
            true
        ));
        assert!(!names_need_saving(
            &mut settings,
            std::slice::from_ref(&s),
            true
        ));
    }

    #[test]
    fn names_without_a_device_or_history_are_pruned_at_start() {
        let now = percent("now", 80);
        let history = HashMap::from([(
            DeviceKey("old".into()),
            vec![Sample::session_break(DeviceKey("old".into()), 1)],
        )]);
        let named = || {
            let mut settings = Settings::default();
            for k in ["now", "old", "gone"] {
                settings.names.insert(DeviceKey(k.into()), k.into());
            }
            settings
        };
        let now = std::slice::from_ref(&now);
        let mut settings = named();
        assert!(prune_names(&mut settings, now, &history, true, true));
        let kept: Vec<&str> = settings.names.keys().map(|k| k.0.as_str()).collect();
        assert_eq!(kept, ["now", "old"]);
        assert!(!prune_names(&mut settings, now, &history, true, true));

        let mut settings = named();
        assert!(!prune_names(&mut settings, now, &history, true, false));
        assert_eq!(settings.names.len(), 2);

        let mut settings = named();
        assert!(!prune_names(
            &mut settings,
            now,
            &HashMap::new(),
            false,
            true
        ));
        assert_eq!(settings, named());
    }

    #[test]
    fn pending_show_rearm_is_bounded_per_widget_and_sequence() {
        let mut wait = None;
        assert!(should_rearm_pending_show(&mut wait, (1, 10)));
        assert!(should_rearm_pending_show(&mut wait, (1, 10)));
        assert!(!should_rearm_pending_show(&mut wait, (1, 10)));
        assert_eq!(wait, None);

        assert!(should_rearm_pending_show(&mut wait, (1, 10)));
        assert!(should_rearm_pending_show(&mut wait, (1, 11)));
        assert!(should_rearm_pending_show(&mut wait, (1, 11)));
        assert!(!should_rearm_pending_show(&mut wait, (1, 11)));
    }
}
