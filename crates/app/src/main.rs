#![windows_subsystem = "windows"]

mod alerts;
mod autostart;
mod diagnostics;
mod list;
mod ui;

use std::ffi::OsString;
use std::io::Write as _;

use batterysight_core::settings::DisplayMode;
use batterysight_win::store::Store;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0,
};
use windows::Win32::Storage::FileSystem::{FILE_TYPE_DISK, FILE_TYPE_PIPE, GetFileType};
use windows::Win32::System::Console::{
    ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
    SetStdHandle,
};
use windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};
use windows::core::w;

const TAKEOVER_WAIT_MS: u32 = 10_000;
const VERSION_TEXT: &str = concat!("batterysight ", env!("CARGO_PKG_VERSION"));
const HELP_TEXT: &str = concat!(
    "batterysight ",
    env!("CARGO_PKG_VERSION"),
    "\n\nUsage:\n  batterysight [OPTIONS]\n\nOptions:\n  --tray-only                 Start with notification-area icons instead of the taskbar widget\n  --list                      Print discovered devices and battery levels, then exit\n  --dump                      List HID collections and Bluetooth devices, then exit\n  --capture <VID:PID> <MIN>   Record vendor HID input reports for 1-60 minutes, then exit\n  -V, --version               Print version and exit\n  -h, --help                  Print this help message and exit"
);

fn main() {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let has = |flag: &str| args.iter().any(|arg| arg == flag);
    let instance = match dispatch(&args, SingleInstance::acquire) {
        Ok(code) => std::process::exit(code),
        Err(None) => return,
        Err(Some(instance)) => instance,
    };
    batterysight_win::trace::enable();
    let tray_only = has("--tray-only");
    let takeover = has("--takeover");

    let store = Store::start();
    let mut settings = store.load_settings();
    settings.autostart = std::env::current_exe().is_ok_and(|exe| autostart::is_enabled(&exe));
    let samples = store.load_history(ui::unix_now_ms());
    let options = ui::Options {
        tray: ui::fallback::start_reason(
            tray_only,
            takeover,
            settings.display == DisplayMode::Tray,
        ),
        watchdog_trips: ui::watchdog::parse_trips_arg(&args, tray_only, takeover),
        watchdog_detail: ui::watchdog::parse_trip_detail_arg(&args),
        debug_stall: cfg!(debug_assertions) && has("--debug-stall-widget"),
        debug_no_anchor: cfg!(debug_assertions) && has("--debug-force-no-anchor"),
    };
    let code = ui::run(&options, store, settings, samples);
    drop(instance);
    std::process::exit(code);
}

struct SingleInstance(HANDLE);

impl SingleInstance {
    fn acquire(takeover: bool) -> Option<SingleInstance> {
        unsafe {
            let mutex = CreateMutexW(None, true, w!(r"Local\BatterySight")).ok()?;
            if GetLastError() != ERROR_ALREADY_EXISTS {
                return Some(SingleInstance(mutex));
            }
            if takeover {
                let waited = WaitForSingleObject(mutex, TAKEOVER_WAIT_MS);
                if waited == WAIT_OBJECT_0 || waited == WAIT_ABANDONED {
                    return Some(SingleInstance(mutex));
                }
            }
            let _ = CloseHandle(mutex);
            None
        }
    }
}

impl Drop for SingleInstance {
    fn drop(&mut self) {
        unsafe {
            let _ = ReleaseMutex(self.0);
            let _ = CloseHandle(self.0);
        }
    }
}

fn dispatch(
    args: &[OsString],
    acquire: impl FnOnce(bool) -> Option<SingleInstance>,
) -> Result<i32, Option<SingleInstance>> {
    if let Some(code) = run_cli(args) {
        return Ok(code);
    }

    Err(acquire(args.iter().any(|arg| arg == "--takeover")))
}

fn cli_info(args: &[OsString]) -> Option<(i32, &'static str)> {
    let first = args.first()?.to_str()?;
    match first {
        "--version" | "-V" => Some(if args.len() == 1 {
            (0, VERSION_TEXT)
        } else {
            (2, "usage: batterysight --version")
        }),
        "--help" | "-h" => Some(if args.len() == 1 {
            (0, HELP_TEXT)
        } else {
            (2, "usage: batterysight --help")
        }),
        _ => None,
    }
}

fn run_cli(args: &[OsString]) -> Option<i32> {
    if let Some((code, text)) = cli_info(args) {
        attach_parent_console();
        if code == 0 {
            let _ = writeln!(std::io::stdout(), "{text}");
        } else {
            let _ = writeln!(std::io::stderr(), "{text}");
        }
        return Some(code);
    }
    if args.first().is_some_and(|arg| arg == "--list") {
        batterysight_win::trace::enable();
        attach_parent_console();
        return Some(list::run());
    }
    let command = diagnostics::command(args)?;
    attach_parent_console();
    Some(diagnostics::run(command))
}

fn attach_parent_console() {
    let redirected = |kind| {
        unsafe { GetStdHandle(kind) }
            .ok()
            .filter(|&h| matches!(unsafe { GetFileType(h) }, FILE_TYPE_DISK | FILE_TYPE_PIPE))
    };
    let (out, err) = (redirected(STD_OUTPUT_HANDLE), redirected(STD_ERROR_HANDLE));
    if out.is_some() && err.is_some() {
        return;
    }

    if unsafe { AttachConsole(ATTACH_PARENT_PROCESS) }.is_ok() {
        for (kind, handle) in [(STD_OUTPUT_HANDLE, out), (STD_ERROR_HANDLE, err)] {
            if let Some(handle) = handle {
                let _ = unsafe { SetStdHandle(kind, handle) };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostics_are_dispatched_before_the_single_instance_check() {
        let running = |_: bool| -> Option<SingleInstance> {
            panic!("the single-instance mutex was consulted for a CLI command")
        };
        for list in [&["--capture", "046D:C547", "0"][..], &["--dump", "extra"]] {
            let list: Vec<OsString> = list.iter().map(OsString::from).collect();
            assert!(matches!(dispatch(&list, running), Ok(2)), "{list:?}");
        }
    }

    #[test]
    fn the_app_starts_only_through_the_single_instance_check() {
        let mut asked = None;
        let args = [OsString::from("--takeover")];
        let outcome = dispatch(&args, |takeover| {
            asked = Some(takeover);
            None
        });
        assert!(matches!(outcome, Err(None)));
        assert_eq!(asked, Some(true));
    }

    #[test]
    fn version_and_help_are_parsed_and_dispatched_before_single_instance() {
        let running = |_: bool| -> Option<SingleInstance> {
            panic!("the single-instance mutex was consulted for an info flag")
        };
        for flag in ["--version", "-V"] {
            let args = [OsString::from(flag)];
            let (code, text) = cli_info(&args).expect("version flag");
            assert_eq!(code, 0);
            assert_eq!(text, format!("batterysight {}", env!("CARGO_PKG_VERSION")));
            assert!(matches!(dispatch(&args, running), Ok(0)));
        }
        for flag in ["--help", "-h"] {
            let args = [OsString::from(flag)];
            let (code, text) = cli_info(&args).expect("help flag");
            assert_eq!(code, 0);
            assert!(text.contains("--list"));
            assert!(text.contains("--version"));
            assert!(text.contains("--tray-only"));
            assert!(matches!(dispatch(&args, running), Ok(0)));
        }
        for bad in [&["--version", "extra"][..], &["--help", "extra"]] {
            let args: Vec<OsString> = bad.iter().map(OsString::from).collect();
            assert_eq!(cli_info(&args).map(|(c, _)| c), Some(2));
            assert!(matches!(dispatch(&args, running), Ok(2)));
        }
        assert_eq!(cli_info(&[OsString::from("--tray-only")]), None);
    }
}
