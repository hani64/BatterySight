# Logitech HID++ Protocol

Implemented in `crates/core/src/engines/hidpp/` (`mod.rs`, `frame.rs`, `discovery.rs`, `battery.rs`, `curves.rs`, `engine.rs`).

## Framing and Software IDs

`crates/core/src/engines/hidpp/frame.rs` builds and classifies HID++ 1.0 and 2.0 frames.

- **Report IDs and sizes** (from Linux `drivers/hid/hid-logitech-hidpp.c`):
  - `SHORT` (`0x10`): 7-byte report (`REPORT_ID_HIDPP_SHORT`).
  - `LONG` (`0x11`): 20-byte report (`REPORT_ID_HIDPP_LONG`).
  - `HIDPP10_ERROR` (`0x8F`): HID++ 1.0 error sub-ID.
  - `HIDPP20_ERROR` (`0xFF`): HID++ 2.0 error feature index.
  - `FIRST_REGISTER_SUB_ID` (`0x80`): sub-IDs `>= 0x80` are reserved for register accesses and errors.
- **Wire layout**: `[report_id, device_index, sub_id | feature_index, address | (function << 4) | software_id, params...]`.
- **Software IDs (`SW_ID`, `SW_IDS`, `next_sw_id`, `feature_sw_id`)**:
  - HID++ 2.0 devices echo the requester's 4-bit software ID in byte 3's low nibble.
  - Notifications use `0x0`, and other HID++ clients on the same machine (observed on PRO X Wireless dongle using `0xF`) share the Windows HID stream because Windows delivers every report to every reader.
  - BatterySight rotates through `SW_IDS = [0xB, 0xC, 0xD, 0xE]` per device index whenever a request times out (`give_up_request`), skipping any ID observed on another program's replies (`foreign_ids`) and never reusing the immediately abandoned ID (`abandoned_ids`). This prevents late replies (e.g., to a Root `getFeature` whose reply carries no feature ID) from answering a later request.
  - HID++ 1.0 register requests and notifications carry no software ID (`0x0D` notification byte 3 is battery percent, not an ID).
- **Reply matching (`Reply`, `ReplyAddress`, `match_fap`, `match_fap_as`, `match_register`)**:
  - Receivers and their slots must reply with the exact requested device index (`ReplyAddress::Exact`).
  - Direct devices addressed as `0xFF` may reply as `0xFF` or `0x00` (`ReplyAddress::Direct`, matching Solaar `base.py`).
  - HID++ 1.0 devices answer a 2.0 protocol ping with `0x8F` `ERR_INVALID_SUB_ID` (`0x01`), signaling HID++ 1.0 fallback.

## Discovery and Requests

`crates/core/src/engines/hidpp/discovery.rs` defines the stateless per-index discovery sequence (`Step`, `Found`, `Outcome`, `request`, `advance`) and write-rule allow-list (`WRITE_RULES`).

- **HID++ 1.0 registers and flags** (Solaar `hidpp10_constants.py`, `receiver.py`):
  - Register `0x00`: notification flags. Receiver adds `NotificationFlag.WIRELESS` (`0x000100`, byte 1 bit 0) while preserving all other bits; HID++ 1.0 devices add `NotificationFlag.BATTERY_STATUS` (`0x100000`, byte 0 bit 4).
  - Register `0x02` (`RECEIVER_CONNECTION`): writing `0x02` asks the receiver to emit one `0x41` link notification per paired slot.
- **HID++ 1.0 error codes**:
  - `0x04` (`ERR_CONNECT_FAIL`): link down.
  - `0x08` (`ERR_UNKNOWN_DEVICE`): slot empty or paired device asleep/off (an idle Superlight behind a LIGHTSPEED receiver returns `0x08`). Marks a known device asleep; actual unpairing arrives via `0x40`/`0x02`.
  - `0x09` (`ERR_RESOURCE`): device busy or asleep.
- **HID++ 2.0 feature probe order (`FEATURES`)**:
  1. `0x0005` (device name and type: fn 0 length, fn 1 name chunks, fn 2 `DeviceKind`).
  2. `0x0003` (firmware/device info: fn 0 unit ID in bytes `1..5`).
  3. Battery features in preference order (first non-zero feature index wins; duplicate index assignments are rejected):
     - `0x1004` unified battery (fn 1 get status)
     - `0x1000` battery level status (fn 0)
     - `0x1001` battery voltage (fn 0)
     - `0x1F20` ADC measurement for headsets (fn 0)
- **HID++ 1.0 fallback**: enables register `0x00` battery flag, then tries register `0x0D` (battery mileage) and falls back to register `0x07` (battery status) if `0x0D` is unsupported.
- **`WRITE_RULES`**: strictly admits only the exact calls emitted by `request` and `Decoder::read` (Root ping/getFeature, `0x0005`, `0x0003`, battery reads, and HID++ 1.0 notification-flag reads/writes).

## Battery Decoders

`crates/core/src/engines/hidpp/battery.rs` decodes replies and broadcasts into `Reading`:

- **`decode_1004`** (Unified Battery `0x1004`, Linux `hidpp20_unifiedbattery_map_status`/`level`): `p[0]` percent (`>100` ignored), `p[1]` coarse bitmask (bit 3 Full, bit 2 Good, bit 1 Low, bit 0 Critical; highest set bit wins), `p[2]` charging status.
- **`decode_1000`** (Battery Level Status `0x1000`, Linux `hidpp20_batterylevel_map_status_capacity`): `p[0]` percent (`>100` yields no level), `p[2]` status.
- **`decode_1001`** (Battery Voltage `0x1001`, Linux `hidpp20_battery_map_status_voltage`): big-endian mV in `p[0..2]`, flags in `p[2]`, mapped through `VoltageCurve::SolaarLiIon` (`SOLAAR_LIION`).
- **`decode_1f20`** (ADC Measurement `0x1F20`, Linux `hidpp20_map_adc_measurement_1f20`): big-endian mV in `p[0..2]`, flags in `p[2]`. Flags other than `0x01`/`0x03`/`0x07` indicate headset off/out of range (`0 mV`, flags `0x00` observed when PRO X Wireless is switched off), ending active `ChargeTrack`. Only a full payload with unknown flags signals off; truncated payloads are ignored.
- **`decode_reg_0d`** (HID++ 1.0 register `0x0D`, Linux `hidpp10_battery_mileage_map_status` / Solaar `parse_battery_status`): `p[0]` percent (`>100` ignored), status in `p[2] >> 6`. Takes `frame[4..]` for register replies and `frame[3..]` for notifications. **Unverified caveat:** Linux `hid-logitech-hidpp` and Solaar disagree on the `0x0D` notification byte offset; BatterySight currently follows Solaar (`frame[3..]`), which has not yet been confirmed on real `0x0D` hardware.
- **`decode_reg_07`** (HID++ 1.0 register `0x07`, Linux `hidpp10_battery_status_map_level`/`status`): `p[0]` level `1..=7`, `p[1]` status.

## Voltage and Charging Curves

`crates/core/src/engines/hidpp/curves.rs` converts millivolts to whole percent (linear interpolation, floored):

- `VoltageCurve::SolaarLiIon` (`SOLAAR_LIION`): Solaar `hidpp20.py` `estimate_battery_level_percentage` (for `0x1001`).
- `VoltageCurve::HeadsetControlG633` (`HEADSETCONTROL_G633`, `"headsetcontrol-g633"` quirk): HeadsetControl `logitech_calibrations.hpp` `LOGITECH_G633` (default for `0x1F20`, used by G933, G935, and G733).
- `VoltageCurve::HeadsetControlG533` (`HEADSETCONTROL_G533`, `"headsetcontrol-g533"` quirk): HeadsetControl `logitech_calibrations.hpp` `LOGITECH_G533` (for G533 `046D:0A66`).
- `VoltageCurve::HeadsetControlG535` (`HEADSETCONTROL_G535`, `"headsetcontrol-g535"` quirk): HeadsetControl `logitech_calibrations.hpp` `LOGITECH_G535` (for G535 `046D:0AC4`).
- `VoltageCurve::ProXWirelessGhub` (`PRO_X_WIRELESS_GHUB`, `"pro-x-wireless-ghub"` quirk): G HUB `pro_headset/pro_x_wireless_headset_battery.xml` discharge table plus `<charging format="charging_topping">` constant-current ascending (`PRO_X_WIRELESS_GHUB_ASCENDING`) and constant-voltage descending (`PRO_X_WIRELESS_GHUB_DESCENDING`) tables (volts × 1000, SoC × 100 floored).
- **`ChargeTrack`** models G HUB's charging continuity:
  - Peak region starts 20 mV below the ascending top (`4275 mV`); a `10 mV` (`topping_fall_mv`) drop from a peak in that region transitions from ascending to descending (topping) while filtering reading noise.
  - While charging, reported percent never drops below the pre-charge non-charging floor or earlier readings of the same charge.
  - A charging reading below the descending table after a peak starts a new charge (missed unplug).
  - After unplugging, elevated post-charge voltage is capped at the last charge's level until a discharge reading settles down to or below it.
  - `ChargeTrack::reset` clears active charge state when the device turns off or stops answering while preserving the pre-charge floor.

## Engine State Machine

`crates/core/src/engines/hidpp/engine.rs` implements `HidppEngine` (one engine per HID group):

- **Collection matching**: Vendor page `0xFF00` usage `1` (short 7 B) / usage `2` (long 20 B) or Logitech G headset `0xFF43` usage `0x0202` (long 20 B). Short wins over long when both exist.
- **Timeouts & delays**:
  - `RECEIVER_TIMEOUT_MS` (`1_000` ms, matching Solaar `0.9 s`).
  - `DEVICE_TIMEOUT_MS` (`4_000` ms, matching Solaar `4 s`; idle Superlight replies observed at 443–1288 ms).
  - `ACTIVITY_GAP_MS` (`300_000` ms / 5 min) floor for `no_in_use_push` devices (headsets drop ~1% per ~8 min of use).
  - `REDISCOVERY_DELAYS_MS` (`[2_000, 10_000, 60_000]` ms) for direct groups whose discovery was cut short (e.g. a freshly plugged PRO X dongle contending with another HID++ client). A walk completing with no battery feature settles permanently (`settled`).
- **Receiver flow**: `is_receiver` recognizes Logitech receivers by either a `"Receiver"` product string or a `0xC500..=0xC5FF` USB PID (handling generic `"USB Input Device"` strings). On `Arrival`, reads/enables register `0x00` wireless notifications, writes register `0x02 = 0x02` to trigger `0x41` per paired slot, and falls back to pinging slots `1..=6` if refused or silent.
  - `0x41` (`LINK_NOTIFICATION`, DJ pairing/link notification): `flags & 0x40` (`LINK_LOST`) indicates link lost (`Asleep`); bytes `5..7` carry little-endian `wpid` (`0` if absent).
  - `0x40` (`CONNECT_DISCONNECT`) with address `0x02` (`UNPAIRED`): device unpaired (`forget` / `Action::Unregister`).
  - Late replies (`abandoned_pings`, `abandoned_lookups`, cap `ABANDONED_LOOKUPS`): an answered ping or exact matching discovery lookup arriving after timeout triggers at most one rediscovery (`late_used`, re-armed by `0x41`, `forget`, or successful discovery).
- **Direct device flow**: Pings `0xFF` (`DIRECT`); if a direct device discovers its battery feature (`0x1F20`) but the first battery read returns `Err20(0x05)` or times out (headset off while dongle is plugged in), it registers `Presence::Asleep` without a level.
- **Device identity**: Uses the 4-byte unit ID from `0x0003` when present and not the `0xFFFFFFFF` placeholder (PRO X dongle reports `0xFFFFFFFF`); otherwise falls back to `logi:<pid>:<index>`, which `Hub::claim` disambiguates with `#2`, `#3` when identical dongles coexist.
- **HID++ 1.0 reconnect**: Re-enables the battery notification flag on register `0x00` on every link-up before reading (HID++ 1.0 devices lose the flag across power cycles).
- **Silent read retries**: On a receiver slot, silence on a known device's battery read is treated as a lost reply and retried once if the current grant still has time (`Connected` 10 s grants allow one retry; `Resume`/`RefreshNow` 3 s grants have expired). On a direct device, silence marks it asleep.
