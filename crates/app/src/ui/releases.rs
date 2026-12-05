//! Opens the latest release in the default browser only on request.

use std::thread;

use batterysight_win::trace::ui_line;
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};
use windows::Win32::UI::Shell::{
    SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::w;

pub(super) fn open() {
    if let Err(e) = thread::Builder::new().spawn(open_in_browser) {
        ui_line(&format!("browser worker not started: {e}"));
    }
}

fn open_in_browser() {
    let mut request = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        // Finish the shell handoff before this worker exits, without shell error dialogs.
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: w!("open"),
        lpFile: w!("https://github.com/hani64/BatterySight/releases/latest"),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: request and literals live through the synchronous call. Successful COM
    // initialization is balanced on this thread, and no process handle is requested.
    let opened = unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)
            .ok()
            .and_then(|()| {
                let result = ShellExecuteExW(&mut request);
                CoUninitialize();
                result
            })
    };
    if let Err(e) = opened {
        ui_line(&format!(
            "could not open the latest release in the browser: {e}"
        ));
    }
}
