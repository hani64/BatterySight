use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use batterysight_core::model::DeviceKey;
use batterysight_core::settings::{MonitorChoice, WidgetSide};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION, EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR,
    MONITOR_DEFAULTTONEAREST, MONITORINFOEXW, MonitorFromWindow, ScreenToClient,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, HWINEVENTHOOK, IUIAutomation, IUIAutomationCondition, IUIAutomationElement,
    SetWinEventHook, TreeScope_Descendants, UnhookWinEvent,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    CHILDID_SELF, CreateWindowExW, DefWindowProcW, DestroyWindow, EVENT_OBJECT_HIDE,
    EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_REORDER, EVENT_OBJECT_SHOW, FindWindowExW,
    FindWindowW, GA_PARENT, GW_HWNDPREV, GWL_STYLE, GetAncestor, GetClassNameW, GetClientRect,
    GetWindow, GetWindowLongW, GetWindowRect, GetWindowThreadProcessId, HWND_TOP, IsWindow,
    IsWindowVisible, MA_NOACTIVATE, MONITORINFOF_PRIMARY, OBJID_WINDOW, PostMessageW,
    SIZE_RESTORED, SWP_ASYNCWINDOWPOS, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, SWP_SHOWWINDOW, SetWindowPos, ULW_ALPHA, UpdateLayeredWindow,
    WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_CONTEXTMENU, WM_DPICHANGED_AFTERPARENT,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_RBUTTONUP,
    WM_SIZE, WM_WINDOWPOSCHANGED, WS_CHILD, WS_CLIPSIBLINGS, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_VISIBLE,
};
use windows::core::{BOOL, PCWSTR, w};

use super::menu::{MonitorInfo, display_number};
use super::{
    DeviceView, WIDGET_CLASS, WM_APP_HOVER_END, WM_APP_MENU, WM_APP_PARTS, hinstance, post, render,
};

const CLOCK_RETRY: Duration = Duration::from_millis(500);
const CLOCK_RETRIES: u32 = 20;

const WIDGETS_POLL: Duration = Duration::from_secs(5);

const WM_MOUSELEAVE: u32 = 0x02A3;

static NEXT_WIDGET_ID: AtomicUsize = AtomicUsize::new(1);

fn next_widget_id() -> usize {
    loop {
        let id = NEXT_WIDGET_ID.fetch_add(1, Ordering::Relaxed);
        if id != 0 {
            return id;
        }
    }
}

#[derive(Debug)]
pub struct CreateFailed;

pub struct Widgets {
    widgets: Vec<Widget>,

    parts: Vec<Parts>,
    hooks: Vec<HWINEVENTHOOK>,

    hooked: Vec<(u32, u32)>,
    uia: Option<Uia>,

    narrower: Option<Narrower>,

    positioner: Option<Positioner>,

    monitors: MonitorChoice,
    side: WidgetSide,
    offset: u16,
}

struct Widget {
    id: usize,
    guard: Arc<Mutex<PositionGuard>>,
    hwnd: HWND,
    bar: HWND,
    primary: bool,

    painted: Option<Painted>,

    pos: Option<(i32, i32)>,

    bar_width: i32,

    devices: Vec<(DeviceKey, i32, i32)>,

    narrowed: bool,
    on_left: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Parts {
    bar: isize,

    clock: Option<i32>,

    widgets: Option<(i32, i32)>,

    center_left: Option<i32>,
}

#[derive(Debug, PartialEq)]
pub struct Hover {
    pub key: DeviceKey,

    pub device: RECT,

    pub bar: RECT,

    pub dpi: u32,
}

#[derive(Clone, Copy, PartialEq)]
struct Painted {
    dpi: u32,
    height: i32,
    light: bool,
    size: SIZE,
}

struct UiaRequest {
    bars: Vec<(isize, bool)>,
    side: WidgetSide,
}

struct Uia {
    requests: Sender<UiaRequest>,
    results: Receiver<Vec<Parts>>,
}

struct Narrower {
    requests: Sender<(isize, i32, i32)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PositionCmd {
    Hide(isize),
    Show {
        hwnd: isize,
        left: i32,
        width: i32,
        height: i32,
    },
}

struct PositionGuard {
    live: bool,
    seq: usize,
    pending_show: bool,
}

struct PositionTask {
    widget_id: usize,
    seq: usize,
    guard: Arc<Mutex<PositionGuard>>,
    cmd: PositionCmd,
}

fn begin_position(guard: &Mutex<PositionGuard>, pending_show: bool) -> usize {
    let mut g = guard.lock().unwrap_or_else(PoisonError::into_inner);
    g.seq = g.seq.wrapping_add(1);
    g.pending_show = pending_show;
    g.seq
}

struct Positioner {
    requests: Sender<PositionTask>,
}

impl Widgets {
    pub fn new(
        views: &[DeviceView],
        light: bool,
        monitors: &MonitorChoice,
        side: WidgetSide,
        offset: u16,
    ) -> Result<Widgets, CreateFailed> {
        let mut widgets = Widgets {
            widgets: Vec::new(),
            parts: Vec::new(),
            hooks: Vec::new(),
            hooked: Vec::new(),
            uia: None,
            narrower: None,
            positioner: None,
            monitors: monitors.clone(),
            side,
            offset,
        };
        widgets.arrange(views, light)?;
        Ok(widgets)
    }

    pub fn invalidate(&mut self) {
        for w in &mut self.widgets {
            w.painted = None;
        }
    }

    pub fn layout(
        &mut self,
        views: &[DeviceView],
        light: bool,
        monitors: &MonitorChoice,
        side: WidgetSide,
        offset: u16,
    ) -> Result<(), CreateFailed> {
        if self.monitors != *monitors {
            self.monitors = monitors.clone();
        }
        let side_changed = self.side != side;
        self.side = side;
        self.offset = offset;
        self.arrange(views, light)?;
        if side_changed {
            self.ask_uia();
        }
        Ok(())
    }

    fn arrange(&mut self, views: &[DeviceView], light: bool) -> Result<(), CreateFailed> {
        self.hook_taskbars();
        let parts = &self.parts;
        let widgets = &self.widgets;
        let side = self.side;
        let offset = self.offset;
        let bars = select(&taskbars(), &self.monitors, monitor_device, |bar| {
            let bar_rect = window_rect(bar);
            let right_anchor = anchor_x(bar, parts, bar_rect);
            let xaml = is_xaml(bar);
            let center_left = (side == WidgetSide::Left && xaml)
                .then(|| center_left_x(bar, parts, bar_rect))
                .flatten();
            if right_anchor.is_none() && center_left.is_none() {
                return false;
            }
            let dpi = unsafe { GetDpiForWindow(bar) }.max(96);
            let height = client_rect(bar).bottom;
            let strip_width = widgets
                .iter()
                .find(|w| w.bar == bar)
                .and_then(|w| {
                    w.painted
                        .filter(|p| p.dpi == dpi && p.height == height && p.light == light)
                })
                .map(|p| p.size.cx)
                .or_else(|| {
                    render::widget_strip(views, dpi, height, light).map(|(p, _)| p.size().cx)
                });
            let Some(strip_width) = strip_width else {
                return false;
            };
            let obs = obstacles(bar, parts, bar_rect);
            let placement = PlacementInput {
                bar_rect,
                strip_width,
                gap: 4 * dpi as i32 / 96,
                side,
                offset_px: i32::from(offset) * dpi as i32 / 96,
                right_anchor,
                obstacles: &obs,
                center_left,
                is_xaml: xaml,
            };
            place_widget(&placement).is_some()
        });
        self.widgets.retain_mut(|w| {
            let alive =
                unsafe { IsWindow(Some(w.hwnd)).as_bool() && IsWindow(Some(w.bar)).as_bool() };
            let keep = alive && bars.iter().any(|&(bar, _)| bar == w.bar);
            if !keep {
                remove(w);
            }
            keep
        });
        let mut ask_uia = false;
        for (bar, primary) in bars {
            if self.widgets.iter().any(|w| w.bar == bar) {
                continue;
            }
            if primary && tray_notify(bar).is_none() {
                continue;
            }
            self.widgets.push(create(bar, primary)?);
            ask_uia |= uia_reads(bar, primary);
        }
        for w in &mut self.widgets {
            let bar_rect = window_rect(w.bar);
            if bar_rect.right - bar_rect.left != w.bar_width && uia_reads(w.bar, w.primary) {
                w.bar_width = bar_rect.right - bar_rect.left;
                ask_uia = true;
            }

            let dpi = unsafe { GetDpiForWindow(w.bar) }.max(96);
            let height = client_rect(w.bar).bottom;
            let stale = w
                .painted
                .is_none_or(|p| p.dpi != dpi || p.height != height || p.light != light);
            if stale {
                paint(w, views, dpi, height, light);
            }
        }
        let prepared: Vec<Option<PreparedBar>> = self
            .widgets
            .iter()
            .map(|w| {
                let painted = w.painted?;
                let bar_rect = window_rect(w.bar);
                Some(PreparedBar {
                    bar_rect,
                    painted,
                    right_anchor: anchor_x(w.bar, &self.parts, bar_rect),
                    obstacles: obstacles(w.bar, &self.parts, bar_rect),
                    center_left: center_left_x(w.bar, &self.parts, bar_rect),
                    is_xaml: is_xaml(w.bar),
                })
            })
            .collect();
        let inputs: Vec<Option<PlacementInput<'_>>> = prepared
            .iter()
            .map(|entry| {
                entry.as_ref().map(|b| PlacementInput {
                    bar_rect: b.bar_rect,
                    strip_width: b.painted.size.cx,
                    gap: 4 * b.painted.dpi as i32 / 96,
                    side: self.side,
                    offset_px: i32::from(self.offset) * b.painted.dpi as i32 / 96,
                    right_anchor: b.right_anchor,
                    obstacles: &b.obstacles,
                    center_left: b.center_left,
                    is_xaml: b.is_xaml,
                })
            })
            .collect();
        let placements = resolve_placements(&inputs);
        for ((w, entry), placed) in self.widgets.iter_mut().zip(&prepared).zip(placements) {
            if let Some(b) = entry {
                position(
                    w,
                    b.bar_rect,
                    placed,
                    b.painted,
                    &mut self.narrower,
                    &mut self.positioner,
                )?;
            }
        }
        if ask_uia {
            self.ask_uia();
        }
        Ok(())
    }

    pub fn taskbar_created(
        &mut self,
        views: &[DeviceView],
        light: bool,
    ) -> Result<(), CreateFailed> {
        self.destroy_windows();
        self.parts.clear();
        self.unhook();
        self.arrange(views, light)?;
        self.ask_uia();
        Ok(())
    }

    pub fn environment_changed(
        &mut self,
        views: &[DeviceView],
        light: bool,
    ) -> Result<(), CreateFailed> {
        self.arrange(views, light)?;
        self.ask_uia();
        Ok(())
    }

    pub fn take_parts(&mut self) {
        let Some(uia) = &self.uia else { return };
        loop {
            match uia.results.try_recv() {
                Ok(parts) => self.parts = parts,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.uia = None;
                    break;
                }
            }
        }
    }

    pub fn missing(&self) -> bool {
        needs_tray(!taskbars().is_empty(), self.visible())
    }

    pub fn shown(&self) -> bool {
        self.widgets.iter().any(|w| w.pos.is_some())
    }

    pub fn visible(&self) -> bool {
        self.widgets
            .iter()
            .any(|w| w.pos.is_some() && style_visible(w.hwnd))
    }

    pub fn on_shown(&mut self, hwnd_raw: usize) {
        if let Some(w) = self.widgets.iter().find(|w| w.hwnd.0 as usize == hwnd_raw)
            && style_visible(w.hwnd)
        {
            w.guard
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pending_show = false;
        }
    }

    pub fn pending_show_key(&self) -> Option<(usize, usize)> {
        self.widgets.iter().find_map(|w| {
            let g = w.guard.lock().unwrap_or_else(PoisonError::into_inner);
            (g.pending_show && !style_visible(w.hwnd)).then_some((w.id, g.seq))
        })
    }

    pub fn on_position_failed(&mut self, id: usize, seq: usize) -> bool {
        let Some(idx) = self.widgets.iter().position(|w| w.id == id) else {
            return false;
        };
        let current_seq = self.widgets[idx]
            .guard
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .seq;
        if current_seq != seq {
            return false;
        }
        if self.widgets[idx].pos.is_none() || !style_visible(self.widgets[idx].hwnd) {
            let mut w = self.widgets.remove(idx);
            remove(&mut w);
        }
        true
    }

    pub fn on_hidden(&mut self, hwnd_raw: usize) {
        if let Some(w) = self
            .widgets
            .iter_mut()
            .find(|w| w.hwnd.0 as usize == hwnd_raw)
            && w.pos.is_none()
            && !style_visible(w.hwnd)
        {
            restore_task_buttons(w);
        }
    }

    pub fn effective_side(&self) -> WidgetSide {
        let mut any_shown = false;
        for w in &self.widgets {
            if w.pos.is_some() {
                any_shown = true;
                if w.on_left {
                    return WidgetSide::Left;
                }
            }
        }
        if any_shown {
            WidgetSide::Right
        } else {
            self.side
        }
    }

    pub fn hit(&self, at: POINT) -> Option<Hover> {
        self.widgets.iter().find_map(|w| {
            let p = w.painted.filter(|_| w.pos.is_some())?;
            let r = window_rect(w.hwnd);
            if !(r.top..r.bottom).contains(&at.y) || !(r.left..r.right).contains(&at.x) {
                return None;
            }
            let (key, x0, x1) = device_at(&w.devices, at.x - r.left)?;
            Some(Hover {
                key: key.clone(),
                device: RECT {
                    left: r.left + x0,
                    right: r.left + x1,
                    ..r
                },
                bar: window_rect(w.bar),
                dpi: p.dpi,
            })
        })
    }

    pub fn destroy(&mut self) {
        self.destroy_windows();
        self.unhook();
    }

    fn destroy_windows(&mut self) {
        for mut w in self.widgets.drain(..) {
            remove(&mut w);
        }
    }

    fn ask_uia(&mut self) {
        let bars: Vec<(isize, bool)> = self
            .widgets
            .iter()
            .filter(|w| uia_reads(w.bar, w.primary))
            .map(|w| (w.bar.0 as isize, w.primary))
            .collect();
        if bars.is_empty() && self.uia.is_none() {
            return;
        }
        if self.uia.is_none() {
            self.uia = spawn_uia();
        }
        if let Some(uia) = &self.uia
            && uia
                .requests
                .send(UiaRequest {
                    bars,
                    side: self.side,
                })
                .is_err()
        {
            self.uia = None;
        }
    }

    fn hook_taskbars(&mut self) {
        let mut threads: Vec<(u32, u32)> = taskbars()
            .into_iter()
            .map(|(bar, _)| {
                let mut pid = 0;

                let tid = unsafe { GetWindowThreadProcessId(bar, Some(&mut pid)) };
                (pid, tid)
            })
            .filter(|&(pid, tid)| pid != 0 && tid != 0)
            .collect();
        threads.sort_unstable();
        threads.dedup();
        if threads == self.hooked {
            return;
        }
        self.unhook();
        for &(pid, tid) in &threads {
            for event in [
                EVENT_OBJECT_LOCATIONCHANGE,
                EVENT_OBJECT_SHOW,
                EVENT_OBJECT_HIDE,
                EVENT_OBJECT_REORDER,
            ] {
                let hook = unsafe {
                    SetWinEventHook(
                        event,
                        event,
                        None,
                        Some(on_win_event),
                        pid,
                        tid,
                        WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                    )
                };
                if !hook.is_invalid() {
                    self.hooks.push(hook);
                }
            }
        }
        self.hooked = threads;
    }

    fn unhook(&mut self) {
        for hook in self.hooks.drain(..) {
            let _ = unsafe { UnhookWinEvent(hook) };
        }
        self.hooked.clear();
    }
}

impl Drop for Widgets {
    fn drop(&mut self) {
        self.destroy();
    }
}

unsafe extern "system" fn on_win_event(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    object: i32,
    child: i32,
    _thread: u32,
    _time: u32,
) {
    if hwnd.is_invalid() {
        return;
    }
    let window = object == OBJID_WINDOW.0 && child == CHILDID_SELF as i32;

    let parent = unsafe { GetAncestor(hwnd, GA_PARENT) };
    if is_layout_trigger(event, window, &class_name(hwnd), &class_name(parent)) {
        super::schedule_layout();
    }
}

const TASKBAR_CLASSES: [&str; 2] = ["Shell_TrayWnd", "Shell_SecondaryTrayWnd"];
const WIDGET_CLASS_NAME: &str = "BatterySightWidget";
const TRAY_NOTIFY_CLASS: &str = "TrayNotifyWnd";

const FEEDS_CLASSES: [&str; 2] = ["ShellFeedsTaskbarViewWindow", "DynamicContent2"];

const TASK_BUTTONS_CLASS: &str = "ReBarWindow32";

const CLOCK_CLASS: &str = "ClockButton";

const XAML_CLASS: &str = "Windows.UI.Composition.DesktopWindowContentBridge";

fn is_layout_trigger(event: u32, window: bool, class: &str, parent_class: &str) -> bool {
    let taskbar = |c: &str| TASKBAR_CLASSES.contains(&c);

    let beside = || {
        taskbar(parent_class)
            && (FEEDS_CLASSES.contains(&class)
                || class == TASK_BUTTONS_CLASS
                || class == CLOCK_CLASS)
    };
    match event {
        EVENT_OBJECT_LOCATIONCHANGE => {
            window && (taskbar(class) || class == TRAY_NOTIFY_CLASS || beside())
        }

        EVENT_OBJECT_SHOW => {
            window && (taskbar(class) || class == TRAY_NOTIFY_CLASS || taskbar(parent_class))
        }

        EVENT_OBJECT_HIDE => window && taskbar(parent_class),
        EVENT_OBJECT_REORDER => taskbar(class),
        _ => false,
    }
}

fn class_name(hwnd: HWND) -> String {
    if hwnd.is_invalid() {
        return String::new();
    }
    let mut buf = [0u16; 32];

    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..usize::try_from(n).unwrap_or(0)])
}

fn needs_tray(taskbar: bool, shown: bool) -> bool {
    taskbar && !shown
}

fn device_at(devices: &[(DeviceKey, i32, i32)], x: i32) -> Option<&(DeviceKey, i32, i32)> {
    devices.iter().find(|(_, x0, x1)| (*x0..*x1).contains(&x))
}

pub unsafe extern "system" fn widget_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_CONTEXTMENU => LRESULT(0),

        WM_LBUTTONUP | WM_RBUTTONUP => {
            if msg == WM_LBUTTONUP && super::take_debug_stall() {
                thread::sleep(super::DEBUG_STALL);
                return LRESULT(0);
            }
            post(WM_APP_MENU);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };

            let _ = unsafe { TrackMouseEvent(&mut track) };
            super::schedule_hover();
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            post(WM_APP_HOVER_END);
            LRESULT(0)
        }
        WM_DPICHANGED_AFTERPARENT => {
            super::schedule_layout();

            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        WM_WINDOWPOSCHANGED => {
            if style_visible(hwnd) {
                super::post_with(super::WM_APP_WIDGET_SHOWN, hwnd.0 as usize);
            } else {
                super::post_with(super::WM_APP_WIDGET_HIDDEN, hwnd.0 as usize);
            }
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }

        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

fn create(bar: HWND, primary: bool) -> Result<Widget, CreateFailed> {
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_NOACTIVATE,
            WIDGET_CLASS,
            w!("BatterySight"),
            WS_CHILD | WS_CLIPSIBLINGS,
            0,
            0,
            1,
            1,
            Some(bar),
            None,
            Some(hinstance()),
            None,
        )
    }
    .map_err(|_| CreateFailed)?;
    Ok(Widget {
        id: next_widget_id(),
        guard: Arc::new(Mutex::new(PositionGuard {
            live: true,
            seq: 0,
            pending_show: false,
        })),
        hwnd,
        bar,
        primary,
        painted: None,
        pos: None,
        bar_width: 0,
        devices: Vec::new(),
        narrowed: false,
        on_left: false,
    })
}

fn remove(w: &mut Widget) {
    {
        let mut guard = w.guard.lock().unwrap_or_else(PoisonError::into_inner);
        guard.live = false;
    }
    restore_task_buttons(w);
    destroy(w.hwnd);
}

fn destroy(hwnd: HWND) {
    unsafe {
        if IsWindow(Some(hwnd)).as_bool() {
            let _ = DestroyWindow(hwnd);
        }
    }
}

fn paint(w: &mut Widget, views: &[DeviceView], dpi: u32, height: i32, light: bool) {
    let Some((painter, columns)) = render::widget_strip(views, dpi, height, light) else {
        return;
    };
    let size = painter.size();
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };

    let painted = unsafe {
        UpdateLayeredWindow(
            w.hwnd,
            None,
            None,
            Some(&size),
            Some(painter.dc()),
            Some(&POINT::default()),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        )
    };
    if painted.is_ok() {
        w.painted = Some(Painted {
            dpi,
            height,
            light,
            size,
        });
        w.devices = views
            .iter()
            .zip(columns)
            .map(|(v, (x0, x1))| (v.key.clone(), x0, x1))
            .collect();
    }
}

struct PreparedBar {
    bar_rect: RECT,
    painted: Painted,
    right_anchor: Option<i32>,
    obstacles: Vec<(i32, i32)>,
    center_left: Option<i32>,
    is_xaml: bool,
}

#[derive(Clone, Copy)]
struct PlacementInput<'a> {
    bar_rect: RECT,
    strip_width: i32,
    gap: i32,
    side: WidgetSide,
    offset_px: i32,
    right_anchor: Option<i32>,
    obstacles: &'a [(i32, i32)],
    center_left: Option<i32>,
    is_xaml: bool,
}

fn resolve_placements(inputs: &[Option<PlacementInput<'_>>]) -> Vec<Option<(i32, bool)>> {
    let initial: Vec<Option<(i32, bool)>> = inputs
        .iter()
        .map(|input| input.as_ref().and_then(place_widget))
        .collect();
    if !initial.iter().any(|p| matches!(p, Some((_, true)))) {
        return initial;
    }
    inputs
        .iter()
        .zip(initial)
        .map(|(input, placed)| match (input, placed) {
            (Some(input), Some((_, false))) => place_widget(&PlacementInput {
                side: WidgetSide::Right,
                offset_px: 0,
                ..*input
            }),
            (_, other) => other,
        })
        .collect()
}

fn place_widget(input: &PlacementInput<'_>) -> Option<(i32, bool)> {
    let bar_width = input.bar_rect.right - input.bar_rect.left;
    let rtl_tray = input
        .right_anchor
        .is_some_and(|a| a < input.bar_rect.left + bar_width / 2);
    if input.side == WidgetSide::Left
        && input.is_xaml
        && !rtl_tray
        && let Some(limit) = input.center_left
    {
        let natural = step_past_right(
            input.bar_rect.left + input.gap,
            input.strip_width,
            input.gap,
            input.obstacles,
        );
        let max_left = limit - input.gap - input.strip_width;
        if natural <= max_left {
            let target = natural.saturating_add(input.offset_px);
            let cleared = step_past_right(target, input.strip_width, input.gap, input.obstacles);
            if cleared <= max_left
                && !overlaps_obstacle(cleared, input.strip_width, input.obstacles)
            {
                return Some((cleared, true));
            }
            let right_edge = step_past(limit, input.strip_width + input.gap, input.obstacles);
            let clamped = (right_edge - input.strip_width - input.gap).clamp(natural, max_left);
            let left = if !overlaps_obstacle(clamped, input.strip_width, input.obstacles) {
                clamped
            } else {
                natural
            };
            return Some((left, true));
        }
    }
    let anchor = input.right_anchor?;
    let natural_right = step_past(anchor, input.strip_width + input.gap, input.obstacles);
    let edge_min = input.bar_rect.left + input.gap;
    let max_left = natural_right - input.strip_width - input.gap;
    if max_left < edge_min {
        return None;
    }
    let target_right = natural_right.saturating_sub(input.offset_px);
    let stepped_right = step_past(target_right, input.strip_width + input.gap, input.obstacles);
    let clear_min = step_past_right(edge_min, input.strip_width, input.gap, input.obstacles);
    let min_left = clear_min.min(max_left);
    let mut left = (stepped_right - input.strip_width - input.gap).clamp(min_left, max_left);
    if overlaps_obstacle(left, input.strip_width, input.obstacles) {
        let cleared = step_past_right(left, input.strip_width, input.gap, input.obstacles);
        left = if cleared <= max_left
            && !overlaps_obstacle(cleared, input.strip_width, input.obstacles)
        {
            cleared
        } else {
            max_left
        };
    }
    Some((left, false))
}

fn overlaps_obstacle(left: i32, width: i32, obstacles: &[(i32, i32)]) -> bool {
    let right = left.saturating_add(width);
    obstacles
        .iter()
        .any(|&(l, r)| l < r && r > left && l < right)
}

fn position(
    w: &mut Widget,
    bar_rect: RECT,
    placed: Option<(i32, bool)>,
    p: Painted,
    narrower: &mut Option<Narrower>,
    positioner: &mut Option<Positioner>,
) -> Result<(), CreateFailed> {
    let shown = style_visible(w.hwnd);
    let Some((screen_left, on_left)) = placed else {
        if shown || w.pos.is_some() {
            let seq = begin_position(&w.guard, false);
            enqueue_position(
                positioner,
                PositionTask {
                    widget_id: w.id,
                    seq,
                    guard: Arc::clone(&w.guard),
                    cmd: PositionCmd::Hide(w.hwnd.0 as isize),
                },
            )?;
            w.pos = None;
            w.on_left = false;
        } else {
            w.pos = None;
            w.on_left = false;
            restore_task_buttons(w);
        }
        return Ok(());
    };
    w.on_left = on_left;
    let mut point = POINT {
        x: screen_left,
        y: bar_rect.top,
    };

    let _ = unsafe { ScreenToClient(w.bar, &mut point) };
    let left = point.x;
    if w.primary && !on_left {
        narrow_task_buttons(w, left, narrower);
    } else {
        restore_task_buttons(w);
    }

    let target = RECT {
        left: screen_left,
        top: bar_rect.top,
        right: screen_left.saturating_add(p.size.cx),
        bottom: bar_rect.top.saturating_add(p.size.cy),
    };
    let actual = window_rect(w.hwnd);
    let at_target = actual.left == screen_left
        && actual.right - actual.left == p.size.cx
        && actual.bottom - actual.top == p.size.cy;
    let covered = is_covered(w.hwnd, target);
    if w.pos == Some((left, p.size.cx)) && shown && at_target && !covered {
        return Ok(());
    }

    let seq = begin_position(&w.guard, true);
    enqueue_position(
        positioner,
        PositionTask {
            widget_id: w.id,
            seq,
            guard: Arc::clone(&w.guard),
            cmd: PositionCmd::Show {
                hwnd: w.hwnd.0 as isize,
                left,
                width: p.size.cx,
                height: p.size.cy,
            },
        },
    )?;
    w.pos = Some((left, p.size.cx));
    Ok(())
}

fn enqueue_position(
    positioner: &mut Option<Positioner>,
    task: PositionTask,
) -> Result<(), CreateFailed> {
    if positioner.is_none() {
        *positioner = Some(spawn_positioner().ok_or(CreateFailed)?);
    }
    if let Some(p) = positioner {
        match p.requests.send(task) {
            Ok(()) => return Ok(()),
            Err(err) => {
                *positioner = None;
                let fresh = spawn_positioner().ok_or(CreateFailed)?;
                fresh.requests.send(err.0).map_err(|_| CreateFailed)?;
                *positioner = Some(fresh);
                return Ok(());
            }
        }
    }
    Err(CreateFailed)
}

fn spawn_positioner() -> Option<Positioner> {
    let (requests, requested) = mpsc::channel();
    thread::Builder::new()
        .name("batterysight-positioner".into())
        .spawn(move || positioner_thread(&requested))
        .ok()?;
    Some(Positioner { requests })
}

fn coalesce_positions(tasks: impl IntoIterator<Item = PositionTask>) -> Vec<PositionTask> {
    let mut batch: Vec<PositionTask> = Vec::new();
    for task in tasks {
        let g = task.guard.lock().unwrap_or_else(PoisonError::into_inner);
        if !g.live || g.seq != task.seq {
            continue;
        }
        drop(g);
        if let Some(existing) = batch.iter_mut().find(|c| c.widget_id == task.widget_id) {
            *existing = task;
        } else {
            batch.push(task);
        }
    }
    batch
}

fn positioner_thread(requests: &Receiver<PositionTask>) {
    while let Ok(first) = requests.recv() {
        for task in coalesce_positions(std::iter::once(first).chain(requests.try_iter())) {
            let mut guard = task.guard.lock().unwrap_or_else(PoisonError::into_inner);
            if !guard.live || guard.seq != task.seq {
                continue;
            }
            let hwnd = match task.cmd {
                PositionCmd::Hide(raw) | PositionCmd::Show { hwnd: raw, .. } => {
                    HWND(raw as *mut c_void)
                }
            };
            if !unsafe { IsWindow(Some(hwnd)) }.as_bool() || class_name(hwnd) != WIDGET_CLASS_NAME {
                guard.pending_show = false;
                continue;
            }
            let res = unsafe {
                match task.cmd {
                    PositionCmd::Hide(_) => SetWindowPos(
                        hwnd,
                        None,
                        0,
                        0,
                        0,
                        0,
                        SWP_HIDEWINDOW
                            | SWP_NOMOVE
                            | SWP_NOSIZE
                            | SWP_NOZORDER
                            | SWP_NOACTIVATE
                            | SWP_ASYNCWINDOWPOS,
                    ),
                    PositionCmd::Show {
                        left,
                        width,
                        height,
                        ..
                    } => SetWindowPos(
                        hwnd,
                        Some(HWND_TOP),
                        left,
                        0,
                        width,
                        height,
                        SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_ASYNCWINDOWPOS,
                    ),
                }
            };
            if res.is_err() || matches!(task.cmd, PositionCmd::Hide(_)) {
                guard.pending_show = false;
            }
            drop(guard);
            if res.is_err() {
                super::post_pair(
                    super::WM_APP_CHECK_WIDGET,
                    task.widget_id,
                    task.seq as isize,
                );
            } else if let PositionCmd::Hide(raw) = task.cmd {
                super::post_with(super::WM_APP_WIDGET_HIDDEN, raw as usize);
            }
        }
    }
}

const MAX_Z_WALK: usize = 64;

fn is_covered(hwnd: HWND, target: RECT) -> bool {
    walk_z_covered(
        hwnd,
        MAX_Z_WALK,
        |cur| unsafe { GetWindow(cur, GW_HWNDPREV) }.ok(),
        |sib| style_visible(sib) && rects_intersect(window_rect(sib), target),
    )
}

fn walk_z_covered<T: Copy + PartialEq>(
    start: T,
    max_steps: usize,
    mut prev_of: impl FnMut(T) -> Option<T>,
    mut covers: impl FnMut(T) -> bool,
) -> bool {
    let mut prev = prev_of(start);
    for _ in 0..max_steps {
        let Some(sib) = prev else {
            return false;
        };
        if sib == start {
            break;
        }
        if covers(sib) {
            return true;
        }
        let next = prev_of(sib);
        if next == Some(sib) {
            return true;
        }
        prev = next;
    }
    prev.is_some_and(|sib| sib != start)
}

fn rects_intersect(a: RECT, b: RECT) -> bool {
    a.left < a.right
        && a.top < a.bottom
        && b.left < b.right
        && b.top < b.bottom
        && a.left < b.right
        && b.left < a.right
        && a.top < b.bottom
        && b.top < a.bottom
}

fn style_visible(hwnd: HWND) -> bool {
    (unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32 & WS_VISIBLE.0) != 0
}

fn step_past(anchor: i32, width: i32, obstacles: &[(i32, i32)]) -> i32 {
    let mut edge = anchor;
    while let Some(left) = obstacles
        .iter()
        .filter(|&&(l, r)| l < r && l < edge && r > edge - width)
        .map(|&(l, _)| l)
        .min()
    {
        edge = left;
    }
    edge
}

fn step_past_right(start: i32, width: i32, gap: i32, obstacles: &[(i32, i32)]) -> i32 {
    let mut edge = start;
    while let Some(right) = obstacles
        .iter()
        .filter(|&&(l, r)| l < r && r + gap > edge && l < edge + width + gap)
        .map(|&(_, r)| r + gap)
        .max()
    {
        edge = right;
    }
    edge
}

fn narrow_task_buttons(w: &mut Widget, left: i32, narrower: &mut Option<Narrower>) {
    if is_xaml(w.bar) {
        return;
    }
    let Some(buttons) = child(w.bar, TASK_BUTTONS_CLASS) else {
        return;
    };
    let r = window_rect(buttons);
    let mut start = POINT {
        x: r.left,
        y: r.top,
    };

    let _ = unsafe { ScreenToClient(w.bar, &mut start) };
    let Some(width) = narrowed_width(start.x, r.right - r.left, left) else {
        return;
    };
    if narrower.is_none() {
        *narrower = spawn_narrower();
    }
    match narrower {
        Some(n)
            if n.requests
                .send((buttons.0 as isize, width, r.bottom - r.top))
                .is_ok() =>
        {
            w.narrowed = true;
        }
        _ => *narrower = None,
    }
}

fn narrowed_width(start: i32, width: i32, widget_left: i32) -> Option<i32> {
    (start < widget_left && start + width > widget_left).then_some(widget_left - start)
}

fn restore_task_buttons(w: &mut Widget) {
    if !std::mem::take(&mut w.narrowed) {
        return;
    }
    post_restore_task_buttons(w.bar);
}

fn post_restore_task_buttons(bar: HWND) {
    if !unsafe { IsWindow(Some(bar)) }.as_bool() {
        return;
    }
    let c = client_rect(bar);
    let size = (c.right & 0xFFFF) | ((c.bottom & 0xFFFF) << 16);

    let _ = unsafe {
        PostMessageW(
            Some(bar),
            WM_SIZE,
            WPARAM(SIZE_RESTORED as usize),
            LPARAM(size as isize),
        )
    };
}

fn spawn_narrower() -> Option<Narrower> {
    let (requests, requested) = mpsc::channel();
    thread::Builder::new()
        .name("batterysight-taskbuttons".into())
        .spawn(move || narrower_thread(&requested))
        .ok()?;
    Some(Narrower { requests })
}

fn narrower_thread(requests: &Receiver<(isize, i32, i32)>) {
    while let Ok(first) = requests.recv() {
        let (buttons, width, height) = requests.try_iter().last().unwrap_or(first);
        let buttons = HWND(buttons as *mut c_void);
        if class_name(buttons) != TASK_BUTTONS_CLASS {
            continue;
        }

        let _ = unsafe {
            SetWindowPos(
                buttons,
                None,
                0,
                0,
                width,
                height,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
            )
        };
    }
}

fn taskbars() -> Vec<(HWND, bool)> {
    let mut out = Vec::new();

    unsafe {
        if let Ok(primary) = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) {
            out.push((primary, true));
        }
        let mut after = None;
        while let Ok(bar) = FindWindowExW(None, after, w!("Shell_SecondaryTrayWnd"), PCWSTR::null())
        {
            out.push((bar, false));
            after = Some(bar);
        }
    }
    out
}

fn select<T: Copy>(
    bars: &[(T, bool)],
    choice: &MonitorChoice,
    device: impl Fn(T) -> String,
    anchored: impl Fn(T) -> bool,
) -> Vec<(T, bool)> {
    let chosen: Vec<(T, bool)> = bars
        .iter()
        .copied()
        .filter(|&(bar, primary)| match choice {
            MonitorChoice::All => true,
            MonitorChoice::Main => primary,
            MonitorChoice::Named(name) => device(bar) == *name,
        })
        .collect();
    if chosen.iter().any(|&(bar, _)| anchored(bar)) {
        chosen
    } else {
        bars.to_vec()
    }
}

fn monitor_device(hwnd: HWND) -> String {
    monitor_info(unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) })
        .map(|(device, _, _)| device)
        .unwrap_or_default()
}

fn monitor_info(monitor: HMONITOR) -> Option<(String, RECT, bool)> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;

    unsafe { GetMonitorInfoW(monitor, &raw mut info.monitorInfo) }
        .as_bool()
        .then(|| {
            let len = info.szDevice.iter().position(|&c| c == 0).unwrap_or(32);
            (
                String::from_utf16_lossy(&info.szDevice[..len]),
                info.monitorInfo.rcMonitor,
                info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
            )
        })
}

pub fn monitors() -> Vec<MonitorInfo> {
    unsafe extern "system" fn add(monitor: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
        let list = unsafe { &mut *(list.0 as *mut Vec<HMONITOR>) };
        list.push(monitor);
        BOOL(1)
    }
    let mut handles: Vec<HMONITOR> = Vec::new();

    let _ =
        unsafe { EnumDisplayMonitors(None, None, Some(add), LPARAM(&raw mut handles as isize)) };
    let mut out: Vec<MonitorInfo> = handles
        .into_iter()
        .filter_map(monitor_info)
        .enumerate()
        .map(|(i, (device, r, primary))| {
            MonitorInfo::new(device, i, r.right - r.left, r.bottom - r.top, primary)
        })
        .collect();
    out.sort_by_key(|m| display_number(&m.device).unwrap_or(usize::MAX));
    out
}

pub fn primary_anchor_ready() -> bool {
    unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) }
        .is_ok_and(|bar| tray_notify(bar).is_some())
}

fn tray_notify(bar: HWND) -> Option<RECT> {
    visible_child(bar, TRAY_NOTIFY_CLASS)
}

fn child(parent: HWND, class: &str) -> Option<HWND> {
    let class: Vec<u16> = class.encode_utf16().chain([0]).collect();

    unsafe { FindWindowExW(Some(parent), None, PCWSTR(class.as_ptr()), PCWSTR::null()) }.ok()
}

fn visible_child(parent: HWND, class: &str) -> Option<RECT> {
    let hwnd = child(parent, class)?;
    let r = window_rect(hwnd);

    (unsafe { IsWindowVisible(hwnd) }.as_bool() && r.right > r.left).then_some(r)
}

fn is_xaml(bar: HWND) -> bool {
    child(bar, XAML_CLASS).is_some()
}

fn uia_reads(bar: HWND, primary: bool) -> bool {
    is_xaml(bar)
        || (!primary && tray_notify(bar).is_none() && visible_child(bar, CLOCK_CLASS).is_none())
}

fn anchor_x(bar: HWND, parts: &[Parts], bar_rect: RECT) -> Option<i32> {
    if let Some(r) = tray_notify(bar) {
        return Some(r.left);
    }
    if !is_xaml(bar)
        && let Some(r) = visible_child(bar, CLOCK_CLASS)
    {
        return Some(r.left);
    }
    parts
        .iter()
        .find(|p| p.bar == bar.0 as isize)
        .and_then(|p| p.clock)
        .map(|offset| bar_rect.left + offset)
}

fn center_left_x(bar: HWND, parts: &[Parts], bar_rect: RECT) -> Option<i32> {
    parts
        .iter()
        .find(|p| p.bar == bar.0 as isize)
        .and_then(|p| p.center_left)
        .map(|offset| bar_rect.left + offset)
}

fn obstacles(bar: HWND, parts: &[Parts], bar_rect: RECT) -> Vec<(i32, i32)> {
    let feeds = FEEDS_CLASSES
        .iter()
        .filter_map(|class| visible_child(bar, class))
        .map(|r| (r.left, r.right));
    let widgets = parts
        .iter()
        .filter(|p| p.bar == bar.0 as isize)
        .filter_map(|p| p.widgets)
        .map(|(l, r)| (bar_rect.left + l, bar_rect.left + r));
    feeds.chain(widgets).collect()
}

fn window_rect(hwnd: HWND) -> RECT {
    let mut r = RECT::default();

    let _ = unsafe { GetWindowRect(hwnd, &mut r) };
    r
}

fn client_rect(hwnd: HWND) -> RECT {
    let mut r = RECT::default();

    let _ = unsafe { GetClientRect(hwnd, &mut r) };
    r
}

fn spawn_uia() -> Option<Uia> {
    let (requests, requested) = mpsc::channel();
    let (found, results) = mpsc::channel();
    thread::Builder::new()
        .name("batterysight-uia".into())
        .spawn(move || uia_thread(&requested, &found))
        .ok()?;
    Some(Uia { requests, results })
}

fn uia_thread(requests: &Receiver<UiaRequest>, results: &Sender<Vec<Parts>>) {
    if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() {
        return;
    }
    serve_parts(requests, results);

    unsafe { CoUninitialize() };
}

fn serve_parts(requests: &Receiver<UiaRequest>, results: &Sender<Vec<Parts>>) {
    let Ok(uia) = (unsafe {
        CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
    }) else {
        return;
    };

    let Ok(all) = (unsafe { uia.CreateTrueCondition() }) else {
        return;
    };
    let mut bars = Vec::new();
    let mut side = WidgetSide::Right;
    let mut found: Vec<Found> = Vec::new();
    let mut sent: Option<Vec<Parts>> = None;
    let mut tries = 0;
    loop {
        let retry = found.iter().any(|f| f.clock_missing) && tries < CLOCK_RETRIES;
        let wait = if retry {
            Some(CLOCK_RETRY)
        } else if found.iter().any(|f| f.polls_widgets(side)) {
            Some(WIDGETS_POLL)
        } else {
            None
        };
        let asked = match wait {
            None => match requests.recv() {
                Ok(asked) => Some(asked),
                Err(_) => return,
            },
            Some(wait) => match requests.recv_timeout(wait) {
                Ok(asked) => Some(asked),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            },
        };
        let answer = asked.is_some();
        if let Some(asked) = asked {
            let latest = requests.try_iter().last().unwrap_or(asked);
            bars = latest.bars;
            side = latest.side;
            tries = 0;
            found = look_up(&uia, &all, &bars);
        } else if retry {
            tries += 1;
            found = look_up(&uia, &all, &bars);
        } else {
            for f in &mut found {
                f.read_widgets_again(&uia, &all, side);
            }
        }
        let parts: Vec<Parts> = found.iter().map(|f| f.parts).collect();
        if answer || sent.as_ref() != Some(&parts) {
            if results.send(parts.clone()).is_err() {
                return;
            }
            sent = Some(parts);
            post(WM_APP_PARTS);
        }
    }
}

struct Found {
    parts: Parts,
    primary: bool,

    clock_missing: bool,
    button: Option<IUIAutomationElement>,
}

impl Found {
    fn polls_widgets(&self, side: WidgetSide) -> bool {
        let bar = window_rect(HWND(self.parts.bar as *mut c_void));
        polls_uia(
            self.parts.widgets.map(|(left, _)| left),
            bar.right - bar.left,
            side,
        )
    }

    fn read_widgets_again(
        &mut self,
        uia: &IUIAutomation,
        all: &IUIAutomationCondition,
        side: WidgetSide,
    ) {
        if side == WidgetSide::Left {
            if let Some(again) = look_up(uia, all, &[(self.parts.bar, self.primary)]).pop() {
                *self = again;
            }
            return;
        }
        let Some(button) = &self.button else { return };
        let bar = HWND(self.parts.bar as *mut c_void);
        let bar_rect = window_rect(bar);

        match unsafe { button.CurrentBoundingRectangle() } {
            Ok(r) if within(&r, &bar_rect) => {
                self.parts.widgets = Some((r.left - bar_rect.left, r.right - bar_rect.left));
            }
            _ => {
                if let Some(again) = look_up(uia, all, &[(self.parts.bar, self.primary)]).pop() {
                    *self = again;
                }
            }
        }
    }
}

fn beside_tray(left: i32, bar_width: i32) -> bool {
    left > bar_width / 2
}

fn polls_uia(widgets_left: Option<i32>, bar_width: i32, side: WidgetSide) -> bool {
    side == WidgetSide::Left || widgets_left.is_some_and(|left| beside_tray(left, bar_width))
}

fn is_center_button(id: &str) -> bool {
    matches!(id, "StartButton" | "SearchButton" | "TaskViewButton") || id.starts_with("Appid:")
}

fn within(r: &RECT, bar: &RECT) -> bool {
    r.right > r.left && r.left >= bar.left && r.right <= bar.right
}

fn look_up(
    uia: &IUIAutomation,
    all: &IUIAutomationCondition,
    bars: &[(isize, bool)],
) -> Vec<Found> {
    bars.iter()
        .map(|&(bar, primary)| {
            let hwnd = HWND(bar as *mut c_void);
            let bar_rect = window_rect(hwnd);
            let mut clock: Option<i32> = None;
            let mut button = None;
            let mut center_left: Option<i32> = None;

            unsafe {
                if let Ok(found) = uia
                    .ElementFromHandle(hwnd)
                    .and_then(|root| root.FindAll(TreeScope_Descendants, all))
                {
                    for el in
                        (0..found.Length().unwrap_or(0)).filter_map(|i| found.GetElement(i).ok())
                    {
                        let Ok(id) = el.CurrentAutomationId() else {
                            continue;
                        };
                        let id_text = id.to_string();
                        let is_clock = id_text == "SystemTrayIcon" && !primary;
                        let is_widgets = id_text == "WidgetsButton" && button.is_none();
                        let is_center = is_center_button(&id_text);
                        let wanted = is_clock || is_widgets || is_center;
                        let Some(r) = wanted
                            .then(|| el.CurrentBoundingRectangle().ok())
                            .flatten()
                            .filter(|r| within(r, &bar_rect))
                        else {
                            continue;
                        };
                        if is_widgets {
                            button = Some((el, r));
                        } else if is_clock {
                            clock = Some(clock.map_or(r.left, |c| c.min(r.left)));
                        } else if is_center {
                            center_left = Some(center_left.map_or(r.left, |c| c.min(r.left)));
                        }
                    }
                }
            }
            Found {
                parts: Parts {
                    bar,
                    clock: clock.map(|x| x - bar_rect.left),
                    widgets: button
                        .as_ref()
                        .map(|(_, r)| (r.left - bar_rect.left, r.right - bar_rect.left)),
                    center_left: center_left.map(|x| x - bar_rect.left),
                },
                primary,
                clock_missing: !primary && clock.is_none(),
                button: button.map(|(el, _)| el),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::EVENT_OBJECT_DESTROY;

    const NOT_TASKBAR: &str = "#32769";

    #[test]
    fn show_of_a_taskbar_its_tray_or_its_child_triggers() {
        for (class, parent) in [
            ("Shell_TrayWnd", NOT_TASKBAR),
            ("Shell_SecondaryTrayWnd", NOT_TASKBAR),
            ("TrayNotifyWnd", "Shell_TrayWnd"),
            (
                "Windows.UI.Composition.DesktopWindowContentBridge",
                "Shell_TrayWnd",
            ),
            ("WorkerW", "Shell_SecondaryTrayWnd"),
        ] {
            assert!(
                is_layout_trigger(EVENT_OBJECT_SHOW, true, class, parent),
                "{class} in {parent}"
            );
        }
    }

    #[test]
    fn show_of_other_windows_or_parts_does_not_trigger() {
        assert!(!is_layout_trigger(
            EVENT_OBJECT_SHOW,
            true,
            "CabinetWClass",
            NOT_TASKBAR
        ));
        assert!(!is_layout_trigger(
            EVENT_OBJECT_SHOW,
            true,
            "MSTaskListWClass",
            "MSTaskSwWClass"
        ));
        assert!(!is_layout_trigger(
            EVENT_OBJECT_SHOW,
            false,
            "Shell_TrayWnd",
            NOT_TASKBAR
        ));
    }

    #[test]
    fn location_change_of_a_taskbar_or_its_tray_triggers() {
        let moved = |class, window| {
            is_layout_trigger(EVENT_OBJECT_LOCATIONCHANGE, window, class, NOT_TASKBAR)
        };
        assert!(moved("Shell_TrayWnd", true));
        assert!(moved("Shell_SecondaryTrayWnd", true));
        assert!(moved("TrayNotifyWnd", true));
        assert!(!moved("ReBarWindow32", true));
        assert!(!moved("Shell_TrayWnd", false));
    }

    #[test]
    fn reorder_of_a_taskbar_triggers_whatever_the_object() {
        assert!(is_layout_trigger(
            EVENT_OBJECT_REORDER,
            false,
            "Shell_TrayWnd",
            NOT_TASKBAR
        ));
        assert!(is_layout_trigger(
            EVENT_OBJECT_REORDER,
            false,
            "Shell_SecondaryTrayWnd",
            NOT_TASKBAR
        ));
        assert!(!is_layout_trigger(
            EVENT_OBJECT_REORDER,
            false,
            "ReBarWindow32",
            "Shell_TrayWnd"
        ));
    }

    #[test]
    fn location_change_of_the_weather_or_task_buttons_triggers() {
        for class in [
            "DynamicContent2",
            "ShellFeedsTaskbarViewWindow",
            "ReBarWindow32",
        ] {
            assert!(
                is_layout_trigger(EVENT_OBJECT_LOCATIONCHANGE, true, class, "Shell_TrayWnd"),
                "{class}"
            );
            assert!(is_layout_trigger(
                EVENT_OBJECT_LOCATIONCHANGE,
                true,
                class,
                "Shell_SecondaryTrayWnd"
            ));

            assert!(!is_layout_trigger(
                EVENT_OBJECT_LOCATIONCHANGE,
                true,
                class,
                NOT_TASKBAR
            ));
            assert!(!is_layout_trigger(
                EVENT_OBJECT_LOCATIONCHANGE,
                false,
                class,
                "Shell_TrayWnd"
            ));
        }

        assert!(is_layout_trigger(
            EVENT_OBJECT_LOCATIONCHANGE,
            true,
            "ClockButton",
            "Shell_SecondaryTrayWnd"
        ));

        assert!(!is_layout_trigger(
            EVENT_OBJECT_LOCATIONCHANGE,
            true,
            "DynamicContent1",
            "TrayDummySearchControl"
        ));
    }

    #[test]
    fn hide_of_a_taskbar_child_triggers() {
        assert!(is_layout_trigger(
            EVENT_OBJECT_HIDE,
            true,
            "DynamicContent2",
            "Shell_TrayWnd"
        ));
        assert!(!is_layout_trigger(
            EVENT_OBJECT_HIDE,
            false,
            "DynamicContent2",
            "Shell_TrayWnd"
        ));
    }

    #[test]
    fn other_events_do_not_trigger() {
        assert!(!is_layout_trigger(
            EVENT_OBJECT_HIDE,
            true,
            "Shell_TrayWnd",
            NOT_TASKBAR
        ));
        assert!(!is_layout_trigger(
            EVENT_OBJECT_DESTROY,
            true,
            "DynamicContent2",
            "Shell_TrayWnd"
        ));
    }

    const TRAY: i32 = 2287;
    const STRIP: i32 = 102 + 4;
    const WEATHER: (i32, i32) = (2101, 2279);

    #[test]
    fn widget_steps_past_the_weather_button() {
        assert_eq!(step_past(TRAY, STRIP, &[WEATHER]), 2101);
    }

    #[test]
    fn widget_stays_next_to_the_tray_without_obstacles() {
        assert_eq!(step_past(TRAY, STRIP, &[]), TRAY);

        assert_eq!(step_past(TRAY, STRIP, &[(0, 180)]), TRAY);
        assert_eq!(step_past(TRAY, STRIP, &[(TRAY, 2560)]), TRAY);

        assert_eq!(step_past(TRAY, STRIP, &[(2200, 2200)]), TRAY);
    }

    #[test]
    fn widget_steps_past_an_obstacle_reaching_into_its_strip() {
        assert_eq!(step_past(TRAY, STRIP, &[(2000, 2182)]), 2000);

        assert_eq!(step_past(TRAY, STRIP, &[(2000, 2181)]), TRAY);
    }

    #[test]
    fn widget_steps_past_obstacles_side_by_side() {
        let near = (2120, 2279);
        let next = (1990, 2060);
        assert_eq!(step_past(TRAY, STRIP, &[next, near]), 1990);

        let clear = (1900, 2014);
        assert_eq!(step_past(TRAY, STRIP, &[clear, near]), 2120);
    }

    #[test]
    fn task_buttons_end_where_the_widget_starts() {
        assert_eq!(narrowed_width(382, 2079 - 382, 1995), Some(1995 - 382));

        assert_eq!(narrowed_width(382, 1500, 1995), None);
        assert_eq!(narrowed_width(382, 1995 - 382, 1995), None);

        assert_eq!(narrowed_width(1995, 300, 1995), None);
        assert_eq!(narrowed_width(2000, 300, 1995), None);
    }

    #[test]
    fn widgets_button_beside_the_tray_is_read_again() {
        assert!(beside_tray(2101, 2560));

        assert!(!beside_tray(12, 2560));
        assert!(!beside_tray(1280, 2560));

        assert!(polls_uia(Some(2101), 2560, WidgetSide::Right));
        assert!(!polls_uia(Some(12), 2560, WidgetSide::Right));
        assert!(!polls_uia(None, 2560, WidgetSide::Right));
        assert!(polls_uia(Some(12), 2560, WidgetSide::Left));
        assert!(polls_uia(Some(2101), 2560, WidgetSide::Left));
        assert!(polls_uia(None, 2560, WidgetSide::Left));
    }

    #[test]
    fn place_widget_left_rechecks_obstacles_after_offset() {
        let bar = RECT {
            left: 0,
            top: 1032,
            right: 1920,
            bottom: 1080,
        };
        let base = PlacementInput {
            bar_rect: bar,
            strip_width: 102,
            gap: 4,
            side: WidgetSide::Left,
            offset_px: 0,
            right_anchor: Some(1700),
            obstacles: &[(400, 600)],
            center_left: Some(900),
            is_xaml: true,
        };
        assert_eq!(place_widget(&base), Some((4, true)));

        let nudged = PlacementInput {
            offset_px: 400,
            ..base
        };
        assert_eq!(place_widget(&nudged), Some((604, true)));

        let blocked_center = PlacementInput {
            offset_px: 288,
            center_left: Some(700),
            ..base
        };
        assert_eq!(place_widget(&blocked_center), Some((292, true)));

        let clamped_before_obstacle = PlacementInput {
            offset_px: 304,
            ..blocked_center
        };
        assert_eq!(place_widget(&clamped_before_obstacle), Some((294, true)));

        let clamped_further = PlacementInput {
            offset_px: 400,
            ..blocked_center
        };
        assert_eq!(place_widget(&clamped_further), Some((294, true)));

        let no_left_room = PlacementInput {
            obstacles: &[(10, 690)],
            center_left: Some(700),
            offset_px: 0,
            ..base
        };
        assert_eq!(place_widget(&no_left_room), Some((1594, false)));
    }

    #[test]
    fn resolve_placements_keeps_fallback_bars_from_reversing_on_mixed_nudge() {
        let bar = RECT {
            left: 0,
            top: 1032,
            right: 1920,
            bottom: 1080,
        };
        let left_bar = |offset_px| PlacementInput {
            bar_rect: bar,
            strip_width: 102,
            gap: 4,
            side: WidgetSide::Left,
            offset_px,
            right_anchor: Some(1700),
            obstacles: &[(12, 152)],
            center_left: Some(900),
            is_xaml: true,
        };
        let fallback_bar = |offset_px| PlacementInput {
            bar_rect: bar,
            strip_width: 102,
            gap: 4,
            side: WidgetSide::Left,
            offset_px,
            right_anchor: Some(1700),
            obstacles: &[],
            center_left: Some(12),
            is_xaml: true,
        };

        let at_32 = resolve_placements(&[Some(left_bar(32)), Some(fallback_bar(32))]);
        let at_16 = resolve_placements(&[Some(left_bar(16)), Some(fallback_bar(16))]);
        assert_eq!(at_32, vec![Some((188, true)), Some((1594, false))]);
        assert_eq!(at_16, vec![Some((172, true)), Some((1594, false))]);

        let all_fallback_32 = resolve_placements(&[Some(fallback_bar(32))]);
        let all_fallback_16 = resolve_placements(&[Some(fallback_bar(16))]);
        assert_eq!(all_fallback_32, vec![Some((1562, false))]);
        assert_eq!(all_fallback_16, vec![Some((1578, false))]);
    }

    #[test]
    fn place_widget_clamped_right_stays_clear_of_obstacles() {
        let bar = RECT {
            left: 0,
            top: 1032,
            right: 1920,
            bottom: 1080,
        };
        let input = PlacementInput {
            bar_rect: bar,
            strip_width: 102,
            gap: 4,
            side: WidgetSide::Right,
            offset_px: 2000,
            right_anchor: Some(1700),
            obstacles: &[(12, 152)],
            center_left: None,
            is_xaml: true,
        };
        assert_eq!(place_widget(&input), Some((156, false)));

        let two_obstacles = PlacementInput {
            obstacles: &[(12, 152), (400, 600)],
            offset_px: 1200,
            ..input
        };
        let (left, on_left) = place_widget(&two_obstacles).unwrap();
        assert!(!on_left);
        assert!(!overlaps_obstacle(left, 102, two_obstacles.obstacles));
    }

    #[test]
    fn place_widget_right_returns_none_when_strip_exceeds_available_room() {
        let bar = RECT {
            left: 0,
            top: 1032,
            right: 1920,
            bottom: 1080,
        };
        let too_wide = PlacementInput {
            bar_rect: bar,
            strip_width: 200,
            gap: 4,
            side: WidgetSide::Right,
            offset_px: 0,
            right_anchor: Some(150),
            obstacles: &[],
            center_left: None,
            is_xaml: true,
        };
        assert_eq!(place_widget(&too_wide), None);

        let blocked_right = PlacementInput {
            right_anchor: Some(300),
            obstacles: &[(12, 152)],
            ..too_wide
        };
        assert_eq!(place_widget(&blocked_right), None);
    }

    #[test]
    fn place_widget_right_with_offset_and_clamping() {
        let bar = RECT {
            left: 0,
            top: 1392,
            right: 2560,
            bottom: 1440,
        };
        let input = PlacementInput {
            bar_rect: bar,
            strip_width: 102,
            gap: 4,
            side: WidgetSide::Right,
            offset_px: 0,
            right_anchor: Some(TRAY),
            obstacles: &[],
            center_left: Some(900),
            is_xaml: true,
        };
        assert_eq!(place_widget(&input), Some((2181, false)));

        let nudged = PlacementInput {
            offset_px: 32,
            ..input
        };
        assert_eq!(place_widget(&nudged), Some((2149, false)));

        let huge_offset = PlacementInput {
            offset_px: 5000,
            ..input
        };
        assert_eq!(place_widget(&huge_offset), Some((4, false)));

        let with_weather = PlacementInput {
            obstacles: &[WEATHER],
            offset_px: 16,
            ..input
        };
        assert_eq!(place_widget(&with_weather), Some((1979, false)));
    }

    #[test]
    fn place_widget_left_on_centered_win11_taskbar() {
        let bar = RECT {
            left: 0,
            top: 1392,
            right: 2560,
            bottom: 1440,
        };
        let input = PlacementInput {
            bar_rect: bar,
            strip_width: 102,
            gap: 4,
            side: WidgetSide::Left,
            offset_px: 0,
            right_anchor: Some(TRAY),
            obstacles: &[(12, 152)],
            center_left: Some(900),
            is_xaml: true,
        };
        assert_eq!(place_widget(&input), Some((156, true)));

        let nudged = PlacementInput {
            offset_px: 40,
            ..input
        };
        assert_eq!(place_widget(&nudged), Some((196, true)));

        let clamped_before_center = PlacementInput {
            offset_px: 2000,
            ..input
        };
        assert_eq!(place_widget(&clamped_before_center), Some((794, true)));

        let no_widgets_btn = PlacementInput {
            obstacles: &[],
            ..input
        };
        assert_eq!(place_widget(&no_widgets_btn), Some((4, true)));
    }

    #[test]
    fn place_widget_left_falls_back_when_no_room_or_win10_or_rtl() {
        let bar = RECT {
            left: 0,
            top: 1392,
            right: 2560,
            bottom: 1440,
        };
        let left_aligned = PlacementInput {
            bar_rect: bar,
            strip_width: 102,
            gap: 4,
            side: WidgetSide::Left,
            offset_px: 0,
            right_anchor: Some(TRAY),
            obstacles: &[],
            center_left: Some(12),
            is_xaml: true,
        };
        assert_eq!(place_widget(&left_aligned), Some((2181, false)));

        let win10 = PlacementInput {
            center_left: Some(900),
            is_xaml: false,
            ..left_aligned
        };
        assert_eq!(place_widget(&win10), Some((2181, false)));

        let crowded = PlacementInput {
            obstacles: &[(12, 152)],
            center_left: Some(250),
            is_xaml: true,
            ..left_aligned
        };
        assert_eq!(place_widget(&crowded), Some((2181, false)));

        let rtl = PlacementInput {
            right_anchor: Some(200),
            center_left: Some(900),
            is_xaml: true,
            ..left_aligned
        };
        assert_eq!(place_widget(&rtl), Some((94, false)));
    }

    #[test]
    fn no_widget_shown_on_a_taskbar_falls_back_to_tray() {
        assert!(needs_tray(true, false));
        assert!(!needs_tray(true, true));

        assert!(!needs_tray(false, false));
    }

    #[test]
    fn hit_maps_x_to_device() {
        let key = |k: &str| DeviceKey(k.into());
        let devices = [(key("A"), 0, 57), (key("B"), 57, 120)];
        let at = |x| device_at(&devices, x).map(|d| d.0.clone());
        assert_eq!(at(0), Some(key("A")));
        assert_eq!(at(56), Some(key("A")));
        assert_eq!(at(57), Some(key("B")));
        assert_eq!(at(119), Some(key("B")));
        assert_eq!(at(120), None);
        assert_eq!(at(-1), None);
        assert_eq!(device_at(&[], 5), None);
    }

    #[test]
    fn monitor_choice_selects_taskbars() {
        let bars = [(1, true), (2, false), (3, false)];
        let device = |bar: i32| format!(r"\\.\DISPLAY{bar}");
        let pick = |choice| select(&bars, &choice, device, |_| true);
        assert_eq!(pick(MonitorChoice::All), bars);
        assert_eq!(pick(MonitorChoice::Main), [(1, true)]);
        assert_eq!(
            pick(MonitorChoice::Named(r"\\.\DISPLAY3".into())),
            [(3, false)]
        );

        assert_eq!(pick(MonitorChoice::Named(r"\\.\DISPLAY9".into())), bars);

        assert_eq!(
            select(&bars[1..], &MonitorChoice::Main, device, |_| true),
            bars[1..]
        );
    }

    #[test]
    fn unanchored_choice_shows_on_every_taskbar_until_anchored() {
        let bars = [(1, true), (2, false), (3, false)];
        let device = |bar: i32| format!(r"\\.\DISPLAY{bar}");
        let display3 = MonitorChoice::Named(r"\\.\DISPLAY3".into());

        assert_eq!(select(&bars, &display3, device, |bar| bar == 1), bars);

        assert_eq!(
            select(&bars, &display3, device, |bar| bar != 2),
            [(3, false)]
        );

        assert_eq!(
            select(&bars, &MonitorChoice::Main, device, |bar| bar != 1),
            bars
        );
    }

    #[test]
    fn left_choice_falls_back_when_named_secondary_lacks_room() {
        let bars = [(1, true), (2, false)];
        let device = |bar: i32| format!(r"\\.\DISPLAY{bar}");
        let display2 = MonitorChoice::Named(r"\\.\DISPLAY2".into());
        let bar_rect = RECT {
            left: 0,
            top: 1392,
            right: 1920,
            bottom: 1440,
        };
        let can_place = |bar: i32, center_left: i32| {
            if bar == 1 {
                return true;
            }
            let input = PlacementInput {
                bar_rect,
                strip_width: 102,
                gap: 4,
                side: WidgetSide::Left,
                offset_px: 0,
                right_anchor: None,
                obstacles: &[(12, 152)],
                center_left: Some(center_left),
                is_xaml: true,
            };
            place_widget(&input).is_some()
        };

        assert_eq!(
            select(&bars, &display2, device, |bar| can_place(bar, 200)),
            bars
        );
        assert_eq!(
            select(&bars, &display2, device, |bar| can_place(bar, 400)),
            [(2, false)]
        );
    }

    #[test]
    fn rects_intersect_only_for_non_empty_overlapping_rects() {
        let target = RECT {
            left: 100,
            top: 1000,
            right: 220,
            bottom: 1048,
        };
        assert!(rects_intersect(
            RECT {
                left: 150,
                top: 1010,
                right: 300,
                bottom: 1040,
            },
            target
        ));
        assert!(!rects_intersect(
            RECT {
                left: 0,
                top: 1000,
                right: 100,
                bottom: 1048,
            },
            target
        ));
        assert!(!rects_intersect(
            RECT {
                left: 220,
                top: 1000,
                right: 340,
                bottom: 1048,
            },
            target
        ));
        assert!(!rects_intersect(
            RECT {
                left: 150,
                top: 1010,
                right: 150,
                bottom: 1040,
            },
            target
        ));
    }

    #[test]
    fn walk_z_covered_terminates_on_none_self_cycle_and_cap() {
        assert!(!walk_z_covered(
            0usize,
            MAX_Z_WALK,
            |cur| match cur {
                0 => Some(1),
                1 => Some(2),
                _ => None,
            },
            |_| false,
        ));

        assert!(walk_z_covered(
            0usize,
            MAX_Z_WALK,
            |cur| match cur {
                0 => Some(1),
                1 => Some(2),
                _ => None,
            },
            |sib| sib == 2,
        ));

        let mut visited = Vec::new();
        assert!(!walk_z_covered(
            0usize,
            MAX_Z_WALK,
            |cur| match cur {
                0 => Some(1),
                1 => Some(0),
                _ => unreachable!(),
            },
            |sib| {
                visited.push(sib);
                false
            },
        ));
        assert_eq!(visited, vec![1]);

        let mut self_loop_steps = 0;
        assert!(walk_z_covered(
            0usize,
            MAX_Z_WALK,
            |cur| {
                self_loop_steps += 1;
                match cur {
                    0 => Some(1),
                    1 => Some(1),
                    _ => None,
                }
            },
            |_| false,
        ));
        assert_eq!(self_loop_steps, 2);

        let mut cycle_steps = 0;
        assert!(walk_z_covered(
            0usize,
            8,
            |cur| {
                cycle_steps += 1;
                match cur {
                    0 | 2 => Some(1),
                    1 => Some(2),
                    _ => None,
                }
            },
            |_| false,
        ));
        assert_eq!(cycle_steps, 9);

        assert!(!walk_z_covered(
            0usize,
            3,
            |cur| (cur < 3).then_some(cur + 1),
            |_| false,
        ));

        assert!(walk_z_covered(
            0usize,
            3,
            |cur| (cur < 4).then_some(cur + 1),
            |_| false,
        ));
    }

    #[test]
    fn coalesce_positions_tracks_widget_lifetime_and_id() {
        let guard_a = Arc::new(Mutex::new(PositionGuard {
            live: true,
            seq: 2,
            pending_show: false,
        }));
        let guard_b = Arc::new(Mutex::new(PositionGuard {
            live: true,
            seq: 1,
            pending_show: false,
        }));
        let dead = Arc::new(Mutex::new(PositionGuard {
            live: false,
            seq: 1,
            pending_show: false,
        }));
        let guard_stale = Arc::new(Mutex::new(PositionGuard {
            live: true,
            seq: 5,
            pending_show: false,
        }));
        let tasks = [
            PositionTask {
                widget_id: 1,
                seq: 1,
                guard: Arc::clone(&guard_a),
                cmd: PositionCmd::Show {
                    hwnd: 10,
                    left: 100,
                    width: 50,
                    height: 40,
                },
            },
            PositionTask {
                widget_id: 2,
                seq: 1,
                guard: Arc::clone(&guard_b),
                cmd: PositionCmd::Show {
                    hwnd: 10,
                    left: 200,
                    width: 60,
                    height: 40,
                },
            },
            PositionTask {
                widget_id: 3,
                seq: 1,
                guard: Arc::clone(&dead),
                cmd: PositionCmd::Hide(10),
            },
            PositionTask {
                widget_id: 4,
                seq: 4,
                guard: Arc::clone(&guard_stale),
                cmd: PositionCmd::Show {
                    hwnd: 10,
                    left: 300,
                    width: 70,
                    height: 40,
                },
            },
            PositionTask {
                widget_id: 1,
                seq: 2,
                guard: Arc::clone(&guard_a),
                cmd: PositionCmd::Hide(10),
            },
        ];
        let out: Vec<(usize, PositionCmd)> = coalesce_positions(tasks)
            .into_iter()
            .map(|t| (t.widget_id, t.cmd))
            .collect();
        assert_eq!(
            out,
            vec![
                (
                    2,
                    PositionCmd::Show {
                        hwnd: 10,
                        left: 200,
                        width: 60,
                        height: 40,
                    }
                ),
                (1, PositionCmd::Hide(10)),
            ]
        );
    }
}
