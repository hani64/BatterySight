# Unsafe Safety Invariants

Every `unsafe` block, `unsafe fn`, and `unsafe impl` in BatterySight is audited and documented here rather than in inline `// SAFETY:` comments. `crates/core` contains no `unsafe` code; all `unsafe` code lives in `crates/win` and `crates/app`. When adding or editing any `unsafe` block, update its entry below in the same PR.

---

## `crates/win`

### `crates/win/src/audio.rs`

- **`Mta::enter` / `Drop for Mta`**: `CoInitializeEx(None, COINIT_MULTITHREADED)` takes no reserved pointer and is balanced by `CoUninitialize` in `Drop`. Callers declare COM objects after `_mta` so every COM interface is released before `CoUninitialize`.
- **`Send` for `Session`**: Both audio-service callback threads and the audio worker thread run in the multithreaded apartment (MTA), where COM interface pointers may be passed and used across threads.
- **`peak`, `render_endpoints`, `endpoint_container`, `endpoint_name`, `print_render_endpoints` (test)**:
  - `CoCreateInstance(&MMDeviceEnumerator, ...)` creates an in-process COM object with no raw pointer arguments.
  - `EnumAudioEndpoints`, `GetCount`, `Item(i)` (`i < count`), `Activate::<IAudioMeterInformation>`, `GetPeakValue`, `OpenPropertyStore`, and `GetValue` are invoked on live COM interfaces with stack keys outliving the calls.
  - `PROPVARIANT` values returned by `GetValue` are read according to their `vt` discriminant (`VT_CLSID` / `VT_LPWSTR`) and always freed once with `PropVariantClear(&mut value)`.
- **`Activity::new`, `watch`, `track`, `release`, `forget`**:
  - `RegisterEndpointNotificationCallback`, `Activate::<IAudioSessionManager2>`, `RegisterSessionNotification`, `GetSessionEnumerator`, `GetSession(i)` (`i < count`), `RegisterAudioSessionNotification`, and `GetState` operate on live COM objects.
  - Every registered callback is explicitly unregistered in `forget` or `release` (`Drop`) before releasing the enumerator/manager/control.

### `crates/win/src/hid_enum.rs`

- **`interface_list`**: `CM_Get_Device_Interface_List_SizeW` receives a valid `&mut u32` and live GUID; `CM_Get_Device_Interface_ListW` receives a writable UTF-16 buffer matching the passed length.
- **`open_for_query`**: `CreateFileW` receives a NUL-terminated UTF-16 `path` slice that outlives the call.
- **`query`, `declares_input_05`**:
  - `HidD_GetAttributes` receives an open handle and valid `&mut HIDD_ATTRIBUTES` with `Size` initialized.
  - `HidD_GetPreparsedData` writes an opaque pointer owned by `PreparsedData` and freed exactly once in `Drop::drop` (`HidD_FreePreparsedData`).
  - `HidP_GetCaps`, `HidP_GetButtonCaps`, and `HidP_GetValueCaps` receive a live preparsed pointer and buffers sized to the reported caps count.
- **`instance_id`, `locate_node`, `node_container`, `cached_product_name`, `cm_result`**:
  - `CM_Get_Device_Interface_PropertyW` and `CM_Get_DevNode_PropertyW` receive NUL-terminated paths/valid `DEVINST` handles and writable buffers bounded by the passed byte size; reserving the final UTF-16 slot guarantees NUL termination for `CM_Locate_DevNodeW`.
  - `CM_Get_Parent` receives a valid `&mut u32` out pointer; `CM_MapCrToWin32Err` maps an integer return code with no pointers.
- **`product_string`**: `HidD_GetProductString` receives an open query handle and a writable buffer sized to the byte length passed.
- **`Drop for OwnedHandle` / `Drop for PreparsedData`**: Close/free handles obtained from successful `CreateFileW` / `HidD_GetPreparsedData` exactly once.

### `crates/win/src/hid_io.rs`

- **`open`**: `CreateFileW` receives a NUL-terminated UTF-16 path (checked before the call) outliving the call.
- **`Op::start` (`ReadFile` / `WriteFile`)**: `Op::submit` transfers ownership of the boxed `#[repr(C)] Op` (with `OVERLAPPED` at offset 0) and its buffer to the kernel until IOCP dequeues its completion packet.
- **`Op::start_feature` (`NtDeviceIoControlFile`, `RtlNtStatusToDosError`)**: Uses the leading two pointer-sized fields of `OVERLAPPED` as `IO_STATUS_BLOCK` and passes the same address as the IOCP APC context; `Op::submit` keeps both `Op` and buffer alive until dequeue. `RtlNtStatusToDosError` translates a status value with no pointers.
- **`Op::submit`**: `Box::into_raw` stabilizes the allocation before submission; if submission reports an immediate error with no queued packet, `Box::from_raw` reclaims ownership immediately.
- **`unsafe fn Op::from_completion`**: Precondition: `overlapped` came from an IOCP completion packet of a submitted `Op` and is reclaimed at most once. Sound because `Op` is `#[repr(C)]` with `OVERLAPPED` as field 0.
- **`Op::result`**: `GetOverlappedResult(..., false)` reads status of an already-completed operation without waiting.

### `crates/win/src/notify.rs`

- **`Registration::new` / `Drop for Registration<T>`**: `CM_Register_Notification` receives a valid filter for the call and a stable `Box::into_raw` context. `Drop` calls `CM_Unregister_Notification` (which blocks until all in-flight callbacks finish) before reclaiming `Box::from_raw(context)`.
- **`on_notification` / `on_radio_notification`**: `PCM_NOTIFY_CALLBACK` functions. `context` is the boxed context kept alive while registered; `data` points to `size` readable bytes supplied by Configuration Manager.
- **`watch_local_radios`**: `BluetoothFindFirstRadio`, `BluetoothFindNextRadio`, and `BluetoothFindRadioClose` operate on valid stack `params`/handle slots; transferred radio handles are owned by `OwnedHandle` (closed on query-remove or drop), while `BluetoothFindRadioClose` closes only the iterator.
- **`unsafe fn hci_link`**: Precondition: if non-null, `data` points to `size` readable `CM_NOTIFY_EVENT_DATA` bytes from CM. Bounds-checks header offsets and payload length before reading `filter`, event GUID, data size, connection type, and connected byte.
- **`unsafe fn symbolic_link`**: Precondition: `data` points to `size` readable `CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE` bytes. Checks the offset and creates a 2-aligned `u16` slice within `size` (follows a GUID in an 8-aligned struct).
- **Test helpers (`only_acl_or_le_events_post_an_address_free_link_change`, `deliver`)**: Construct properly 8-aligned buffers sized to the header plus inline payload/link before calling the callbacks.

### `crates/win/src/power.rs`

- **`register_power` / `Drop for PowerGuard`**: `PowerRegisterSuspendResumeNotification` receives a pointer to `DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS` stored inside `PowerGuard` (pinned in place for the guard's life) carrying a `Box::into_raw(Box::new(poster))` context. On registration failure, `Box::from_raw` immediately frees the context. On success, the context is intentionally leaked because `PowerUnregisterSuspendResumeNotification` (called in `Drop`) is not documented to wait for running callbacks.
- **`on_power` (and test `automatic_resume_is_posted`)**: `PDEVICE_NOTIFY_CALLBACK_ROUTINE`; `context` is the leaked, never-freed `Poster` (or a live `Poster` in the unit test).

### `crates/win/src/reactor.rs`

- **`Reactor::new`, `open`, `Drop`**: `CreateIoCompletionPort` creates the port and associates open file handles while the port outlives them. `Drop` drains all I/O and closes the port only after setting the shared `RwLock` port value to `0` so surviving `Poster`s cannot touch it.
- **`expire_features`, `close_where`**: `CancelIoEx` receives an open file handle and either `None` or a still-pending `Op`'s `OVERLAPPED` pointer (kept alive until dequeue).
- **`dequeue`**: `GetQueuedCompletionStatusEx` writes into a live stack array of `OVERLAPPED_ENTRY`. Packets with `KEY_POSTED` reclaim `Box::from_raw(lpOverlapped.cast::<OsEvent>())`; file packets reclaim `Op::from_completion(lpOverlapped)` once.
- **`Poster::post`**: Holds the shared port `RwLock` read guard across `PostQueuedCompletionStatus` so the port remains open; on failure, reclaims the leaked `Box<OsEvent>` immediately.
- **`clock_ms`**: `GetTickCount64()` takes no arguments or pointers.
- **Test helpers (`Server`, `feature_control`, `feature_cancel`, `PendingCall`, `read_aborted_from_outside_fails_without_reissue`, `oversized_report_fails_read_once`)**: Operate on live named-pipe handles and owned fake-kernel pending `Op` buffers before queueing completion packets back to IOCP.

### `crates/win/src/system/bluetooth.rs`

- **`instance_ids`**: `CM_Get_Device_ID_List_SizeW` and `CM_Get_Device_ID_ListW` pass `PCWSTR::null()` with `CM_GETIDLIST_FILTER_NONE` and a writable UTF-16 slice bounded by its length.
- **`locate`**: `CM_Locate_DevNodeW` receives a NUL-terminated UTF-16 instance ID and a writable `&mut u32`.
- **`property`**: `CM_Get_DevNode_PropertyW` receives a valid `DEVINST`, property key reference, writable `&mut DEVPROPTYPE`, and either null (for size query, never decoding unread bytes) or a writable buffer matching `size`.

### `crates/win/src/system/xbox.rs`

- **`game_class`**: `CM_Get_DevNode_PropertyW` writes into a bounded UTF-16 slice whose length matches `size` (reserving a trailing NUL).
- **`read_xinput`**: `XInputGetState` and `XInputGetBatteryInformation` write into stack-allocated `XINPUT_STATE` and `XINPUT_BATTERY_INFORMATION` structs.

---

## `crates/app`

### `crates/app/src/autostart.rs`

- **`read`, `write`, `delete`**: `RegGetValueW`, `RegSetKeyValueW`, and `RegDeleteKeyValueW` operate on `HKEY_CURRENT_USER` with static NUL-terminated literal key/value names and stack buffers whose byte lengths match the passed sizes.

### `crates/app/src/main.rs`

- **`SingleInstance::acquire` / `Drop`**: `CreateMutexW` uses a static NUL-terminated literal name; handles are closed on error or in `Drop` (`ReleaseMutex` + `CloseHandle` on the owning main thread).
- **`attach_parent_console`**: `GetStdHandle`, `GetFileType`, `AttachConsole`, and `SetStdHandle` take no pointers and only restore valid handles already opened by this process.

### `crates/app/src/ui/card.rs`

- **`Card::show`, `hide`, `window`, `Drop`**: `CreateWindowExW` uses a class registered by `ui::run` and static literal strings; `UpdateLayeredWindow`, `SetWindowPos`, `ShowWindow`, and `DestroyWindow` act on `Card`'s own window with live pointers and the painter's selected DIB DC.
- **`window_proc`**: `extern "system"` callback forwarding unhandled messages for its own window to `DefWindowProcW`.
- **`monitor_of`**: `MonitorFromRect` and `GetMonitorInfoW` receive stack structs outliving the calls with `cbSize` initialized.

### `crates/app/src/ui/chart.rs`

- **`system_colors`**: Calls `GetSysColor(COLOR_WINDOW)` and `GetSysColor(COLOR_WINDOWTEXT)` with no pointers.
- **`paint`**: Runs GDI calls on the caller's live DC. Calls `SaveDC` first and `RestoreDC` before deleting any created pens/brushes so no GDI object is deleted while selected.
- **`unsafe fn fill`, `text`, `text_width`**: Precondition: `dc` is a live HDC. Brushes created in `fill` are never selected into the DC and are deleted before returning; wide strings and `SIZE` outlive `TextOutW` and `GetTextExtentPoint32W`.

### `crates/app/src/ui/dwrite.rs`

- **`Engine::new`**: `D2D1CreateFactory`, `DWriteCreateFactory`, `GetSystemFontCollection`, `CreateDCRenderTarget`, and `CreateStrokeStyle` operate on live COM factories with stack structs outliving the calls.
- **`Engine::fonts`, `face`, `measure`**: Pass NUL-terminated strings and live out-parameters (`index`, `exists`, `metrics`) to live DirectWrite COM interfaces.
- **`Engine::draw`, `stroke`**: Bind the DC render target to a live DIB DC covering `size`/`bounds` and ensure every pointer outlives the Direct2D call reading it. `Engine::draw` pairs `BeginDraw` and `EndDraw` on every path (the drawing calls between them are infallible). In `Engine::stroke`, if `CreatePathGeometry`, `Open`, or `Close` returns an error after `BeginDraw`, the function returns early without calling `EndDraw`; the caller (`dwrite::with` -> `failed`) immediately tears down the thread-local engine (rebuilding on `D2DERR_RECREATE_TARGET` or switching DirectWrite off for the rest of the session) so the render target is never reused in an open draw state.

### `crates/app/src/ui/history_window.rs`

- **`WindowThread::send`, `run`, `take_updates`**: `PostMessageW` passes no pointers; `GetMessageW`, `IsDialogMessageW`, `TranslateMessage`, `DispatchMessageW`, `ShowWindow`, `SetForegroundWindow`, `DestroyWindow` act on the window thread's own window and stack `MSG`.
- **`Drop for Window`**: Deletes `HFONT` only after the window and all child controls are destroyed.
- **`invalidate`, `create`, `child`, `layout`, `set_font`, `set_devices`**: Operate on the thread's own window/controls with live stack structs (`POINT`, `MONITORINFO`, `RECT`, `NONCLIENTMETRICSW`, wide strings). `set_font` deletes the old `HFONT` only after all controls switch to the new font.
- **`window_proc`, `command`**: `WM_GETMINMAXINFO` and `WM_DPICHANGED` `lparam` pointers are guaranteed valid by Windows for those messages; `GetDlgItem`/`SendMessageW(LB_GETCURSEL)`/`DestroyWindow`/`PostQuitMessage`/`DefWindowProcW` act on the window's own handles.
- **`paint`, `draw`**: Pairs `BeginPaint`/`EndPaint`, creates and destroys a compatible memory DC and bitmap after deselecting all objects, and restores the original font before returning.

### `crates/app/src/ui/menu.rs`

- **`track`**: Creates, populates, displays (`SetForegroundWindow`, `GetCursorPos`, `TrackPopupMenu`), and destroys (`DestroyMenu`, which frees attached submenus) menus owned by the UI thread.
- **`unsafe fn append`**: Precondition: `menu` is a live `HMENU` on this thread. `AppendMenuW` copies wide strings that live through the call; any unattached submenu is destroyed explicitly on failure.

### `crates/app/src/ui/mod.rs`

- **`hover_delay`, `tick_ms`, `hinstance`**: `GetDoubleClickTime`, `GetTickCount64`, and `GetModuleHandleW(None)` take no pointers.
- **`run`, `host_proc`, `create_host`, `post`, `post_with`, `post_pair`, `exit`, `fall_back_to_tray`, `schedule_self_retry`, `retry_widget`, `choose_widget`, `choose_tray`, `hover`, `hit`, `end_hover`, `check_widget_later`, `start_widget_checks`**: Register process-lifetime window classes with static literals, run the main `GetMessageW` loop, update the watchdog beat immediately on `WM_APP_PING`, disarm the watchdog in `fall_back_to_tray` only after `set_surface` drops attached taskbar child windows, manage timers (`SetTimer`/`KillTimer`) on our own host window, query `GetCursorPos` into a stack `POINT`, post pointer-free `WM_APP_*` messages, and forward unhandled messages to `DefWindowProcW`.
- **`light_theme`**: `RegGetValueW` reads a `DWORD` into a stack `u32` whose size matches `RRF_RT_REG_DWORD`.

### `crates/app/src/ui/notify.rs`

- **`show`, `remove`**: `SetTimer` and `KillTimer` operate on our own host window (`NOTIFY_TIMER`).

### `crates/app/src/ui/releases.rs`

- **`open_in_browser`**: Calls `CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)` and balances successful initialization with `CoUninitialize` on the same worker thread. `ShellExecuteExW` receives stack `SHELLEXECUTEINFOW` with live static literals and requests no process handle.

### `crates/app/src/ui/render.rs`

- **`Painter::new`, `font`, `selected_face_is`, `select`, `measure`, `begin`, `draw`, `fill`, `pixels`, `into_icon`, `Drop`**:
  - Owns a memory `HDC`, created `HFONT`s, and a top-down 32-bit `CreateDIBSection` (`HBITMAP` + `bits` pointer).
  - `pixels` calls `GdiFlush` and returns a slice borrowing `&mut self` for `width * height * 4` bytes while the DIB is alive and unaliased.
  - `into_icon` deselects the DIB before `CreateIconIndirect` copies it and deletes the temporary mask bitmap.
  - `Drop` restores the saved original font and bitmap into the DC before calling `DeleteObject` / `DeleteDC`.
- **`card_gdi` & unit tests**: Operate on the live painter DC; tests destroy icons returned by `tray_icon` via `DestroyIcon`.

### `crates/app/src/ui/screenshots.rs`

- **`dib_pixels`**: Calls `GdiFlush` and reads the `width * height * 4` byte top-down 32-bit DIB section currently selected in the caller's live memory DC.
- **`render_chart`**: Creates a memory DC, top-down 32-bit DIB section, and `HFONT`, restores originals, and deletes all GDI handles before returning.

### `crates/app/src/ui/tray.rs`

- **`NotifyArea::notify`, `balloon`, `destroy`, `shell_notify`, `shell_notify_tip`**: Pass stack `NOTIFYICONDATAW` structs outliving `Shell_NotifyIconW`; `DestroyIcon` frees icons created by `render::tray_icon` once no longer displayed.
- **`icon_size`**: `GetSystemMetrics(SM_CXSMICON)` takes no pointers.

### `crates/app/src/ui/watchdog.rs`

- **`now_ms`**: `GetTickCount64()` takes no pointers.
- **`fullscreen_app_active`**: `SHQueryUserNotificationState()` returns an enum value directly with no pointer arguments.
- **`explorer_responsive`**: `FindWindowW` uses a static literal class name; `SendMessageTimeoutW` writes into a stack `usize` outliving the call.
- **`spawn`**: Uses a 3-state atomic (`STOPPED`/`STARTING`/`RUNNING`) so failed thread creation resets to `STOPPED` and callers refuse to attach unprotected widgets.
- **`trip`**: Checks `EXITING` (set in `Ui::exit` so explicit teardown stays supervised without relaunching) before spawning the replacement process, and calls `ExitProcess(TRIPPED_EXIT_CODE)` without synchronous trace I/O so a stalled widget thread releases Explorer's input queue.

### `crates/app/src/ui/widget.rs`

- **Window & layered painting (`create`, `destroy`, `paint`, `position`, `enqueue_position`, `positioner_thread`, `is_covered`, `widget_proc`, `style_visible`, `arrange`, `hit`)**: `CreateWindowExW`, `UpdateLayeredWindow`, `ShowWindow`, `DestroyWindow`, `IsWindow`, `IsWindowVisible`, `GetWindow`, `GetDpiForWindow`, `ScreenToClient`, `TrackMouseEvent`, and `DefWindowProcW` act on our own widget windows (and sibling taskbar windows walked read-only by `is_covered` up to `MAX_Z_WALK` steps with cycle termination) and live stack structs; `positioner_thread` holds each `PositionTask`'s `Arc<Mutex<PositionGuard>>` (`live` cleared and dropped in `remove` before `DestroyWindow`, `seq` checked against the latest layout request, and `pending_show` cleared only on failure, hide, or stale window while `widget_proc` clears it via `WM_APP_WIDGET_SHOWN` once `style_visible(hwnd)` is true) across `IsWindow`, `WIDGET_CLASS_NAME`, and `SetWindowPos(..., SWP_ASYNCWINDOWPOS)` off the UI thread, then drops the guard before posting `WM_APP_CHECK_WIDGET` tagged with `(task.widget_id, task.seq)` if a `Show` or `Hide` call fails or `WM_APP_WIDGET_HIDDEN` after a successful `Hide` (covering already-hidden widgets whose pending `Show` was coalesced away). `widget_proc` posts `WM_APP_WIDGET_SHOWN` when `style_visible(hwnd)` and `WM_APP_WIDGET_HIDDEN` when `!style_visible(hwnd)` on `WM_WINDOWPOSCHANGED` so the UI thread clears `pending_show` only after an async show executes and runs `restore_task_buttons` only after an async hide has executed and `w.pos.is_none()`.
- **WinEvent hooks (`hook_taskbars`, `unhook`, `on_win_event`)**: `GetWindowThreadProcessId`, `SetWinEventHook` (out-of-context, matching `WINEVENTPROC`), `UnhookWinEvent` (called on the installing thread), and `GetAncestor`/`GetClassNameW` use stack buffers outliving the calls.
- **Taskbar & monitor inspection (`taskbars`, `monitor_device`, `monitor_info`, `monitors`, `primary_anchor_ready`, `child`, `visible_child`, `window_rect`, `client_rect`)**: `FindWindowW`, `FindWindowExW`, `MonitorFromWindow`, `GetMonitorInfoW`, `EnumDisplayMonitors` (passing a live `Vec` pointer for the synchronous enumeration), `GetWindowRect`, and `GetClientRect` read window-manager state with live stack structs.
- **Win10 task button narrowing (`narrow_task_buttons`, `restore_task_buttons`, `narrower_thread`)**: `ScreenToClient`, `PostMessageW(WM_SIZE)` (asynchronous), and `SetWindowPos(..., SWP_ASYNCWINDOWPOS)` on the windowless narrower thread operate on taskbar child handles without waiting on Explorer.
- **Win11 UI Automation (`uia_thread`, `serve_parts`, `read_widgets_again`, `look_up`)**: Initializes MTA COM (`CoInitializeEx`), creates `CUIAutomation`, drops all COM objects inside `serve_parts` before `CoUninitialize`, and invokes UIA COM methods solely on the windowless MTA thread. Inside `look_up`, `ElementFromHandle`, `FindAll(TreeScope_Descendants, all)`, `Length`, `GetElement(i)` (`0 <= i < length`), `CurrentAutomationId`, and `CurrentBoundingRectangle` operate on live `IUIAutomation`, `IUIAutomationCondition`, `IUIAutomationElementArray`, and `IUIAutomationElement` COM pointers scoped to the MTA thread; only the retained `WidgetsButton` `IUIAutomationElement` outlives `look_up` inside `serve_parts`'s `watched` list, which is dropped before `CoUninitialize`.
