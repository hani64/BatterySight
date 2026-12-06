# BatterySight Documentation

BatterySight keeps all architectural notes, protocol details, catalog explanations, and `unsafe` safety invariants in this directory instead of inline code comments. Source files (`crates/**/*.rs`, `crates/core/catalog/*.toml`, `crates/app/batterysight.rc`, `assets/**/*.py`, `.github/scripts/*.py`) contain zero comments. References flow from `docs/` to code by file path and symbol name, and CI verifies both the zero-comment rule and the links/coverage below via [`.github/scripts/check_docs_policy.py`](../.github/scripts/check_docs_policy.py).

## Documents

| Document | Covers |
|---|---|
| [Core Architecture](architecture/core.md) | `crates/core`: device state, catalog loader, sans-IO engines, hub, scheduler, history, settings, monotonic time, and replay tests |
| [Windows Platform Layer](architecture/win.md) | `crates/win`: device runtime thread, IOCP reactor, HID enumeration/I/O, WASAPI audio metering, power/CM notifications, atomic store, tracing, diagnostics, and system device providers |
| [Application & UI](architecture/app.md) | `crates/app`: entry point, CLI modes, autostart, alerts, taskbar widget, hover card, history window, DirectWrite/GDI rendering, tray fallback, menu, notifications, release links, and watchdog |
| [HID++ Protocol](protocols/hidpp.md) | Logitech HID++ 1.0/2.0 framing, software ID rotation, discovery, battery decoders, and G HUB voltage/charging curves |
| [Vendor & System Protocols](protocols/vendors.md) | SteelSeries, HyperX, Rapoo, Pulsar SONiX, Bluetooth PnP cache, Xbox WGI/XInput, and BT/cable handover |
| [Device Catalog](catalog.md) | `crates/core/catalog/*.toml` schema, matching rules, quirks, and vendor-specific catalog notes |
| [Unsafe Safety Invariants](safety.md) | Soundness invariants for every `unsafe` block and `unsafe fn` in `crates/win` and `crates/app` |
| [Build & Asset Tools](tools.md) | Manifest/icon build script, resource script, icon/screenshot generators, and the docs/comment policy checker |

## Module Index

### `crates/core`

| File | Documentation |
|---|---|
| `crates/core/src/lib.rs` | [Core Architecture — Overview](architecture/core.md#overview) |
| `crates/core/src/catalog.rs` | [Core Architecture — Catalog Loader](architecture/core.md#catalog-loader), [Device Catalog](catalog.md) |
| `crates/core/src/engine.rs` | [Core Architecture — Engine Trait & Write Rules](architecture/core.md#engine-trait-and-write-rules) |
| `crates/core/src/hid.rs` | [Core Architecture — HID Types](architecture/core.md#hid-types) |
| `crates/core/src/history.rs` | [Core Architecture — Battery History](architecture/core.md#battery-history) |
| `crates/core/src/hub.rs` | [Core Architecture — Sans-IO Hub](architecture/core.md#sans-io-hub) |
| `crates/core/src/model.rs` | [Core Architecture — Device Model](architecture/core.md#device-model) |
| `crates/core/src/scheduler.rs` | [Core Architecture — Scheduler](architecture/core.md#scheduler) |
| `crates/core/src/settings.rs` | [Core Architecture — Settings](architecture/core.md#settings) |
| `crates/core/src/time.rs` | [Core Architecture — Monotonic Time](architecture/core.md#monotonic-time) |
| `crates/core/src/engines/mod.rs` | [Vendor & System Protocols — Engine Selection](protocols/vendors.md#engine-selection) |
| `crates/core/src/engines/hidpp/mod.rs` | [HID++ Protocol](protocols/hidpp.md) |
| `crates/core/src/engines/hidpp/battery.rs` | [HID++ Protocol — Battery Decoders](protocols/hidpp.md#battery-decoders) |
| `crates/core/src/engines/hidpp/curves.rs` | [HID++ Protocol — Voltage & Charging Curves](protocols/hidpp.md#voltage-and-charging-curves) |
| `crates/core/src/engines/hidpp/discovery.rs` | [HID++ Protocol — Discovery & Requests](protocols/hidpp.md#discovery-and-requests) |
| `crates/core/src/engines/hidpp/engine.rs` | [HID++ Protocol — Engine State Machine](protocols/hidpp.md#engine-state-machine) |
| `crates/core/src/engines/hidpp/frame.rs` | [HID++ Protocol — Framing & Software IDs](protocols/hidpp.md#framing-and-software-ids) |
| `crates/core/src/engines/hyperx.rs` | [Vendor & System Protocols — HyperX](protocols/vendors.md#hyperx) |
| `crates/core/src/engines/rapoo.rs` | [Vendor & System Protocols — Rapoo](protocols/vendors.md#rapoo) |
| `crates/core/src/engines/sonix.rs` | [Vendor & System Protocols — Pulsar SONiX](protocols/vendors.md#pulsar-sonix) |
| `crates/core/src/engines/steelseries.rs` | [Vendor & System Protocols — SteelSeries](protocols/vendors.md#steelseries) |
| `crates/core/tests/hidpp_replay.rs` | [Core Architecture — Replay Tests](architecture/core.md#replay-tests) |
| `crates/core/tests/vendor_replay.rs` | [Core Architecture — Replay Tests](architecture/core.md#replay-tests) |

### `crates/win`

| File | Documentation |
|---|---|
| `crates/win/src/lib.rs` | [Windows Platform Layer — Overview](architecture/win.md#overview) |
| `crates/win/src/audio.rs` | [Windows Platform Layer — Audio Activity](architecture/win.md#audio-activity), [Safety — `audio.rs`](safety.md#crateswinsrcaudiors) |
| `crates/win/src/diagnostics.rs` | [Windows Platform Layer — Diagnostics](architecture/win.md#diagnostics) |
| `crates/win/src/hid_enum.rs` | [Windows Platform Layer — HID Enumeration](architecture/win.md#hid-enumeration), [Safety — `hid_enum.rs`](safety.md#crateswinsrchid_enumrs) |
| `crates/win/src/hid_io.rs` | [Windows Platform Layer — Overlapped HID I/O](architecture/win.md#overlapped-hid-io), [Safety — `hid_io.rs`](safety.md#crateswinsrchid_iors) |
| `crates/win/src/notify.rs` | [Windows Platform Layer — Interface & Radio Notifications](architecture/win.md#interface-and-radio-notifications), [Safety — `notify.rs`](safety.md#crateswinsrcnotifyrs) |
| `crates/win/src/power.rs` | [Windows Platform Layer — Suspend & Resume](architecture/win.md#suspend-and-resume), [Safety — `power.rs`](safety.md#crateswinsrcpowerrs) |
| `crates/win/src/reactor.rs` | [Windows Platform Layer — IOCP Reactor](architecture/win.md#iocp-reactor), [Safety — `reactor.rs`](safety.md#crateswinsrcreactorrs) |
| `crates/win/src/runtime.rs` | [Windows Platform Layer — Device Runtime](architecture/win.md#device-runtime) |
| `crates/win/src/store.rs` | [Windows Platform Layer — Persistence Store](architecture/win.md#persistence-store) |
| `crates/win/src/trace.rs` | [Windows Platform Layer — Troubleshooting Log](architecture/win.md#troubleshooting-log) |
| `crates/win/src/system/mod.rs` | [Vendor & System Protocols — System Path Parsing](protocols/vendors.md#system-path-parsing) |
| `crates/win/src/system/bluetooth.rs` | [Vendor & System Protocols — Bluetooth Cache](protocols/vendors.md#bluetooth-cache), [Safety — `bluetooth.rs`](safety.md#crateswinsrcsystembluetoothrs) |
| `crates/win/src/system/handover.rs` | [Vendor & System Protocols — Controller Handover](protocols/vendors.md#controller-handover) |
| `crates/win/src/system/xbox.rs` | [Vendor & System Protocols — Xbox Controllers](protocols/vendors.md#xbox-controllers), [Safety — `xbox.rs`](safety.md#crateswinsrcsystemxboxrs) |

### `crates/app`

| File | Documentation |
|---|---|
| `crates/app/build.rs` | [Build & Asset Tools — Manifest & Resource Build](tools.md#manifest-and-resource-build) |
| `crates/app/src/main.rs` | [Application & UI — Entry Point & Single Instance](architecture/app.md#entry-point-and-single-instance), [Safety — `main.rs`](safety.md#cratesappsrcmainrs) |
| `crates/app/src/alerts.rs` | [Application & UI — Low-Battery Alerts](architecture/app.md#low-battery-alerts) |
| `crates/app/src/autostart.rs` | [Application & UI — Start with Windows](architecture/app.md#start-with-windows), [Safety — `autostart.rs`](safety.md#cratesappsrcautostartrs) |
| `crates/app/src/diagnostics.rs` | [Application & UI — CLI Diagnostics Dispatch](architecture/app.md#cli-diagnostics-dispatch) |
| `crates/app/src/list.rs` | [Application & UI — CLI List Mode](architecture/app.md#cli-list-mode) |
| `crates/app/src/ui/mod.rs` | [Application & UI — UI Loop & Re-entrancy](architecture/app.md#ui-loop-and-re-entrancy), [Safety — `ui/mod.rs`](safety.md#cratesappsrcuimodrs) |
| `crates/app/src/ui/card.rs` | [Application & UI — Hover Card](architecture/app.md#hover-card), [Safety — `card.rs`](safety.md#cratesappsrcuicardrs) |
| `crates/app/src/ui/chart.rs` | [Application & UI — History Chart](architecture/app.md#history-chart), [Safety — `chart.rs`](safety.md#cratesappsrcuichartrs) |
| `crates/app/src/ui/dwrite.rs` | [Application & UI — DirectWrite & Direct2D](architecture/app.md#directwrite-and-direct2d), [Safety — `dwrite.rs`](safety.md#cratesappsrcuidwriters) |
| `crates/app/src/ui/fallback.rs` | [Application & UI — Tray Fallback Policy](architecture/app.md#tray-fallback-policy) |
| `crates/app/src/ui/history_window.rs` | [Application & UI — Battery History Window](architecture/app.md#battery-history-window), [Safety — `history_window.rs`](safety.md#cratesappsrcuihistory_windowrs) |
| `crates/app/src/ui/menu.rs` | [Application & UI — Context Menu](architecture/app.md#context-menu), [Safety — `menu.rs`](safety.md#cratesappsrcuimenurs) |
| `crates/app/src/ui/notify.rs` | [Application & UI — Toast Notifications](architecture/app.md#toast-notifications), [Safety — `notify.rs`](safety.md#cratesappsrcuinotifyrs) |
| `crates/app/src/ui/releases.rs` | [Application & UI — Release Page Handoff](architecture/app.md#release-page-handoff), [Safety — `releases.rs`](safety.md#cratesappsrcuireleasesrs) |
| `crates/app/src/ui/render.rs` | [Application & UI — Bitmap & Icon Rendering](architecture/app.md#bitmap-and-icon-rendering), [Safety — `render.rs`](safety.md#cratesappsrcuirenderrs) |
| `crates/app/src/ui/screenshots.rs` | [Application & UI — Screenshot Renderer](architecture/app.md#screenshot-renderer), [Safety — `screenshots.rs`](safety.md#cratesappsrcuiscreenshotsrs) |
| `crates/app/src/ui/tray.rs` | [Application & UI — Tray Icons](architecture/app.md#tray-icons), [Safety — `tray.rs`](safety.md#cratesappsrcuitrayrs) |
| `crates/app/src/ui/watchdog.rs` | [Application & UI — Widget Watchdog](architecture/app.md#widget-watchdog), [Safety — `watchdog.rs`](safety.md#cratesappsrcuiwatchdogrs) |
| `crates/app/src/ui/widget.rs` | [Application & UI — Taskbar Widget](architecture/app.md#taskbar-widget), [Safety — `widget.rs`](safety.md#cratesappsrcuiwidgetrs) |
