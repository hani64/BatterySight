# Application & UI (`crates/app`)

## Entry Point and Single Instance

`crates/app/src/main.rs` wires startup and CLI dispatch:

- `run_cli` handles `--version`/`-V`, `--help`/`-h` (`cli_info`), `--list`, `--dump`, and `--capture` before the single-instance mutex and before opening the store, so CLI tools work alongside a running BatterySight instance. `--version`, `--help`, `--dump`, and `--capture` add no trace lines; `--list` logs like the app.
- `attach_parent_console` attaches a GUI-subsystem process to its parent console while preserving any redirected file/pipe `stdout`/`stderr` handles.
- `SingleInstance` acquires the per-session named mutex `Local\BatterySight` on the main thread. Hidden flag `--takeover` (used by the widget watchdog relaunch) waits up to `TAKEOVER_WAIT_MS` for the exiting instance to release it.
- Loads `settings.toml`, `history.tsv`, and the Windows autostart state before creating any window so brief disk/registry I/O never runs while sharing Explorer's input queue.

## CLI Diagnostics Dispatch

`crates/app/src/diagnostics.rs` parses `--dump` and `--capture` arguments (`command`) and delegates to `batterysight_win::diagnostics`, returning exit code `0` (success), `1` (failure), or `2` (usage error).

## CLI List Mode

`crates/app/src/list.rs` implements `batterysight --list`:

- Checks present USB products from Configuration Manager text alone (no opens) to detect whether a SteelSeries Nova base station is present (applying a longer settle floor covering its 5 s settle + 2 s reply window).
- Starts the runtime, waits via `settle` until snapshots are quiet for `QUIET` (longer than HID++ device timeout) and past the floor (capped at `MAX_WAIT`), then prints one line per device: `{name}  [{via}]  {level}{charge}  ({key})  {status}[ asleep]`.

## Start with Windows

`crates/app/src/autostart.rs` manages `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` (`BatterySight` quoted exe path) and `...\Explorer\StartupApproved\Run` (Windows Task Manager / Settings "Startup apps" override):

- `is_enabled` runs once at startup before UI creation; `set` runs on `Store`'s writer thread, never on the UI thread.
- `approved` treats absent values as enabled and an odd first byte (`0x03...`) as disabled (matching Windows Task Manager and Electron's `GetLoginItemSettings` behavior); turning autostart on writes `02` followed by 11 zero bytes if `StartupApproved` had disabled it, and turning it off deletes both values.

## Low-Battery Alerts

`crates/app/src/alerts.rs` decides when a snapshot raises a notification (`Alerts::check`):

- Alerts once on a fresh update (`updated_ms` changed) for an awake, shown, non-charging, non-full device at or below its threshold (or coarse `Low`/`Critical`).
- Re-arms only when the device charges, rises `REARM_POINTS` (10 points) above its threshold, moves to coarse `Good`/`Full`, or has its threshold changed (`Alerts::rearm`).
- In-memory only (restarting the app re-alerts once if still low).

## UI Loop and Re-entrancy

`crates/app/src/ui/mod.rs` coordinates the hidden top-level host window (receiving `TaskbarCreated` broadcasts), widgets or tray icons, hover card, menu, notifications, and history window:

- **Threading**: the UI thread never blocks on disk, registry, UIA, or Explorer-blocking layout (`positioner_thread` dispatches lifetime- and sequence-bound `PositionTask` `SetWindowPos(..., SWP_ASYNCWINDOWPOS)` calls off the UI thread, holding each widget's `Arc<Mutex<PositionGuard>>` (`live`, layout `seq`, and `pending_show`) across `SetWindowPos` so destruction cannot interleave with HWND reuse and superseded tasks are skipped, coalescing by `widget_id`, verifying the actual window rect on the layout fast path, keeping `pending_show` set until `widget_proc` observes `style_visible(hwnd)` on `WM_WINDOWPOSCHANGED` and posts `WM_APP_WIDGET_SHOWN` (or `positioner_thread` sees a failure or hide), bounding `WM_APP_CHECK_WIDGET` re-arms across the entire missing-widget handoff (`MAX_PENDING_SHOW_REARMS = 2`), tagging failed `Show`/`Hide` checks with `(widget_id, seq)` so `Widgets::on_position_failed` ignores superseded failures and tears down current failed hides or unshown widgets (restoring Win10 task buttons), returning `CreateFailed` on worker creation/send failure, and verifying `style_visible(w.hwnd)` in `Widgets::missing`). Device runtime callbacks post `WM_APP_CHANGED`; disk/registry writes go to `Store`; the history window runs on its own thread; UIA and Win10 task-button narrowing run on windowless worker threads; the watchdog runs on a windowless thread.
- **Re-entrancy rule**: Explorer-facing calls (`CreateWindowExW`/`DestroyWindow` on taskbar children, `SetWindowPos`, `UpdateLayeredWindow`, `Shell_NotifyIconW`) can synchronously dispatch sent messages like `TaskbarCreated`. Therefore:
  1. External window messages and WinEvent callbacks never borrow `UI` state directly—they only post `WM_APP_*` messages (coalesced via `LAYOUT_PENDING`, `ENV_PENDING`, `HOVER_PENDING`, `TIPS_PENDING`). The sole exception is `WM_ENDSESSION` (when `wp.0 != 0`), which calls `exit()` directly to flush writes before Windows terminates the session; `exit()` checks `ui_busy()` and re-posts `WM_APP_EXIT` if `UI` is currently borrowed, otherwise takes `UI` out immediately and calls `Ui::exit`.
  2. Only `WM_APP_*` handlers borrow `UI` state; if already borrowed during a nested dispatch, the message is re-posted.
  3. No borrow is held across the menu's modal loop (`MENU_OPEN` suppresses hover cards while open).
- **View building (`views`, `captions_for`, `distinguishing_word`)**: orders shown devices, hides excluded ones, marks offline grace devices with `×` (clearing stale low/charging styling), and generates compact 3-character uppercase disambiguation captions when multiple shown devices share a `DeviceKind` (falling back to last 3 letters or `1, 2, ...` ordinals on clashes).
- **Session breaks & names**: records history session breaks on startup, `PBT_APMSUSPEND`, and `PBT_APMRESUMEAUTOMATIC`; remembers/prunes `Settings::names` and saves only when `Store::settings_loaded` is true.
- **Theme**: reads `SystemUsesLightTheme` from the Personalize registry key (taskbar follows Windows mode, not app mode).

## Taskbar Widget

`crates/app/src/ui/widget.rs` renders the in-taskbar strip as a `WS_CHILD | WS_CLIPSIBLINGS` layered (`WS_EX_LAYERED | WS_EX_NOACTIVATE`) child of `Shell_TrayWnd` and chosen `Shell_SecondaryTrayWnd` windows:

- **Anchoring, left/right placement, and obstacles**: `place_widget` places the strip on the right (`WidgetSide::Right`, default) left of `TrayNotifyWnd` (or `ClockButton` / UIA `SystemTrayIcon` on secondary taskbars), stepping past Win10 weather (`ShellFeedsTaskbarViewWindow` / `DynamicContent2`) and Win11 `WidgetsButton` (`step_past`), then shifting inward by the DPI-scaled `widget_offset` while keeping the clamped rectangle clear of all obstacles (`overlaps_obstacle` / `step_past_right`); if the strip is too wide to fit between the left edge and `right_anchor` (`max_left < edge_min`), `place_widget` returns `None` so the strip hides on that taskbar (and falls back to tray icons if no bar can host it) instead of overlapping the tray. On centered Windows 11 XAML taskbars (`WidgetSide::Left`), it anchors at the taskbar's left edge, steps right past `WidgetsButton` (`step_past_right`), applies `widget_offset` while clamping monotonically to the rightmost obstacle-free slot before `center_left` so nudging never flips sides, and falls back to right-anchored placement automatically on Windows 10, left-aligned Win11 taskbars, RTL taskbars, or whenever centered icons (`center_left`) leave insufficient room at offset 0. `resolve_placements` pins fallback right-placed bars to their natural right position (`offset = 0`) when another bar is placed on the left so nudging never moves any displayed strip opposite to the command, while `Widgets::effective_side` exposes the active placement side so menu nudge controls match the rendered strip. Auto-hide follows the parent automatically.
- **Win10 task buttons**: narrows primary `ReBarWindow32` (`narrow_task_buttons`) on a dedicated windowless `narrower_thread` using `SWP_ASYNCWINDOWPOS` when placed on the right so Explorer never waits on the UI thread, and keeps `w.narrowed` owned on the UI thread so `WM_SIZE` restoration runs only after `WM_APP_WIDGET_HIDDEN` is posted (either by `widget_proc` on `WM_WINDOWPOSCHANGED` when `!style_visible(hwnd)` or by `positioner_thread` after a successful `Hide`, covering already-hidden widgets whose pending `Show` was coalesced away) and `w.pos.is_none() && !style_visible(w.hwnd)` so a later layout's narrowing is never undone, or immediately on removal/exit.
- **Event-driven hooks**: installs out-of-context WinEvent hooks (`SetWinEventHook`) strictly on the taskbar threads (`is_layout_trigger`) to re-layout and raise covered widgets without polling; `is_covered` (via `walk_z_covered`) walks at most `MAX_Z_WALK` `GW_HWNDPREV` siblings, stops if the walk returns to the widget itself, and raises when a visible sibling's rect intersects the widget's target rect (`rects_intersect`) or when a cyclic/over-deep Z-order chain hits the walk bound, avoiding both UI hangs and unnecessary `SetWindowPos` storms.
- **Win11 XAML UIA thread (`uia_thread`)**: runs in an MTA thread with no windows, finding secondary clocks, `WidgetsButton`, and the leftmost centered taskbar button (`StartButton`, `SearchButton`, `TaskViewButton`, `Appid:*` -> `Parts::center_left`) in a single `FindAll` pass; retries missing secondary clocks every 500 ms up to 10 s and polls every 5 s (`polls_uia`) whenever `WidgetsButton` sits beside the tray (re-reading its bounding rect) or `WidgetSide::Left` is selected (re-running `look_up` in `read_widgets_again` so both `center_left` and `WidgetsButton` stay current as centered taskbar controls change).
- **Monitor selection (`select`)**: falls back to all taskbars temporarily when a chosen monitor is disconnected, its secondary clock has not arrived from UIA yet, or left placement cannot fit on an unanchored secondary XAML taskbar, then narrows once a valid placement is available.

## Hover Card

`crates/app/src/ui/card.rs` displays a compact two-line `WS_POPUP` layered, topmost, non-activating, click-through window above (or below/beside) the hovered device on a widget after `GetDoubleClickTime()` (`hover_delay`):

- Built strictly from in-memory snapshot and history (`card_text`, also reused for tray icon tooltips): `"name · level"` on line 1, status/age and optional time-left estimate on line 2.
- `place` centers the card on the device's strip columns, flips below top taskbars or beside vertical taskbars, and clamps inside the monitor's work area.

## Bitmap and Icon Rendering

`crates/app/src/ui/render.rs` draws 32-bit BGRA bitmaps for the widget strip (`widget_strip`), tray icons (`tray_icon`), and hover card (`card`):

- Prefers DirectWrite/Direct2D (`dwrite`) for gamma-correct grayscale antialiasing and premultiplied alpha; falls back transparently to GDI + `colorize`.
- Uses `Segoe Fluent Icons` (Win11) / `Segoe MDL2 Assets` (Win10), preferring `Segoe MDL2 Assets` for the gamepad glyph (`CONTROLLER_FACES`).
- Sets a minimum alpha floor of `1` on widget strips so the entire strip receives clicks, stacks device captions below glyphs when taskbar height allows, splits inter-device gaps at their midpoints for hover hit-testing (`device_columns`), and converts premultiplied BGRA to straight alpha for `CreateIconIndirect` tray icons.

## DirectWrite and Direct2D

`crates/app/src/ui/dwrite.rs` owns thread-local Direct2D/DirectWrite factories, system font collection, and a software DC render target:

- `init` warms up factories and draws a 1×1 test DIB on the UI thread before any widget attaches to Explorer's input queue so font/rasterizer disk loads never stall the taskbar.
- Creates `solid`, `dashed`, and optional `dotted` stroke styles (`StrokeKind::Solid`, `Dashed`, `Dotted`); if dotted style creation fails, `Engine::stroke` falls back to `dashed` without disabling DirectWrite.
- A lost render target (`D2DERR_RECREATE_TARGET`) is rebuilt on the next paint; any other failure disables DirectWrite for the session and falls back to GDI.

## Tray Icons

`crates/app/src/ui/tray.rs` implements the notification-area fallback (`Tray`, `sync`, `NotifyArea`):

- Shows one numbered icon (`1, 2, ...`) per visible device (percent digits or device glyph), or one placeholder icon when no device is present so the menu stays reachable.
- Updates tooltips independently of icons (`Action::Tip`), preserves `NIF_SHOWTIP`, truncates long tooltips via `fit_tip` (trimming the device name with `…` without splitting UTF-16 surrogate pairs) and surrogate-safe `copy_wide`, and clears tracked icons on `TaskbarCreated`.

## Tray Fallback Policy

`crates/app/src/ui/fallback.rs` tracks `TrayReason` (`UserChoice`, `TrayOnlyFlag`, `Watchdog`, `CreateFailed`, `NoAnchor`), traces fallbacks to `sends.log`, and enforces retry budgets at the shared `retry_widget` entry point: bounded self-retries (`15 s`, `60 s`, `300 s`, 3 attempts max) run for transient failures (`CreateFailed`, `NoAnchor`) and for bounded watchdog auto-recovery (`MAX_WATCHDOG_AUTO_RETRIES = 2`, allowing up to 2 recovery cycles / 3 watchdog restarts). While `watchdog_guarded` is active (`TrayReason::Watchdog` or `watchdog::trips() > 0` prior to the 5-minute healthy reset), `self_retry` progress and `watchdog_attempts` persist across quick returns to tray mode (`NoAnchor`/`CreateFailed`), total attempts across timer and taskbar/display events never exceed 3 per restart, `SHQueryUserNotificationState` defers retrying for `FULLSCREEN_WAIT_MS` (`15 s`) without consuming attempts while a fullscreen app is active (`retry_widget` returns `RetryOutcome::Deferred` so `WM_APP_SELF_RETRY` preserves the `15 s` timer instead of overwriting it via `schedule_self_retry`), `apply` queues changed settings before entering `choose_widget`, `fall_back_to_tray` keeps the watchdog armed until old taskbar child windows are dropped, and widget restoration requires `watchdog::spawn()` to succeed before leaving tray mode.

## Context Menu

`crates/app/src/ui/menu.rs` builds `Model` purely from in-memory snapshot, settings, and monitor enumeration (no device traffic, no disk I/O):

- Offers per-device submenus (show/hide, move left/right among shown devices, low-battery threshold presets + custom hand-edited value, in-use poll interval presets at/above device minimum), **Battery history…**, **Show on**, **Taskbar position** (right next to clock, left on centered taskbar, move left/right, reset offset), **Show as** (with automatic fallback explanation), **Start with Windows**, **About & Updates ▸ Check latest update**, **Refresh now**, and **Exit**.
- Escapes `&` as `&&` so device names never become Win32 mnemonics; `track` sets foreground on the host window before `TrackPopupMenu` so clicks outside dismiss the menu cleanly.

## Toast Notifications

`crates/app/src/ui/notify.rs` shows low-battery warnings via `Shell_NotifyIconW` warning balloons (rendered as Windows 10/11 toasts without an AppUserModelID):

- Reuses the device's tray icon in tray mode, or adds a temporary icon (`TEMP_ICON_ID`, auto-removed after `TEMP_ICON_MS` = 60 s via `NOTIFY_TIMER`, on mode switches, `TaskbarCreated`, or exit) and updates it via `Action::Modify` when a subsequent alert switches device, level text, tooltip, or theme.
- `delete_on_trip` lets the watchdog remove a live temporary icon before calling `ExitProcess` if Explorer is responsive.

## Release Page Handoff

`crates/app/src/ui/releases.rs` opens BatterySight's GitHub latest-release page in the user's default browser strictly on explicit menu selection (`Check latest update`), spawning a short-lived worker thread running `CoInitializeEx` (`APARTMENTTHREADED | DISABLE_OLE1DDE`) + `ShellExecuteExW` (`SEE_MASK_FLAG_NO_UI`) so the UI thread never blocks and the app makes zero network requests itself.

## Battery History Window

`crates/app/src/ui/history_window.rs` runs a standard top-level window on its own dedicated thread with its own message loop so modal resize/caption loops and painting never stall the UI thread or trip the watchdog:

- The UI thread sends initial copies and incremental sample updates (`Update`) over a channel + `PostMessageW(WM_APP_UPDATES)`; `close` waits at most 1 s on exit.
- Lists snapshot devices in user order (including hidden/offline) followed by disconnected devices present in history (by remembered `Settings::names` or key).
- Double-buffers chart and time-left painting through a memory bitmap (`WS_CLIPCHILDREN`) and handles `WM_DPICHANGED` (re-laying out and invalidating even when the clamped size does not change), `WM_GETMINMAXINFO`, and dialog keyboard navigation (`IsDialogMessageW`).

## History Chart

`crates/app/src/ui/chart.rs` builds and renders the time-series battery plot:

- `plot` extracts awake lines (`Line`, carrying in the last sample before the window start), bridges (`BridgeKind`: dashed sleep bridges within `BRIDGE_MAX_CHANGE` = 5% and dotted rising bridges for >5% rises across sleep/unobserved gaps indicating likely off-PC charging), and charging shaded spans; continues short unobserved restarts within `SHORT_GAP_MS` (5 min) and `BRIDGE_MAX_CHANGE`, and omits `provisional` wake readings.
- `columns` downsamples to a bounded number of sub-pixel points per pixel column, collapsing sub-visible sleep bridges (`< MIN_BRIDGE_PX` = 3 px) into continuous lines, smoothing small per-column jitter (`<= COLUMN_JITTER` = 3%) to a mean while keeping larger swings, and widening multi-minute charging spans (`>= MIN_CHARGE_WIDEN_MS` = 60 s) to a minimum visible width before sorting and merging bands.
- `paint` selects light defaults or a dark/high-contrast system palette (`system_colors`, `colors_for` via `COLOR_WINDOW`/`COLOR_WINDOWTEXT`), draws axes, shading, and grid with GDI (restoring DC state before deleting pens/brushes), and strokes antialiased lines via Direct2D (`Engine::stroke`) with GDI fallback.

## Widget Watchdog

`crates/app/src/ui/watchdog.rs` protects Explorer's taskbar input queue from stalls while widgets exist:

- The widget thread updates an atomic heartbeat (`beat`) on every message-loop turn, 500 ms timer, and active `WM_APP_PING` wakeups; a windowless thread checks every 500 ms and posts `WM_APP_PING` once staleness reaches 1 s (`PING_AFTER_MS`) so `WM_TIMER` starvation under CPU load cannot trigger false trips.
- `Staleness` counts only gaps between on-time checks (`<= ON_TIME_GAP_MS`), so system sleep or thread starvation never causes false trips.
- Runs `SHQueryUserNotificationState` (`fullscreen_app_active`) off the watchdog thread on a single lazily-spawned windowless `batterysight-fullscreen` probe thread triggered once staleness reaches `PING_AFTER_MS` (`1 s`), reading the cached state via `cached_fullscreen` (expiring after `FULLSCREEN_CACHE_MS` = `5 s` and failing closed to desktop thresholds) so the watchdog thread never blocks on shell queries. Short-circuits unconditionally above `fullscreen_hard_limit_ms` (`20 s`) without probing Explorer again before `trip()`, enforcing `3 s / 8 s` (`limit_ms / hard_limit_ms`) on the desktop and `10 s / 20 s` (`fullscreen_limit_ms / fullscreen_hard_limit_ms`) during fullscreen/busy apps (soft limits require Explorer to answer `WM_NULL` within 200 ms; hard limits trip unconditionally).
- `watchdog::spawn` uses a 3-state atomic lifecycle (`STOPPED`, `STARTING`, `RUNNING`) so a failed thread spawn never permanently latches and callers keep or restore tray mode instead of leaving widgets unguarded.
- Before exiting on a trip, rechecks `ARMED` and `HEARTBEAT` (`still_stalled_for_trip`) so UI recovery or disarming during a slow shell query cancels the trip, then flushes `Store`, best-effort removes any temporary notify icon, spawns `--tray-only --takeover --watchdog-trips=<n+1> --watchdog-detail=<stale>,<fs>,<exp>` unless `watchdog::set_exiting()` was set during `Ui::exit` (keeping surface teardown supervised without relaunching on explicit exit), and calls `ExitProcess(TRIPPED_EXIT_CODE)` without performing any blocking trace file I/O (unqueried `fs`/`exp` values are encoded as `?` and logged as `unknown` at startup in `fallback Watchdog stale_ms=... fullscreen=... explorer_ok=...`). Five minutes of healthy widget uptime (`HEALTHY_RESET_MS`) resets `TRIPS` to `0`.

## Screenshot Renderer

`crates/app/src/ui/screenshots.rs` contains `#[ignore]` helpers (`cargo test -p batterysight screenshots -- --ignored`) that render demo 192-DPI widget, hover card, and history chart bitmaps into `target/screenshots/` for `assets/screenshots/compose.py`, plus an env-gated real-history preview renderer (`chart_previews`, `BATTERYSIGHT_HISTORY`, covering `24h`, `7d`, and `30d`).
