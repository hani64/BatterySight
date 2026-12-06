#[cfg(test)]
use std::ffi::c_void;
use std::ptr::NonNull;
use std::slice;

use batterysight_core::hid::CollectionId;
use windows::Wdk::System::IO::NtDeviceIoControlFile;
use windows::Win32::Foundation::{
    ERROR_INVALID_PARAMETER, ERROR_IO_PENDING, ERROR_MORE_DATA, GENERIC_READ, GENERIC_WRITE,
    HANDLE, RtlNtStatusToDosError, STATUS_PENDING, WIN32_ERROR,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, ReadFile,
    WriteFile,
};
use windows::Win32::System::IO::{GetOverlappedResult, OVERLAPPED};
#[cfg(test)]
use windows::Win32::{
    Foundation::NTSTATUS,
    System::IO::{IO_STATUS_BLOCK, PIO_APC_ROUTINE},
};
use windows::core::PCWSTR;

use crate::hid_enum::OwnedHandle;

const IOCTL_HID_SET_FEATURE: u32 = (0x0B << 16) | (100 << 2) | 1;
const IOCTL_HID_GET_FEATURE: u32 = (0x0B << 16) | (100 << 2) | 2;

#[cfg(test)]
pub(crate) type FeatureControl = unsafe fn(
    HANDLE,
    Option<HANDLE>,
    PIO_APC_ROUTINE,
    Option<*const c_void>,
    *mut IO_STATUS_BLOCK,
    u32,
    Option<*const c_void>,
    u32,
    Option<*mut c_void>,
    u32,
) -> NTSTATUS;

#[cfg(test)]
pub(crate) const FEATURE_CONTROL: FeatureControl = NtDeviceIoControlFile;

pub(crate) fn is_exclusive(usage_page: u16, usage: u16) -> bool {
    usage_page == 0x01 && matches!(usage, 0x02 | 0x06)
}

pub(crate) fn is_vendor(usage_page: u16) -> bool {
    usage_page >= 0xFF00
}

pub(crate) fn open(path: &[u16], read: bool, write: bool) -> windows::core::Result<OwnedHandle> {
    if path.last() != Some(&0) {
        return Err(ERROR_INVALID_PARAMETER.into());
    }
    let read = if read { GENERIC_READ.0 } else { 0 };
    let write = if write { GENERIC_WRITE.0 } else { 0 };

    let handle = unsafe {
        CreateFileW(
            PCWSTR(path.as_ptr()),
            read | write,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED,
            None,
        )
    }?;
    Ok(OwnedHandle(handle))
}

pub(crate) fn padded(bytes: &[u8], len: usize) -> Option<Vec<u8>> {
    if bytes.is_empty() || bytes.len() > len {
        return None;
    }
    let mut buffer = Vec::with_capacity(len);
    buffer.extend_from_slice(bytes);
    buffer.resize(len, 0);
    Some(buffer)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Read,
    Write,
    SetFeature,
    GetFeature { report_id: u8 },
}

#[repr(C)]
pub(crate) struct Op {
    overlapped: OVERLAPPED,
    pub(crate) collection: CollectionId,
    pub(crate) kind: Kind,
    pub(crate) buffer: Vec<u8>,
}

impl Op {
    pub(crate) fn new(collection: CollectionId, kind: Kind, buffer: Vec<u8>) -> Box<Op> {
        Box::new(Op {
            overlapped: OVERLAPPED::default(),
            collection,
            kind,
            buffer,
        })
    }

    pub(crate) fn start(self: Box<Self>, handle: HANDLE) -> bool {
        self.submit(|kind, buffer, len, overlapped| {
            let result = unsafe {
                match kind {
                    Kind::Read => ReadFile(
                        handle,
                        Some(slice::from_raw_parts_mut(buffer, len)),
                        None,
                        Some(overlapped),
                    ),
                    Kind::Write => WriteFile(
                        handle,
                        Some(slice::from_raw_parts(buffer, len)),
                        None,
                        Some(overlapped),
                    ),
                    _ => unreachable!("feature controls use start_feature"),
                }
            };
            if queues_completion(&result) {
                Ok(())
            } else {
                result
            }
        })
        .is_ok()
    }

    pub(crate) fn start_feature(
        self: Box<Self>,
        handle: HANDLE,
        #[cfg(test)] control: FeatureControl,
    ) -> windows::core::Result<NonNull<OVERLAPPED>> {
        #[cfg(not(test))]
        let control = NtDeviceIoControlFile;
        self.submit(|kind, buffer, len, overlapped| {
            let len = len as u32;
            let (code, input, input_len, output, output_len) = match kind {
                Kind::SetFeature => (
                    IOCTL_HID_SET_FEATURE,
                    Some(buffer.cast_const().cast()),
                    len,
                    None,
                    0,
                ),
                Kind::GetFeature { .. } => {
                    (IOCTL_HID_GET_FEATURE, None, 0, Some(buffer.cast()), len)
                }
                _ => unreachable!("read and write use start"),
            };

            let status = unsafe {
                (*overlapped).Internal = STATUS_PENDING.0 as usize;
                control(
                    handle,
                    None,
                    None,
                    Some(overlapped.cast_const().cast()),
                    overlapped.cast(),
                    code,
                    input,
                    input_len,
                    output,
                    output_len,
                )
            };

            if status.0.cast_unsigned() >> 30 == 3 {
                let error = unsafe { RtlNtStatusToDosError(status) };
                Err(WIN32_ERROR(error).into())
            } else {
                Ok(())
            }
        })
    }

    fn submit(
        mut self: Box<Self>,
        issue: impl FnOnce(Kind, *mut u8, usize, *mut OVERLAPPED) -> windows::core::Result<()>,
    ) -> windows::core::Result<NonNull<OVERLAPPED>> {
        self.overlapped = OVERLAPPED::default();
        let op = Box::into_raw(self);
        let overlapped = op.cast::<OVERLAPPED>();

        let result = unsafe {
            issue(
                (*op).kind,
                (*op).buffer.as_mut_ptr(),
                (*op).buffer.len(),
                overlapped,
            )
        };
        match result {
            Ok(()) => Ok(NonNull::new(overlapped).expect("Box yields a non-null pointer")),
            Err(error) => {
                drop(unsafe { Box::from_raw(op) });
                Err(error)
            }
        }
    }

    pub(crate) unsafe fn from_completion(overlapped: *mut OVERLAPPED) -> Box<Op> {
        unsafe { Box::from_raw(overlapped.cast::<Op>()) }
    }

    pub(crate) fn result(&self, handle: HANDLE) -> windows::core::Result<usize> {
        let mut transferred = 0;

        unsafe { GetOverlappedResult(handle, &self.overlapped, &mut transferred, false) }?;
        Ok(transferred as usize)
    }
}

fn queues_completion(result: &windows::core::Result<()>) -> bool {
    match result {
        Ok(()) => true,
        Err(error) => {
            error.code() == ERROR_IO_PENDING.to_hresult()
                || error.code() == ERROR_MORE_DATA.to_hresult()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_OPERATION_ABORTED};

    #[test]
    fn only_mouse_and_keyboard_are_exclusive() {
        assert!(is_exclusive(0x01, 0x02));
        assert!(is_exclusive(0x01, 0x06));
        assert!(!is_exclusive(0x01, 0x05));
        assert!(!is_exclusive(0x0C, 0x01));
        assert!(!is_exclusive(0xFF00, 0x02));
    }

    #[test]
    fn only_vendor_pages_are_vendor() {
        assert!(is_vendor(0xFF00));
        assert!(is_vendor(0xFFC0));
        assert!(!is_vendor(0x0001));
        assert!(!is_vendor(0x000C));
        assert!(!is_vendor(0xFEFF));
    }

    #[test]
    fn writes_are_zero_padded_to_the_report() {
        assert_eq!(padded(&[0x10, 1], 4), Some(vec![0x10, 1, 0, 0]));
        assert_eq!(padded(&[1, 2, 3], 3), Some(vec![1, 2, 3]));
        assert_eq!(padded(&[1, 2, 3], 2), None);
        assert_eq!(padded(&[], 7), None);
    }

    #[test]
    fn warnings_and_pending_queue_a_completion() {
        assert!(queues_completion(&Ok(())));
        assert!(queues_completion(&Err(ERROR_IO_PENDING.into())));
        assert!(queues_completion(&Err(ERROR_MORE_DATA.into())));
        assert!(!queues_completion(&Err(ERROR_ACCESS_DENIED.into())));
        assert!(!queues_completion(&Err(ERROR_OPERATION_ABORTED.into())));
    }
}
