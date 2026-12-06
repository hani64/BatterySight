use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::Arc;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use batterysight_core::history::{self, Sample};
use batterysight_core::model::{DeviceKey, DeviceState};
use batterysight_core::settings::Settings;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, COLOR_WINDOW, COLOR_WINDOWTEXT, CreateCompatibleBitmap, CreateCompatibleDC,
    CreateFontIndirectW, DeleteDC, DeleteObject, EndPaint, FillRect, GetMonitorInfoW, GetSysColor,
    GetSysColorBrush, HDC, HFONT, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    MonitorFromPoint, PAINTSTRUCT, SRCCOPY, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
    TextOutW,
};
use windows::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI,
    SystemParametersInfoForDpi,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BM_SETCHECK, BN_CLICKED, BS_AUTORADIOBUTTON, BS_PUSHLIKE, CW_USEDEFAULT, CreateWindowExW,
    DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetCursorPos, GetDlgItem,
    GetMessageW, HMENU, IDCANCEL, IsDialogMessageW, IsIconic, LB_ADDSTRING, LB_GETCURSEL,
    LB_RESETCONTENT, LB_SETCURSEL, LBN_SELCHANGE, LBS_NOINTEGRALHEIGHT, LBS_NOTIFY, MINMAXINFO,
    MSG, NONCLIENTMETRICSW, PostMessageW, PostQuitMessage, SPI_GETNONCLIENTMETRICS, SW_RESTORE,
    SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_NOZORDER, SendMessageW, SetForegroundWindow, SetWindowPos,
    ShowWindow, TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_COMMAND, WM_DESTROY,
    WM_DPICHANGED, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_PAINT, WM_SETFONT, WM_SIZE, WS_CHILD,
    WS_CLIPCHILDREN, WS_EX_CLIENTEDGE, WS_EX_CONTROLPARENT, WS_GROUP, WS_OVERLAPPEDWINDOW,
    WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};
use windows::core::{PCWSTR, w};

use super::{HISTORY_CLASS, chart, hinstance, unix_now_ms};

const HOUR: Duration = Duration::from_secs(3600);

const RANGES: [(PCWSTR, Duration); 3] = [
    (w!("24 h"), HOUR.saturating_mul(24)),
    (w!("7 d"), HOUR.saturating_mul(24 * 7)),
    (w!("30 d"), HOUR.saturating_mul(24 * 30)),
];
const ID_LIST: i32 = 100;

const ID_RANGE: i32 = 101;

const BST_CHECKED: usize = 1;

const WM_APP_UPDATES: u32 = WM_APP + 1;

const CLOSE_WAIT: Duration = Duration::from_secs(1);

const STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_OVERLAPPEDWINDOW.0 | WS_CLIPCHILDREN.0);

const EX_STYLE: WINDOW_EX_STYLE = WS_EX_CONTROLPARENT;

const START_SIZE: (i32, i32) = (760, 420);
const MIN_SIZE: (i32, i32) = (560, 320);

thread_local! {

    static THREAD: RefCell<Option<WindowThread>> = const { RefCell::new(None) };

    static WINDOW: RefCell<Option<Window>> = const { RefCell::new(None) };
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub key: DeviceKey,
    pub name: String,
}

pub fn devices(
    states: &[DeviceState],
    settings: &Settings,
    history: &HashMap<DeviceKey, Vec<Sample>>,
) -> Vec<Device> {
    let mut list: Vec<Device> = settings
        .ordered(states)
        .into_iter()
        .map(|s| Device {
            key: s.key.clone(),
            name: s.name.clone(),
        })
        .collect();
    let mut rest: Vec<&DeviceKey> = history
        .iter()
        .filter(|(key, samples)| {
            samples.iter().any(|s| !s.is_break()) && !list.iter().any(|d| d.key == **key)
        })
        .map(|(key, _)| key)
        .collect();
    rest.sort();
    list.extend(rest.into_iter().map(|key| Device {
        key: key.clone(),
        name: settings.names.get(key).unwrap_or(&key.0).clone(),
    }));
    list
}

enum Update {
    Show(Vec<Device>),

    Data {
        devices: Vec<Device>,
        samples: Vec<Sample>,
    },

    Close,
}

struct WindowThread {
    updates: Sender<Update>,

    hwnd: Arc<AtomicIsize>,

    done: Receiver<()>,
    thread: JoinHandle<()>,
}

impl WindowThread {
    fn start(devices: Vec<Device>, history: HashMap<DeviceKey, Vec<Sample>>) -> Option<Self> {
        let (updates, queue) = mpsc::channel();
        let (done_tx, done) = mpsc::channel::<()>();
        let hwnd = Arc::new(AtomicIsize::new(0));
        let slot = Arc::clone(&hwnd);
        let thread = thread::Builder::new()
            .name("batterysight-history".into())
            .spawn(move || {
                run(devices, history, queue, &slot);
                drop(done_tx);
            })
            .ok()?;
        Some(WindowThread {
            updates,
            hwnd,
            done,
            thread,
        })
    }

    fn alive(&self) -> bool {
        matches!(self.done.try_recv(), Err(TryRecvError::Empty))
    }

    fn send(&self, update: Update) {
        if self.updates.send(update).is_err() {
            return;
        }
        let hwnd = self.hwnd.load(Ordering::SeqCst);
        if hwnd != 0 {
            let _ = unsafe {
                PostMessageW(
                    Some(HWND(hwnd as *mut c_void)),
                    WM_APP_UPDATES,
                    WPARAM(0),
                    LPARAM(0),
                )
            };
        }
    }
}

fn with_thread<R>(f: impl FnOnce(&mut Option<WindowThread>) -> R) -> Option<R> {
    THREAD.with(|cell| cell.try_borrow_mut().ok().map(|mut t| f(&mut t)))
}

pub fn open(devices: Vec<Device>, history: &HashMap<DeviceKey, Vec<Sample>>) {
    with_thread(|thread| match thread.as_ref().filter(|t| t.alive()) {
        Some(t) => t.send(Update::Show(devices)),

        None => *thread = WindowThread::start(devices, history.clone()),
    });
}

pub fn is_open() -> bool {
    with_thread(|thread| thread.as_ref().is_some_and(WindowThread::alive)).unwrap_or(false)
}

pub fn update(devices: Vec<Device>, samples: &[Sample]) {
    with_thread(|thread| {
        if let Some(t) = thread.as_ref().filter(|t| t.alive()) {
            t.send(Update::Data {
                devices,
                samples: samples.to_vec(),
            });
        }
    });
}

pub fn close() {
    let Some(Some(t)) = with_thread(Option::take) else {
        return;
    };
    t.send(Update::Close);

    if t.done.recv_timeout(CLOSE_WAIT) == Err(RecvTimeoutError::Disconnected) {
        let _ = t.thread.join();
    }
}

fn run(
    devices: Vec<Device>,
    history: HashMap<DeviceKey, Vec<Sample>>,
    queue: Receiver<Update>,
    slot: &AtomicIsize,
) {
    let Some(hwnd) = create() else {
        return;
    };
    WINDOW.with(|cell| {
        *cell.borrow_mut() = Some(Window {
            font: None,
            devices: Vec::new(),
            selected: None,
            range: 0,
            history,
            queue,
        });
    });
    set_font(hwnd);
    set_devices(hwnd, devices);
    layout(hwnd);

    unsafe {
        if let Ok(first) = GetDlgItem(Some(hwnd), ID_RANGE) {
            SendMessageW(first, BM_SETCHECK, Some(WPARAM(BST_CHECKED)), None);
        }
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        let _ = SetForegroundWindow(hwnd);
    }
    slot.store(hwnd.0 as isize, Ordering::SeqCst);

    take_updates(hwnd);
    let mut msg = MSG::default();

    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
        unsafe {
            if !IsDialogMessageW(hwnd, &msg).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
    slot.store(0, Ordering::SeqCst);

    WINDOW.with(|cell| cell.borrow_mut().take());
}

fn take_updates(hwnd: HWND) {
    while let Some(Ok(update)) = with_window(|w| w.queue.try_recv()) {
        match update {
            Update::Show(devices) => {
                set_devices(hwnd, devices);
                invalidate(hwnd);

                unsafe {
                    if IsIconic(hwnd).as_bool() {
                        let _ = ShowWindow(hwnd, SW_RESTORE);
                    }
                    let _ = SetForegroundWindow(hwnd);
                }
            }
            Update::Data { devices, samples } => {
                set_devices(hwnd, devices);
                if !samples.is_empty() {
                    with_window(|w| history::add(&mut w.history, samples, unix_now_ms()));
                    invalidate(hwnd);
                }
            }
            Update::Close => {
                let _ = unsafe { DestroyWindow(hwnd) };
                return;
            }
        }
    }
}

struct Window {
    font: Option<HFONT>,

    devices: Vec<Device>,
    selected: Option<DeviceKey>,

    range: usize,
    history: HashMap<DeviceKey, Vec<Sample>>,

    queue: Receiver<Update>,
}

impl Drop for Window {
    fn drop(&mut self) {
        if let Some(font) = self.font.take() {
            let _ = unsafe { DeleteObject(font.into()) };
        }
    }
}

fn with_window<R>(f: impl FnOnce(&mut Window) -> R) -> Option<R> {
    WINDOW.with(|cell| cell.try_borrow_mut().ok()?.as_mut().map(f))
}

fn invalidate(hwnd: HWND) {
    let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
}

fn scale(value: i32, dpi: u32) -> i32 {
    value * dpi as i32 / 96
}

fn create() -> Option<HWND> {
    let instance = hinstance();

    unsafe {
        let mut cursor = POINT::default();
        let _ = GetCursorPos(&mut cursor);
        let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let (mut dpi, mut dpi_y) = (96, 96);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
        let mut frame = RECT {
            left: 0,
            top: 0,
            right: scale(START_SIZE.0, dpi),
            bottom: scale(START_SIZE.1, dpi),
        };
        let _ = AdjustWindowRectExForDpi(&mut frame, STYLE, false, EX_STYLE, dpi);
        let (width, height) = (frame.right - frame.left, frame.bottom - frame.top);
        let (x, y) = if GetMonitorInfoW(monitor, &mut info).as_bool() {
            let work = info.rcWork;
            (
                work.left + ((work.right - work.left - width) / 2).max(0),
                work.top + ((work.bottom - work.top - height) / 2).max(0),
            )
        } else {
            (CW_USEDEFAULT, CW_USEDEFAULT)
        };
        let hwnd = CreateWindowExW(
            EX_STYLE,
            HISTORY_CLASS,
            w!("Battery history — BatterySight"),
            STYLE,
            x,
            y,
            width,
            height,
            None,
            None,
            Some(instance),
            None,
        )
        .ok()?;
        let list = WS_TABSTOP
            | WS_GROUP
            | WS_VSCROLL
            | WINDOW_STYLE((LBS_NOTIFY | LBS_NOINTEGRALHEIGHT) as u32);
        let mut made = child(
            hwnd,
            w!("LISTBOX"),
            PCWSTR::null(),
            list,
            WS_EX_CLIENTEDGE,
            ID_LIST,
        );
        for (i, (label, _)) in RANGES.iter().enumerate() {
            let mut style = WINDOW_STYLE((BS_AUTORADIOBUTTON | BS_PUSHLIKE) as u32);
            if i == 0 {
                style |= WS_GROUP | WS_TABSTOP;
            }
            made &= child(
                hwnd,
                w!("BUTTON"),
                *label,
                style,
                WINDOW_EX_STYLE(0),
                ID_RANGE + i as i32,
            );
        }
        if !made {
            let _ = DestroyWindow(hwnd);
            return None;
        }
        Some(hwnd)
    }
}

fn child(
    parent: HWND,
    class: PCWSTR,
    text: PCWSTR,
    style: WINDOW_STYLE,
    ex_style: WINDOW_EX_STYLE,
    id: i32,
) -> bool {
    unsafe {
        CreateWindowExW(
            ex_style,
            class,
            text,
            WS_CHILD | WS_VISIBLE | style,
            0,
            0,
            0,
            0,
            Some(parent),
            Some(HMENU(id as isize as *mut c_void)),
            Some(hinstance()),
            None,
        )
    }
    .is_ok()
}

struct Areas {
    list: RECT,
    ranges: [RECT; RANGES.len()],
    text: (i32, i32),
    chart: RECT,
}

fn areas(client: RECT, dpi: u32) -> Areas {
    let px = |v| scale(v, dpi);
    let margin = px(12);
    let list = RECT {
        left: margin,
        top: margin,
        right: margin + px(200),
        bottom: (client.bottom - margin).max(margin),
    };
    let left = list.right + margin;
    let ranges = std::array::from_fn(|i| {
        let x = left + i as i32 * px(70);
        RECT {
            left: x,
            top: margin,
            right: x + px(64),
            bottom: margin + px(28),
        }
    });
    let text_top = margin + px(40);
    let chart_top = text_top + px(28);
    Areas {
        list,
        ranges,
        text: (left, text_top),
        chart: RECT {
            left,
            top: chart_top,
            right: (client.right - margin).max(left),
            bottom: (client.bottom - margin).max(chart_top),
        },
    }
}

fn layout(hwnd: HWND) {
    unsafe {
        let mut client = RECT::default();
        let _ = GetClientRect(hwnd, &mut client);
        let a = areas(client, GetDpiForWindow(hwnd));
        let places = std::iter::once((ID_LIST, a.list)).chain(
            a.ranges
                .iter()
                .enumerate()
                .map(|(i, r)| (ID_RANGE + i as i32, *r)),
        );
        for (id, r) in places {
            if let Ok(control) = GetDlgItem(Some(hwnd), id) {
                let _ = SetWindowPos(
                    control,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
    }
}

fn set_font(hwnd: HWND) {
    unsafe {
        let mut metrics = NONCLIENTMETRICSW {
            cbSize: size_of::<NONCLIENTMETRICSW>() as u32,
            ..Default::default()
        };
        let got = SystemParametersInfoForDpi(
            SPI_GETNONCLIENTMETRICS.0,
            metrics.cbSize,
            Some((&raw mut metrics).cast()),
            0,
            GetDpiForWindow(hwnd),
        );
        if got.is_err() {
            return;
        }
        let font = CreateFontIndirectW(&metrics.lfMessageFont);
        if font.is_invalid() {
            return;
        }
        let Some(old) = with_window(|w| w.font.replace(font)) else {
            let _ = DeleteObject(font.into());
            return;
        };
        for id in std::iter::once(ID_LIST).chain((0..RANGES.len() as i32).map(|i| ID_RANGE + i)) {
            if let Ok(control) = GetDlgItem(Some(hwnd), id) {
                SendMessageW(
                    control,
                    WM_SETFONT,
                    Some(WPARAM(font.0 as usize)),
                    Some(LPARAM(1)),
                );
            }
        }
        if let Some(old) = old {
            let _ = DeleteObject(old.into());
        }
    }
}

fn set_devices(hwnd: HWND, devices: Vec<Device>) {
    let changed = with_window(|w| {
        if w.devices == devices {
            return None;
        }
        if !w
            .selected
            .as_ref()
            .is_some_and(|key| devices.iter().any(|d| d.key == *key))
        {
            w.selected = devices.first().map(|d| d.key.clone());
        }
        let at = w
            .selected
            .as_ref()
            .and_then(|key| devices.iter().position(|d| d.key == *key));
        let names: Vec<Vec<u16>> = devices.iter().map(|d| wide(&d.name)).collect();
        w.devices = devices;
        Some((names, at))
    });
    let Some(Some((names, at))) = changed else {
        return;
    };

    unsafe {
        let Ok(list) = GetDlgItem(Some(hwnd), ID_LIST) else {
            return;
        };
        SendMessageW(list, LB_RESETCONTENT, None, None);
        for name in &names {
            SendMessageW(
                list,
                LB_ADDSTRING,
                None,
                Some(LPARAM(name.as_ptr() as isize)),
            );
        }
        if let Some(at) = at {
            SendMessageW(list, LB_SETCURSEL, Some(WPARAM(at)), None);
        }
    }
    invalidate(hwnd);
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

pub unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_SIZE => {
            layout(hwnd);
            invalidate(hwnd);
        }
        WM_GETMINMAXINFO => unsafe {
            let dpi = GetDpiForWindow(hwnd).max(96);
            let info = &mut *(lp.0 as *mut MINMAXINFO);
            info.ptMinTrackSize = POINT {
                x: scale(MIN_SIZE.0, dpi),
                y: scale(MIN_SIZE.1, dpi),
            };
        },
        WM_DPICHANGED => {
            set_font(hwnd);

            unsafe {
                let r = *(lp.0 as *const RECT);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            layout(hwnd);
            invalidate(hwnd);
        }
        WM_COMMAND => command(hwnd, (wp.0 & 0xFFFF) as i32, ((wp.0 >> 16) & 0xFFFF) as u32),
        WM_PAINT => paint(hwnd),

        WM_ERASEBKGND => return LRESULT(1),
        WM_APP_UPDATES => take_updates(hwnd),

        WM_DESTROY => unsafe { PostQuitMessage(0) },

        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
    LRESULT(0)
}

fn command(hwnd: HWND, id: i32, code: u32) {
    if id == ID_LIST && code == LBN_SELCHANGE {
        let at = unsafe { GetDlgItem(Some(hwnd), ID_LIST) }
            .map(|list| unsafe { SendMessageW(list, LB_GETCURSEL, None, None) }.0);
        with_window(|w| {
            let device = at
                .ok()
                .and_then(|at| usize::try_from(at).ok())
                .and_then(|at| w.devices.get(at));
            w.selected = device.map(|d| d.key.clone());
        });
        invalidate(hwnd);
    } else if (ID_RANGE..ID_RANGE + RANGES.len() as i32).contains(&id) && code == BN_CLICKED {
        with_window(|w| w.range = (id - ID_RANGE) as usize);
        invalidate(hwnd);
    } else if id == IDCANCEL.0 {
        let _ = unsafe { DestroyWindow(hwnd) };
    }
}

fn paint(hwnd: HWND) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(hwnd, &mut ps);
        let mut client = RECT::default();
        let _ = GetClientRect(hwnd, &mut client);
        let (width, height) = (client.right.max(1), client.bottom.max(1));
        let memory = CreateCompatibleDC(Some(dc));
        let bitmap = CreateCompatibleBitmap(dc, width, height);
        let original = SelectObject(memory, bitmap.into());
        FillRect(memory, &client, GetSysColorBrush(COLOR_WINDOW));
        let a = areas(client, GetDpiForWindow(hwnd));
        WINDOW.with(|cell| {
            if let Ok(state) = cell.try_borrow()
                && let Some(w) = state.as_ref()
            {
                w.draw(memory, &a);
            }
        });
        let _ = BitBlt(dc, 0, 0, width, height, Some(memory), 0, 0, SRCCOPY);
        SelectObject(memory, original);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        let _ = EndPaint(hwnd, &ps);
    }
}

impl Window {
    fn draw(&self, dc: HDC, a: &Areas) {
        let samples = self
            .selected
            .as_ref()
            .and_then(|key| self.history.get(key))
            .map_or(&[][..], Vec::as_slice);
        let line = if self.selected.is_some() {
            history::time_left_text(history::time_left(samples, unix_now_ms()))
        } else {
            "No devices yet".to_owned()
        };

        unsafe {
            let original = self.font.map(|font| SelectObject(dc, font.into()));
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, COLORREF(GetSysColor(COLOR_WINDOWTEXT)));
            let text = wide(&line);
            let _ = TextOutW(dc, a.text.0, a.text.1, &text[..text.len() - 1]);
            chart::paint(dc, a.chart, samples, RANGES[self.range].1);
            if let Some(original) = original {
                SelectObject(dc, original);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use batterysight_core::model::{
        Charge, DeviceKind, Level, Presence, Source, Verification, Via,
    };

    fn state(key: &str, name: &str, presence: Presence) -> DeviceState {
        DeviceState {
            key: DeviceKey(key.into()),
            name: name.into(),
            kind: DeviceKind::Mouse,
            via: Via::Receiver,
            level: Some(Level::Percent(50)),
            millivolts: None,
            charge: Charge::Discharging,
            presence,
            updated_ms: 0,
            source: Source::Query,
            verification: Verification::HardwareTested,
            poll_min_ms: None,
            reports_changes: false,
        }
    }

    fn sample(key: &str) -> Sample {
        Sample {
            at_unix_ms: 1,
            key: DeviceKey(key.into()),
            level: None,
            charge: Charge::Unknown,
            presence: Presence::Online,
            millivolts: None,
            source: Source::Query,
        }
    }

    #[test]
    fn devices_in_user_order_then_history_only_keys() {
        let states = [
            state("a", "G305", Presence::Online),
            state("b", "PRO X", Presence::Offline),
            state("c", "K400", Presence::Asleep),
        ];
        let mut settings = Settings {
            order: vec![DeviceKey("c".into())],
            ..Settings::default()
        };

        settings.set_hidden(&DeviceKey("a".into()), true);
        let history = HashMap::from([
            (DeviceKey("z".into()), vec![sample("z")]),
            (DeviceKey("a".into()), vec![sample("a")]),
            (DeviceKey("y".into()), vec![sample("y")]),
        ]);
        let names: Vec<String> = devices(&states, &settings, &history)
            .into_iter()
            .map(|d| d.name)
            .collect();

        assert_eq!(names, ["K400", "G305", "PRO X", "y", "z"]);

        settings
            .names
            .insert(DeviceKey("z".into()), "Galaxy Buds2".into());
        settings
            .names
            .insert(DeviceKey("a".into()), "Old name".into());
        let names: Vec<String> = devices(&states, &settings, &history)
            .into_iter()
            .map(|d| d.name)
            .collect();
        assert_eq!(names, ["K400", "G305", "PRO X", "y", "Galaxy Buds2"]);
    }

    #[test]
    fn devices_with_only_breaks_are_not_listed() {
        let history = HashMap::from([
            (
                DeviceKey("x".into()),
                vec![Sample::session_break(DeviceKey("x".into()), 1)],
            ),
            (
                DeviceKey("y".into()),
                vec![sample("y"), Sample::session_break(DeviceKey("y".into()), 2)],
            ),
        ]);
        let keys: Vec<String> = devices(&[], &Settings::default(), &history)
            .into_iter()
            .map(|d| d.key.0)
            .collect();
        assert_eq!(keys, ["y"]);
    }
}
