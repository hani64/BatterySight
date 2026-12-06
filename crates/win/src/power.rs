use std::ffi::c_void;
use std::ptr;

use windows::Win32::Foundation::{ERROR_SUCCESS, HANDLE};
use windows::Win32::System::Power::{
    DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS, HPOWERNOTIFY, PowerRegisterSuspendResumeNotification,
    PowerUnregisterSuspendResumeNotification,
};
use windows::Win32::UI::WindowsAndMessaging::{DEVICE_NOTIFY_CALLBACK, PBT_APMRESUMEAUTOMATIC};

use crate::reactor::{OsEvent, Poster};

pub struct PowerGuard {
    handle: HPOWERNOTIFY,

    _params: Box<DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS>,
}

impl Drop for PowerGuard {
    fn drop(&mut self) {
        let _ = unsafe { PowerUnregisterSuspendResumeNotification(self.handle) };
    }
}

pub fn register_power(poster: Poster) -> windows::core::Result<PowerGuard> {
    let context = Box::into_raw(Box::new(poster));
    let params = Box::new(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
        Callback: Some(on_power),
        Context: context.cast(),
    });
    let mut handle = ptr::null_mut();

    let registered = unsafe {
        PowerRegisterSuspendResumeNotification(
            DEVICE_NOTIFY_CALLBACK,
            HANDLE(
                ptr::from_ref::<DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS>(&params)
                    .cast_mut()
                    .cast(),
            ),
            &mut handle,
        )
    }
    .ok();
    if let Err(error) = registered {
        drop(unsafe { Box::from_raw(context) });
        return Err(error);
    }
    Ok(PowerGuard {
        handle: HPOWERNOTIFY(handle as isize),
        _params: params,
    })
}

unsafe extern "system" fn on_power(
    context: *const c_void,
    kind: u32,
    _setting: *const c_void,
) -> u32 {
    if kind == PBT_APMRESUMEAUTOMATIC {
        unsafe { &*context.cast::<Poster>() }.post(OsEvent::Resume);
    }
    ERROR_SUCCESS.0
}

#[cfg(test)]
mod tests {
    use super::*;

    use windows::Win32::UI::WindowsAndMessaging::{PBT_APMRESUMEAUTOMATIC, PBT_APMSUSPEND};

    use crate::reactor::{OsEvent, Reactor};

    #[test]
    fn automatic_resume_is_posted() {
        let mut reactor = Reactor::new().unwrap();
        let poster = reactor.poster();
        let context = std::ptr::from_ref(&poster).cast();

        unsafe {
            on_power(context, PBT_APMSUSPEND, std::ptr::null());
            on_power(context, PBT_APMRESUMEAUTOMATIC, std::ptr::null());
        }
        assert_eq!(reactor.wait(Some(0), 0), vec![OsEvent::Resume]);
    }

    #[test]
    fn registers_and_unregisters() {
        let reactor = Reactor::new().unwrap();
        let guard = register_power(reactor.poster()).unwrap();
        drop(guard);
    }
}
