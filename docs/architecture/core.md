# Core Architecture (`crates/core`)

## Overview

`crates/core` (`crates/core/src/lib.rs`) contains all platform-independent BatterySight logic: device catalog, sans-IO protocol engines, hub orchestrator, wake-safe scheduler, device state model, battery history, settings serialization, and monotonic time. It has zero Windows API dependencies and never reads clocks or performs I/O.

## Device Model

`crates/core/src/model.rs` defines the shared device snapshot types:

- `DeviceKey`: stable device identity across reconnects.
- `CoarseLevel`: ordered bucketed battery levels (`Critical`, `Low`, `Good`, `Full`) for devices without percentages.
- `Via`: transport reached through (`Receiver`, `Usb`, `Bluetooth`).
- `Verification`: verification level (`HardwareTested`, `SourceVerified`, `CommunityTested`, runtime-only `Generic`).
- `Source`: reading origin (`Push`, `Query`, `Os`).
- `DeviceState` and `DeviceUpdate`: partial merge (`DeviceState::apply`) where `None` leaves existing fields untouched, sleeping/offline updates preserve the last known `level` and `millivolts` when both `level` and `millivolts` are omitted (supplying `millivolts` with `level: None` updates the stored voltage), and any update supplying a new `level` replaces `millivolts` (`None` clears stale voltage, including in `Hub::observe_system`); `DeviceState` also carries `poll_min_ms` (minimum interval floor for audio or awake-signal reads) and `reports_changes` (whether the device reports battery changes on its own).
- `SystemObservation`: reading from a Windows system provider (`bluetooth`, `xbox`) that bypasses HID grant routing.

## Monotonic Time

`crates/core/src/time.rs` defines `Ms` (monotonic milliseconds). Core code never queries a system clock; callers inject `now`.

## HID Types

`crates/core/src/hid.rs` defines transport-neutral HID descriptors:

- `CollectionId`: identifies one opened HID top-level collection.
- `GroupId`: identifies all collections belonging to one physical device or receiver.
- `CollectionRole`: protocol-defined role (`Receive`, `Command`, etc.) assigned by an engine.
- `ReportKind`: output write or feature GET/SET operation (`Output`, `SetFeature`, `GetFeature`) requested on an opened collection.
- `ReportOrigin`: whether a received report arrived as `Input` or `FeatureReply`.
- `Collection`: top-level collection capabilities (report lengths in bytes, optional USB `interface` number from PnP instance ID, `input_report_05` cached descriptor flag for SONiX, and `product` metadata).
- `HidGroup`: all collections exposed by one physical device or receiver.

## Catalog Loader

`crates/core/src/catalog.rs` parses all embedded vendor TOML files listed in `BUILTIN_FILES` via `Catalog::builtin`.

- Panics on parse errors in debug builds; release builds fall back to an empty catalog so bad data cannot crash the app (the `builtin_catalog_parses_and_resolves_owner_devices` test enforces validity in CI).
- Separates direct USB ID lookups (`direct_entries`, `device`) from receiver wireless ID lookups (`device_by_wpid`).
- Enforces `CatalogError` invariants: valid TOML shape (`Toml`), disallowed `generic` status in TOML (`BadStatus`), non-empty `source` (`EmptySource`), and at least one of `pids` or `wpids` (`NoIds`).
- Full schema and per-vendor rules live in [Device Catalog](../catalog.md).

## Engine Trait and Write Rules

`crates/core/src/engine.rs` defines the sans-IO `Engine` interface (one instance per HID group):

- Engines turn incoming reports, ticks, grants, and SET completions (`FeatureSetId`) into `Action` values (`Send`, `Register`, `Unregister`, `Update`, `Presence`, `Asleep`, `Connected`, `Awake`, `Rediscover`, `DiscoveryFailed`).
- No command may be sent unless the engine explicitly declares it via `WriteRule` (`HidppTarget`, `HidppFeatureParams`, `HidppRegisterParams`, `hidpp_fields`, `write_allowed`) and holds a live `Grant` from the hub.
- Feature transactions carry an absolute deadline capped by grant expiry; output reports use `None` and track replies in engine state.
- `on_write_not_sent` informs an engine when a proposed write was refused or failed to start; the engine remains responsible for timing out the request.
- `group_key` provides the scheduler key for conversations with the group itself (e.g., a receiver); `group_one_shots` marks dongles that can answer `Arrival`/`Resume`/`RefreshNow` even before a radio device registers.

## Scheduler

`crates/core/src/scheduler.rs` is the sole authority deciding when anything may be sent to a device:

- **Triggers (`Trigger`)**: `Arrival`, `Rediscovery` (at most `REDISCOVERIES` = 3 after each arrival), `Connected`, `Resume`, `RefreshNow`, `Activity` (audio on the physical container or opted-in charging check; never wakes an asleep device), and `Awake` (fresh device-originated activity report). Opening the menu is deliberately never a trigger.
- **Capabilities (`Capabilities`)**: `pushes_battery`, `query_wakes`, `audio`, `awake_signal`, `charging`, and `min_query_gap_ms` (0 disables interval grants; `DEFAULT_INTERVAL_MS` = 10 min unless `min_query_gap_ms` is longer).
- **Grants (`Grant`, `Policy`, `OpenGrant`, `PendingSend`)**: monotonic, non-reused grant IDs bounding `max_requests` and `expires_ms`. Feature transactions (`request_feature_transaction`) may take a higher operation budget while respecting ordinary eligibility and lifetime.
- **Post-wake timing**: a fresh registration or wake sets `woke = true` so the first interval grant waits only `min_query_gap_ms` rather than the longer user/default gap. `Connected` grants preserve `woke` so link-up reads behave identically to wake pushes.
- **Lifecycle**: re-registering a known key preserves its read history and sleep/wake state; `rearm_arrival` resets arrival + rediscovery budgets for groups that registered no device on resume/refresh; `note_read` updates interval timing from unsolicited pushes or discovery reads; `mark_asleep` stops queries until `mark_awake` or `Connected`.

## Sans-IO Hub

`crates/core/src/hub.rs` owns all engines, device states, removal grace periods, and the scheduler:

- Processes `HubInput` (HID arrival/removal, reports, feature replies/completions, write failures, ticks, resume, refresh, audio activity, user interval updates, system observations) and returns `HubOutput` (admitted writes, snapshot-changed flag, discovery failures, typed refusal events exposing no payload or identity).
- **Multi-group ownership & grace**: multiple groups can serve one `DeviceKey` (e.g., receiver + USB cable); the latest registrant owns the device. Losing all groups puts the device offline in removal grace (`REMOVAL_GRACE_MS` = 60 s) while keeping last values and scheduler history; level-less re-registrations across all engines (including HID++) preserve the cached `updated_ms` and `source`; system devices bypass scheduler registration even during grace.
- **Shared key disambiguation (`Hub::claim`)**: identical devices without a unit ID (`engines::shared_key`) get `#2`, `#3`, ... suffixes while coexisting; the hub translates between the engine's local key and the hub key transparently.
- **Recursion guard**: bounds nested grant delivery depth (`MAX_NESTED_GRANTS`) so an engine emitting `Connected` inside `on_grant` cannot recurse infinitely.
- **Write admission (`Hub::admit_write`)**: checks collection ownership, grant validity, and engine `WriteRule`s before emitting any outbound frame.

## Battery History

`crates/core/src/history.rs` records and analyzes battery samples from snapshots only (never generating device traffic), using wall-clock unix milliseconds:

- **Constants**: `RECORD_EVERY_MS` (30 min for unchanged fresh readings), `KEEP_MS` (30 days), `FUTURE_SLACK_MS` (1 day tolerance for clock adjustments), `MIN_SPAN_MS` (2 h) and `MIN_POINTS` (3) for time-left estimates, `PROVISIONAL_MS` (10 min wake-reading suppression window), and `MAX_UNIX_MS` timestamp sanity ceiling (rejecting `>= 2286` torn-line concatenations).
- **TSV format (`Sample::to_line`, `Sample::parse`)**: tab-separated `time`, `key`, `level` (percent, coarse word, or `-`), `charge`, `presence`, `millivolts` (or `-`), `source`. Keys containing tabs or newlines are skipped. Strict field validation rejects torn or merged lines and percentages `> 100`.
- **Session breaks (`Sample::session_break`, `Recorder::session_break`)**: written as an offline sample with empty level/millivolts, unknown charge, and `Source::Os` on startup, suspend, and resume so discharge spans and chart lines break cleanly across unobserved periods. Repeated breaks without an intervening reading add nothing.
- **Provisional wake readings (`provisional`)**: a voltage-derived wake push (`millivolts.is_some()` at index `0` with no prior history or after a non-awake sample that is not a session break) followed within 10 min by an in-use awake reading (excluding another voltage push after a non-online sample or session break) yields to the in-use reading in charts and `time_left` estimates (preventing rested-battery voltage inflation while keeping pushes that follow a recorded session break).
- **Time-left estimate (`time_left`, `left_hours`, `time_left_text`)**: walks backward over the most recent qualifying awake discharging span (`>= 2 h`, `>= 3` samples, non-rising percent) and projects remaining time from the latest sample's level (rounded to nearest hour; `0` formats as `"less than 1 h"`).

## Settings

`crates/core/src/settings.rs` models hand-editable `settings.toml` persistence:

- Fields: `order`, `hidden`, `thresholds` (`1..=100` or `Off`, default `15%`), `intervals` (`1..=1440` min), `monitors` (`MonitorChoice`: `All`, `Main`, `Named(szDevice)`), `display` (`DisplayMode`: widget vs. tray icons), `widget_side` (`WidgetSide`: `Right` or `Left`), `widget_offset` (`0..=2000`, 96-DPI DIPs inward from the chosen anchor, nudged in `WIDGET_OFFSET_STEP` = 16 DIP increments via `nudge_widget_left`/`nudge_widget_right`), `autostart`, and `names` (last-seen names for history display of disconnected devices).
- **Atomic validation**: unknown fields are ignored for forward compatibility, while any wrong-shape or out-of-range field rejects the whole file (`SettingsError`) so a hand edit is never half-applied.
- `Settings::ordered` places known devices in user order and appends new devices stably in snapshot order; `move_left` / `move_right` swap only across visible devices while keeping hidden devices in place.

## Replay Tests

- **`crates/core/tests/hidpp_replay.rs`**: replays HID++ fixture transcripts in `crates/core/tests/fixtures/hidpp/*.txt` through a real `Hub` and built-in `HidppEngine`, asserting every outbound frame byte-for-byte. Fixture syntax uses `out <short|long> <hex>`, `in <short|long> <hex>`, `@t+<ms>`, `resume`, and `#` metadata/comment lines.
- **`crates/core/tests/vendor_replay.rs`**: replays synthesized vendor frames for Rapoo, SteelSeries, HyperX, and Pulsar SONiX through the real catalog, engine selection, and `Hub`.
