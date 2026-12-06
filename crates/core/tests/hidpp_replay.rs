use batterysight_core::catalog::Catalog;
use batterysight_core::hid::{
    Collection, CollectionId, GroupId, HidGroup, ReportKind, ReportOrigin,
};
use batterysight_core::hub::{Hub, HubInput, HubOutput};
use batterysight_core::model::{
    Charge, CoarseLevel, DeviceKind, Level, Presence, Source, Verification, Via,
};
use batterysight_core::scheduler::Policy;

const CATALOG: &str = r#"
[[family]]
engine = "hidpp"
vid = 0x046D
status = "source-verified"
source = "test"

[[device]]
name = "PRO X Wireless Gaming Headset"
vid = 0x046D
pids = [0x0ABA]
kind = "headset"
engine = "hidpp"
status = "source-verified"
source = "test"
quirks = { voltage_curve = "pro-x-wireless-ghub" }

[[device]]
name = "PRO X Superlight"
vid = 0x046D
pids = [0xC094]
wpids = [0x4093]
kind = "mouse"
engine = "hidpp"
status = "hardware-tested"
source = "test"
"#;

const SHORT: CollectionId = CollectionId(1);
const LONG: CollectionId = CollectionId(2);

enum Entry {
    In(CollectionId, Vec<u8>),
    Out(CollectionId, Vec<u8>),

    Wait(u64),

    Resume,
}

fn parse(name: &str, text: &str) -> Vec<(usize, Entry)> {
    let mut entries = Vec::new();
    for (n, raw) in text.lines().enumerate() {
        let line = raw.split('#').next().unwrap_or_default().trim();
        if line.is_empty() {
            continue;
        }
        if let Some(ms) = line.strip_prefix("@t+") {
            let ms = ms
                .parse()
                .unwrap_or_else(|_| panic!("{name}:{}: bad wait {ms:?}", n + 1));
            entries.push((n + 1, Entry::Wait(ms)));
            continue;
        }
        if line == "resume" {
            entries.push((n + 1, Entry::Resume));
            continue;
        }
        let mut words = line.split_whitespace();
        let dir = words.next();
        let (collection, len) = match words.next() {
            Some("short") => (SHORT, 7),
            Some("long") => (LONG, 20),
            other => panic!("{name}:{}: bad role {other:?}", n + 1),
        };
        let mut bytes: Vec<u8> = words
            .map(|w| u8::from_str_radix(w, 16).unwrap_or_else(|_| panic!("{name}:{}: {w}", n + 1)))
            .collect();
        assert!(bytes.len() <= len, "{name}:{}: frame too long", n + 1);
        bytes.resize(len, 0);
        let entry = match dir {
            Some("in") => Entry::In(collection, bytes),
            Some("out") => Entry::Out(collection, bytes),
            other => panic!("{name}:{}: bad direction {other:?}", n + 1),
        };
        entries.push((n + 1, entry));
    }
    entries
}

fn collection(
    id: CollectionId,
    usage_page: u16,
    usage: u16,
    len: u16,
    pid: u16,
    product: &str,
) -> Collection {
    Collection {
        id,
        vid: 0x046D,
        pid,
        usage_page,
        usage,
        interface: None,
        input_len: len,
        input_report_05: None,
        output_len: len,
        feature_len: 0,
        product: product.into(),
    }
}

fn receiver() -> HidGroup {
    HidGroup {
        id: GroupId(7),
        collections: vec![
            collection(SHORT, 0xFF00, 0x0001, 7, 0xC547, "USB Receiver"),
            collection(LONG, 0xFF00, 0x0002, 20, 0xC547, "USB Receiver"),
        ],
    }
}

fn headset() -> HidGroup {
    HidGroup {
        id: GroupId(8),
        collections: vec![collection(
            LONG,
            0xFF43,
            0x0202,
            20,
            0x0ABA,
            "PRO X Wireless Gaming Headset",
        )],
    }
}

struct Expect {
    key: &'static str,
    name: &'static str,
    kind: DeviceKind,
    via: Via,
    level: Level,
    millivolts: Option<u16>,
    charge: Charge,
    presence: Presence,
}

fn replay(name: &str, text: &str, group: HidGroup) -> Hub {
    let entries = parse(name, text);
    let mut hub = Hub::new(Catalog::parse(CATALOG).unwrap(), Policy::default());
    let mut now = 0;
    let mut sent = sends(hub.handle(HubInput::GroupArrived(group), now));
    let mut expected = Vec::new();
    for (line, entry) in entries {
        let input = match entry {
            Entry::Out(collection, bytes) => {
                expected.push((collection, bytes));
                continue;
            }
            Entry::In(collection, bytes) => {
                now += 1;
                HubInput::Report {
                    collection,
                    origin: ReportOrigin::Input,
                    bytes,
                }
            }
            Entry::Wait(ms) => {
                now += ms;
                HubInput::Tick
            }
            Entry::Resume => {
                now += 1;
                HubInput::Resume
            }
        };
        assert_eq!(sent, expected, "{name}: writes before line {line}");
        sent.extend(sends(hub.handle(input, now)));
    }
    assert_eq!(sent, expected, "{name}: writes at end of transcript");
    hub
}

fn sends(out: Vec<HubOutput>) -> Vec<(CollectionId, Vec<u8>)> {
    out.into_iter()
        .filter_map(|o| match o {
            HubOutput::Send {
                collection,
                kind: ReportKind::Output,
                bytes,
                deadline: None,
                set_id: None,
            } => Some((collection, bytes)),
            HubOutput::Send { kind, .. } => panic!("unexpected HID++ operation: {kind:?}"),
            HubOutput::WriteRefused {
                kind,
                collection,
                reason,
            } => panic!("unexpected HID++ refusal: {kind:?} {collection:?} {reason:?}"),
            HubOutput::StateChanged | HubOutput::DiscoveryFailed { .. } => None,
        })
        .collect()
}

fn check(hub: &Hub, name: &str, want: &Expect) {
    let snap = hub.snapshot();
    assert_eq!(snap.len(), 1, "{name}: {snap:?}");
    let s = &snap[0];
    assert_eq!(s.key.0, want.key, "{name}");
    assert_eq!(s.name, want.name, "{name}");
    assert_eq!(s.kind, want.kind, "{name}");
    assert_eq!(s.via, want.via, "{name}");
    assert_eq!(s.level, Some(want.level), "{name}");
    assert_eq!(s.millivolts, want.millivolts, "{name}");
    assert_eq!(s.charge, want.charge, "{name}");
    assert_eq!(s.presence, want.presence, "{name}");
}

fn until(text: &str, marker: &str) -> String {
    let end = text
        .find(marker)
        .unwrap_or_else(|| panic!("no {marker:?} in fixture"));
    let end = text[end..].find('\n').map_or(text.len(), |n| end + n + 1);
    text[..end].to_owned()
}

#[test]
fn receiver_mouse_discovery() {
    let name = "receiver_mouse_discovery.txt";
    let hub = replay(
        name,
        include_str!("fixtures/hidpp/receiver_mouse_discovery.txt"),
        receiver(),
    );
    check(
        &hub,
        name,
        &Expect {
            key: "logi:unit:1A2B3C4D",
            name: "PRO X Superlight",
            kind: DeviceKind::Mouse,
            via: Via::Receiver,
            level: Level::Percent(78),
            millivolts: None,
            charge: Charge::Discharging,
            presence: Presence::Online,
        },
    );
}

#[test]
fn builtin_logitech_headsets_resolve_with_source_verified_metadata() {
    let cat = Catalog::builtin();
    for (pid, expected_name) in [
        (0x0A5B, "G933 Artemis Spectrum"),
        (0x0A87, "G935 Wireless Gaming Headset"),
        (0x0A66, "G533 Wireless Gaming Headset"),
        (0x0AC4, "G535 LIGHTSPEED Wireless Gaming Headset"),
        (0x0AB5, "G733 LIGHTSPEED Wireless Gaming Headset"),
        (0x0AFE, "G733 LIGHTSPEED Wireless Gaming Headset"),
        (0x0B1F, "G733 LIGHTSPEED Wireless Gaming Headset"),
        (0x0AFB, "Logitech G PRO Series"),
        (0x0AFC, "Logitech G PRO Series"),
    ] {
        let entry = cat
            .devices()
            .iter()
            .find(|d| d.vid == 0x046D && d.pids.contains(&pid))
            .unwrap_or_else(|| panic!("missing catalog entry for 046D:{pid:04X}"));
        assert_eq!(entry.name, expected_name);
        assert_eq!(entry.kind, DeviceKind::Headset);
        assert_eq!(entry.status, Verification::SourceVerified);
    }
}

#[test]
fn builtin_headset_curves_apply_via_catalog_replay() {
    for (pid, name, mv, want_pct) in [
        (0x0A66u16, "G533 Wireless Gaming Headset", 3850u16, 50u8),
        (
            0x0AC4u16,
            "G535 LIGHTSPEED Wireless Gaming Headset",
            3817u16,
            50u8,
        ),
        (0x0AFBu16, "Logitech G PRO Series", 3830u16, 50u8),
    ] {
        let [hi, lo] = mv.to_be_bytes();
        let transcript = format!(
            "\
out long 11 FF 00 1B 00 00 5A
in  long 11 FF 00 1B 04 02 5A
out long 11 FF 00 0B 00 05
in  long 11 FF 00 0B 00 00 00
out long 11 FF 00 0B 00 03
in  long 11 FF 00 0B 00 00 00
out long 11 FF 00 0B 10 04
in  long 11 FF 00 0B 00 00 00
out long 11 FF 00 0B 10 00
in  long 11 FF 00 0B 00 00 00
out long 11 FF 00 0B 10 01
in  long 11 FF 00 0B 00 00 00
out long 11 FF 00 0B 1F 20
in  long 11 FF 00 0B 06 00 04
out long 11 FF 06 0B
in  long 11 FF 06 0B {hi:02X} {lo:02X} 01
"
        );
        let group = HidGroup {
            id: GroupId(8),
            collections: vec![collection(LONG, 0xFF43, 0x0202, 20, pid, name)],
        };
        let entries = parse(name, &transcript);
        let mut hub = Hub::new(Catalog::builtin(), Policy::default());
        let mut now = 0;
        let mut sent = sends(hub.handle(HubInput::GroupArrived(group), now));
        let mut expected = Vec::new();
        for (line, entry) in entries {
            let input = match entry {
                Entry::Out(col, bytes) => {
                    expected.push((col, bytes));
                    continue;
                }
                Entry::In(col, bytes) => {
                    now += 1;
                    HubInput::Report {
                        collection: col,
                        origin: ReportOrigin::Input,
                        bytes,
                    }
                }
                Entry::Wait(ms) => {
                    now += ms;
                    HubInput::Tick
                }
                Entry::Resume => {
                    now += 1;
                    HubInput::Resume
                }
            };
            assert_eq!(sent, expected, "{name}: writes before line {line}");
            sent.extend(sends(hub.handle(input, now)));
        }
        assert_eq!(sent, expected, "{name}: writes at end of transcript");
        let snap = hub.snapshot();
        assert_eq!(snap.len(), 1, "{name}: {snap:?}");
        assert_eq!(snap[0].name, name);
        assert_eq!(snap[0].kind, DeviceKind::Headset);
        assert_eq!(snap[0].millivolts, Some(mv));
        assert_eq!(snap[0].level, Some(Level::Percent(want_pct)), "{name}");
        assert_eq!(snap[0].charge, Charge::Discharging);
        assert_eq!(snap[0].presence, Presence::Online);
    }
}

#[test]
fn headset_long_only_discovery() {
    let name = "headset_long_only_discovery.txt";
    let hub = replay(
        name,
        include_str!("fixtures/hidpp/headset_long_only_discovery.txt"),
        headset(),
    );
    check(
        &hub,
        name,
        &Expect {
            key: "logi:0ABA:255",
            name: "PRO X Wireless Gaming Headset",
            kind: DeviceKind::Headset,
            via: Via::Usb,

            level: Level::Percent(68),
            millivolts: Some(3971),
            charge: Charge::Charging,
            presence: Presence::Online,
        },
    );
}

#[test]
fn receiver_hidpp10_discovery() {
    let name = "receiver_hidpp10_discovery.txt";
    let hub = replay(
        name,
        include_str!("fixtures/hidpp/receiver_hidpp10_discovery.txt"),
        receiver(),
    );
    check(
        &hub,
        name,
        &Expect {
            key: "logi:C547:1",
            name: "USB Receiver",
            kind: DeviceKind::Other,
            via: Via::Receiver,
            level: Level::Coarse(CoarseLevel::Low),
            millivolts: None,
            charge: Charge::Discharging,
            presence: Presence::Online,
        },
    );
}

#[test]
fn headset_off_at_start() {
    let name = "0aba-headset-off-at-start.txt";
    let hub = replay(
        name,
        include_str!("fixtures/hidpp/0aba-headset-off-at-start.txt"),
        headset(),
    );
    check(
        &hub,
        name,
        &Expect {
            key: "logi:0ABA:255",
            name: "PRO X Wireless Gaming Headset",
            kind: DeviceKind::Headset,
            via: Via::Usb,
            level: Level::Percent(68),
            millivolts: Some(3828),
            charge: Charge::Discharging,
            presence: Presence::Online,
        },
    );
}

fn c547_mouse() -> Expect {
    Expect {
        key: "logi:unit:1A2B3C4D",
        name: "PRO X Superlight",
        kind: DeviceKind::Mouse,
        via: Via::Receiver,
        level: Level::Percent(80),
        millivolts: None,
        charge: Charge::Discharging,
        presence: Presence::Online,
    }
}

#[test]
fn c547_slow_ping() {
    let name = "c547-slow-ping.txt";
    let hub = replay(
        name,
        include_str!("fixtures/hidpp/c547-slow-ping.txt"),
        receiver(),
    );
    check(&hub, name, &c547_mouse());
}

#[test]
fn c547_late_ping_reply() {
    let name = "c547-late-ping-reply.txt";
    let hub = replay(
        name,
        include_str!("fixtures/hidpp/c547-late-ping-reply.txt"),
        receiver(),
    );
    check(&hub, name, &c547_mouse());
}

#[test]
fn c547_late_lookup_reply() {
    let name = "c547-late-lookup-reply.txt";
    let hub = replay(
        name,
        include_str!("fixtures/hidpp/c547-late-lookup-reply.txt"),
        receiver(),
    );
    check(&hub, name, &c547_mouse());
}

#[test]
fn c547_late_ping_reply_ignores_other_reports() {
    let name = "c547-late-ping-reply-filtered.txt";
    let hub = replay(
        name,
        include_str!("fixtures/hidpp/c547-late-ping-reply-filtered.txt"),
        receiver(),
    );
    check(&hub, name, &c547_mouse());
}

fn superlight(level: u8, presence: Presence) -> Expect {
    Expect {
        key: "logi:unit:1A2B3C4D",
        name: "PRO X Superlight",
        kind: DeviceKind::Mouse,
        via: Via::Receiver,
        level: Level::Percent(level),
        millivolts: None,
        charge: Charge::Discharging,
        presence,
    }
}

fn pro_x_headset(level: u8, millivolts: u16, presence: Presence) -> Expect {
    Expect {
        key: "logi:0ABA:255",
        name: "PRO X Wireless Gaming Headset",
        kind: DeviceKind::Headset,
        via: Via::Usb,
        level: Level::Percent(level),
        millivolts: Some(millivolts),
        charge: Charge::Discharging,
        presence,
    }
}

#[test]
fn c547_superlight_arrival() {
    let name = "c547-superlight-arrival.txt";
    let hub = replay(
        name,
        include_str!("fixtures/hidpp/c547-superlight-arrival.txt"),
        receiver(),
    );
    check(&hub, name, &superlight(80, Presence::Online));
    assert_eq!(hub.snapshot()[0].verification, Verification::HardwareTested);
}

#[test]
fn c547_superlight_resume() {
    let name = "c547-superlight-resume.txt";
    let text = include_str!("fixtures/hidpp/c547-superlight-resume.txt");

    let hub = replay(name, &until(text, "# +2669.168 s"), receiver());
    check(&hub, name, &superlight(80, Presence::Asleep));
    let hub = replay(name, text, receiver());
    check(&hub, name, &superlight(79, Presence::Online));
}

#[test]
fn headset_arrival() {
    let name = "0aba-headset-arrival.txt";
    let text = include_str!("fixtures/hidpp/0aba-headset-arrival.txt");

    let hub = replay(name, &until(text, "# +45.038 s"), headset());
    check(&hub, name, &pro_x_headset(87, 3969, Presence::Online));

    let hub = replay(name, text, headset());
    check(&hub, name, &pro_x_headset(86, 3966, Presence::Asleep));
}

#[test]
fn headset_resume() {
    let name = "0aba-headset-resume.txt";
    let hub = replay(
        name,
        include_str!("fixtures/hidpp/0aba-headset-resume.txt"),
        headset(),
    );

    check(&hub, name, &pro_x_headset(83, 3938, Presence::Online));
}

#[test]
fn headset_stalled_discovery_is_retried() {
    let name = "0aba-headset-stalled-discovery.txt";
    let text = include_str!("fixtures/hidpp/0aba-headset-stalled-discovery.txt");

    let hub = replay(name, &until(text, "11 FF 06 00 0E B2 01"), headset());
    assert!(hub.snapshot().is_empty(), "{:?}", hub.snapshot());

    let hub = replay(name, text, headset());
    check(&hub, name, &pro_x_headset(51, 3762, Presence::Online));
}

#[test]
fn late_lookup_reply_is_not_taken_for_a_later_lookup() {
    let name = "0aba-headset-late-lookup-reply.txt";
    let text = include_str!("fixtures/hidpp/0aba-headset-late-lookup-reply.txt");
    let hub = replay(name, text, headset());
    check(&hub, name, &pro_x_headset(51, 3762, Presence::Online));
}

#[test]
fn receiver_1000_discovery_and_push() {
    let name = "receiver_1000_discovery.txt";
    let hub = replay(
        name,
        include_str!("fixtures/hidpp/receiver_1000_discovery.txt"),
        receiver(),
    );
    check(
        &hub,
        name,
        &Expect {
            key: "logi:unit:11223344",
            name: "USB Receiver",
            kind: DeviceKind::Other,
            via: Via::Receiver,
            level: Level::Percent(60),
            millivolts: None,
            charge: Charge::Charging,
            presence: Presence::Online,
        },
    );
}

#[test]
fn receiver_1001_voltage_discovery() {
    let name = "receiver_1001_discovery.txt";
    let hub = replay(
        name,
        include_str!("fixtures/hidpp/receiver_1001_discovery.txt"),
        receiver(),
    );
    check(
        &hub,
        name,
        &Expect {
            key: "logi:unit:55667788",
            name: "USB Receiver",
            kind: DeviceKind::Other,
            via: Via::Receiver,
            level: Level::Percent(70),
            millivolts: Some(3922),
            charge: Charge::Discharging,
            presence: Presence::Online,
        },
    );
}

#[test]
fn receiver_hidpp10_reg_0d_discovery_and_notification() {
    let name = "receiver_hidpp10_0d_discovery.txt";
    let hub = replay(
        name,
        include_str!("fixtures/hidpp/receiver_hidpp10_0d_discovery.txt"),
        receiver(),
    );
    check(
        &hub,
        name,
        &Expect {
            key: "logi:C547:1",
            name: "USB Receiver",
            kind: DeviceKind::Other,
            via: Via::Receiver,
            level: Level::Percent(72),
            millivolts: None,
            charge: Charge::Charging,
            presence: Presence::Online,
        },
    );
}

#[test]
fn generic_usb_product_name_with_c5xx_pid_is_detected_as_receiver() {
    let name = "receiver_1000_discovery.txt";
    let generic_receiver = HidGroup {
        id: GroupId(9),
        collections: vec![
            collection(SHORT, 0xFF00, 0x0001, 7, 0xC547, "USB Input Device"),
            collection(LONG, 0xFF00, 0x0002, 20, 0xC547, "USB Input Device"),
        ],
    };
    let hub = replay(
        name,
        include_str!("fixtures/hidpp/receiver_1000_discovery.txt"),
        generic_receiver,
    );
    check(
        &hub,
        name,
        &Expect {
            key: "logi:unit:11223344",
            name: "USB Input Device",
            kind: DeviceKind::Other,
            via: Via::Receiver,
            level: Level::Percent(60),
            millivolts: None,
            charge: Charge::Charging,
            presence: Presence::Online,
        },
    );
}

#[test]
fn receiver_to_usb_cable_handoff_shares_one_unit_id_row() {
    let name = "receiver_mouse_discovery.txt";
    let mut hub = replay(
        name,
        include_str!("fixtures/hidpp/receiver_mouse_discovery.txt"),
        receiver(),
    );
    let cable_short = CollectionId(11);
    let cable_long = CollectionId(12);
    let cable = HidGroup {
        id: GroupId(10),
        collections: vec![
            collection(cable_short, 0xFF00, 0x0001, 7, 0xC094, "PRO X Superlight"),
            collection(cable_long, 0xFF00, 0x0002, 20, 0xC094, "PRO X Superlight"),
        ],
    };
    let mut now = 10_000;
    let mut send = |hub: &mut Hub, input: HubInput| {
        now += 1;
        sends(hub.handle(input, now))
    };
    let pad = |len: usize, bytes: &[u8]| {
        let mut out = bytes.to_vec();
        out.resize(len, 0);
        out
    };
    assert_eq!(
        send(&mut hub, HubInput::GroupArrived(cable)),
        vec![(cable_short, pad(7, &[0x10, 0xFF, 0x00, 0x1B, 0, 0, 0x5A]))]
    );
    for (reply, expected_out) in [
        (
            pad(20, &[0x11, 0xFF, 0x00, 0x1B, 0x04, 0x02, 0x5A]),
            Some(pad(7, &[0x10, 0xFF, 0x00, 0x0B, 0x00, 0x05, 0x00])),
        ),
        (
            pad(20, &[0x11, 0xFF, 0x00, 0x0B, 0x03]),
            Some(pad(7, &[0x10, 0xFF, 0x00, 0x0B, 0x00, 0x03, 0x00])),
        ),
        (
            pad(20, &[0x11, 0xFF, 0x00, 0x0B, 0x02]),
            Some(pad(7, &[0x10, 0xFF, 0x00, 0x0B, 0x10, 0x04, 0x00])),
        ),
        (
            pad(20, &[0x11, 0xFF, 0x00, 0x0B, 0x06]),
            Some(pad(7, &[0x10, 0xFF, 0x03, 0x0B, 0x00, 0x00, 0x00])),
        ),
        (
            pad(20, &[0x11, 0xFF, 0x03, 0x0B, 0x00]),
            Some(pad(7, &[0x10, 0xFF, 0x03, 0x2B, 0x00, 0x00, 0x00])),
        ),
        (
            pad(20, &[0x11, 0xFF, 0x03, 0x2B, 0x03]),
            Some(pad(7, &[0x10, 0xFF, 0x02, 0x0B, 0x00, 0x00, 0x00])),
        ),
        (
            pad(20, &[0x11, 0xFF, 0x02, 0x0B, 0x00, 0x1A, 0x2B, 0x3C, 0x4D]),
            Some(pad(7, &[0x10, 0xFF, 0x06, 0x1B, 0x00, 0x00, 0x00])),
        ),
        (
            pad(20, &[0x11, 0xFF, 0x06, 0x1B, 0x52, 0x04, 0x01, 0x00]),
            None,
        ),
    ] {
        let out = send(
            &mut hub,
            HubInput::Report {
                collection: cable_long,
                origin: ReportOrigin::Input,
                bytes: reply,
            },
        );
        assert_eq!(
            out,
            expected_out
                .into_iter()
                .map(|b| (cable_short, b))
                .collect::<Vec<_>>()
        );
    }
    check(
        &hub,
        "cable handoff",
        &Expect {
            key: "logi:unit:1A2B3C4D",
            name: "PRO X Superlight",
            kind: DeviceKind::Mouse,
            via: Via::Usb,
            level: Level::Percent(82),
            millivolts: None,
            charge: Charge::Charging,
            presence: Presence::Online,
        },
    );
    assert!(send(&mut hub, HubInput::GroupRemoved(GroupId(7))).is_empty());
    check(
        &hub,
        "after receiver removed",
        &Expect {
            key: "logi:unit:1A2B3C4D",
            name: "PRO X Superlight",
            kind: DeviceKind::Mouse,
            via: Via::Usb,
            level: Level::Percent(82),
            millivolts: None,
            charge: Charge::Charging,
            presence: Presence::Online,
        },
    );
}

#[test]
fn hidpp_replug_without_level_preserves_cached_sample_age() {
    let name = "headset_long_only_discovery.txt";
    let mut hub = replay(
        name,
        include_str!("fixtures/hidpp/headset_long_only_discovery.txt"),
        headset(),
    );
    let before = hub.snapshot()[0].clone();
    assert_eq!(before.level, Some(Level::Percent(68)));
    assert_eq!(before.millivolts, Some(3971));
    assert_eq!(before.source, Source::Push);
    let saved_at = before.updated_ms;

    let pad = |bytes: &[u8]| {
        let mut out = bytes.to_vec();
        out.resize(20, 0);
        out
    };
    let mut now = saved_at + 10_000;
    hub.handle(HubInput::GroupRemoved(GroupId(8)), now);
    now += 1_000;
    let replugged = HidGroup {
        id: GroupId(9),
        collections: vec![collection(
            LONG,
            0xFF43,
            0x0202,
            20,
            0x0ABA,
            "PRO X Wireless Gaming Headset",
        )],
    };
    let out = sends(hub.handle(HubInput::GroupArrived(replugged), now));
    assert_eq!(
        out,
        vec![(LONG, pad(&[0x11, 0xFF, 0x00, 0x1B, 0, 0, 0x5A]))]
    );
    for reply in [
        pad(&[0x11, 0xFF, 0x00, 0x1B, 0x04, 0x02, 0x5A]),
        pad(&[0x11, 0xFF, 0x00, 0x0B, 0x00]),
        pad(&[0x11, 0xFF, 0x00, 0x0B, 0x00]),
        pad(&[0x11, 0xFF, 0x00, 0x0B, 0x00]),
        pad(&[0x11, 0xFF, 0x00, 0x0B, 0x00]),
        pad(&[0x11, 0xFF, 0x00, 0x0B, 0x00]),
        pad(&[0x11, 0xFF, 0x00, 0x0B, 0x06]),
        pad(&[0x11, 0xFF, 0xFF, 0x06, 0x0B, 0x05]),
    ] {
        now += 1;
        let _ = sends(hub.handle(
            HubInput::Report {
                collection: LONG,
                origin: ReportOrigin::Input,
                bytes: reply,
            },
            now,
        ));
    }
    let after = hub.snapshot()[0].clone();
    assert_eq!(after.key, before.key);
    assert_eq!(after.presence, Presence::Asleep);
    assert_eq!(after.level, Some(Level::Percent(68)));
    assert_eq!(after.millivolts, Some(3971));
    assert_eq!(after.updated_ms, saved_at);
    assert_eq!(after.source, Source::Push);
}
