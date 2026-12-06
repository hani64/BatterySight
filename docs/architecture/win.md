# Windows Platform Layer (`crates/win`)

## Overview

`crates/win` (`crates/win/src/lib.rs`) implements all Windows I/O for BatterySight: device runtime thread, single-thread IOCP reactor, Configuration Manager HID enumeration, overlapped HID handles, WASAPI audio metering, PnP/radio/power notifications, background atomic file store, rotating troubleshooting log, local CLI diagnostics, and Windows system providers (`bluetooth`, `xbox`, `handover`).

## Device Runtime

`crates/win/src/runtime.rs` runs `Hub` on a dedicated device thread over `Reactor`:

- `RuntimeHandle` controls the device thread (`refresh`, `set_intervals`, `stop` waiting up to `STOP_TIMEOUT` = 2 s) and exposes the latest ordered `Snapshot`. Dropping it signals stop without blocking.
- The device thread enters the COM multithreaded apartment (`Mta`), registers HID/Bluetooth/power/WGI notifications before the initial scan so no arrival is missed, starts the WASAPI audio thread, and runs the event loop until stopped, releasing all COM objects before `CoUninitialize`.
- **Group identity**: tracks opened groups by sorted lowercased interface `PathSet` across enumerations (which mint fresh `CollectionId`/`GroupId`). Preselected roles (`Selection`) are opened strictly without falling back to alternate collections on failure. Legacy `HidD_GetProductString` is called only after Logitech admission (never for catalog selection) and empty failures are not cached.
- **Read-failure guard (`ReadFailureGuard`)**: keeps a failing group closed after back-to-back failures until arrival/resume/refresh, and caps reopens to `REOPEN_LIMIT` within `REOPEN_WINDOW` (1 min) to prevent busy loops on flapping devices; selection changes on a still-present group are exempted once.
- **Audio activity (`AudioActivity`)**: tracks active render containers and meters `audio::peak` only when a due audio-eligible device is online. Audibility threshold is `-60 dBFS` (linear `1e-3`, filtering digital near-silence ~`-115 dBFS` from paused players). Silent active containers back off exponentially from `SILENT_RECHECK_MS` (15 s) up to `SILENT_RECHECK_MAX_MS` (5 min); silent PCs set no audio timer at all.
- **System deduplication (`Device::publish`)**: combines HID, Bluetooth, and Xbox rows, preferring a live source over a grace-period source and running `Handover::apply` for BT/USB controller transitions.

## IOCP Reactor

`crates/win/src/reactor.rs` multiplexes overlapped HID I/O and cross-thread `Poster` events on a single I/O Completion Port:

- Each opened handle gets a unique generation completion key (`>= FIRST_IO_KEY`); `KEY_POSTED` delivers cross-thread `OsEvent`s via a leaked `Box<OsEvent>` in the `OVERLAPPED` slot.
- `Reactor::open` refuses exclusive mouse/keyboard collections and arms input reads only for receive collections.
- `Reactor::write` zero-pads output reports to the collection's output length and reports immediate or deferred errors as `OsEvent::WriteFailed`.
- `Reactor::feature` / `Reactor::feature_set` submit one correlated feature control at a time per command handle with an absolute monotonic deadline (`clock_ms` via `GetTickCount64`). Overdue operations are cancelled with `CancelIoEx`, keeping their slot occupied until the completion packet dequeues. For unnumbered reports, the returned transfer length excludes Windows' synthetic report ID byte.
- `Reactor::close_group` cancels and closes handles while retiring their keys so late completion packets only free their `Op` allocations without emitting events.
- `Reactor::drop` cancels and drains all pending I/O and frees queued posted events before closing the port; surviving `Poster`s see port `0` under the RwLock and drop events safely.

## HID Enumeration

`crates/win/src/hid_enum.rs` enumerates HID top-level collections without waking or querying devices:

- Lists interface paths via `CM_Get_Device_Interface_List_SizeW` / `CM_Get_Device_Interface_ListW` (retrying if the list grows between calls).
- Opens each interface with `dwDesiredAccess = 0` and shared read/write solely to read `HidD_GetAttributes` and `HidD_GetPreparsedData` / `HidP_GetCaps` (served locally by the HID class driver). Also checks cached input button/value caps for Report ID `05` (`declares_input_05`) for Pulsar SONiX `MI_01` detection.
- Reads `ContainerId` (`DEVPKEY_Device_ContainerId`, ignoring the shared non-removable system container `{00000000-0000-0000-FFFF-FFFFFFFFFFFF}`), PnP `MI_xx` interface number (`interface_number`, from the hardware segment only), and cached PnP bus-reported product name (`DEVPKEY_Device_BusReportedDeviceDesc` via `cached_product_name`, checking parent within the same container boundary).
- Groups interfaces by `(vid, pid, container)` (`group`), joining container-less siblings via `physical_key` (stripping `&colNN` and instance leaf suffix) only when siblings agree on one known container.
- `product_string` (`HidD_GetProductString`) is an explicit legacy device request reserved strictly for post-admission Logitech paths because it can block on disconnected Bluetooth devices.

## Overlapped HID I/O

`crates/win/src/hid_io.rs` manages overlapped handles (`OwnedHandle`) and `#[repr(C)] Op` allocations:

- `is_exclusive` identifies system mouse (`0x01/0x02`) and keyboard (`0x01/0x06`) collections; `is_vendor` accepts usage pages `0xFF00..=0xFFFF`.
- `open` opens NUL-terminated paths with `FILE_SHARE_READ | FILE_SHARE_WRITE` and `FILE_FLAG_OVERLAPPED`.
- `Op` places `OVERLAPPED` as its first `#[repr(C)]` field so the pointer handed to `ReadFile`/`WriteFile`/`NtDeviceIoControlFile` (`IOCTL_HID_GET_FEATURE` / `IOCTL_HID_SET_FEATURE`) is also the `Box<Op>` pointer recovered in `Op::from_completion`.
- `Op::start_feature` uses `NtDeviceIoControlFile` directly with `OVERLAPPED`'s leading two pointer-sized fields as `IO_STATUS_BLOCK` so `NT_ERROR` distinguishes fatal immediate failures from synchronous warnings (like `ERROR_MORE_DATA`) that still queue an IOCP packet.

## Audio Activity

`crates/win/src/audio.rs` watches render endpoint sessions on a dedicated MTA thread:

- `start` returns immediately (never blocking startup if the Windows Audio service is slow after logon); failures post `OsEvent::AudioUnavailable`.
- Registers `IMMNotificationClient` on `IMMDeviceEnumerator`, `IAudioSessionNotification` on each active render endpoint's `IAudioSessionManager2`, and `IAudioSessionEvents` on each session. All COM callbacks run on audio-service threads and only forward enum messages (`Message`) to the audio thread (`Session` is `Send` because both sides live in the MTA).
- Tracks active session counts per PnP container (`DEVPKEY_Device_ContainerId` via `endpoint_container` and `IPropertyStore`, freed with `PropVariantClear`) and posts `OsEvent::AudioActive` on `0 -> 1` and `1 -> 0` transitions.
- `peak` is called on the device thread (also in MTA) to read the max `IAudioMeterInformation::GetPeakValue` across a container's active render endpoints.

## Interface and Radio Notifications

`crates/win/src/notify.rs` registers Configuration Manager notifications (`Registration<T>`) whose thread-pool callbacks only post `OsEvent`s to the reactor:

- HID interface filter (`GUID_DEVINTERFACE_HID`): posts `InterfaceArrived` / `InterfaceRemoved` (including NUL-terminated symbolic link extracted from `CM_NOTIFY_EVENT_DATA`).
- Bluetooth radio interface filter + per-radio `CM_NOTIFY_FILTER_TYPE_DEVICEHANDLE` watches (enumerated via `BluetoothFindFirstRadio` / `BluetoothFindNextRadio`, never initiating inquiry): posts `OsEvent::BluetoothInterface` and address-free `OsEvent::BluetoothLink` for ACL/LE HCI link events (ignoring SCO). On `CM_NOTIFY_ACTION_DEVICEQUERYREMOVE`, closes the watched radio handle immediately before returning.
- `Registration::drop` calls `CM_Unregister_Notification` (which waits for in-flight callbacks) before freeing the boxed context.

## Suspend and Resume

`crates/win/src/power.rs` registers `PowerRegisterSuspendResumeNotification` (`PowerGuard`) to post `OsEvent::Resume` on `PBT_APMRESUMEAUTOMATIC`. Because `PowerUnregisterSuspendResumeNotification` is not documented to wait for an in-flight callback, the callback's `Box<Poster>` context is intentionally leaked on registration (dropping events harmlessly once the reactor closes).

## Persistence Store

`crates/win/src/store.rs` manages `%LOCALAPPDATA%\BatterySight\settings.toml` and `history.tsv`:

- Blocking loads (`load_settings`, `load_history`) run once at startup before any window exists, retrying up to `READ_RETRIES` on transient sharing violations and stripping optional UTF-8 BOMs.
- Unparseable `settings.toml` is renamed to `settings.toml.bad`; unreadable files set `keep_existing` so automatic saves never overwrite unread settings (a user change renames it aside first).
- All writes run on a single background writer thread (`save_settings`, `append_history`, `run` for off-UI registry writes) with coalescing between jobs and atomic temp-file + `sync_all` + rename for settings and history rewrites.
- Startup history pruning drops samples older than 30 days or torn lines; if complete unparseable or far-future lines would be dropped, copies the file to `history.tsv.bad` first. `Store::stop` drains queued writes up to 1 s.

## Troubleshooting Log

`crates/win/src/trace.rs` implements the rotating `%LOCALAPPDATA%\BatterySight\sends.log` (enabled for GUI mode and `--list`, skipped for `--dump` and `--capture`):

- Formats lines for `in`/`out`, `feature-get`/`feature-set`/`feature-reply`, typed `refused write` (no payload/path/identity), `audio`, `held`/`released`/`open failed`, `discovery`, `ui`, and `store` events.
- Rotates to `sends.old.log` at ~1 MiB without locking the file against concurrent readers/writers; oversized legacy logs rename before tail trimming (avoiding repeated temp staging while locked) and drop empty tail windows instead of creating an empty archive. If rotation fails, pauses writes at a 2 MiB ceiling and periodically rechecks recovery. Never fails the app on I/O errors.

## Diagnostics

`crates/win/src/diagnostics.rs` implements local read-only `--dump` and `--capture` contributor tools:

- `--dump` prints a versioned header (`batterysight-dump 1`) plus sorted `hid` and `bluetooth` lines from cached metadata only (never printing device paths, serial numbers, container IDs, or reports), escaping control and bidirectional characters in quoted names.
- `--capture <VVVV:PPPP> <1..=60>` opens matching vendor-defined input collections shared and read-only, labels them ephemerally (`c1`, `c2`, ...), prints timestamped uppercase hex input reports (`batterysight-capture 1`), flushes output after each report batch so redirected captures survive early termination, and never writes or opens system mouse/keyboard/gamepad collections.
