# Device Catalog

All built-in device definitions live in TOML files under `crates/core/catalog/` and are embedded and parsed by `crates/core/src/catalog.rs` (`BUILTIN_FILES`, `Catalog::builtin`). Every catalog file is strictly data with zero `#` comments; protocol notes and evidence links belong here and in each entry's `source` field.

## Entry Schema

Each `[[device]]` row declares:

- `name`: Display name shown in the UI; overrides any name reported by the device itself.
- `vid`: USB vendor ID (`u16`).
- `pids` and/or `wpids`: Every entry requires at least one ID (`CatalogError::NoIds`). USB `pids` and wireless `wpids` are separate namespaces:
  - `pids`: Direct USB product IDs (the device itself on cable, or a dedicated single-device dongle/base station).
  - `wpids`: Wireless product IDs reported by a receiver for a paired slot; a receiver's own USB PID never identifies paired devices.
- `kind`: `mouse`, `keyboard`, `headset`, `speaker`, `controller`, or `other`.
- `engine`: Protocol engine (`hidpp`, `steelseries`, `steelseries-mouse`, `hyperx`, `hyperx-legacy`, `rapoo`, `sonix`, `corsair-void`, `corsair-bragi`, `compx17`, `sony-headset`, `evision1a`).
- `status`: `hardware-tested`, `source-verified`, or `community-tested`. `generic` is rejected in catalog files (`parse_status`) because it is runtime-only for uncataloged family matches.
- `source`: Mandatory non-empty verification evidence (`CatalogError::EmptySource`).
- `receive` / `send`: Optional `CollectionSelector` tables (`usage_page`, `usage`, `interface`, `input_len`, `output_len`, `feature_len`, `product`). All specified fields must match the same HID top-level collection. `product` is an ASCII case-insensitive substring of the OS-cached PnP product name (never a HID string request).
- Engine-specific fields:
  - `quirks`: `voltage_curve` (named curve in `crates/core/src/engines/hidpp/curves.rs`), `query_wakes` (query wakes device, so only observed activity justifies one), `no_in_use_push` (reports battery only at power on/off, so read on observed audio activity with a 5-minute floor and 10-minute default).
  - `rapoo`: `RapooConfig` input status format (`RapooReport`) and optional known wired PID (`wired_pid`).
  - `steelseries`: `SteelseriesReport` layout, battery scale, and report ID.
  - `hyperx`: `HyperxReport` exact control report format.
  - `compx17`: `Compx17Config` optional `wired_pids` list distinguishing USB cable PIDs (`Via::Usb`) from wireless receiver PIDs (`Via::Receiver`).
  - `sony`: `SonyHeadsetReport` protocol variant (`pulse3d` passive `0xB0`, `inzone` report-`0x02` vendor HCI).
  - `evision`: `EvisionConfig` with `form` (`vgn` `04 00 00 1A 06`, `atk` `04 01 00 1A 00`) and `wired_pids` for USB-cable transport detection.
  - `steelseries_mouse`: `SteelseriesMouseReport` transport and encoding (`steps-receiver`, `steps-cable`, `gen2-receiver`, `gen2-cable`).
  - `hyperx_legacy`: `HyperxLegacyReport` protocol variant (`hp-06ffbb`, `ngenuity2-receiver`, `ngenuity2-cable`).
  - `corsair_bragi`: `CorsairBragiMode` transport and Bragi route (`receiver-slot1`, `cable-direct`, `cable-slot1`).

`[[family]]` entries grant engine coverage for all devices of a vendor (`vid`) without a specific `[[device]]` entry (currently Logitech HID++ only). Unit tests (`builtin_catalog_parses_and_resolves_owner_devices`, `builtin_catalog_invariants_hold`) validate that every `quirks.voltage_curve` resolves via `curves::curve_by_name`, every engine entry supplies its required config and `send`/`receive` selectors (without unrelated engine configs or Generic Desktop mouse/keyboard selectors), and every `community-tested` entry links to a report URL.

## Per-Vendor Catalog Notes

### Logitech (`crates/core/catalog/logitech.toml`)

- Vendor ID `0x046D`. Devices without an entry are covered by the `[[family]]` HID++ entry.
- Direct dongles (such as the PRO X Wireless headset `046D:0ABA`, `hardware-tested`, `046D:0AAA`, and `source-verified` wireless HID++ headsets `G933`, `G935`, `G533`, `G535`, and `G733`) match via `pids`.
- Receiver-paired devices (such as PRO X Superlight `wpids = [0x4093]` on a C547 receiver, plus its direct cable PID `0xC094`) match behind a receiver exclusively via the `wpid` reported in the receiver's `0x41` notification; without a `wpid`, the device falls back to the vendor family entry.
- `no_in_use_push = true` on PRO X Wireless (`046D:0ABA`, `046D:0AAA`) enables audio-gated reads while sound is actively playing (10-minute default, 5-minute minimum floor).

### SteelSeries (`crates/core/catalog/steelseries.toml`)

- Exact USB PID/protocol rows only; there is no SteelSeries vendor family fallback.
- `send` also receives `B0` battery replies on the same collection.
- `receive` selects the separate input-only event collection even when that collection advertises an output capability.
- Windows `HIDP_CAPS` lengths include the leading report ID byte even for unnumbered reports.

### HyperX (`crates/core/catalog/hyperx.toml`)

- One vendor collection carries both reads and output. Lengths are Windows HID widths including the numbered report ID; do not substitute alternate widths or writes.
- Key external capture references for cataloged rows:
  - `03F0:05B7` / `03F0:0C9D` / `03F0:0FCC` (Cloud III Wireless / Cloud II Core): Windows `05B7` event capture in HyperBatteryMonitor `#13`; Windows `0FCC` selector/exchange in HaloBattery `#435`/`#436`.
  - `03F0:0995` (Cloud II Core Wireless): NGENUITY capture and analysis in HaloBattery `#155`/`#177`.
  - `03F0:098D` (Cloud Alpha Wireless): Interleaved `25` push and query replies in HyperHeadset `#26`; Windows caps in HaloBattery `#220`/`#318`.
  - `03F0:08BE` (Cloud Alpha 2 Wireless, `universal-link-probe`): Windows HID descriptor/captures in HaloBattery `#26`; `FB 0A` link events in HeadsetControl; `52 01` link query in HeadsetAutoSwitch `src/Alpha2Monitor.cs:15,20,104,155-156`.
  - `03F0:0F98` (Pulsefire Haste 2 Wireless, `universal`): NGENUITY USB capture and HID descriptor in `ngenuity-linux-cli`; native Windows collection in `lares` PR `#85`.
  - `03F0:06BE` / `03F0:02CC` (Cloud III S Wireless, `ngenuity3`): NGENUITY-3 `0C 02 03` GET / `0D 02 03` push protocol on `01C0:0001` in HyperHeadset `src/devices/cloud_iii_s_wireless.rs:9,31-44,77` and HyperBatteryMonitor `Devices/Cloud3SAlternateReceiverDevice.cs:5-31,91-155`.

### Pulsar (`crates/core/catalog/pulsar.toml`)

- SONiX control uses `MI_03` / `FFFF:0001` (64 wire bytes plus Windows' report ID slot = 65 bytes).
- Fusion2 events use `MI_01` / Input Report ID `05`. Because no fixed Windows RX usage or length is published, the engine inspects cached HID descriptor capabilities (`Collection::input_report_05`) for Report ID `05`.
- Cable PIDs and other `3710` protocols are intentionally not admitted.

### Rapoo (`crates/core/catalog/rapoo.toml`)

- Rapoo VT interrupt input only; no vendor family fallback and no command selectors (strictly read-only passive listening).
- For `CH584` entries, Rapoo A HUB identifies the input handler and collection without a fixed descriptor input width; the status body requires eight payload bytes.

### Corsair (`crates/core/catalog/corsair.toml`)

- Legacy Void / Void Pro / Void Elite Wireless and HS70 / HS70 Pro Wireless dongles (`0x1B1C`, `engine = "corsair-void"`), selecting vendor collection `FFC5:0001` on interface 3 (`send` carries both `[0xC9, 0x64]` output probes and `0x64` input pushes).

### Compx 17-byte (`crates/core/catalog/compx.toml`)

- Compx/Kysona 17-byte wireless gaming mice (`engine = "compx17"`), selecting `interface = 1`, `FF02:0002`, 17-byte input/output report `0x08` across Pulsar (`3554` and `3710`), Kysona (`3554`), VXE/ATK (`3554`, `373B`), LAMZU (`3554`), Hitscan (`3770`), Redragon (`3554`), Scyrox (`3554`), and Cougar (`3554`).

### Sony (`crates/core/catalog/sony.toml`)

- Sony PULSE 3D (`054C:0D5E`, passive `receive` on interface 3 `FF01:0020`, `sony = "pulse3d"`) and Sony INZONE H5 / H9 II (`054C:0EBF` / `054C:0FA8`, interface 5 `FF04:0001`, `sony = "inzone"`).

### Evision (`crates/core/catalog/evision.toml`)

- Evision/Weisheng `1A` wireless keyboards (`engine = "evision1a"`) on `FF1C:0092` (64-byte report `0x04`): VGN S87 (`373B:1028/1029`), ATK Z87 (`373B:1012/1013`), and product-gated `320F:5088/5055` models (ATK V75X, VGN V98Pro, S99, N75 Pro, VXE75).

### SteelSeries Mice (`crates/core/catalog/steelseries_mice.toml`)

- SteelSeries wireless mice (`0x1038`, `engine = "steelseries-mouse"`) on interface 3 `FFC0:0001` (with optional passive interface 4 `FFC1:0001` event collection on Aerox 3 Wireless): Aerox 3/5/9 Wireless and editions, Aerox 3 Wireless Gen 2, Prime Wireless, and Prime Mini Wireless (separate receiver `00 D2` and cable `00 92` PID entries).

### HyperX Legacy (`crates/core/catalog/hyperx_legacy.toml`)

- HP `06 FF BB` wireless headsets (`03F0:0696/018B` Cloud II Wireless HP on `FF90:0303` interface 0, `03F0:0D93` Cloud Stinger 2 Wireless on `FF90:0303` interface 3), and NGENUITY2 legacy wireless mice (`0951:16E1` Pulsefire Dart receiver and `03F0:028E/048E` Pulsefire Haste Wireless on `FF00:0001` interface 2; `0951:16E2` Pulsefire Dart cable on `FF13:0001` interface 1; `engine = "hyperx-legacy"`).

### Corsair Bragi (`crates/core/catalog/corsair_bragi.toml`)

- Corsair Bragi wireless headsets (`0x1B1C`, `engine = "corsair-bragi"`) on `FF42:0001` (64-byte reports `0x02` out / `0x01` in): Virtuoso RGB Wireless XT (`0A64`/`0A62`), Virtuoso RGB Wireless SE (`0A3E`/`0A3D`/`0A40`), HS80 RGB Wireless (`0A6B`/`0A69`) on interface 3, and Void Wireless V2 (`2A08`), Virtuoso MAX (`2A02`), HS80 MAX (`0A97`) on interface 4.
