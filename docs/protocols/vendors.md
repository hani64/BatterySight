# Vendor & System Protocols

## Engine Selection

`crates/core/src/engines/mod.rs` resolves a physical HID group's `Selection` before opening handles (`select`, `select_with`, `wants`, `Selection::reads`):

- Matches catalog candidates by VID/PID descriptors first; only asks the caller for cached PnP product metadata when a candidate has a `product` gate (`None` means metadata unavailable, never a mismatch).
- A cataloged USB PID must pass its own descriptor/product gates and never falls back to a broad vendor family default.
- Ambiguous matches (multiple entries or multiple collections tying for a role) fail closed (returning `None`).
- Once selected, a handle open failure never silently reselects another entry or promotes an alternate collection to the command role.
- `shared_key` reports keys built without a unique hardware serial/unit ID so `Hub::claim` can disambiguate identical devices present simultaneously.

## SteelSeries

`crates/core/src/engines/steelseries.rs` supports SteelSeries Nova dongles (unnumbered reports) and base stations (numbered reports), battery-only.

- **Timing**:
  - `REPLY_MS` (`2_000` ms): `B0` replies have no transaction ID and are indistinguishable from GG traffic, so only the first compatible reply inside this window is attributed to a query.
  - `STATION_SETTLE_MS` (`5_000` ms) / `DONGLE_SETTLE_MS` (`1_000` ms): delay after discovery before the first query.
- **Framing and scales**:
  - Windows supplies a leading `0x00` report ID byte before unnumbered `B0` reports; transport code does not strip it.
  - Command collection (`send`) also carries `B0` input replies; `receive` carries event pushes (`B5`/`B7`/`B9`/`BB`).
  - Nova 7 uses quarter steps (`0..=4`); Nova Pro uses eight steps truncated to whole percent; Nova 5 / 3P / Omni / Elite report direct percentages (with Nova 5X at its documented offset).
  - GameBuds (`B5`) use bits 0 and 1 for active buds (reporting the lower active-bud level); BT state bytes `[2..4]` are ignored, and `B9`/`BB` are transparency/mic-mute settings rather than link/charge events.
- **Link vs. battery separation**:
  - Link-change notifications update presence only without altering the last battery reading's age or source.
  - A docked bud's reading belongs to its previous link, not the next one; on link-up without a sample, the engine waits for battery input before publishing.
  - `B7` charging enums are kept distinct from `B0` headset-battery status; unknown charge alone cannot establish presence.
- **Base-station spare battery**:
  - Station status (`B0`, `bytes[7]`) and `07 B7` pushes (`bytes[3]`) report the docked spare battery on the station's scale (`1..=8` steps for `Station06Steps`, `1..=100`% for `Station01Percent`). Real hardware reports `0x00` for an empty charging bay (no separate presence flag exists, and a flat battery docked in the bay charges past 0 quickly) and `0xFF` while the base station is still starting up.
  - Headset and spare-bay decoding are decoupled: an out-of-range or unknown (`0xFF`) spare byte simply skips the spare update without rejecting a valid headset reading, and a `07 B7` push with an offline or absent headset (`raw` out of range or `state` not in `{1, 2, 4, 8}`) still applies a valid spare-bay update.
  - When docked (`1..=max`), the spare battery is registered separately as `steelseries:<pid>:spare` (`"{entry.name} (Spare)"`, `DeviceKind::Other`, `Via::Usb`), independent of the headset's wireless link state, with `Charge::Full` at 100% and `Charge::Charging` below 100% (preventing spurious low-battery alerts when docking a depleted battery, while `CAPS.charging = false` ensures `Hub::charging_reads` never polls the spare key). When `0x00` is observed, it is unregistered (`Action::Unregister`).

## HyperX

`crates/core/src/engines/hyperx.rs` supports `HyperxReport::Hx66` (Cloud III / Cloud II Core), `HyperxReport::Alpha21bb` (`21 BB`, Cloud Alpha), `HyperxReport::Ngenuity3` (`0C 02 03` GET / `0D 02 03` push, Cloud III S Wireless), `HyperxReport::Universal` (`50 02` / `FB 0A`, link-up only, e.g., Pulsefire Haste 2 Wireless), and `HyperxReport::UniversalLinkProbe` (`52 01` dongle link probe + `50 02` / `FB 0A`, e.g., Cloud Alpha 2 Wireless).

- Replies and pushes use distinct selectors even on a shared open handle; only documented payload offsets are read (ignoring opaque trailing bytes such as Cloud Alpha's `0B` tail and mute state, which has no battery-model equivalent).
- Off bursts include a zero-voltage battery push that is handled as off/asleep rather than a 0% sample.
- Same-selector traffic from another open handle (e.g., NGENUITY) can satisfy an in-flight step at most once and never opens, extends, or restarts a grant.
- **NGENUITY-3 (`0C 02 03` / `0D 02 03`)**:
  - Strictly enforces byte `[3] == 0x01` (GET) and `[4] == 0x00` in both `BytePattern::Exact` write rules and `0x0C` reply decoding so settings SET commands/echoes (`0x00`) are never admitted; `0xFF` values on link (`0x02`), battery (`0x06`), and charge (`0x48`) replies clear the pending query and mark the headset offline (never 0%), while unknown state values are ignored.
  - Spontaneous `0D 02 03 00` input notifications update battery (`0x01`), charge (`0x0A`), and link (`0x0C`, `0` offline / `1` online) passively without periodic polling.
- **Universal receivers**:
  - Only dedicated target `0` is admitted (routing bits are never masked).
  - `FF` ACKs/NACKs never advance battery state.
  - For `HyperxReport::UniversalLinkProbe` (Cloud Alpha 2 `03F0:08BE`), `Arrival`, `Resume`, and `RefreshNow` send the dongle-local `52 01` link probe (`Wake::LinkProbe`, never waking a sleeping device) and issue one `50 02` battery read only when a matching `53 01 01` reply arrives inside the probe window (deferring the online transition until `51 02` arrives so a dropped or unsent `50 02` never suppresses a subsequent `FB 0A 01` wake, and keeping an active `Wake::LinkProbe` intact if `FB 0A 01` arrives mid-probe); unsolicited `53 01 01` from another handle is ignored, while `53 01 00` always disproves a link (`Offline`) and cancels any pending probe/wake. `HyperxReport::Universal` (Pulsefire Haste 2 `03F0:0F98`) never allowlists or sends `52 01` and remains strictly link-up-only (`FB 0A 01`).
  - `FB 0A 01` link edges obtain scheduler authority on the input edge and spend it after the settle grace; `on_write_not_sent` clears the matching pending probe/reply or legacy query.
  - Push and query replies share the same frame shape with no transaction ID.

## Rapoo

`crates/core/src/engines/rapoo.rs` reads Rapoo VT mice from interrupt input only (`select` assigns a unique `receive` collection and never assigns a command role).

- Re-checks the preselected collection's descriptor at engine construction (cached PnP product gates are enforced only during pre-open admission).
- `decode` returns `None` for non-matching frames and `Some(None)` for documented unavailable percentage values.
- Nordic (`0x07`) frames require a non-zero link/sensor byte (`bytes[1] != 0`, excluding `0xB0..=0xB3`, with low connection nibble `0` wireless or `2` wired), at least one non-zero X/Y DPI byte (`bytes[3..7]`), and a valid status/level pair: `bytes[7]` in `1..=2` accepts `0..=100%`, while `bytes[7] == 0` (observed as level-valid on Nordic V2 firmware) requires `percent` in `1..=100` so all-zero or unlinked frames (`[0x07, 0x00, ...]`, zeroed DPI, or `state = 0, percent = 0`) are ignored and never emit a false `0%` Online reading or wake an asleep mouse. CH584 (`0x08`) requires `bytes[1] != 0` with `bytes[7]` in `1..=2`.
- Optional model PID fields are not unit IDs (`0` may appear on padded Windows reads).
- `RefreshNow`, `Arrival`, and `Resume` passively observe the existing reader with no writes or deadlines.
- `0x7F` heartbeats prove presence without refreshing the last measurement's timestamp/age; status charging bits are left unknown where public sources disagree.

## Pulsar SONiX

`crates/core/src/engines/sonix.rs` implements the report-0 65-byte (`0x00` + 64 wire bytes) control mailbox and Fusion2 `MI_01` report-5 events.

- Checksum: little-endian sum of wire bytes `0..62` equals `0x008A` (excluding Windows' leading `0x00` report ID byte).
- **Safe shared-mailbox protocol**:
  - No `SET` is issued until a preflight `GET` observes a known non-busy buffer; the preflight never supplies a battery reading or link-down result (it may hold another client's latched reply).
  - Any busy report blocks a `SET`; only a completed reply matching our command proves it ran.
  - Feature transactions budget a preflight `GET`, subsequent `GET`s, and at most two `SET`s within one bounded recovery deadline.
  - A link-down cancels the active conversation, but an already-submitted overlapped `GET` keeps the slot occupied until its deadline/dequeue.
- **Fusion2 events**:
  - `05 07` battery pushes appear at wake/cable transitions (not guaranteed on every percent change); a valid push marks the device linked (so subsequent `05 0D` awake pulses are accepted even if `05 08 01 01` was missed) and cancels any pending fallback dispatch, while only a real link edge arms the fallback or admits level-triggered reads.
  - Authority is acquired on the link edge itself so a late `Tick` cannot revive an expired edge.
  - Feinmann has no verified wake event to clear a previous terminal `05`.

## Corsair Legacy Void / HS70

`crates/core/src/engines/corsair_void.rs` implements `CorsairVoidEngine` for legacy pre-Bragi Corsair Void / Void Pro / Void Elite / HS70 / HS70 Pro wireless headsets (`0x1B1C`, `FFC5:0001` interface 3).

- Sends only zero-padded `[0xC9, 0x64]` (`BytePattern::ZeroPadded`, never `0xC8`, audible `0xCA`, or `0xFF`) once 100 ms (`SETTLE_MS`) after arrival, on `Resume`, and on `RefreshNow`, relying on unsolicited `0x64` input reports otherwise (zero idle polling).
- Decodes 5-byte `0x64` input reports: low 7 bits of `[2]` = percent (`0..=100`, bit 7 is mic boom), `[3]` = connection (`16` wired, `177` wireless, `49`/`51`/`52` disconnected), `[4]` = status (`0` disconnected, `1..=3` discharging, `4` full = `100%`, `5` charging — omits the raw level while charging because firmware over-reports by ~54 points).

## Compx / Kysona 17-byte Mice

`crates/core/src/engines/compx17.rs` implements `Compx17Engine` for Compx/Nordic 17-byte wireless gaming mice (`interface = 1`, `FF02:0002`, 17-byte input/output report ID `0x08`).

- Strictly allowlists only two exact 17-byte output frames (`BytePattern::Exact`): dongle-local online probe (`08 03 ... 4A`) and battery read (`08 04 ... 49`). Never sends `0x02` driver status, `0x07` flash write, `0x09` factory reset, or `0x0F` profile writes.
- Every input frame must start with `0x08`, carry status byte `[2] == 0`, and satisfy `bytes[16] == 0x55u8.wrapping_sub(sum(bytes[0..16]))`.
- Online probe (`0x03`) always runs first: `[6] == 0` marks a registered mouse `Presence::Asleep` without issuing `0x04`; `[6] == 1 && [10] == 0` advances to `0x04`.
- Battery reply (`0x04`) decodes `[6]` (0–100%), `[7]` (0/1 external power -> `Discharging`/`Charging`/`Full`), and big-endian millivolts `[8..10]` when within `2500..=5000` mV. Receiver replies with `0%` and `connected == 0` are dropped as unreachable sentinels so cached readings are preserved.
- Unsolicited `0x0A` power-change events (`[6] == 0x40`) emit `Action::Awake`, letting the scheduler trigger a read with a 60-second minimum gap (`MIN_QUERY_GAP_MS`); DPI (`0x01`) and profile (`0x04`) events are ignored.

## Sony Wireless Headsets

`crates/core/src/engines/sony.rs` implements `SonyHeadsetEngine` (`engine = "sony-headset"`) for Sony 2.4 GHz wireless headsets on vendor-defined HID collections:

- **PULSE 3D (`sony = "pulse3d"`, `054C:0D5E`)**: Strictly passive (`receive` only on interface 3 `FF01:0020`, `allowed_writes() = &[]`). Parses 8-byte `0xB0` input reports: `[4] & 0x08` is connected/offline; `[3]` is `0..=100` (steps of 10) while discharging or `0x80` while charging (omitting level while charging so the last known level is preserved).
- **INZONE H5 (`054C:0EBF`) and INZONE H9 II (`054C:0FA8`) (`sony = "inzone"`, interface 5 `FF04:0001`)**: Uses Sony's 64-byte report-`0x02` vendor HCI-over-HID framing. Strictly allowlists one exact 64-byte read-only `EID_BATTERY_INFO` (`0x04`) `ETYPE_GET` (`0x01`) frame with fixed `TID = 2` (avoiding `TID = 1` used by unsolicited `ETYPE_NTFY_ACTIVE` pushes; never sends `ETYPE_SET` or settings writes). Validates HCI header, Sony key ID (`0xC396`), destination (`ADDR_PC`), and trailing byte checksum before decoding battery (`0x04`, `0xFF` = offline) and 2.4 GHz link (`0x01`) events.

## Evision `1A` Wireless Keyboards

`crates/core/src/engines/evision1a.rs` implements `Evision1aEngine` (`engine = "evision1a"`) for Evision/Weisheng wireless keyboards on vendor collection `FF1C:0092` (64-byte input/output report ID `0x04`).

- Strictly allowlists a single exact 64-byte `ReportKind::Output` frame per catalog form: VGN (`04 00 00 1A 06 ...`) or ATK (`04 01 00 1A 00 ...`). Never sends `0x01`/`0x02` configure, `0x06` config write, `0x0B` color write, or `0x0D` factory reset.
- Rejects exact echoes of the outgoing request, mismatched `[1..=2]` headers, and zeroed receiver frames (`pct == 0 && state == 0`); treats `bytes[3] == 0xFF` as `Presence::Asleep`, and parses `bytes[3] == 0x1A` (`bytes[5..=6] == [0, 0]`, `bytes[8]` 0–100%, `bytes[9]` 0 discharging / 1–2 charging or full).
- Queries `04 1A` only on `Arrival`, `Resume`, and `RefreshNow` (`group_one_shots() == true`, `min_query_gap_ms = 0`, zero periodic polling while idle or in use), coalescing overlapping queries while a reply is pending. Shared `320F:5088`/`5055` entries are gated by product-name substring selectors and `wired_pids` distinguishes USB-cable (`Via::Usb`) from 2.4 GHz dongle (`Via::Receiver`).

## SteelSeries Wireless Mice

`crates/core/src/engines/steelseries_mouse.rs` implements `SteelseriesMouseEngine` (`engine = "steelseries-mouse"`) for SteelSeries Aerox 3/5/9 Wireless, Aerox 3 Wireless Gen 2, and Prime / Prime Mini Wireless mice on vendor collection `FFC0:0001` interface 3 (65-byte unnumbered output report including leading report ID `0x00`).

- Strictly allowlists a single exact 65-byte `ReportKind::Output` frame per catalog mode: `00 D2` for wireless receivers (`StepsReceiver`, `Gen2Receiver`) and `00 92` for USB cables (`StepsCable`, `Gen2Cable`). Never sends save (`11`/`51`), sleep/dim timers (`29`/`69`), High-Efficiency (`28`/`68`), lighting (`61`–`67`), pairing (`3B`/`01`), or feature reports.
- On Aerox 3 Wireless receivers exposing interface 4 `FFC1:0001` (`query_wakes = true`, `group_one_shots() == false`, `awake_signal = true`, 5-minute `MIN_QUERY_GAP_MS`), passively receives `BC 01`/`BC 00` wake/sleep notifications and `12 <b>` battery pushes, suppresses `Resume`/`RefreshNow` probes when asleep, and drops late `CMD` replies while asleep.
- Models without an interface 4 event collection (Aerox 3 Gen 2, Aerox 5/9, Prime / Prime Mini, and wired cable PIDs) set `awake_signal = false`, `min_query_gap_ms = 0`, and `group_one_shots() == true`, querying `00 D2` / `00 92` only on `Arrival`, `Resume`, and `RefreshNow` (zero periodic polling; `40 FF` marks `Presence::Asleep`).
- Step models (`StepsReceiver`, `StepsCable`) decode `D2`/`92` replies where bit 7 is charging and bits `0..=6` must be in `1..=21` (`(step - 1) * 5%`), rejecting `0` (−5% bug), `> 21` (630% bug), and `0xFF` NACKs. Gen 2 (`Gen2Receiver`, `Gen2Cable`) decodes `<status 0..=2> <percent 0..=100> 00` and rejects `0xFF` unmeasured frames.

## HyperX HP `06 FF BB` Headsets and NGENUITY2 Legacy Mice

`crates/core/src/engines/hyperx_legacy.rs` implements `HyperxLegacyEngine` (`engine = "hyperx-legacy"`) for two vendor-collection HyperX families:

- **HP `06 FF BB` headsets (`hyperx_legacy = "hp-06ffbb"`, Cloud II Wireless HP `03F0:0696/018B`, Cloud Stinger 2 Wireless `03F0:0D93`)**: Uses `FF90:0303` (interface 0 for Cloud II Wireless HP, interface 3 for Cloud Stinger 2 Wireless; 52-byte output, >= 20-byte input, report ID `0x06`). Strictly allowlists only `06 FF BB 03` (charging) and `06 FF BB 02` (battery + big-endian mV), never sending `06 FF BB 01` (which unmutes the mic / resets state) or `06 FF BB 22` (sets auto-off). Treats `0%` with `0 mV` as `Presence::Offline` (never `0%` Online), suppresses `03` presence flips while offline, supports `RefreshNow`/`Resume` recovery via `group_one_shots() == true`, and queries during audible audio with a 5-minute `MIN_QUERY_GAP_MS`.
- **NGENUITY2 legacy mice (`hyperx_legacy = "ngenuity2-receiver"` / `"ngenuity2-cable"`, Pulsefire Dart `0951:16E1/16E2`, Pulsefire Haste Wireless `03F0:028E/048E`)**: Uses `FF00:0001` interface 2 (and `FF13:0001` interface 1 for Pulsefire Dart on USB cable `0951:16E2`, 65-byte unnumbered reports including leading report ID `0x00`). Strictly allowlists `00 46` (receiver connection check) and `00 51` (battery heartbeat), never sending `DE FF` flash save or `D0`/`D1`/`D2` settings/LED writes. Receiver probes `00 46` first (`0` marks asleep without sending `00 51` and suppresses resume/refresh probes and late `00 51` replies until `FF 03` reports awake), sets `awake_signal = false` / `min_query_gap_ms = 0`, rejects malformed `51 00 02 ...` replies and `0`/`0xFF` sentinel levels, and handles unsolicited `FF 03` wake/sleep pushes.

## Corsair Bragi Wireless Headsets

`crates/core/src/engines/corsair_bragi.rs` implements `CorsairBragiEngine` (`engine = "corsair-bragi"`) for Corsair Bragi wireless headsets (Virtuoso RGB Wireless XT/SE/MAX, HS80 RGB/MAX, Void Wireless V2) on vendor collection `FF42:0001` (64-byte output report `0x02`, 64-byte input report `0x01`, interface 3 or 4).

- Stays strictly in hardware mode: allowlists only two exact 64-byte `ReportKind::Output` GET frames (`02 <route> 02 10` charge state, `02 <route> 02 0F` battery tenths of %), where `<route>` is `0x09` on wireless receivers (and wired Virtuoso SE) and `0x08` on wired Virtuoso XT / HS80. Never sends `01 03 00 02` software-mode switches, settings writes, or keepalive `0x12` (which resets wired HS80).
- Matches `01 <source> 02 <status> <u32 LE>` replies strictly against the active query phase (`1..=3` for charge, `1..=1000` tenths for level), treats status `0x05` as `Presence::Offline`, skips unsolicited `0x0E` volume events, and passively parses `0x03` property notifications when emitted.
- Wireless receivers declare `query_wakes = true` and `audio = true` (`MIN_QUERY_GAP_MS = 300_000`) without `group_one_shots`, so idle or offline headsets are never woken on resume, refresh, or audio activity and recover passively via `0x03` notifications. Wired cable modes (`CableDirect`, `CableSlot1`) enable `group_one_shots() == true` so a transient `0x05` offline reply can always recover on `RefreshNow` or `Resume`.

## System Path Parsing

`crates/win/src/system/mod.rs` classifies HID device paths purely from Configuration Manager path strings without opening any device:

- `HidBus` (`hid_bus`): `Usb` (`HID#VID_...`), `Bluetooth` (`HID#{00001124-...}` Classic or `HID#{00001812-...}` GATT/LE), or `Other`.
- `PathVendor` (`path_vendor`): parses only the hardware segment (between the 1st and 2nd `#`, never the instance segment) into `UsbIf { vid, pid }` (`vid_045e&pid_0b12`, `vid&0002045e_pid&02e0`, `vid&02045e_pid&0b13`), `BluetoothSig(u16)` (source `0001`/`01`), or `Unknown`.
- `present_products` / `products_in`: extracts present USB-IF VID:PIDs from the NUL-separated interface list text alone.

## Bluetooth Cache

`crates/win/src/system/bluetooth.rs` reads local cached Windows PnP devnode properties without opening Bluetooth handles or initiating inquiries. Instance IDs (which can contain radio MAC addresses) are used only in-place during scanning and never retained in observations or diagnostics.

- Uses `CM_Get_Device_ID_ListW` unfiltered (`CM_GETIDLIST_FILTER_NONE`, avoiding service filters that can create devnodes) and locates nodes with `CM_LOCATE_DEVNODE_NORMAL` (currently present in the device tree) vs `CM_LOCATE_DEVNODE_PHANTOM` (installed but absent, for cached metadata). Per-devnode Configuration Manager errors inside `read_node` / `collect_groups` skip only the failing devnode and mark the `Scan` as `incomplete` (`scan_with_status`), so `Source::reconcile_scan` emits healthy observations while preserving uncertain active peers and scheduling a retry instead of falsely emitting `SystemGone` (while `instance_ids` failures still fail the scan).
- Reads `DEVPKEY_Device_ContainerId`, friendly name (skipping fallback raw-address names), `DEVPKEY_Bluetooth_ClassOfDevice`, `IsConnected` (checked only on the peer `DEV_` node because HOGP service nodes remain present when a pad is off), and the cached battery percentage key (`{104EA319-6EE2-4701-BD47-8DDBF425BBE5}`, pid 2).
- **Phantom vs. present folding**: a present devnode's battery always beats a phantom devnode's frozen value (e.g., an old pairing's HFP node lingering in the same container); between nodes of equal presence, the lower value wins.
- **BLE device kind**: BLE peers lack Class of Device, so `hid_node_usages` inspects `HardwareIds` (`UP:xxxx_U:yyyy`) and `MatchingDeviceId` on HID devnodes sharing the container (Generic Desktop usages `4`/`5` = controller, `2` = mouse, `6` = keyboard; game wins, mouse+keyboard fails closed to `None` -> `Other`).
- **Coalesced connect follow-ups**: schedules scans at 4 s and 15 s (`CONNECT_SETTLE_MS`, since BLE levels settle ~8 s after connect) on radio link events, never periodically while idle. Retries a failed scan once until a scan succeeds while idle.

## Xbox Controllers

`crates/win/src/system/xbox.rs` reads USB-cabled and Xbox Wireless Adapter controllers from local driver state via `Windows.Gaming.Input` (`RawGameController` / `Gamepad::TryGetBatteryReport`) with `XInput` as fallback. It sends nothing to any controller (no rumble, no `XInputSetState`, no GIP writes, no GameInput).

- **Excluding Bluetooth pads**: over Bluetooth, WGI reports a placeholder lowest bucket and XInput reports disconnected. `xbox.rs` parses cached HID interface paths (`HidProducts` via `non_usb_products`) and excludes any Microsoft product appearing on a non-USB HID path, carrying Microsoft's Bluetooth SIG company ID (`0x0006`), or failing to parse when its hardware segment mentions Microsoft's VID or its devnode lists `HID_DEVICE_SYSTEM_GAME` (failing closed on unreadable compatible IDs).
- **Quantization & provider lock**: only trusts documented WGI 100/70/40/10% buckets. Once WGI produces a valid bucket for an identified pad, XInput is never consulted again. XInput checks `XInputGetState` first and reads only `BATTERY_DEVTYPE_GAMEPAD` (ignoring adapter headset echoes), and maps slots only when every gamepad eligible for an XInput slot is an identified pad.
- **Stable keys**: hashes non-empty `NonRoamableId` with fixed 64-bit FNV-1a into `pad:wgi:<16 hex>` (never storing the raw opaque ID); falls back to per-session `pad:wgi:<counter>` if absent or duplicated across two objects.
- **Grace hiding**: pairs replugged WGI objects (same name/transport) or WGI-replacing-XInput rows 1-to-1 with departed rows in grace so duplicates do not linger.
- Polls local driver state every 30 s only while a controller is present (or retrying a failed initial list).

## Controller Handover

`crates/win/src/system/handover.rs` deduplicates rows when an Xbox controller switches between Bluetooth (`bt:`) and a USB cable (`pad:`), which share no container ID, PID, or address.

- Pairs a controller row of one family departing and one of the other family arriving within `WINDOW_MS` (15 s, covering ~6 s Bluetooth reconnect plus the 4 s connect follow-up).
- Pairing is 1-to-1: the departed row is hidden for the rest of its grace period; online rows are never hidden, non-controller rows never pair, and a departing row prunes its own recent arrival record so an already-unplugged device cannot later hide another family's departure.
- Purely operates on published snapshots without touching any device.
