use batterysight_core::catalog::Catalog;
use batterysight_core::engine::FeatureSetId;
use batterysight_core::engines::rapoo::RapooEngine;
use batterysight_core::hid::{
    Collection, CollectionId, GroupId, HidGroup, ReportKind, ReportOrigin,
};
use batterysight_core::hub::{Hub, HubInput, HubOutput};
use batterysight_core::model::{
    Charge, DeviceKey, DeviceKind, Level, Presence, Source, Verification, Via,
};
use batterysight_core::scheduler::Policy;
use batterysight_core::time::Ms;

const RX: CollectionId = CollectionId(1);
const OTHER: CollectionId = CollectionId(2);

const NORDIC: [u8; 19] = [
    0x07, 0x20, 3, 0x40, 6, 0x40, 6, 2, 65, 0, 1, 1, 0, 0x13, 0x46, 0, 0, 0, 0xCC,
];
const CH584: [u8; 19] = [
    0x08, 0x20, 3, 0x40, 6, 0x40, 6, 1, 42, 0, 1, 1, 0, 0x11, 0x4A, 0, 0, 0, 0xCC,
];
const LEGACY: [u8; 7] = [0xBB, 0xB0, 0x51, 0x20, 3, 1, 98];

fn collection(pid: u16, usage: u16, len: u16) -> Collection {
    Collection {
        id: RX,
        vid: 0x24AE,
        pid,
        usage_page: 0xFF00,
        usage,
        interface: Some(1),
        input_len: len,
        input_report_05: None,
        output_len: len,
        feature_len: 0,
        product: String::new(),
    }
}

fn group(rx: Collection) -> HidGroup {
    HidGroup {
        id: GroupId(1),
        collections: vec![rx],
    }
}

fn feed(hub: &mut Hub, input: HubInput, now: Ms) -> Vec<HubOutput> {
    let out = hub.handle(input, now);
    assert!(
        out.iter().all(|event| *event == HubOutput::StateChanged),
        "passive engine emitted {out:?} at {now}"
    );
    out
}

fn report(hub: &mut Hub, bytes: &[u8], now: Ms) -> Vec<HubOutput> {
    feed(
        hub,
        HubInput::Report {
            collection: RX,
            origin: ReportOrigin::Input,
            bytes: bytes.to_vec(),
        },
        now,
    )
}

fn hub() -> Hub {
    Hub::new(Catalog::builtin(), Policy::default())
}

fn replay(rx: Collection, bytes: &[u8], name: &str, level: u8, via: Via) {
    let mut hub = hub();
    assert!(feed(&mut hub, HubInput::GroupArrived(group(rx)), 0).is_empty());
    assert!(hub.snapshot().is_empty());
    assert_eq!(report(&mut hub, bytes, 10), [HubOutput::StateChanged]);
    let snap = hub.snapshot();
    assert_eq!(snap.len(), 1);
    let state = &snap[0];
    assert_eq!(state.name, name);
    assert_eq!(state.kind, DeviceKind::Mouse);
    assert_eq!(state.via, via);
    assert_eq!(state.level, Some(Level::Percent(level)));
    assert_eq!(state.charge, Charge::Unknown);
    assert_eq!(state.presence, Presence::Online);
    assert_eq!(state.source, Source::Push);
    assert_eq!(state.updated_ms, 10);
    assert_eq!(state.verification, Verification::SourceVerified);
    assert!(state.reports_changes);
    assert_eq!(state.poll_min_ms, None);
}

#[test]
fn rapoo_vt7_nordic_07_receiver_and_cable() {
    replay(
        collection(0x1413, 2, 19),
        &NORDIC,
        "Rapoo VT7",
        65,
        Via::Receiver,
    );
    let mut wired = NORDIC;
    wired[1] = 0x22;
    replay(collection(0x4613, 2, 19), &wired, "Rapoo VT7", 65, Via::Usb);
}

#[test]
fn rapoo_vt2_pro_max_nordic_07_short_status() {
    replay(
        collection(0x1423, 2, 13),
        &NORDIC[..13],
        "Rapoo VT2 Pro Max",
        65,
        Via::Receiver,
    );
}

#[test]
fn rapoo_vt9_pro_v2_nordic_07_receiver_and_cable() {
    let mut status = NORDIC;
    status[13] = 0xA9;
    replay(
        collection(0x14A9, 2, 19),
        &status,
        "Rapoo VT9 Pro V2",
        65,
        Via::Receiver,
    );
    status[1] = 0x22;
    replay(
        collection(0x46A9, 2, 19),
        &status,
        "Rapoo VT9 Pro V2",
        65,
        Via::Usb,
    );
}

#[test]
fn rapoo_vt1_se_ch584_08_receiver_and_cable() {
    replay(
        collection(0x1A11, 0x0F, 19),
        &CH584,
        "Rapoo VT1 SE",
        42,
        Via::Receiver,
    );
    let mut wired = CH584;
    wired[1] = 0x22;
    replay(
        collection(0x4A11, 0x0F, 19),
        &wired,
        "Rapoo VT1 SE",
        42,
        Via::Usb,
    );
}

#[test]
fn rapoo_vt7_se_ch584_08_receiver_and_cable() {
    let mut status = CH584;
    status[13] = 0;
    replay(
        collection(0x1A00, 0x0F, 19),
        &status,
        "Rapoo VT7 SE",
        42,
        Via::Receiver,
    );
    status[1] = 0x22;
    replay(
        collection(0x4A00, 0x0F, 19),
        &status,
        "Rapoo VT7 SE",
        42,
        Via::Usb,
    );
}

#[test]
fn rapoo_vt9_pro_legacy_bb_b0() {
    replay(
        collection(0x1205, 2, 7),
        &LEGACY,
        "Rapoo VT9 Pro (1st gen)",
        98,
        Via::Receiver,
    );
}

#[test]
fn rapoo_vt3_pro_max_and_nordic_v2_catalog_entries_replay() {
    replay(
        collection(0x1244, 2, 7),
        &LEGACY,
        "Rapoo VT3 Pro Max",
        98,
        Via::Receiver,
    );
    let mut vt3_pro_max = hub();
    feed(
        &mut vt3_pro_max,
        HubInput::GroupArrived(group(collection(0x1244, 2, 7))),
        0,
    );
    assert!(report(&mut vt3_pro_max, &[0xBB, 0xB0, 0x51, 0x20, 3, 2, 0x7F], 10).is_empty());
    assert!(vt3_pro_max.snapshot().is_empty());
    for (dongle, wired, name) in [
        (0x14A1, 0x46A1, "Rapoo VT3 Air / VT0 Air MAX"),
        (0x14A2, 0x46A2, "Rapoo VT3S Air Max"),
        (0x14A5, 0x46A5, "Rapoo VT3 Pro V2"),
        (0x14A6, 0x46A6, "Rapoo VT3S Pro V2"),
        (0x1B06, 0x4B06, "Rapoo VT3 Max V2"),
        (0x146D, 0x466D, "Rapoo VT3 Max Master V2"),
        (0x14A7, 0x46A7, "Rapoo VT7 Pro V2"),
        (0x14A8, 0x46A8, "Rapoo VT7S Pro V2"),
        (0x1B10, 0x4B10, "Rapoo VT9 Air Max V2"),
        (0x1410, 0x4610, "Rapoo VT0"),
        (0x1420, 0x4620, "Rapoo VT0 Max"),
    ] {
        let mut status = NORDIC;
        status[7] = 0;
        status[13] = (wired & 0xFF) as u8;
        status[14] = (wired >> 8) as u8;
        replay(collection(dongle, 2, 19), &status, name, 65, Via::Receiver);
        status[1] = 0x22;
        replay(collection(wired, 2, 19), &status, name, 65, Via::Usb);
    }
}

#[test]
fn rapoo_nordic_rejects_zeroed_and_unlinked_frames_before_registration_and_while_asleep() {
    let mut all_zero_19 = [0u8; 19];
    all_zero_19[0] = 0x07;
    let mut all_zero_13 = [0u8; 13];
    all_zero_13[0] = 0x07;
    let mut zero_link_state0 = NORDIC;
    zero_link_state0[1] = 0x00;
    zero_link_state0[7] = 0;
    let mut zero_link_state1 = NORDIC;
    zero_link_state1[1] = 0x00;
    zero_link_state1[7] = 1;
    let mut unlinked_zero_body = [0u8; 19];
    unlinked_zero_body[0] = 0x07;
    unlinked_zero_body[1] = 0x20;
    let mut unlinked_zero_dpi = [0u8; 19];
    unlinked_zero_dpi[0] = 0x07;
    unlinked_zero_dpi[1] = 0x20;
    unlinked_zero_dpi[7] = 1;
    let mut state0_zero_pct = NORDIC;
    state0_zero_pct[7] = 0;
    state0_zero_pct[8] = 0;

    let mut fresh_short = hub();
    feed(
        &mut fresh_short,
        HubInput::GroupArrived(group(collection(0x1423, 2, 13))),
        0,
    );
    assert!(report(&mut fresh_short, &all_zero_13, 10).is_empty());
    assert!(fresh_short.snapshot().is_empty());

    let mut hub = hub();
    feed(
        &mut hub,
        HubInput::GroupArrived(group(collection(0x14A1, 2, 19))),
        0,
    );
    for invalid in [
        &all_zero_19[..],
        &zero_link_state0,
        &zero_link_state1,
        &unlinked_zero_body,
        &unlinked_zero_dpi,
        &state0_zero_pct,
    ] {
        assert!(
            report(&mut hub, invalid, 10).is_empty(),
            "before registration: {invalid:02X?}"
        );
    }
    assert!(hub.snapshot().is_empty());
    assert_eq!(hub.next_deadline(), None);

    let mut valid = NORDIC;
    valid[7] = 0;
    valid[13..15].copy_from_slice(&0x46A1u16.to_le_bytes());
    assert_eq!(report(&mut hub, &valid, 100), [HubOutput::StateChanged]);
    assert_eq!(
        feed(&mut hub, HubInput::Tick, 60_100),
        [HubOutput::StateChanged]
    );
    let asleep = hub.snapshot();
    assert_eq!(asleep[0].presence, Presence::Asleep);
    assert_eq!(asleep[0].level, Some(Level::Percent(65)));
    assert_eq!(hub.next_deadline(), None);

    for invalid in [
        &all_zero_19[..],
        &zero_link_state0,
        &zero_link_state1,
        &unlinked_zero_body,
        &unlinked_zero_dpi,
        &state0_zero_pct,
    ] {
        assert!(
            report(&mut hub, invalid, 70_000).is_empty(),
            "while asleep: {invalid:02X?}"
        );
    }
    assert_eq!(hub.snapshot(), asleep);
    assert_eq!(hub.next_deadline(), None);
}

#[test]
fn rapoo_vt9_pro_185a_legacy_bb_b0() {
    let mut status = LEGACY;
    status[2] = 0x42;
    replay(
        collection(0x185A, 2, 7),
        &status,
        "Rapoo VT9 Pro",
        98,
        Via::Receiver,
    );
}

#[test]
fn rapoo_vt3_pro_legacy_unknown_level_does_not_replace_last_percent() {
    let mut hub = hub();
    feed(
        &mut hub,
        HubInput::GroupArrived(group(collection(0x1215, 2, 7))),
        0,
    );
    let unavailable = [0xBB, 0xB0, 0x51, 0x20, 3, 2, 0x7F];
    assert_eq!(report(&mut hub, &LEGACY, 1), [HubOutput::StateChanged]);
    assert!(report(&mut hub, &[0xBB, 0xB0, 0x51, 0x20, 3, 1, 0x7F], 2).is_empty());
    let out = report(&mut hub, &unavailable, 3);
    let online = hub.snapshot();
    assert_eq!(online[0].updated_ms, 1, "presence is not a new measurement");
    assert_eq!(online[0].presence, Presence::Online);
    assert_eq!(online[0].level, Some(Level::Percent(98)));
    assert_eq!(online[0].charge, Charge::Unknown);
    assert!(out.is_empty(), "no snapshot change while already online");
    assert_eq!(hub.next_deadline(), Some(60_003));
    assert!(feed(&mut hub, HubInput::Tick, 60_002).is_empty());
    assert_eq!(
        feed(&mut hub, HubInput::Tick, 60_003),
        [HubOutput::StateChanged]
    );
    assert_eq!(hub.snapshot()[0].presence, Presence::Asleep);
    assert_eq!(
        report(&mut hub, &unavailable, 60_004),
        [HubOutput::StateChanged]
    );
    assert_eq!(
        hub.snapshot(),
        online,
        "wake without a new battery measurement"
    );
    assert_eq!(hub.next_deadline(), Some(120_004));

    let mut unread = Hub::new(Catalog::builtin(), Policy::default());
    feed(
        &mut unread,
        HubInput::GroupArrived(group(collection(0x1215, 2, 7))),
        0,
    );
    assert_eq!(
        report(&mut unread, &unavailable, 1),
        [HubOutput::StateChanged]
    );
    let initial = unread.snapshot();
    assert_eq!(initial[0].presence, Presence::Online);
    assert_eq!(initial[0].level, None);
    assert_eq!(unread.next_deadline(), Some(60_001));
}

#[test]
fn rapoo_rearrival_heartbeat_keeps_the_cached_sample_age() {
    let mut hub = hub();
    let rx = collection(0x1215, 2, 7);
    feed(&mut hub, HubInput::GroupArrived(group(rx.clone())), 0);
    assert_eq!(report(&mut hub, &LEGACY, 1), [HubOutput::StateChanged]);
    feed(&mut hub, HubInput::GroupRemoved(GroupId(1)), 50);
    let mut returned = group(rx);
    returned.id = GroupId(2);
    feed(&mut hub, HubInput::GroupArrived(returned), 60);

    report(&mut hub, &[0xBB, 0xB0, 0x51, 0x20, 3, 2, 0x7F], 70);
    let state = hub.snapshot().remove(0);
    assert_eq!(state.level, Some(Level::Percent(98)));
    assert_eq!((state.updated_ms, state.source), (1, Source::Push));
    assert_eq!(state.presence, Presence::Online);
}

#[test]
fn rapoo_vt3_pro_legacy_bb_b0_receiver_and_cable() {
    let mut status = LEGACY;
    status[5] = 2;
    replay(
        collection(0x1215, 2, 7),
        &status,
        "Rapoo VT3 Pro",
        98,
        Via::Receiver,
    );
    replay(
        collection(0x4415, 2, 7),
        &status,
        "Rapoo VT3 Pro",
        98,
        Via::Usb,
    );
}

#[test]
fn rapoo_rejects_wrong_roles_and_models() {
    let cases = [
        (
            "consumer page",
            Collection {
                usage_page: 0x000C,
                ..collection(0x1205, 2, 7)
            },
        ),
        ("mailbox usage", collection(0x1205, 0x0E, 7)),
        ("same-usage legacy sibling", collection(0x1205, 2, 10)),
        ("office model", collection(0x1870, 2, 7)),
        ("conflicting PID", collection(0x1417, 2, 7)),
        ("unverified legacy model", collection(0x1233, 2, 7)),
        (
            "foreign VID",
            Collection {
                vid: 0x1234,
                ..collection(0x1205, 2, 7)
            },
        ),
    ];
    let hub = hub();
    for (label, rx) in cases {
        assert!(
            hub.select_group(&group(rx), |_, _| None).is_none(),
            "{label}"
        );
    }
    assert!(
        hub.select_group(&group(collection(0x1A11, 2, 19)), |_, _| None)
            .is_none()
    );
    let mut g = group(collection(0x1205, 2, 7));
    g.collections.push(Collection {
        id: OTHER,
        ..g.collections[0].clone()
    });
    assert!(
        hub.select_group(&g, |_, _| None).is_none(),
        "ambiguous exact RX"
    );
}

#[test]
fn rapoo_passive_selection_requires_only_the_preselected_receive_path() {
    let catalog = Catalog::builtin();
    let entry = catalog
        .devices()
        .iter()
        .find(|entry| entry.vid == 0x24AE && entry.pids.contains(&0x1205))
        .unwrap();
    let mut g = group(collection(0x1205, 2, 7));
    g.collections.push(Collection {
        id: OTHER,
        ..collection(0x1205, 2, 10)
    });
    assert!(RapooEngine::new(&g, entry).is_some());
    let mut hub = Hub::new(catalog, Policy::default());
    let selection = hub
        .select_group(&g, |_, _| None)
        .expect("select passive RX");
    assert_eq!(selection.command_report_id(), None);
    assert!(selection.opens(RX));
    assert!(selection.reads(RX));
    assert!(
        !selection.sends(RX),
        "output-capable descriptor must still open read-only"
    );
    assert!(!selection.opens(OTHER));
    assert!(!selection.sends(OTHER));
    assert!(selection.ready(&g));
    assert!(!selection.ready(&HidGroup {
        id: g.id,
        collections: vec![g.collections[1].clone()],
    }));

    feed(&mut hub, HubInput::MatchedGroupArrived(g, selection), 0);
    for (collection, origin) in [
        (OTHER, ReportOrigin::Input),
        (RX, ReportOrigin::FeatureReply),
    ] {
        assert!(
            feed(
                &mut hub,
                HubInput::Report {
                    collection,
                    origin,
                    bytes: LEGACY.to_vec(),
                },
                1,
            )
            .is_empty()
        );
        assert!(hub.snapshot().is_empty());
    }
    assert_eq!(report(&mut hub, &LEGACY, 2), [HubOutput::StateChanged]);
}

#[test]
fn rapoo_rejects_cross_model_malformed_and_cybercafe_frames() {
    for (rx, frame, wrong_id, offset) in [
        (collection(0x1413, 2, 19), &NORDIC[..], 0x08, 8),
        (collection(0x1A11, 0x0F, 19), &CH584[..], 0x07, 8),
        (collection(0x1205, 2, 7), &LEGACY[..], 0xBC, 6),
    ] {
        let mut hub = hub();
        feed(&mut hub, HubInput::GroupArrived(group(rx)), 0);
        assert_eq!(report(&mut hub, frame, 100), [HubOutput::StateChanged]);
        let before = hub.snapshot();
        let mut other_id = frame.to_vec();
        other_id[0] = wrong_id;
        let mut too_large = frame.to_vec();
        too_large.push(0);
        let mut out_of_range = frame.to_vec();
        out_of_range[offset] = 101;
        let mut bad_status = frame.to_vec();
        bad_status[offset - 1] = 0xFF;
        for invalid in [
            &other_id[..],
            &too_large,
            &frame[..frame.len() - 1],
            &out_of_range,
            &bad_status,
            &[],
        ] {
            assert!(
                report(&mut hub, invalid, 5_099).is_empty(),
                "{invalid:02X?}"
            );
        }
        for event in [0xB1, 0xB2, 0xB3] {
            let mut invalid = frame.to_vec();
            invalid[1] = event;
            assert!(
                report(&mut hub, &invalid, 5_099).is_empty(),
                "{invalid:02X?}"
            );
        }
        if offset == 8 {
            let mut foreign = frame.to_vec();
            foreign[13..15].copy_from_slice(&0x466Du16.to_le_bytes());
            assert!(
                report(&mut hub, &foreign, 5_099).is_empty(),
                "foreign embedded model PID"
            );
            foreign.copy_from_slice(frame);
            foreign[1] = 0xB0;
            assert!(report(&mut hub, &foreign, 5_099).is_empty());
        }
        assert_eq!(hub.snapshot(), before);
        assert_eq!(hub.next_deadline(), Some(60_100));
    }
}

#[test]
fn rapoo_refresh_preserves_last_reading_and_natural_reports_wake_after_idle() {
    let mut hub = hub();
    feed(
        &mut hub,
        HubInput::GroupArrived(group(collection(0x1413, 2, 19))),
        0,
    );
    assert!(feed(&mut hub, HubInput::RefreshNow, 1).is_empty());
    assert!(feed(&mut hub, HubInput::Resume, 5_001).is_empty());
    assert!(hub.snapshot().is_empty());
    assert_eq!(hub.next_deadline(), None);

    assert_eq!(report(&mut hub, &NORDIC, 10_000), [HubOutput::StateChanged]);
    let online = hub.snapshot();
    assert_eq!(online[0].presence, Presence::Online);
    assert_eq!(hub.next_deadline(), Some(70_000));
    assert!(feed(&mut hub, HubInput::RefreshNow, 10_001).is_empty());
    assert!(feed(&mut hub, HubInput::Tick, 15_001).is_empty());
    assert!(feed(&mut hub, HubInput::Activity(online[0].key.clone()), 69_998).is_empty());
    assert!(feed(&mut hub, HubInput::Tick, 69_999).is_empty());
    assert_eq!(hub.snapshot(), online);
    assert_eq!(hub.next_deadline(), Some(70_000));

    assert_eq!(
        feed(&mut hub, HubInput::Tick, 70_000),
        [HubOutput::StateChanged]
    );
    let asleep = hub.snapshot();
    assert_eq!(asleep[0].presence, Presence::Asleep);
    assert_eq!(asleep[0].level, Some(Level::Percent(65)));
    assert_eq!(asleep[0].updated_ms, 10_000);
    assert_eq!(hub.next_deadline(), None);
    assert!(feed(&mut hub, HubInput::RefreshNow, 70_001).is_empty());
    assert!(feed(&mut hub, HubInput::Resume, 75_001).is_empty());
    assert!(feed(&mut hub, HubInput::Tick, 75_001).is_empty());
    assert_eq!(hub.snapshot(), asleep);

    let mut wake = NORDIC;
    wake[8] = 0;
    assert_eq!(report(&mut hub, &wake, 75_002), [HubOutput::StateChanged]);
    let fresh = hub.snapshot();
    assert_eq!(fresh.len(), 1);
    assert_eq!(fresh[0].presence, Presence::Online);
    assert_eq!(fresh[0].level, Some(Level::Percent(0)));
    assert_eq!(fresh[0].updated_ms, 75_002);
    assert_eq!(hub.next_deadline(), Some(135_002));
}

fn steelseries_group(pid: u16, interface: u8, width: u16) -> HidGroup {
    let command = Collection {
        id: RX,
        vid: 0x1038,
        pid,
        interface: Some(interface),
        usage_page: 0xFFC0,
        usage: 1,
        input_len: width,
        input_report_05: None,
        output_len: width,
        feature_len: 0,
        product: String::new(),
    };
    let event = Collection {
        id: OTHER,
        interface: Some(if width == 65 { 5 } else { interface }),
        usage_page: 0xFF00,
        output_len: 0,
        ..command.clone()
    };
    HidGroup {
        id: GroupId(1),
        collections: vec![command, event],
    }
}

fn steelseries_input(
    hub: &mut Hub,
    collection: CollectionId,
    bytes: &[u8],
    now: Ms,
) -> Vec<HubOutput> {
    hub.handle(
        HubInput::Report {
            collection,
            origin: ReportOrigin::Input,
            bytes: bytes.to_vec(),
        },
        now,
    )
}

fn steelseries_sent(out: Vec<HubOutput>, expected: Option<(u8, usize)>) {
    let sends: Vec<_> = out
        .into_iter()
        .filter(|output| *output != HubOutput::StateChanged)
        .collect();
    let wanted: Vec<_> = expected
        .into_iter()
        .map(|(id, width)| {
            let mut bytes = vec![0; width];
            bytes[..2].copy_from_slice(&[id, 0xB0]);
            HubOutput::Send {
                collection: RX,
                kind: ReportKind::Output,
                bytes,
                deadline: None,
                set_id: None,
            }
        })
        .collect();
    assert_eq!(sends, wanted);
}

fn steelseries_state(hub: &Hub, presence: Presence, level: Option<u8>, charge: Charge) {
    let states = hub.snapshot();
    assert_eq!(states.len(), 1, "only the headset, never a spare or case");
    let state = &states[0];
    assert_eq!(state.kind, DeviceKind::Headset);
    assert_eq!(state.via, Via::Receiver);
    assert_eq!(state.presence, presence);
    assert_eq!(state.level, level.map(Level::Percent));
    assert_eq!(state.charge, charge);
    assert_eq!(state.verification, Verification::SourceVerified);
    assert!(state.reports_changes);
    assert_eq!(state.poll_min_ms, None);
}

#[test]
fn steelseries_nova_status_uses_exact_pid_scale_and_windows_report_id() {
    for (pid, frame, level, charge) in [
        (0x2202, [0, 0xB0, 3, 3, 1, 0], 75, Charge::Charging),
        (0x22A1, [0, 0xB0, 3, 3, 3, 0], 3, Charge::Discharging),
        (0x2253, [0, 0xB0, 3, 3, 97, 3], 97, Charge::Discharging),
    ] {
        let mut hub = hub();
        let group = steelseries_group(pid, 3, 65);
        let selected = hub
            .select_group(&group, |_, _| panic!("no metadata gate"))
            .expect("a supported PID has an exact selection");
        assert_eq!(selected.command_report_id(), Some(0));
        assert!(selected.reads(RX) && selected.sends(RX));
        assert!(selected.reads(OTHER) && !selected.sends(OTHER));
        steelseries_sent(hub.handle(HubInput::GroupArrived(group), 0), None);
        assert!(steelseries_input(&mut hub, RX, &frame[1..], 1).is_empty());
        assert!(steelseries_input(&mut hub, OTHER, &frame, 2).is_empty());
        steelseries_sent(steelseries_input(&mut hub, RX, &frame, 3), None);
        steelseries_state(&hub, Presence::Online, Some(level), charge);
        assert_eq!(hub.snapshot()[0].source, Source::Push);
        assert!(hub.snapshot()[0].name.starts_with("SteelSeries "));
    }
}

#[test]
fn steelseries_dongle_only_sends_once_per_proven_link_edge_and_one_shot() {
    let mut hub = hub();
    let request = Some((0, 65));
    steelseries_sent(
        hub.handle(HubInput::GroupArrived(steelseries_group(0x2232, 3, 65)), 0),
        None,
    );
    let due = hub.next_deadline().expect("initial settle");
    assert!((1_000..=2_000).contains(&due));
    steelseries_sent(hub.handle(HubInput::RefreshNow, 2), None);
    steelseries_sent(hub.handle(HubInput::Resume, 3), None);
    steelseries_sent(hub.handle(HubInput::Tick, due - 1), None);
    steelseries_sent(hub.handle(HubInput::Tick, due), request);

    steelseries_sent(
        steelseries_input(&mut hub, OTHER, &[0, 0xB9, 3, 2], due + 1),
        None,
    );
    steelseries_sent(
        steelseries_input(&mut hub, RX, &[0, 0xB0, 3, 0, 80, 3], due + 2),
        None,
    );
    assert_eq!(hub.snapshot()[0].source, Source::Query);
    assert_eq!(hub.next_deadline(), None);

    steelseries_sent(
        steelseries_input(&mut hub, OTHER, &[0, 0xB7, 79, 2], 2_100),
        None,
    );
    steelseries_sent(
        steelseries_input(&mut hub, OTHER, &[0, 0xBB, 1, 2], 2_101),
        None,
    );
    steelseries_state(&hub, Presence::Online, Some(79), Charge::Charging);

    let sampled = |hub: &Hub, at: Ms| {
        let state = &hub.snapshot()[0];
        assert_eq!((state.updated_ms, state.source), (at, Source::Push));
    };
    sampled(&hub, 2_101);
    let key = hub.snapshot()[0].key.clone();
    hub.handle(HubInput::SetIntervals([(key.clone(), 1)].into()), 2_102);
    steelseries_sent(hub.handle(HubInput::Tick, 900_000), None);
    steelseries_sent(hub.handle(HubInput::Activity(key), 900_001), None);
    assert_eq!(hub.next_deadline(), None);

    steelseries_sent(
        steelseries_input(&mut hub, OTHER, &[0, 0xB9, 3, 2], 900_002),
        None,
    );
    steelseries_sent(
        steelseries_input(&mut hub, OTHER, &[0, 0xB9, 2, 2], 900_003),
        None,
    );
    steelseries_state(&hub, Presence::Offline, Some(79), Charge::Unknown);
    sampled(&hub, 2_101);
    steelseries_sent(
        steelseries_input(&mut hub, OTHER, &[0, 0xB7, 0, 2], 900_004),
        None,
    );
    steelseries_state(&hub, Presence::Offline, Some(79), Charge::Unknown);
    steelseries_sent(
        steelseries_input(&mut hub, OTHER, &[0, 0xB9, 3, 2], 900_005),
        request,
    );
    steelseries_sent(
        steelseries_input(&mut hub, OTHER, &[0, 0xB9, 3, 2], 900_006),
        None,
    );
    steelseries_state(&hub, Presence::Online, Some(79), Charge::Unknown);
    sampled(&hub, 2_101);
    steelseries_sent(hub.handle(HubInput::Tick, 910_000), None);
    steelseries_sent(hub.handle(HubInput::Resume, 910_001), request);
    steelseries_sent(hub.handle(HubInput::RefreshNow, 910_002), request);
    steelseries_sent(
        steelseries_input(&mut hub, OTHER, &[0, 0xB9, 2, 2], 910_003),
        None,
    );
    steelseries_state(&hub, Presence::Offline, Some(79), Charge::Unknown);
    sampled(&hub, 2_101);

    steelseries_sent(hub.handle(HubInput::RefreshNow, 910_004), request);
    steelseries_sent(
        steelseries_input(&mut hub, RX, &[0, 0xB0, 3, 0, 65, 2], 910_005),
        None,
    );
    steelseries_state(&hub, Presence::Online, Some(65), Charge::NotCharging);
    steelseries_sent(
        steelseries_input(&mut hub, OTHER, &[0, 0xB9, 3, 2], 910_006),
        None,
    );

    steelseries_sent(
        steelseries_input(&mut hub, RX, &[0, 0xB0, 2, 0, 40, 2], 920_000),
        None,
    );
    steelseries_state(&hub, Presence::Offline, Some(65), Charge::Unknown);
    let state = &hub.snapshot()[0];
    assert_eq!((state.updated_ms, state.source), (910_005, Source::Query));
}

#[test]
fn steelseries_rearrival_link_up_before_b0_keeps_the_cached_sample_age() {
    let mut hub = hub();
    steelseries_sent(
        hub.handle(HubInput::GroupArrived(steelseries_group(0x2232, 3, 65)), 0),
        None,
    );
    let due = hub.next_deadline().expect("initial settle");
    steelseries_sent(hub.handle(HubInput::Tick, due), Some((0, 65)));
    steelseries_sent(
        steelseries_input(&mut hub, RX, &[0, 0xB0, 3, 0, 80, 3], due + 1),
        None,
    );
    steelseries_sent(hub.handle(HubInput::GroupRemoved(GroupId(1)), 10_000), None);
    let mut returned = steelseries_group(0x2232, 3, 65);
    returned.id = GroupId(2);
    steelseries_sent(hub.handle(HubInput::GroupArrived(returned), 10_010), None);

    steelseries_sent(
        steelseries_input(&mut hub, OTHER, &[0, 0xB9, 3, 2], 10_020),
        None,
    );
    steelseries_state(&hub, Presence::Online, Some(80), Charge::Discharging);
    let state = &hub.snapshot()[0];
    assert_eq!((state.updated_ms, state.source), (due + 1, Source::Query));
}

#[test]
fn steelseries_gamebuds_link_uses_b5_and_only_active_buds() {
    let mut hub = hub();
    steelseries_sent(
        hub.handle(HubInput::GroupArrived(steelseries_group(0x230A, 3, 65)), 0),
        None,
    );
    steelseries_sent(hub.handle(HubInput::Tick, 2_000), Some((0, 65)));
    assert!(steelseries_input(&mut hub, RX, &[0, 0xB0, 3, 3, 2, 2, 0, 0], 2_001).is_empty());

    assert!(steelseries_input(&mut hub, OTHER, &[0, 0xB9, 3], 2_002).is_empty());
    assert!(steelseries_input(&mut hub, OTHER, &[0, 0xBB, 1], 2_003).is_empty());
    let request = Some((0, 65));
    steelseries_sent(
        steelseries_input(&mut hub, OTHER, &[0, 0xB5, 0, 3, 3, 2], 2_004),
        request,
    );
    steelseries_sent(
        steelseries_input(&mut hub, OTHER, &[0, 0xB5, 0, 3, 3, 3], 2_005),
        None,
    );
    steelseries_sent(
        steelseries_input(&mut hub, RX, &[0, 0xB0, 0, 0, 3, 3, 83, 32], 2_006),
        None,
    );
    steelseries_state(&hub, Presence::Online, Some(32), Charge::Unknown);
    steelseries_sent(
        steelseries_input(&mut hub, OTHER, &[0, 0xB5, 3, 3, 3, 2], 2_007),
        None,
    );
    steelseries_state(&hub, Presence::Online, Some(83), Charge::Unknown);
    steelseries_sent(
        steelseries_input(&mut hub, OTHER, &[0, 0xB7, 82, 0], 2_008),
        None,
    );
    steelseries_state(&hub, Presence::Online, Some(82), Charge::Unknown);
    steelseries_sent(
        steelseries_input(&mut hub, OTHER, &[0, 0xB5, 3, 3, 2, 2], 2_009),
        None,
    );
    steelseries_state(&hub, Presence::Offline, Some(82), Charge::Unknown);
    assert_eq!(
        hub.snapshot()[0].updated_ms,
        2_008,
        "a dock-out is not a reading"
    );
    let offline = hub.snapshot();
    steelseries_sent(
        steelseries_input(&mut hub, OTHER, &[0, 0xB5, 0, 0, 2, 3], 2_010),
        request,
    );
    assert_eq!(
        hub.snapshot(),
        offline,
        "no sample for the newly linked right bud"
    );
    steelseries_sent(
        steelseries_input(&mut hub, OTHER, &[0, 0xB7, 0, 57], 2_011),
        None,
    );
    steelseries_state(&hub, Presence::Online, Some(57), Charge::Unknown);
    steelseries_sent(
        steelseries_input(&mut hub, OTHER, &[0, 0xB5, 0, 0, 3, 3], 2_012),
        None,
    );
    steelseries_state(&hub, Presence::Online, Some(57), Charge::Unknown);
    steelseries_sent(
        steelseries_input(&mut hub, OTHER, &[0, 0xB7, 0, 56], 2_013),
        None,
    );
    steelseries_state(&hub, Presence::Online, Some(0), Charge::Unknown);
}

#[test]
fn steelseries_stations_keep_numbered_framing_and_track_spare_battery() {
    for (
        pid,
        interface,
        rid,
        raw,
        level,
        push_raw,
        push_level,
        spare_push_raw,
        spare_push_level,
        spare_b0_raw,
        spare_b0_level,
    ) in [
        (0x12E5, 4, 0x06, 5, 62, 7, 87, 3, 37, 6, 75),
        (0x2244, 3, 0x01, 99, 99, 95, 95, 42, 42, 88, 88),
    ] {
        let mut hub = hub();
        let group = steelseries_group(pid, interface, 64);
        let selection = hub.select_group(&group, |_, _| None).expect("station role");
        assert_eq!(selection.command_report_id(), Some(rid));
        assert!(selection.reads(RX) && selection.sends(RX));
        assert!(selection.reads(OTHER) && !selection.sends(OTHER));
        steelseries_sent(hub.handle(HubInput::GroupArrived(group), 0), None);
        let due = hub.next_deadline().expect("station must settle");
        assert!(due >= 5_000);
        steelseries_sent(hub.handle(HubInput::Tick, due - 1), None);
        steelseries_sent(hub.handle(HubInput::Tick, due), Some((rid, 64)));
        let frame = [rid, 0xB0, 0, 0, 1, 0, raw, 0, 8, 1, 2, 10, 3, 0, 8, 2];
        assert!(steelseries_input(&mut hub, OTHER, &frame, due + 1).is_empty());
        assert!(steelseries_input(&mut hub, RX, &[0x07, 0x19, 0, 0], due + 2).is_empty());
        steelseries_sent(steelseries_input(&mut hub, RX, &frame, due + 3), None);
        steelseries_state(&hub, Presence::Online, Some(level), Charge::Charging);
        assert_eq!(hub.snapshot()[0].source, Source::Query);

        let headset_key = DeviceKey(format!("steelseries:{pid:04x}"));
        let spare_key = DeviceKey(format!("steelseries:{pid:04x}:spare"));
        let by_key = |hub: &Hub, key: &DeviceKey| {
            hub.snapshot()
                .into_iter()
                .find(|s| &s.key == key)
                .expect("device in snapshot")
        };

        steelseries_sent(
            steelseries_input(
                &mut hub,
                OTHER,
                &[0x07, 0xB7, push_raw, spare_push_raw, 4],
                due + 4,
            ),
            None,
        );
        assert_eq!(hub.snapshot().len(), 2);
        let hs = by_key(&hub, &headset_key);
        assert_eq!(
            (hs.presence, hs.level, hs.charge, hs.via, hs.kind),
            (
                Presence::Online,
                Some(Level::Percent(push_level)),
                Charge::NotCharging,
                Via::Receiver,
                DeviceKind::Headset,
            )
        );
        let sp = by_key(&hub, &spare_key);
        assert_eq!(
            (sp.presence, sp.level, sp.charge, sp.via, sp.kind, sp.source),
            (
                Presence::Online,
                Some(Level::Percent(spare_push_level)),
                Charge::Charging,
                Via::Usb,
                DeviceKind::Other,
                Source::Push,
            )
        );
        assert_eq!(sp.name, format!("{} (Spare)", hs.name));
        assert_eq!(hub.next_deadline(), None);

        let mut charged = frame;
        charged[6] = push_raw;
        charged[7] = spare_b0_raw;
        charged[15] = 4;
        steelseries_sent(steelseries_input(&mut hub, RX, &charged, due + 5), None);
        let hs = by_key(&hub, &headset_key);
        assert_eq!(
            (hs.presence, hs.level, hs.charge),
            (
                Presence::Online,
                Some(Level::Percent(push_level)),
                Charge::Full
            )
        );
        let sp = by_key(&hub, &spare_key);
        assert_eq!(
            (sp.presence, sp.level, sp.charge),
            (
                Presence::Online,
                Some(Level::Percent(spare_b0_level)),
                Charge::Charging,
            )
        );
        assert_eq!(hub.next_deadline(), None);

        let mut full_spare = charged;
        full_spare[7] = if rid == 0x06 { 8 } else { 100 };
        steelseries_sent(steelseries_input(&mut hub, RX, &full_spare, due + 6), None);
        let sp = by_key(&hub, &spare_key);
        assert_eq!(
            (sp.presence, sp.level, sp.charge),
            (Presence::Online, Some(Level::Percent(100)), Charge::Full)
        );

        steelseries_sent(
            steelseries_input(&mut hub, RX, &[0x07, 0xB5, 0, 0, 4], due + 7),
            None,
        );
        let hs = by_key(&hub, &headset_key);
        assert_eq!(
            (hs.presence, hs.level, hs.charge),
            (
                Presence::Offline,
                Some(Level::Percent(push_level)),
                Charge::Unknown
            )
        );
        let sp = by_key(&hub, &spare_key);
        assert_eq!(sp.presence, Presence::Online);

        let mut removed = charged;
        removed[7] = 0;
        removed[14] = 4;
        steelseries_sent(steelseries_input(&mut hub, RX, &removed, due + 8), None);
        let sp = by_key(&hub, &spare_key);
        assert_eq!(sp.presence, Presence::Offline);

        steelseries_sent(
            steelseries_input(&mut hub, OTHER, &[0x07, 0xB5, 0, 0, 8], due + 9),
            Some((rid, 64)),
        );
        steelseries_sent(
            steelseries_input(&mut hub, RX, &[0x07, 0xB5, 0, 0, 8], due + 10),
            None,
        );
        steelseries_sent(hub.handle(HubInput::Tick, 1_000_000), None);
        assert_eq!(hub.snapshot().len(), 1);
        assert_eq!(hub.snapshot()[0].key, headset_key);
        assert_eq!(hub.next_deadline(), None);
    }
}

#[test]
fn steelseries_station_tracks_spare_battery_while_headset_is_off() {
    for (pid, interface, rid, low_raw, low_pct, mid_raw, mid_pct, full_raw) in [
        (0x12E5, 4, 0x06, 1, 12, 4, 50, 8),
        (0x2290, 3, 0x01, 5, 5, 50, 50, 100),
    ] {
        let mut hub = hub();
        let group = steelseries_group(pid, interface, 64);
        steelseries_sent(hub.handle(HubInput::GroupArrived(group), 0), None);
        let due = hub.next_deadline().expect("station settle");
        steelseries_sent(hub.handle(HubInput::Tick, due), Some((rid, 64)));
        let frame = [
            rid, 0xB0, 0, 0, 1, 0, 0xFF, low_raw, 8, 1, 2, 10, 3, 0, 4, 1,
        ];
        steelseries_sent(steelseries_input(&mut hub, RX, &frame, due + 1), None);
        let snap = hub.snapshot();
        assert_eq!(snap.len(), 1);
        assert_eq!(
            snap[0].key,
            DeviceKey(format!("steelseries:{pid:04x}:spare"))
        );
        assert_eq!(snap[0].level, Some(Level::Percent(low_pct)));
        assert_eq!(snap[0].charge, Charge::Charging);
        assert_eq!(snap[0].via, Via::Usb);
        assert_eq!(snap[0].kind, DeviceKind::Other);
        assert_eq!(snap[0].presence, Presence::Online);
        assert_eq!(snap[0].source, Source::Query);
        assert_eq!(hub.next_deadline(), None);

        steelseries_sent(
            steelseries_input(&mut hub, OTHER, &[0x07, 0xB7, 0xFF, mid_raw, 0], due + 2),
            None,
        );
        let snap = hub.snapshot();
        assert_eq!(snap.len(), 1);
        assert_eq!(snap[0].level, Some(Level::Percent(mid_pct)));
        assert_eq!(snap[0].charge, Charge::Charging);
        assert_eq!(snap[0].source, Source::Push);
        assert_eq!(hub.next_deadline(), None);

        steelseries_sent(
            steelseries_input(
                &mut hub,
                OTHER,
                &[0x07, 0xB7, 0xFF, full_raw, 0xFF],
                due + 3,
            ),
            None,
        );
        let snap = hub.snapshot();
        assert_eq!(snap.len(), 1);
        assert_eq!(snap[0].level, Some(Level::Percent(100)));
        assert_eq!(snap[0].charge, Charge::Full);
        assert_eq!(snap[0].source, Source::Push);

        steelseries_sent(
            steelseries_input(&mut hub, OTHER, &[0x07, 0xB7, 0, 0, 1], due + 4),
            None,
        );
        let snap = hub.snapshot();
        assert_eq!(snap.len(), 1);
        assert_eq!(snap[0].presence, Presence::Offline);
        steelseries_sent(hub.handle(HubInput::Tick, 1_000_000), None);
        assert!(hub.snapshot().is_empty());
        assert_eq!(hub.next_deadline(), None);
    }
}

#[test]
fn steelseries_station_decouples_unexpected_spare_byte_from_headset_and_empty_bay() {
    for (pid, interface, rid, bad_spare, hs_raw, hs_pct, sp_raw, sp_pct, hs_next, hs_next_pct) in [
        (0x12E5, 4, 0x06, 9, 4, 50, 3, 37, 6, 75),
        (0x2290, 3, 0x01, 101, 45, 45, 12, 12, 82, 82),
    ] {
        let mut hub = hub();
        let group = steelseries_group(pid, interface, 64);
        steelseries_sent(hub.handle(HubInput::GroupArrived(group), 0), None);
        let due = hub.next_deadline().expect("station settle");
        steelseries_sent(hub.handle(HubInput::Tick, due), Some((rid, 64)));

        let empty_b0 = [rid, 0xB0, 0, 0, 1, 0, hs_raw, 0, 8, 1, 2, 10, 3, 0, 8, 8];
        steelseries_sent(steelseries_input(&mut hub, RX, &empty_b0, due + 1), None);
        assert_eq!(hub.snapshot().len(), 1);
        steelseries_state(&hub, Presence::Online, Some(hs_pct), Charge::Discharging);

        let startup_b0 = [
            rid, 0xB0, 0, 0, 1, 0, hs_next, 0xFF, 8, 1, 2, 10, 3, 0, 8, 2,
        ];
        steelseries_sent(steelseries_input(&mut hub, RX, &startup_b0, due + 2), None);
        assert_eq!(hub.snapshot().len(), 1);
        steelseries_state(&hub, Presence::Online, Some(hs_next_pct), Charge::Charging);

        let docked_b0 = [
            rid, 0xB0, 0, 0, 1, 0, hs_raw, sp_raw, 8, 1, 2, 10, 3, 0, 8, 8,
        ];
        steelseries_sent(steelseries_input(&mut hub, RX, &docked_b0, due + 3), None);
        assert_eq!(hub.snapshot().len(), 2);

        let headset_key = DeviceKey(format!("steelseries:{pid:04x}"));
        let spare_key = DeviceKey(format!("steelseries:{pid:04x}:spare"));
        let by_key = |hub: &Hub, key: &DeviceKey| {
            hub.snapshot()
                .into_iter()
                .find(|s| &s.key == key)
                .expect("device in snapshot")
        };

        let bad_spare_b0 = [
            rid, 0xB0, 0, 0, 1, 0, hs_next, bad_spare, 8, 1, 2, 10, 3, 0, 8, 2,
        ];
        steelseries_sent(
            steelseries_input(&mut hub, RX, &bad_spare_b0, due + 4),
            None,
        );
        let hs = by_key(&hub, &headset_key);
        let sp = by_key(&hub, &spare_key);
        assert_eq!(
            (hs.presence, hs.level, hs.charge, hs.updated_ms),
            (
                Presence::Online,
                Some(Level::Percent(hs_next_pct)),
                Charge::Charging,
                due + 4,
            )
        );
        assert_eq!(
            (sp.presence, sp.level, sp.charge, sp.updated_ms),
            (
                Presence::Online,
                Some(Level::Percent(sp_pct)),
                Charge::Charging,
                due + 3,
            )
        );

        steelseries_sent(
            steelseries_input(
                &mut hub,
                OTHER,
                &[0x07, 0xB7, hs_raw, bad_spare, 8],
                due + 5,
            ),
            None,
        );
        let hs = by_key(&hub, &headset_key);
        let sp = by_key(&hub, &spare_key);
        assert_eq!(
            (hs.level, hs.charge, hs.updated_ms),
            (Some(Level::Percent(hs_pct)), Charge::Discharging, due + 5)
        );
        assert_eq!(
            (sp.presence, sp.level, sp.charge, sp.updated_ms),
            (
                Presence::Online,
                Some(Level::Percent(sp_pct)),
                Charge::Charging,
                due + 3,
            )
        );

        steelseries_sent(
            steelseries_input(&mut hub, OTHER, &[0x07, 0xB7, hs_next, 0xFF, 2], due + 6),
            None,
        );
        let hs = by_key(&hub, &headset_key);
        let sp = by_key(&hub, &spare_key);
        assert_eq!(
            (hs.level, hs.charge, hs.updated_ms),
            (Some(Level::Percent(hs_next_pct)), Charge::Charging, due + 6)
        );
        assert_eq!(
            (sp.presence, sp.level, sp.charge, sp.updated_ms),
            (
                Presence::Online,
                Some(Level::Percent(sp_pct)),
                Charge::Charging,
                due + 3,
            )
        );
        assert_eq!(hub.next_deadline(), None);
        steelseries_sent(hub.handle(HubInput::Tick, 1_000_000), None);
    }
}

#[test]
fn steelseries_rejects_malformed_or_foreign_frames_and_unmatched_roles() {
    let mut hub = hub();
    for (label, pid, interface, width) in [
        ("unknown PID", 0x22FF, 3, 65),
        ("station bootloader", 0x2245, 3, 64),
        ("wired GameDAC", 0x12CB, 4, 64),
        ("wrong interface", 0x2202, 4, 65),
        ("wrong width", 0x2202, 3, 64),
    ] {
        assert!(
            hub.select_group(&steelseries_group(pid, interface, width), |_, _| None)
                .is_none(),
            "{label}"
        );
    }
    let mut group = steelseries_group(0x2202, 3, 65);
    group.collections.push(Collection {
        id: CollectionId(3),
        ..group.collections[0].clone()
    });
    assert!(hub.select_group(&group, |_, _| None).is_none());
    group.collections[2] = Collection {
        id: CollectionId(3),
        ..group.collections[1].clone()
    };
    assert!(hub.select_group(&group, |_, _| None).is_none());

    steelseries_sent(
        hub.handle(HubInput::GroupArrived(steelseries_group(0x2202, 3, 65)), 0),
        None,
    );
    steelseries_sent(
        steelseries_input(&mut hub, RX, &[0, 0xB0, 3, 4, 3, 0], 1),
        None,
    );
    steelseries_state(&hub, Presence::Online, Some(100), Charge::Discharging);
    let original = hub.snapshot();
    for (collection, bytes) in [
        (RX, &[0, 0xB0, 3, 1, 3][..]),
        (RX, &[0, 0xB0, 3, 5, 1, 0]),
        (RX, &[0, 0xB0, 9, 2, 1, 0]),
        (RX, &[0, 0xB0, 3, 2, 4, 0]),
        (RX, &[0, 0xB1, 3, 2, 1, 0]),
        (RX, &[1, 0xB0, 3, 2, 1, 0]),
        (RX, &[0, 0xB9, 2]),
        (OTHER, &[0, 0xB7, 5]),
        (OTHER, &[0, 0xB9]),
        (OTHER, &[0, 0xBB, 0xFF]),
        (OTHER, &[0, 0xB5, 0, 0, 2, 2]),
    ] {
        assert!(
            steelseries_input(&mut hub, collection, bytes, 2).is_empty(),
            "{bytes:02x?}"
        );
    }
    assert!(
        hub.handle(
            HubInput::Report {
                collection: RX,
                origin: ReportOrigin::FeatureReply,
                bytes: vec![0, 0xB0, 3, 2, 1, 0],
            },
            2,
        )
        .is_empty()
    );
    assert_eq!(hub.snapshot(), original);

    for (pid, interface, rid, bad_level) in [(0x12E5, 4, 6, 9), (0x2290, 3, 1, 101)] {
        let mut hub = self::hub();
        hub.handle(
            HubInput::GroupArrived(steelseries_group(pid, interface, 64)),
            0,
        );
        let good = [rid, 0xB0, 0, 0, 1, 0, 4, 8, 8, 1, 2, 10, 3, 0, 8, 8];
        steelseries_sent(steelseries_input(&mut hub, RX, &good, 1), None);
        let original = hub.snapshot();
        assert_eq!(original.len(), 2);
        assert!(steelseries_input(&mut hub, RX, &good[..15], 2).is_empty());
        for (offset, byte) in [
            (0, 7),
            (1, 0xB1),
            (6, bad_level),
            (6, 0xFF),
            (14, 3),
            (15, 3),
        ] {
            let mut bad = good;
            bad[offset] = byte;
            assert!(
                steelseries_input(&mut hub, RX, &bad, 2).is_empty(),
                "{bad:02x?}"
            );
        }
        for bytes in [
            &[0x07, 0xB7, 4, 0][..],
            &[0x07, 0xB7, bad_level, 0xFF, 4],
            &[0x07, 0xB5, 0, 0],
            &[0x07, 0xB5, 0, 0, 0xFF],
            &[0x01, 0xB7, 4, 0, 2],
        ] {
            assert!(
                steelseries_input(&mut hub, OTHER, bytes, 2).is_empty(),
                "{bytes:02x?}"
            );
        }
        assert_eq!(hub.snapshot(), original);
    }
}

#[test]
fn steelseries_7_plus_passively_reads_both_documented_event_paths() {
    let mut hub = hub();
    let group = steelseries_group(0x2212, 3, 65);
    steelseries_sent(hub.handle(HubInput::GroupArrived(group), 0), None);
    steelseries_sent(hub.handle(HubInput::Tick, 1_500), Some((0, 65)));
    let push = [0, 0xB7, 3];
    steelseries_sent(steelseries_input(&mut hub, RX, &push, 1_501), None);
    steelseries_state(&hub, Presence::Online, Some(75), Charge::Unknown);
    let push = [0, 0xB7, 2];
    steelseries_sent(steelseries_input(&mut hub, OTHER, &push, 1_502), None);
    steelseries_state(&hub, Presence::Online, Some(50), Charge::Unknown);
    steelseries_sent(hub.handle(HubInput::Tick, 999_999), None);
    assert_eq!(hub.next_deadline(), None);
}

#[test]
fn steelseries_an_expired_arrival_grant_is_not_retried() {
    let mut hub = hub();
    let group = steelseries_group(0x12E5, 4, 64);
    steelseries_sent(hub.handle(HubInput::GroupArrived(group), 0), None);

    steelseries_sent(hub.handle(HubInput::Tick, 10_001), None);
    assert_eq!(hub.next_deadline(), None);
    steelseries_sent(hub.handle(HubInput::Tick, 100_000), None);
    steelseries_sent(hub.handle(HubInput::RefreshNow, 100_001), Some((6, 64)));
}

#[test]
fn steelseries_station_unknown_push_charge_never_rearms_the_radio_edge() {
    let mut hub = hub();
    let group = steelseries_group(0x12E5, 4, 64);
    steelseries_sent(hub.handle(HubInput::GroupArrived(group), 0), None);
    let request = Some((6, 64));
    steelseries_sent(hub.handle(HubInput::Tick, 5_000), request);
    steelseries_sent(
        steelseries_input(&mut hub, RX, &[7, 0xB5, 0, 0, 4], 5_001),
        None,
    );
    let up = [7, 0xB5, 0, 0, 8];
    steelseries_sent(steelseries_input(&mut hub, OTHER, &up, 5_002), request);
    steelseries_sent(
        steelseries_input(&mut hub, OTHER, &[7, 0xB7, 4, 0, 1], 5_003),
        None,
    );
    steelseries_sent(steelseries_input(&mut hub, RX, &up, 5_004), None);
    steelseries_state(&hub, Presence::Online, Some(50), Charge::Unknown);
}

#[test]
fn steelseries_station_passive_b7_updates_an_existing_reading_without_radio_evidence() {
    let mut hub = hub();
    let group = steelseries_group(0x2290, 3, 64);
    steelseries_sent(hub.handle(HubInput::GroupArrived(group), 0), None);
    steelseries_sent(hub.handle(HubInput::Tick, 5_000), Some((1, 64)));

    let unknown = [7, 0xB7, 79, 0, 1];
    let charging = [7, 0xB7, 80, 0, 2];
    assert!(steelseries_input(&mut hub, OTHER, &unknown, 5_001).is_empty());
    assert!(hub.snapshot().is_empty());
    steelseries_sent(steelseries_input(&mut hub, OTHER, &charging, 5_002), None);
    steelseries_state(&hub, Presence::Online, Some(80), Charge::Charging);
    steelseries_sent(steelseries_input(&mut hub, OTHER, &unknown, 5_003), None);
    steelseries_state(&hub, Presence::Online, Some(79), Charge::Unknown);

    let up = [7, 0xB5, 0, 0, 8];
    steelseries_sent(steelseries_input(&mut hub, OTHER, &up, 5_004), None);
    let down = [7, 0xB5, 0, 0, 4];
    steelseries_sent(steelseries_input(&mut hub, OTHER, &down, 5_005), None);
    assert!(steelseries_input(&mut hub, OTHER, &charging, 5_006).is_empty());
    assert!(steelseries_input(&mut hub, OTHER, &unknown, 5_007).is_empty());
    steelseries_state(&hub, Presence::Offline, Some(79), Charge::Unknown);
}

#[test]
fn steelseries_station_b0_reports_link_up_even_when_charge_is_unknown() {
    let mut hub = hub();
    let group = steelseries_group(0x2290, 3, 64);
    steelseries_sent(hub.handle(HubInput::GroupArrived(group), 0), None);
    steelseries_sent(hub.handle(HubInput::Tick, 5_000), Some((1, 64)));
    let linked = [1, 0xB0, 1, 0, 1, 0, 91, 0, 8, 1, 2, 10, 3, 0, 8, 1];
    steelseries_sent(steelseries_input(&mut hub, RX, &linked, 5_001), None);
    steelseries_sent(
        steelseries_input(&mut hub, OTHER, &[7, 0xB5, 0, 0, 8], 5_002),
        None,
    );
    steelseries_state(&hub, Presence::Online, Some(91), Charge::Unknown);
}

#[test]
fn steelseries_dongle_replays_charge_before_level_but_not_across_disconnect() {
    for disconnect in [false, true] {
        let mut hub = hub();
        let group = steelseries_group(0x2232, 3, 65);
        steelseries_sent(hub.handle(HubInput::GroupArrived(group), 0), None);
        steelseries_sent(hub.handle(HubInput::Tick, 1_500), Some((0, 65)));

        assert!(steelseries_input(&mut hub, OTHER, &[0, 0xBB, 1, 2], 1_501).is_empty());
        assert!(
            hub.snapshot().is_empty(),
            "charging alone must not register"
        );
        if disconnect {
            assert!(steelseries_input(&mut hub, OTHER, &[0, 0xB9, 2, 2], 1_502).is_empty());
            steelseries_sent(
                steelseries_input(&mut hub, OTHER, &[0, 0xB9, 3, 2], 1_503),
                Some((0, 65)),
            );
        }
        steelseries_sent(
            steelseries_input(&mut hub, OTHER, &[0, 0xB7, 80, 2], 1_504),
            None,
        );
        let charge = if disconnect {
            Charge::Unknown
        } else {
            Charge::Charging
        };
        steelseries_state(&hub, Presence::Online, Some(80), charge);
    }
}

fn hyperx_group(pid: u16, page: u16, usage: u16, width: u16) -> HidGroup {
    let command = Collection {
        id: RX,
        vid: 0x03F0,
        pid,
        usage_page: page,
        usage,
        interface: Some(3),
        input_len: width,
        input_report_05: None,
        output_len: width,
        feature_len: 0,
        product: String::new(),
    };
    let consumer = Collection {
        id: OTHER,
        usage_page: 0x000C,
        usage: 1,
        input_len: 2,
        output_len: 0,
        ..command.clone()
    };
    HidGroup {
        id: GroupId(1),
        collections: vec![consumer, command],
    }
}

fn hyperx_packet(width: usize, prefix: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0; width];
    bytes[..prefix.len()].copy_from_slice(prefix);
    bytes
}

fn hyperx_sent(out: Vec<HubOutput>, width: usize, prefix: &[u8]) {
    let sends: Vec<_> = out
        .into_iter()
        .filter(|output| *output != HubOutput::StateChanged)
        .collect();
    let expected: Vec<_> = (!prefix.is_empty())
        .then(|| HubOutput::Send {
            collection: RX,
            kind: ReportKind::Output,
            bytes: hyperx_packet(width, prefix),
            deadline: None,
            set_id: None,
        })
        .into_iter()
        .collect();
    assert_eq!(sends, expected);
}

fn hyperx_input(hub: &mut Hub, now: Ms, width: usize, prefix: &[u8], expected: &[u8]) {
    let out = hub.handle(
        HubInput::Report {
            collection: RX,
            origin: ReportOrigin::Input,
            bytes: hyperx_packet(width, prefix),
        },
        now,
    );
    hyperx_sent(out, width, expected);
}

#[test]
fn hyperx_hx66_replays_only_one_shots_and_passive_changes() {
    for (pid, name) in [
        (0x05B7, "HyperX Cloud III Wireless"),
        (0x0C9D, "HyperX Cloud III Wireless"),
        (0x0FCC, "HyperX Cloud III Wireless"),
        (0x0995, "HyperX Cloud II Core Wireless"),
    ] {
        let mut hub = hub();
        let group = hyperx_group(pid, 0xFF13, 1, 62);
        let selected = hub
            .select_group(&group, |_, _| panic!("no metadata gate"))
            .unwrap();
        assert_eq!(selected.command_report_id(), Some(0x66));
        assert!(selected.reads(RX) && selected.sends(RX) && !selected.opens(OTHER));
        hyperx_sent(
            hub.handle(HubInput::GroupArrived(group), 0),
            62,
            &[0x66, 0x82],
        );

        hyperx_input(&mut hub, 1, 62, &[0x66, 0x0D, 0x0F, 0x51, 73], &[]);
        hyperx_input(&mut hub, 2, 62, &[0x66, 0x0F, 1], &[]);
        hyperx_input(&mut hub, 3, 62, &[0x66, 0x0B, 1], &[]);
        hyperx_input(&mut hub, 4, 62, &[0x66, 0x89, 0x0F, 0x54, 75], &[]);
        hyperx_input(&mut hub, 5, 62, &[0x66, 0x82, 2], &[]);
        hyperx_input(&mut hub, 6, 62, &[0x66, 0x82, 1], &[0x66, 0x89]);
        hyperx_input(&mut hub, 7, 62, &[0x66, 0x82, 1], &[]);
        hyperx_input(&mut hub, 8, 62, &[0x66, 0x8A, 0], &[]);
        hyperx_input(
            &mut hub,
            9,
            62,
            &[0x66, 0x89, 0x0F, 0x54, 75],
            &[0x66, 0x8A],
        );
        hyperx_input(&mut hub, 10, 62, &[0x66, 0x8A, 0], &[]);
        let state = &hub.snapshot()[0];
        assert_eq!(state.name, name);
        assert_eq!(state.verification, Verification::SourceVerified);
        assert_eq!(state.kind, DeviceKind::Headset);
        assert_eq!(state.via, Via::Receiver);
        assert_eq!(state.source, Source::Query);
        assert_eq!(state.level, Some(Level::Percent(75)));
        assert_eq!(state.millivolts, Some(3924));
        assert_eq!(state.presence, Presence::Online);
        assert_eq!(state.charge, Charge::NotCharging);
        assert!(state.reports_changes);
        assert_eq!(state.poll_min_ms, None);
        let key = state.key.clone();

        hyperx_input(&mut hub, 11, 62, &[0x66, 0x0C, 1], &[]);
        hyperx_input(&mut hub, 12, 62, &[0x66, 0x0A, 1], &[]);
        assert_eq!(hub.snapshot()[0].charge, Charge::Charging);
        let last_reading = hub.snapshot().remove(0);
        let assert_presence = |hub: &Hub, presence: Presence, charge: Charge| {
            let state = &hub.snapshot()[0];
            assert_eq!(state.presence, presence);
            assert_eq!(state.charge, charge);
            assert_eq!(state.level, last_reading.level);
            assert_eq!(state.millivolts, last_reading.millivolts);
            assert_eq!(state.updated_ms, last_reading.updated_ms);
            assert_eq!(state.source, last_reading.source);
        };
        assert_eq!(hub.next_deadline(), None);
        assert_eq!(hub.audio_ready_at(&key), None);
        hyperx_sent(hub.handle(HubInput::Tick, 600_012), 62, &[]);
        hyperx_sent(hub.handle(HubInput::Activity(key), 600_013), 62, &[]);
        hyperx_input(&mut hub, 600_014, 62, &[0x66, 0x0B, 0], &[]);
        hyperx_input(&mut hub, 600_015, 62, &[0x66, 0x0D, 0, 0, 0], &[]);
        hyperx_input(&mut hub, 600_016, 62, &[0x66, 0x0F, 0], &[]);
        assert_presence(&hub, Presence::Offline, Charge::Unknown);
        hyperx_input(&mut hub, 600_017, 62, &[0x66, 0x0F, 1], &[]);
        hyperx_input(&mut hub, 600_018, 62, &[0x66, 0x0B, 1], &[]);
        assert_presence(&hub, Presence::Online, Charge::Unknown);

        hyperx_sent(hub.handle(HubInput::Resume, 600_019), 62, &[0x66, 0x82]);
        hyperx_input(&mut hub, 600_020, 62, &[0x66, 0x82, 1], &[0x66, 0x89]);
        hyperx_input(&mut hub, 600_021, 62, &[0x66, 0x89, 0, 0, 0], &[]);
        assert_presence(&hub, Presence::Offline, Charge::Unknown);

        hyperx_sent(hub.handle(HubInput::RefreshNow, 600_022), 62, &[0x66, 0x82]);
        hyperx_input(&mut hub, 600_023, 62, &[0x66, 0x82, 1], &[0x66, 0x89]);
        assert_presence(&hub, Presence::Online, Charge::Unknown);
        hyperx_sent(hub.handle(HubInput::Resume, 620_024), 62, &[0x66, 0x82]);
        hyperx_input(&mut hub, 620_025, 62, &[0x66, 0x82, 0], &[]);
        assert_presence(&hub, Presence::Offline, Charge::Unknown);
    }
}

#[test]
fn hyperx_alpha_keeps_audible_reads_after_a_push_without_charging_checks() {
    let mut hub = hub();
    let group = hyperx_group(0x098D, 0xFF43, 0x0202, 31);
    let selected = hub
        .select_group(&group, |_, _| panic!("no metadata gate"))
        .unwrap();
    assert_eq!(selected.command_report_id(), Some(0x21));
    assert!(selected.reads(RX) && selected.sends(RX) && !selected.opens(OTHER));
    hyperx_sent(
        hub.handle(HubInput::GroupArrived(group), 0),
        31,
        &[0x21, 0xBB, 3],
    );
    hyperx_input(&mut hub, 1, 31, &[0x21, 0xBB, 0x25, 94], &[]);
    hyperx_input(&mut hub, 2, 31, &[0x21, 0xBB, 0x24, 2], &[]);
    hyperx_input(&mut hub, 3, 31, &[0x21, 0xBC, 3, 2], &[]);
    hyperx_input(&mut hub, 4, 31, &[0x21, 0xBB, 0x0C, 0], &[]);
    hyperx_input(&mut hub, 5, 31, &[0x21, 0xBB, 3, 0], &[]);
    assert_eq!(hub.snapshot()[0].level, Some(Level::Percent(94)));
    assert_eq!(hub.snapshot()[0].source, Source::Push);
    hyperx_input(&mut hub, 6, 31, &[0x21, 0xBB, 3, 2], &[0x21, 0xBB, 0x0C]);
    hyperx_input(&mut hub, 7, 31, &[0x21, 0xBB, 0x26, 1], &[]);
    hyperx_input(&mut hub, 8, 31, &[0x21, 0xBB, 0x23, 1], &[]);
    hyperx_input(&mut hub, 9, 31, &[0x21, 0xBB, 0x0B, 85], &[]);
    hyperx_input(
        &mut hub,
        10,
        31,
        &[0x21, 0xBB, 0x0C, 0],
        &[0x21, 0xBB, 0x0B],
    );
    hyperx_input(
        &mut hub,
        11,
        31,
        &[0x21, 0xBB, 0x0B, 85, 0x0F, 0xFE, 1],
        &[],
    );
    hyperx_input(&mut hub, 12, 31, &[0x21, 0xBB, 0x26, 1], &[]);
    let state = &hub.snapshot()[0];
    assert_eq!(state.name, "HyperX Cloud Alpha Wireless");
    assert_eq!(state.verification, Verification::SourceVerified);
    assert_eq!(state.level, Some(Level::Percent(85)));
    assert_eq!(state.charge, Charge::Charging);
    assert_eq!(state.millivolts, None);
    assert!(!state.reports_changes);
    assert_eq!(state.poll_min_ms, Some(300_000));
    let key = state.key.clone();
    assert_eq!(hub.audio_ready_at(&key), Some(300_011));
    assert_eq!(hub.next_deadline(), None);
    hyperx_sent(
        hub.handle(HubInput::Activity(key.clone()), 300_010),
        31,
        &[],
    );
    hyperx_sent(hub.handle(HubInput::Tick, 300_011), 31, &[]);
    hyperx_sent(
        hub.handle(HubInput::Activity(key.clone()), 300_011),
        31,
        &[0x21, 0xBB, 3],
    );
    hyperx_input(
        &mut hub,
        300_012,
        31,
        &[0x21, 0xBB, 3, 2],
        &[0x21, 0xBB, 0x0C],
    );
    hyperx_input(
        &mut hub,
        300_013,
        31,
        &[0x21, 0xBB, 0x0C, 1],
        &[0x21, 0xBB, 0x0B],
    );
    hyperx_input(&mut hub, 300_014, 31, &[0x21, 0xBB, 0x0B, 84], &[]);
    assert_eq!(hub.audio_ready_at(&key), Some(900_014));
    hub.handle(HubInput::SetIntervals([(key.clone(), 1)].into()), 300_015);
    assert_eq!(hub.audio_ready_at(&key), Some(600_014));
    hyperx_sent(
        hub.handle(HubInput::Activity(key.clone()), 600_013),
        31,
        &[],
    );
    hyperx_sent(hub.handle(HubInput::Tick, 600_014), 31, &[]);
    hyperx_sent(
        hub.handle(HubInput::Activity(key.clone()), 600_014),
        31,
        &[0x21, 0xBB, 3],
    );
    hyperx_input(&mut hub, 600_015, 31, &[0x21, 0xBB, 3, 1], &[]);
    assert_eq!(hub.snapshot()[0].presence, Presence::Offline);
    assert_eq!(hub.snapshot()[0].level, Some(Level::Percent(84)));
    assert_eq!(hub.snapshot()[0].charge, Charge::Unknown);
    assert_eq!(hub.audio_ready_at(&key), None);
    hyperx_sent(
        hub.handle(HubInput::Activity(key.clone()), 900_014),
        31,
        &[],
    );
    hyperx_input(&mut hub, 900_015, 31, &[0x21, 0xBB, 0x24, 2], &[]);
    hyperx_sent(
        hub.handle(HubInput::Activity(key.clone()), 900_016),
        31,
        &[0x21, 0xBB, 3],
    );
    hyperx_input(&mut hub, 900_017, 31, &[0x21, 0xBB, 0x24, 1], &[]);
    hyperx_input(&mut hub, 900_018, 31, &[0x21, 0xBB, 3, 2], &[]);
    assert_eq!(hub.audio_ready_at(&key), None);
    hyperx_sent(hub.handle(HubInput::Resume, 900_019), 31, &[0x21, 0xBB, 3]);
    hyperx_input(&mut hub, 900_020, 31, &[0x21, 0xBB, 3, 1], &[]);
    hyperx_sent(
        hub.handle(HubInput::RefreshNow, 900_021),
        31,
        &[0x21, 0xBB, 3],
    );
}

#[test]
fn hyperx_wrong_windows_roles_widths_and_unsupported_protocols_do_not_open() {
    let hub = hub();
    for group in [
        hyperx_group(0x098D, 0xFF43, 0x0202, 64),
        hyperx_group(0x098D, 0xFF13, 1, 31),
        hyperx_group(0x1743, 0xFF43, 0x0202, 31),
        hyperx_group(0x1765, 0xFF43, 0x0202, 31),
        hyperx_group(0x0995, 0xFF13, 1, 64),
        hyperx_group(0x069F, 0xFF13, 1, 62),
        hyperx_group(0x069F, 0xFF13, 1, 64),
        hyperx_group(0x0795, 0xFF13, 1, 62),
        hyperx_group(0x0696, 0xFF13, 1, 62),
        hyperx_group(0x06BE, 0xFF13, 1, 62),
    ] {
        assert!(
            hub.select_group(&group, |_, _| panic!("no metadata gate"))
                .is_none()
        );
    }
    let alpha = hyperx_group(0x098D, 0xFF43, 0x0202, 31);
    for wrong in [
        Collection {
            vid: 0x0951,
            ..alpha.collections[1].clone()
        },
        Collection {
            interface: Some(2),
            ..alpha.collections[1].clone()
        },
        Collection {
            input_len: 64,
            ..alpha.collections[1].clone()
        },
        Collection {
            output_len: 0,
            ..alpha.collections[1].clone()
        },
    ] {
        assert!(
            hub.select_group(&group(wrong), |_, _| panic!("no metadata gate"))
                .is_none()
        );
    }
    let mut ambiguous = alpha;
    ambiguous.collections.push(Collection {
        id: CollectionId(3),
        ..ambiguous.collections[1].clone()
    });
    assert!(
        hub.select_group(&ambiguous, |_, _| panic!("no metadata gate"))
            .is_none()
    );
}

#[test]
fn hyperx_foreign_short_late_and_over_budget_replies_never_send() {
    let alpha = || hyperx_group(0x098D, 0xFF43, 0x0202, 31);
    let mut hub = hub();
    hyperx_sent(
        hub.handle(HubInput::GroupArrived(alpha()), 0),
        31,
        &[0x21, 0xBB, 3],
    );
    for (collection, origin, width) in [
        (OTHER, ReportOrigin::Input, 31),
        (RX, ReportOrigin::FeatureReply, 31),
        (RX, ReportOrigin::Input, 4),
        (RX, ReportOrigin::Input, 64),
    ] {
        hyperx_sent(
            hub.handle(
                HubInput::Report {
                    collection,
                    origin,
                    bytes: hyperx_packet(width, &[0x21, 0xBB, 3, 2]),
                },
                1,
            ),
            31,
            &[],
        );
    }
    hyperx_input(&mut hub, 20_000, 31, &[0x21, 0xBB, 3, 2], &[]);
    assert!(hub.snapshot().is_empty());
    hyperx_sent(hub.handle(HubInput::Tick, 20_001), 31, &[]);

    let mut hub = Hub::new(
        Catalog::builtin(),
        Policy {
            discovery_budget: 1,
            ..Policy::default()
        },
    );
    hyperx_sent(
        hub.handle(HubInput::GroupArrived(alpha()), 0),
        31,
        &[0x21, 0xBB, 3],
    );
    hyperx_input(&mut hub, 1, 31, &[0x21, 0xBB, 3, 2], &[]);
    hyperx_input(&mut hub, 2, 31, &[0x21, 0xBB, 0x0C, 1], &[]);
}

fn hyperx_universal_group(pid: u16, page: u16, usage: u16) -> HidGroup {
    let mut group = hyperx_group(pid, page, usage, 64);
    group.collections[1].interface = Some(2);
    group
}

fn hyperx_universal_alpha() -> HidGroup {
    hyperx_universal_group(0x08BE, 0xFF13, 0xFF00)
}

#[test]
fn hyperx_universal_valid_wake_push_cancels_grace_without_enabling_interval_reads() {
    for (pid, page, usage, kind, probes_link) in [
        (0x08BE, 0xFF13, 0xFF00, DeviceKind::Headset, true),
        (0x0F98, 0xFF00, 1, DeviceKind::Mouse, false),
    ] {
        let mut hub = hub();
        let group = hyperx_universal_group(pid, page, usage);
        let selected = hub
            .select_group(&group, |_, _| panic!("no metadata gate"))
            .expect("documented dedicated universal collection");
        assert_eq!(selected.command_report_id(), Some(0x50));
        assert!(selected.reads(RX) && selected.sends(RX) && !selected.opens(OTHER));
        let expected_probe: &[u8] = if probes_link { &[0x52, 1] } else { &[] };
        hyperx_sent(
            hub.handle(HubInput::GroupArrived(group), 0),
            64,
            expected_probe,
        );
        hyperx_sent(hub.handle(HubInput::Resume, 1), 64, &[]);
        hyperx_sent(hub.handle(HubInput::RefreshNow, 2), 64, &[]);
        hyperx_input(&mut hub, 3, 64, &[0x53, 1, 0], &[]);
        hyperx_input(&mut hub, 4, 64, &[0x51, 2, 35, 0], &[]);
        assert!(hub.snapshot().is_empty());
        assert_eq!(hub.next_deadline(), None);
        hyperx_input(&mut hub, 10, 64, &[0xFB, 0x0A, 1], &[]);
        assert_eq!(hub.next_deadline(), Some(2010));
        hyperx_input(
            &mut hub,
            2009,
            64,
            &[0x51, 2, 74, 1, 26, 0, 0x9C, 0x0F],
            &[],
        );
        let reading = hub.snapshot().remove(0);
        assert_eq!(reading.kind, kind);
        assert_eq!(reading.verification, Verification::SourceVerified);
        assert_eq!(reading.via, Via::Receiver);
        assert_eq!(reading.presence, Presence::Online);
        assert_eq!(reading.source, Source::Push);
        assert_eq!(reading.level, Some(Level::Percent(74)));
        assert_eq!(reading.millivolts, Some(3996));
        assert_eq!(reading.charge, Charge::Charging);
        assert!(!reading.reports_changes);
        assert_eq!(reading.poll_min_ms, None);
        assert_eq!(hub.audio_ready_at(&reading.key), None);
        assert_eq!(hub.next_deadline(), None);
        hyperx_sent(hub.handle(HubInput::Tick, 2010), 64, &[]);
        hub.handle(
            HubInput::SetIntervals([(reading.key.clone(), 1)].into()),
            2011,
        );
        hyperx_sent(
            hub.handle(HubInput::RefreshNow, 600_000),
            64,
            expected_probe,
        );
        hyperx_input(&mut hub, 600_001, 64, &[0x53, 1, 0], &[]);
        hyperx_sent(hub.handle(HubInput::Resume, 600_002), 64, expected_probe);
        hyperx_input(&mut hub, 600_003, 64, &[0x53, 1, 0], &[]);
        hyperx_sent(
            hub.handle(HubInput::Activity(reading.key), 600_004),
            64,
            &[],
        );
        hyperx_sent(hub.handle(HubInput::Tick, 600_005), 64, &[]);
    }
}

#[test]
fn hyperx_universal_52_01_probe_reads_50_02_only_when_linked() {
    let mut hub = hub();
    hyperx_sent(
        hub.handle(HubInput::GroupArrived(hyperx_universal_alpha()), 0),
        64,
        &[0x52, 1],
    );
    hyperx_input(&mut hub, 10, 64, &[0x53, 1, 1], &[0x50, 2]);
    hyperx_input(&mut hub, 20, 64, &[0x51, 2, 83, 0, 26, 0, 0x40, 0x0F], &[]);
    let reading = &hub.snapshot()[0];
    assert_eq!(reading.presence, Presence::Online);
    assert_eq!(reading.level, Some(Level::Percent(83)));
    assert_eq!(reading.charge, Charge::NotCharging);
    assert_eq!(reading.source, Source::Query);

    hyperx_sent(hub.handle(HubInput::RefreshNow, 50_000), 64, &[0x52, 1]);
    hyperx_input(&mut hub, 50_010, 64, &[0x53, 1, 0], &[]);
    assert_eq!(hub.snapshot()[0].presence, Presence::Offline);

    hyperx_input(&mut hub, 50_020, 64, &[0x53, 1, 1], &[]);
    assert_eq!(hub.snapshot()[0].presence, Presence::Offline);

    let mut zero_disc_hub = Hub::new(
        Catalog::builtin(),
        Policy {
            discovery_budget: 0,
            ..Policy::default()
        },
    );
    hyperx_sent(
        zero_disc_hub.handle(HubInput::GroupArrived(hyperx_universal_alpha()), 0),
        64,
        &[],
    );
    hyperx_sent(
        zero_disc_hub.handle(HubInput::RefreshNow, 100),
        64,
        &[0x52, 1],
    );
    hyperx_input(&mut zero_disc_hub, 105, 64, &[0xFB, 0x0A, 1], &[]);
    hyperx_input(&mut zero_disc_hub, 110, 64, &[0x53, 1, 1], &[0x50, 2]);
    hyperx_input(
        &mut zero_disc_hub,
        120,
        64,
        &[0x51, 2, 79, 0, 26, 0, 0x40, 0x0F],
        &[],
    );
    assert_eq!(zero_disc_hub.snapshot()[0].level, Some(Level::Percent(79)));
    assert_eq!(zero_disc_hub.snapshot()[0].source, Source::Query);
}

#[test]
fn hyperx_universal_53_01_01_with_dropped_or_unsent_50_02_does_not_suppress_wake() {
    let mut hub = hub();
    hyperx_sent(
        hub.handle(HubInput::GroupArrived(hyperx_universal_alpha()), 0),
        64,
        &[0x52, 1],
    );
    hyperx_input(&mut hub, 10, 64, &[0x53, 1, 1], &[0x50, 2]);
    assert!(hub.snapshot().is_empty());

    hyperx_input(&mut hub, 2_000, 64, &[0xFB, 0x0A, 1], &[]);
    assert_eq!(hub.next_deadline(), Some(4_000));
    hyperx_sent(hub.handle(HubInput::RefreshNow, 4_000), 64, &[]);
    hyperx_sent(hub.handle(HubInput::Tick, 4_000), 64, &[0x50, 2]);
    hyperx_input(
        &mut hub,
        4_010,
        64,
        &[0x51, 2, 70, 0, 26, 0, 0x20, 0x0F],
        &[],
    );
    assert_eq!(hub.snapshot()[0].presence, Presence::Online);
    assert_eq!(hub.snapshot()[0].level, Some(Level::Percent(70)));

    hyperx_input(&mut hub, 5_000, 64, &[0xFB, 0x0A, 0], &[]);
    assert_eq!(hub.snapshot()[0].presence, Presence::Offline);

    hyperx_sent(hub.handle(HubInput::RefreshNow, 10_000), 64, &[0x52, 1]);
    hyperx_input(&mut hub, 10_010, 64, &[0x53, 1, 1], &[0x50, 2]);
    assert_eq!(hub.snapshot()[0].presence, Presence::Offline);
    hub.handle(
        HubInput::WriteNotSent {
            collection: RX,
            bytes: hyperx_packet(64, &[0x50, 2]),
        },
        10_011,
    );
    hyperx_input(
        &mut hub,
        10_012,
        64,
        &[0x51, 2, 99, 0, 26, 0, 0x20, 0x0F],
        &[],
    );
    assert_eq!(hub.snapshot()[0].presence, Presence::Offline);
    assert_eq!(hub.snapshot()[0].level, Some(Level::Percent(70)));

    hyperx_sent(hub.handle(HubInput::RefreshNow, 10_020), 64, &[0x52, 1]);
    hyperx_input(&mut hub, 10_030, 64, &[0x53, 1, 1], &[0x50, 2]);
    assert_eq!(hub.snapshot()[0].presence, Presence::Offline);

    hyperx_input(&mut hub, 12_000, 64, &[0xFB, 0x0A, 1], &[]);
    assert_eq!(hub.next_deadline(), Some(14_000));
    hyperx_sent(hub.handle(HubInput::Tick, 14_000), 64, &[0x50, 2]);
    hyperx_input(
        &mut hub,
        14_010,
        64,
        &[0x51, 2, 68, 1, 26, 0, 0x10, 0x0F],
        &[],
    );
    assert_eq!(hub.snapshot()[0].presence, Presence::Online);
    assert_eq!(hub.snapshot()[0].level, Some(Level::Percent(68)));
    assert_eq!(hub.snapshot()[0].charge, Charge::Charging);
}

#[test]
fn hyperx_ngenuity3_cloud_iii_s_replay_and_pushes() {
    for pid in [0x06BE, 0x02CC] {
        let mut hub = hub();
        let group = HidGroup {
            id: GroupId(1),
            collections: vec![Collection {
                id: RX,
                vid: 0x03F0,
                pid,
                usage_page: 0x01C0,
                usage: 1,
                interface: Some(3),
                input_len: 64,
                input_report_05: None,
                output_len: 64,
                feature_len: 0,
                product: String::new(),
            }],
        };
        let selected = hub
            .select_group(&group, |_, _| panic!("no metadata gate"))
            .expect("cloud iii s collection");
        assert_eq!(selected.command_report_id(), Some(0x0C));
        assert!(selected.reads(RX) && selected.sends(RX));

        hyperx_sent(
            hub.handle(HubInput::GroupArrived(group), 0),
            64,
            &[0x0C, 0x02, 0x03, 0x01, 0x00, 0x02],
        );
        for ignored in [
            &[0x0C, 0x02, 0x03, 0x00, 0x00, 0x02, 0x02][..],
            &[0x0C, 0x02, 0x03, 0x01, 0x01, 0x02, 0x02],
            &[0x0C, 0x02, 0x03, 0x01, 0x00, 0x02, 0x03],
            &[0x0C, 0x02, 0x03, 0x01, 0x00, 0x02, 0xFE],
        ] {
            hyperx_input(&mut hub, 5, 64, ignored, &[]);
        }
        hyperx_input(
            &mut hub,
            10,
            64,
            &[0x0C, 0x02, 0x03, 0x01, 0x00, 0x02, 0x02],
            &[0x0C, 0x02, 0x03, 0x01, 0x00, 0x06],
        );
        hyperx_input(
            &mut hub,
            15,
            64,
            &[0x0C, 0x02, 0x03, 0x00, 0x00, 0x06, 12],
            &[],
        );
        hyperx_input(
            &mut hub,
            20,
            64,
            &[0x0C, 0x02, 0x03, 0x01, 0x00, 0x06, 76],
            &[0x0C, 0x02, 0x03, 0x01, 0x00, 0x48],
        );
        hyperx_input(
            &mut hub,
            25,
            64,
            &[0x0C, 0x02, 0x03, 0x00, 0x00, 0x48, 0x02],
            &[],
        );
        hyperx_input(
            &mut hub,
            30,
            64,
            &[0x0C, 0x02, 0x03, 0x01, 0x00, 0x48, 0x01],
            &[],
        );
        let state = &hub.snapshot()[0];
        assert_eq!(state.name, "HyperX Cloud III S Wireless");
        assert_eq!(state.kind, DeviceKind::Headset);
        assert_eq!(state.presence, Presence::Online);
        assert_eq!(state.level, Some(Level::Percent(76)));
        assert_eq!(state.charge, Charge::Charging);
        assert_eq!(state.source, Source::Query);
        assert!(state.reports_changes);

        hyperx_input(&mut hub, 40, 64, &[0x0D, 0x02, 0x03, 0x00, 0x01, 77], &[]);
        hyperx_input(&mut hub, 41, 64, &[0x0D, 0x02, 0x03, 0x00, 0x0A, 0x02], &[]);
        let state = &hub.snapshot()[0];
        assert_eq!(state.level, Some(Level::Percent(77)));
        assert_eq!(state.charge, Charge::Full);
        assert_eq!(state.source, Source::Push);

        for ignored in [
            &[0x0D, 0x02, 0x03, 0x00, 0x0C, 0x02][..],
            &[0x0D, 0x02, 0x03, 0x00, 0x0C, 0xFF],
            &[0x0D, 0x02, 0x03, 0x01, 0x0C, 0x00],
        ] {
            hyperx_input(&mut hub, 41, 64, ignored, &[]);
        }
        assert_eq!(hub.snapshot()[0].presence, Presence::Online);

        hyperx_input(&mut hub, 42, 64, &[0x0D, 0x02, 0x03, 0x00, 0x0C, 0x00], &[]);
        assert_eq!(hub.snapshot()[0].presence, Presence::Offline);

        hyperx_input(&mut hub, 43, 64, &[0x0D, 0x02, 0x03, 0x00, 0x0C, 0x01], &[]);
        assert_eq!(hub.snapshot()[0].presence, Presence::Online);

        hyperx_input(&mut hub, 44, 64, &[0x0D, 0x02, 0x03, 0x00, 0x0C, 0x00], &[]);
        assert_eq!(hub.snapshot()[0].presence, Presence::Offline);

        for off_state in [0x00, 0x01, 0xFF] {
            let at = 10_000 + Ms::from(off_state) * 100;
            hyperx_sent(
                hub.handle(HubInput::RefreshNow, at),
                64,
                &[0x0C, 0x02, 0x03, 0x01, 0x00, 0x02],
            );
            hyperx_input(
                &mut hub,
                at + 10,
                64,
                &[0x0C, 0x02, 0x03, 0x01, 0x00, 0x02, off_state],
                &[],
            );
            assert_eq!(hub.snapshot()[0].presence, Presence::Offline);
            assert_eq!(hub.snapshot()[0].level, Some(Level::Percent(77)));
        }

        hyperx_sent(
            hub.handle(HubInput::RefreshNow, 40_000),
            64,
            &[0x0C, 0x02, 0x03, 0x01, 0x00, 0x02],
        );
        hyperx_input(
            &mut hub,
            40_010,
            64,
            &[0x0C, 0x02, 0x03, 0x01, 0x00, 0x02, 0x02],
            &[0x0C, 0x02, 0x03, 0x01, 0x00, 0x06],
        );
        hyperx_input(
            &mut hub,
            40_020,
            64,
            &[0x0C, 0x02, 0x03, 0x01, 0x00, 0x06, 75],
            &[0x0C, 0x02, 0x03, 0x01, 0x00, 0x48],
        );
        assert_eq!(hub.snapshot()[0].presence, Presence::Online);
        hyperx_input(
            &mut hub,
            40_030,
            64,
            &[0x0C, 0x02, 0x03, 0x01, 0x00, 0x48, 0xFF],
            &[],
        );
        assert_eq!(hub.snapshot()[0].presence, Presence::Offline);
        hyperx_sent(
            hub.handle(HubInput::RefreshNow, 40_031),
            64,
            &[0x0C, 0x02, 0x03, 0x01, 0x00, 0x02],
        );
    }
}

#[test]
fn hyperx_universal_sends_only_one_exact_fallback_after_a_valid_edge_without_a_push() {
    let mut hub = hub();
    hyperx_sent(
        hub.handle(HubInput::GroupArrived(hyperx_universal_alpha()), 0),
        64,
        &[0x52, 1],
    );
    hyperx_input(&mut hub, 0, 64, &[0x53, 1, 0], &[]);
    for (collection, origin, width, prefix) in [
        (OTHER, ReportOrigin::Input, 64, &[0xFB, 0x0A, 1][..]),
        (RX, ReportOrigin::FeatureReply, 64, &[0xFB, 0x0A, 1]),
        (RX, ReportOrigin::Input, 63, &[0xFB, 0x0A, 1]),
        (RX, ReportOrigin::Input, 65, &[0xFB, 0x0A, 1]),
        (RX, ReportOrigin::Input, 64, &[0xFB, 0x4A, 1]),
        (RX, ReportOrigin::Input, 64, &[0xFB, 0x0A, 2]),
        (RX, ReportOrigin::Input, 64, &[0x53, 1, 1]),
        (RX, ReportOrigin::Input, 64, &[0x66, 0x0B, 1]),
    ] {
        hyperx_sent(
            hub.handle(
                HubInput::Report {
                    collection,
                    origin,
                    bytes: hyperx_packet(width, prefix),
                },
                1,
            ),
            64,
            &[],
        );
        assert_eq!(hub.next_deadline(), None);
    }
    hyperx_input(&mut hub, 2, 64, &[0xFB, 0x0A, 1], &[]);
    hyperx_input(&mut hub, 1000, 64, &[0xFB, 0x0A, 1], &[]);
    assert_eq!(hub.next_deadline(), Some(2002));

    for (index, frame) in [
        &[0x51, 3, 78, 0][..],
        &[0x51, 0x42, 78, 0],
        &[0x51, 0x82, 78, 0],
        &[0x51, 0xC2, 78, 0],
        &[0x51, 2, 101, 0],
        &[0x51, 2, 78, 4],
        &[
            0xFF, 1, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 0x50, 0x42, 0,
        ],
        &[0xFF, 1, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 0x52, 1, 0],
        &[0xFF, 1, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 0x50, 2, 3],
        &[0xFF, 1, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 0x50, 2, 0],
    ]
    .into_iter()
    .enumerate()
    {
        hyperx_input(&mut hub, 1500 + index as Ms, 64, frame, &[]);
        assert_eq!(hub.next_deadline(), Some(2002));
        assert!(hub.snapshot().is_empty());
    }
    hyperx_sent(hub.handle(HubInput::Tick, 2001), 64, &[]);
    hyperx_sent(hub.handle(HubInput::Tick, 2002), 64, &[0x50, 2]);
    hyperx_input(&mut hub, 2003, 64, &[0x51, 0x42, 78, 0], &[]);
    hyperx_input(&mut hub, 2004, 64, &[0x51, 3, 78, 0], &[]);
    hyperx_input(&mut hub, 2005, 64, &[0x51, 2, 78, 4], &[]);
    assert!(hub.snapshot().is_empty());
    hyperx_input(
        &mut hub,
        2006,
        64,
        &[0x51, 2, 78, 2, 26, 0, 0x80, 0x0F],
        &[],
    );
    let state = &hub.snapshot()[0];
    assert_eq!(state.level, Some(Level::Percent(78)));
    assert_eq!(state.charge, Charge::Full);
    assert_eq!(state.source, Source::Query);
    assert_eq!(hub.next_deadline(), None);
    hyperx_input(&mut hub, 4000, 64, &[0xFB, 0x0A, 1], &[]);
    hyperx_input(&mut hub, 4001, 64, &[0x51, 2, 99, 0], &[]);
    hyperx_sent(hub.handle(HubInput::Tick, 6000), 64, &[]);
    assert_eq!(hub.snapshot()[0].level, Some(Level::Percent(78)));
}

#[test]
fn hyperx_universal_down_cancels_grace_and_pending_reply_without_refreshing_the_sample() {
    let mut hub = hub();
    hyperx_sent(
        hub.handle(HubInput::GroupArrived(hyperx_universal_alpha()), 0),
        64,
        &[0x52, 1],
    );
    hyperx_input(&mut hub, 0, 64, &[0x53, 1, 0], &[]);
    hyperx_input(&mut hub, 1, 64, &[0xFB, 0x0A, 1], &[]);
    hyperx_input(&mut hub, 2, 64, &[0x51, 2, 67, 1, 26, 0, 0x21, 0x0F], &[]);
    let reading = hub.snapshot().remove(0);
    hyperx_input(&mut hub, 3, 64, &[0xFB, 0x0A, 0], &[]);
    let assert_last_sample = |hub: &Hub, presence| {
        let state = &hub.snapshot()[0];
        assert_eq!(state.presence, presence);
        assert_eq!(state.charge, Charge::Unknown);
        assert_eq!(state.level, reading.level);
        assert_eq!(state.millivolts, reading.millivolts);
        assert_eq!(state.updated_ms, reading.updated_ms);
        assert_eq!(state.source, reading.source);
    };
    assert_last_sample(&hub, Presence::Offline);
    hyperx_input(&mut hub, 4, 64, &[0xFB, 0x0A, 1], &[]);
    assert_last_sample(&hub, Presence::Online);
    hyperx_input(&mut hub, 2003, 64, &[0xFB, 0x0A, 0], &[]);
    assert_eq!(hub.next_deadline(), None);
    hyperx_sent(hub.handle(HubInput::Tick, 2004), 64, &[]);
    hyperx_input(&mut hub, 2005, 64, &[0x51, 2, 86, 1], &[]);
    assert_last_sample(&hub, Presence::Offline);

    hyperx_input(&mut hub, 3000, 64, &[0xFB, 0x0A, 1], &[]);
    hyperx_sent(hub.handle(HubInput::Tick, 5000), 64, &[0x50, 2]);
    hyperx_input(&mut hub, 5001, 64, &[0xFB, 0x0A, 0], &[]);
    assert_eq!(hub.next_deadline(), None);
    hyperx_input(&mut hub, 5002, 64, &[0x51, 2, 86, 1], &[]);
    assert_last_sample(&hub, Presence::Offline);

    hyperx_input(&mut hub, 6000, 64, &[0xFB, 0x0A, 1], &[]);
    hyperx_sent(hub.handle(HubInput::Tick, 8000), 64, &[0x50, 2]);
    hyperx_input(&mut hub, 9001, 64, &[0x51, 2, 86, 1], &[]);
    assert_last_sample(&hub, Presence::Online);
    hyperx_input(&mut hub, 9900, 64, &[0xFB, 0x0A, 1], &[]);
    hyperx_sent(hub.handle(HubInput::Tick, 12_000), 64, &[]);
}

fn hyperx_universal_status_down_cancels_wake(after_fallback: bool) {
    let mut hub = hub();
    hyperx_sent(
        hub.handle(HubInput::GroupArrived(hyperx_universal_alpha()), 0),
        64,
        &[0x52, 1],
    );
    hyperx_input(&mut hub, 1, 64, &[0x53, 1, 0], &[]);
    hyperx_input(&mut hub, 10, 64, &[0xFB, 0x0A, 1], &[]);
    hyperx_input(&mut hub, 11, 64, &[0x51, 2, 74, 1, 26, 0, 0x9C, 0x0F], &[]);
    let mut expected = hub.snapshot().remove(0);
    hyperx_input(&mut hub, 12, 64, &[0xFB, 0x0A, 0], &[]);
    hyperx_input(&mut hub, 13, 64, &[0xFB, 0x0A, 1], &[]);

    for (collection, origin, width, frame) in [
        (OTHER, ReportOrigin::Input, 64, [0x53, 1, 0]),
        (RX, ReportOrigin::FeatureReply, 64, [0x53, 1, 0]),
        (RX, ReportOrigin::Input, 63, [0x53, 1, 0]),
        (RX, ReportOrigin::Input, 65, [0x53, 1, 0]),
        (RX, ReportOrigin::Input, 64, [0x53, 0x41, 0]),
        (RX, ReportOrigin::Input, 64, [0x53, 2, 0]),
        (RX, ReportOrigin::Input, 64, [0x53, 1, 2]),
        (RX, ReportOrigin::Input, 64, [0x53, 1, 1]),
    ] {
        hyperx_sent(
            hub.handle(
                HubInput::Report {
                    collection,
                    origin,
                    bytes: hyperx_packet(width, &frame),
                },
                1013,
            ),
            64,
            &[],
        );
        assert_eq!(hub.next_deadline(), Some(2013));
        assert_eq!(hub.snapshot()[0].presence, Presence::Online);
    }

    let down = if after_fallback {
        hyperx_sent(hub.handle(HubInput::Tick, 2013), 64, &[0x50, 2]);
        2014
    } else {
        2012
    };

    hyperx_input(&mut hub, down, 64, &[0x53, 1, 0], &[]);
    hyperx_sent(hub.handle(HubInput::Tick, 2015), 64, &[]);
    hyperx_input(&mut hub, 2016, 64, &[0x53, 1, 1], &[]);
    hyperx_input(
        &mut hub,
        2017,
        64,
        &[0x51, 2, 92, 1, 26, 0, 0x88, 0x0F],
        &[],
    );
    assert_eq!(hub.next_deadline(), None);
    expected.presence = Presence::Offline;
    expected.charge = Charge::Unknown;
    assert_eq!(hub.snapshot(), [expected]);
}

#[test]
fn hyperx_universal_exact_asleep_status_cancels_grace() {
    hyperx_universal_status_down_cancels_wake(false);
}

#[test]
fn hyperx_universal_exact_asleep_status_cancels_pending_reply() {
    hyperx_universal_status_down_cancels_wake(true);
}

#[test]
fn hyperx_universal_zero_budget_never_retries_or_sends() {
    let mut hub = Hub::new(
        Catalog::builtin(),
        Policy {
            discovery_budget: 0,
            ..Policy::default()
        },
    );
    hyperx_sent(
        hub.handle(HubInput::GroupArrived(hyperx_universal_alpha()), 0),
        64,
        &[],
    );
    hyperx_input(&mut hub, 1, 64, &[0xFB, 0x0A, 1], &[]);
    assert_eq!(hub.next_deadline(), Some(2001));
    hyperx_sent(hub.handle(HubInput::Tick, 2001), 64, &[]);
    assert_eq!(hub.next_deadline(), None);
    hyperx_input(&mut hub, 2002, 64, &[0x51, 2, 85, 0], &[]);
    assert!(hub.snapshot().is_empty());
    hyperx_sent(hub.handle(HubInput::Tick, 20_000), 64, &[]);
}

#[test]
fn hyperx_universal_denies_wrong_roles_and_unverified_targets() {
    let hub = hub();
    let alpha = hyperx_universal_alpha();
    let command = &alpha.collections[1];
    for wrong in [
        Collection {
            interface: Some(0),
            ..command.clone()
        },
        Collection {
            usage: 1,
            ..command.clone()
        },
        Collection {
            usage_page: 0xFF00,
            ..command.clone()
        },
        Collection {
            input_len: 63,
            ..command.clone()
        },
        Collection {
            output_len: 65,
            ..command.clone()
        },
        Collection {
            pid: 0x0ABE,
            ..command.clone()
        },
    ] {
        assert!(
            hub.select_group(&group(wrong), |_, _| panic!("no metadata gate"))
                .is_none()
        );
    }
    let mut ambiguous = alpha;
    ambiguous.collections.push(Collection {
        id: CollectionId(3),
        ..ambiguous.collections[1].clone()
    });
    assert!(
        hub.select_group(&ambiguous, |_, _| panic!("no metadata gate"))
            .is_none()
    );
    for (pid, page, usage, interface) in [
        (0x0AC1, 0xFF90, 0xFF00, 3),
        (0x0CC1, 0xFF90, 0xFF00, 3),
        (0x0BC1, 0xFF90, 0xFF00, 3),
        (0x06C1, 0xFF90, 0xFF00, 3),
        (0x01BF, 0xFF90, 0xFF00, 3),
        (0x01C5, 0xFF90, 0xFF00, 3),
        (0x0D97, 0xFF00, 1, 2),
        (0x0AB5, 0xFF00, 1, 2),
        (0x0DA0, 0xFF00, 1, 2),
    ] {
        let mut group = hyperx_universal_group(pid, page, usage);
        group.collections[1].interface = Some(interface);
        assert!(
            hub.select_group(&group, |_, _| panic!("no metadata gate"))
                .is_none()
        );
    }
}

const SONIX_UP: &[u8] = &[0x05, 0x08, 0x01, 0x01];
const SONIX_DOWN: &[u8] = &[0x05, 0x08, 0x02, 0x01];
const SONIX_PUSH: &[u8] = &[0x05, 0x07, 0x01, 0x51, 0x01];
const SONIX_PULSE: &[u8] = &[0x05, 0x0D, 0x64];

const SONIX_OK: &[u8] = &[0, 1, 0x08, 0x81, 1, 0, 0, 24];
const SONIX_PENDING: &[u8] = &[0, 2, 0x08, 0x81, 1];
const SONIX_ASLEEP: &[u8] = &[0, 5, 0x08, 0x81, 1];
const SONIX_FOREIGN: &[u8] = &[0, 1, 0x08, 0x81, 2, 0, 0, 99];

fn sonix_group(pid: u16) -> HidGroup {
    let rx = Collection {
        id: RX,
        vid: 0x3710,
        pid,
        usage_page: 0xFF01,
        usage: 1,
        interface: Some(1),
        input_len: 8,
        input_report_05: Some(true),
        output_len: 0,
        feature_len: 0,
        product: String::new(),
    };
    let tx = Collection {
        id: OTHER,
        interface: Some(3),
        usage_page: 0xFFFF,
        input_len: 0,
        feature_len: 65,
        input_report_05: None,
        ..rx.clone()
    };
    HidGroup {
        id: GroupId(1),
        collections: vec![rx, tx],
    }
}

fn sonix_report(
    hub: &mut Hub,
    now: Ms,
    collection: CollectionId,
    origin: ReportOrigin,
    width: usize,
    prefix: &[u8],
) -> Vec<HubOutput> {
    hub.handle(
        HubInput::Report {
            collection,
            origin,
            bytes: hyperx_packet(width, prefix),
        },
        now,
    )
}

fn sonix_input(hub: &mut Hub, now: Ms, prefix: &[u8]) -> Vec<HubOutput> {
    sonix_report(hub, now, RX, ReportOrigin::Input, 8, prefix)
}

fn sonix_mailbox(hub: &mut Hub, now: Ms, prefix: &[u8]) -> Vec<HubOutput> {
    sonix_report(hub, now, OTHER, ReportOrigin::FeatureReply, 65, prefix)
}

fn sonix_send(out: Vec<HubOutput>, expected: Option<(ReportKind, Ms)>) -> Option<FeatureSetId> {
    let sent: Vec<_> = out
        .into_iter()
        .filter(|e| *e != HubOutput::StateChanged)
        .collect();
    let Some((kind, at)) = expected else {
        assert!(sent.is_empty(), "unexpected operation: {sent:?}");
        return None;
    };
    let mut bytes = vec![0; 65];
    if kind == ReportKind::SetFeature {
        bytes[2..5].copy_from_slice(&[8, 0x81, 1]);
        bytes[63] = 0x8A;
    }
    let [
        HubOutput::Send {
            collection,
            kind: sent_kind,
            bytes: sent_bytes,
            deadline,
            set_id,
        },
    ] = sent.as_slice()
    else {
        panic!("expected one {kind:?}, got {sent:?}");
    };
    assert_eq!(
        (*collection, *sent_kind, sent_bytes, *deadline),
        (OTHER, kind, &bytes, Some(at))
    );
    assert_eq!(set_id.is_some(), kind == ReportKind::SetFeature);
    *set_id
}

fn sonix_complete_set(hub: &mut Hub, at: Ms, collection: CollectionId, id: FeatureSetId) {
    sonix_send(
        hub.handle(HubInput::FeatureSetComplete { collection, id }, at),
        None,
    );
}

fn sonix_ready_mailbox(hub: &mut Hub, at: Ms, response: &[u8], deadline: Ms) -> FeatureSetId {
    let out = sonix_mailbox(hub, at, response);
    let id = sonix_send(out, Some((ReportKind::SetFeature, deadline))).unwrap();
    sonix_complete_set(hub, at, OTHER, id);
    id
}

fn sonix_arrival(hub: &mut Hub, pid: u16, deadline: Ms) {
    sonix_send(
        hub.handle(HubInput::GroupArrived(sonix_group(pid)), 0),
        Some((ReportKind::GetFeature, deadline)),
    );
}

fn sonix_snapshot(hub: &Hub, percent: u8, charge: Charge, source: Source) {
    let states = hub.snapshot();
    assert_eq!(states.len(), 1);
    assert_eq!(states[0].level, Some(Level::Percent(percent)));
    assert_eq!(states[0].charge, charge);
    assert_eq!(states[0].source, source);
    assert_eq!(states[0].via, Via::Receiver);
    assert_eq!(states[0].verification, Verification::SourceVerified);
}

#[test]
fn sonix_link_edge_grace_is_not_a_pulse_and_a_push_suppresses_it() {
    let mut hub = hub();
    sonix_arrival(&mut hub, 0x5402, 1_000);
    sonix_send(hub.handle(HubInput::Tick, 1_000), None);
    sonix_send(sonix_input(&mut hub, 2_000, SONIX_PULSE), None);
    sonix_send(sonix_input(&mut hub, 2_010, SONIX_UP), None);
    sonix_send(sonix_input(&mut hub, 2_020, SONIX_PULSE), None);
    sonix_send(sonix_input(&mut hub, 2_500, SONIX_UP), None);
    sonix_send(hub.handle(HubInput::Tick, 4_009), None);
    sonix_send(sonix_input(&mut hub, 4_009, SONIX_PUSH), None);
    sonix_send(hub.handle(HubInput::Tick, 4_010), None);
    sonix_snapshot(&hub, 81, Charge::Charging, Source::Push);
    assert_eq!(hub.snapshot()[0].presence, Presence::Online);

    sonix_send(sonix_input(&mut hub, 5_000, SONIX_DOWN), None);
    sonix_send(sonix_input(&mut hub, 65_000, SONIX_PULSE), None);
    assert_ne!(hub.snapshot()[0].presence, Presence::Online);
    sonix_send(sonix_input(&mut hub, 70_000, SONIX_UP), None);
    sonix_send(sonix_input(&mut hub, 71_000, SONIX_UP), None);
    sonix_send(hub.handle(HubInput::Tick, 71_999), None);
    sonix_send(
        hub.handle(HubInput::Tick, 72_000),
        Some((ReportKind::GetFeature, 73_000)),
    );
    sonix_send(hub.handle(HubInput::Tick, 73_000), None);
    sonix_send(sonix_input(&mut hub, 74_000, SONIX_UP), None);
    sonix_send(hub.handle(HubInput::Tick, 80_000), None);
}

#[test]
fn sonix_awake_uses_shared_interval_and_requires_a_fresh_linked_pulse() {
    let mut hub = hub();
    sonix_arrival(&mut hub, 0x5402, 1_000);
    sonix_send(hub.handle(HubInput::Tick, 1_000), None);
    sonix_send(sonix_input(&mut hub, 2_000, SONIX_UP), None);
    sonix_send(sonix_input(&mut hub, 2_100, SONIX_PUSH), None);
    let state = hub.snapshot().pop().unwrap();
    assert_eq!(state.poll_min_ms, Some(60_000));
    let key = state.key;
    let interval = |ms| HubInput::SetIntervals([(key.clone(), ms)].into());
    sonix_send(hub.handle(interval(1_000), 2_100), None);
    sonix_send(sonix_input(&mut hub, 62_099, SONIX_PULSE), None);
    sonix_send(hub.handle(HubInput::Tick, 62_100), None);
    sonix_send(hub.handle(HubInput::Activity(key.clone()), 62_100), None);
    sonix_send(
        sonix_report(
            &mut hub,
            62_100,
            RX,
            ReportOrigin::FeatureReply,
            8,
            SONIX_PULSE,
        ),
        None,
    );
    sonix_send(
        sonix_input(&mut hub, 62_100, SONIX_PULSE),
        Some((ReportKind::GetFeature, 63_100)),
    );
    sonix_send(sonix_input(&mut hub, 62_101, SONIX_PULSE), None);
    sonix_send(hub.handle(HubInput::RefreshNow, 62_102), None);
    sonix_send(hub.handle(HubInput::Tick, 63_100), None);
    sonix_send(hub.handle(interval(180_000), 63_100), None);
    sonix_send(sonix_input(&mut hub, 242_101, SONIX_PULSE), None);
    sonix_send(hub.handle(HubInput::Tick, 242_102), None);
    sonix_send(
        sonix_input(&mut hub, 242_102, SONIX_PULSE),
        Some((ReportKind::GetFeature, 243_102)),
    );
}

#[test]
fn sonix_busy_get_first_and_awake_reply_after_four_operations() {
    let mut hub = hub();
    sonix_arrival(&mut hub, 0x5402, 1_000);
    sonix_send(hub.handle(HubInput::Tick, 1_000), None);
    sonix_send(sonix_input(&mut hub, 2_000, SONIX_UP), None);
    sonix_send(sonix_input(&mut hub, 2_100, SONIX_PUSH), None);
    let deadline = 63_100;
    let get = Some((ReportKind::GetFeature, deadline));
    sonix_send(sonix_input(&mut hub, 62_100, SONIX_PULSE), get);
    sonix_send(sonix_mailbox(&mut hub, 62_100, &[0, 2, 1, 0x84, 4]), None);
    sonix_send(hub.handle(HubInput::Tick, 62_119), None);
    sonix_send(hub.handle(HubInput::Tick, 62_120), get);
    sonix_send(sonix_mailbox(&mut hub, 62_120, SONIX_PENDING), None);
    sonix_send(hub.handle(HubInput::Tick, 62_140), get);
    sonix_ready_mailbox(&mut hub, 62_140, SONIX_FOREIGN, deadline);
    sonix_send(sonix_mailbox(&mut hub, 62_141, SONIX_OK), None);
    sonix_snapshot(&hub, 81, Charge::Charging, Source::Push);
    sonix_send(hub.handle(HubInput::Tick, 62_160), get);
    sonix_send(sonix_mailbox(&mut hub, 62_160, SONIX_OK), None);
    sonix_snapshot(&hub, 24, Charge::Charging, Source::Query);
    assert_eq!(hub.next_deadline(), None);
}

#[test]
fn sonix_resends_once_only_after_matching_pending_and_a_stable_reset() {
    let mut hub = hub();
    sonix_arrival(&mut hub, 0x5402, 1_000);
    let get = Some((ReportKind::GetFeature, 1_000));
    let initial = sonix_ready_mailbox(&mut hub, 0, SONIX_FOREIGN, 1_000);
    for (at, mailbox) in [
        (20, SONIX_FOREIGN),
        (40, SONIX_FOREIGN),
        (60, SONIX_FOREIGN),
        (80, SONIX_PENDING),
        (100, SONIX_FOREIGN),
        (120, SONIX_FOREIGN),
    ] {
        sonix_send(hub.handle(HubInput::Tick, at), get);
        sonix_send(sonix_mailbox(&mut hub, at, mailbox), None);
    }
    sonix_send(hub.handle(HubInput::Tick, 140), get);
    let out = sonix_mailbox(&mut hub, 140, SONIX_FOREIGN);
    let resend = sonix_send(out, Some((ReportKind::SetFeature, 1_000))).unwrap();
    sonix_complete_set(&mut hub, 140, OTHER, initial);
    sonix_send(hub.handle(HubInput::Tick, 160), None);
    sonix_complete_set(&mut hub, 160, OTHER, resend);
    for at in (180..1_000).step_by(20) {
        sonix_send(hub.handle(HubInput::Tick, at), get);
        sonix_send(
            sonix_mailbox(
                &mut hub,
                at,
                if at == 180 {
                    SONIX_PENDING
                } else {
                    SONIX_FOREIGN
                },
            ),
            None,
        );
    }
    sonix_send(hub.handle(HubInput::Tick, 1_000), None);
    sonix_send(sonix_mailbox(&mut hub, 1_001, SONIX_OK), None);
    sonix_send(hub.handle(HubInput::Tick, 600_000), None);
    assert_eq!(hub.next_deadline(), None);
    assert!(hub.snapshot().iter().all(|s| s.level.is_none()));
}

#[test]
fn sonix_rejects_wrong_echo_width_role_and_level_then_05_is_final() {
    let mut hub = hub();
    sonix_arrival(&mut hub, 0x5402, 1_000);
    sonix_send(sonix_input(&mut hub, 0, SONIX_PUSH), None);
    sonix_ready_mailbox(&mut hub, 0, SONIX_OK, 1_000);
    for (at, reply) in [
        (20, SONIX_OK),
        (40, SONIX_FOREIGN),
        (60, &[0, 1, 0x08, 0x81, 1, 0, 0, 101][..]),
        (80, &[0, 5, 0x08, 0x85, 1][..]),
    ] {
        sonix_send(
            hub.handle(HubInput::Tick, at),
            Some((ReportKind::GetFeature, 1_000)),
        );
        sonix_send(sonix_mailbox(&mut hub, at, reply), None);
        sonix_snapshot(&hub, 81, Charge::Charging, Source::Push);
    }
    sonix_send(
        hub.handle(HubInput::Tick, 100),
        Some((ReportKind::GetFeature, 1_000)),
    );
    for (collection, origin, width, bytes) in [
        (RX, ReportOrigin::FeatureReply, 65, SONIX_OK),
        (OTHER, ReportOrigin::Input, 65, SONIX_OK),
        (OTHER, ReportOrigin::FeatureReply, 64, SONIX_OK),
    ] {
        sonix_send(
            sonix_report(&mut hub, 100, collection, origin, width, bytes),
            None,
        );
    }
    sonix_send(sonix_mailbox(&mut hub, 120, SONIX_ASLEEP), None);
    sonix_snapshot(&hub, 81, Charge::Charging, Source::Push);
    assert_eq!(hub.snapshot()[0].presence, Presence::Asleep);
    sonix_send(hub.handle(HubInput::Tick, 140), None);
    sonix_send(sonix_mailbox(&mut hub, 141, SONIX_OK), None);
    sonix_send(sonix_input(&mut hub, 90_000, SONIX_PULSE), None);
    assert_eq!(hub.next_deadline(), None);
}

#[test]
fn sonix_down_cancels_and_the_earlier_grant_expiry_caps_operations() {
    let mut hub = Hub::new(
        Catalog::builtin(),
        Policy {
            discovery_ms: 70,
            ..Policy::default()
        },
    );
    sonix_arrival(&mut hub, 0x5402, 70);
    sonix_send(sonix_input(&mut hub, 0, SONIX_PUSH), None);
    sonix_ready_mailbox(&mut hub, 0, &[], 70);
    sonix_send(
        hub.handle(HubInput::Tick, 20),
        Some((ReportKind::GetFeature, 70)),
    );
    sonix_send(sonix_input(&mut hub, 21, SONIX_DOWN), None);
    sonix_send(sonix_mailbox(&mut hub, 22, SONIX_OK), None);
    sonix_send(hub.handle(HubInput::Tick, 70), None);
    assert_eq!(hub.snapshot()[0].level, Some(Level::Percent(81)));
    assert_ne!(hub.snapshot()[0].presence, Presence::Online);

    sonix_send(sonix_input(&mut hub, 100, SONIX_UP), None);
    sonix_send(hub.handle(HubInput::Tick, 2_100), None);
    sonix_send(hub.handle(HubInput::Tick, 100_000), None);
    assert_eq!(hub.next_deadline(), None);
}

#[test]
fn sonix_validates_read_and_write_roles_per_pid_without_substitution() {
    let hub = hub();
    let select = |g: &HidGroup| hub.select_group(g, |_, _| panic!("no product gate"));
    for pid in [0x5402, 0x5403, 0x5404] {
        let mut g = sonix_group(pid);
        let chosen = select(&g).expect("documented battery command collection");
        assert_eq!(chosen.reads(RX), pid != 0x5404);
        assert!(!chosen.reads(OTHER));
        assert!(!chosen.sends(RX));
        assert!(chosen.sends(OTHER));
        assert_eq!(chosen.command_report_id(), Some(0));
        g.collections[1].interface = Some(2);
        assert!(select(&g).is_none());
    }
    let mut g = sonix_group(0x5402);
    g.collections.push(Collection {
        id: CollectionId(3),
        ..g.collections[1].clone()
    });
    assert!(select(&g).is_none());
    let mut g = sonix_group(0x5402);
    g.collections.push(Collection {
        id: CollectionId(3),
        ..g.collections[0].clone()
    });
    assert!(select(&g).is_none());
    for (page, width, has_report_05) in [
        (0xFF01, 8, None),
        (0xFF01, 8, Some(false)),
        (1, 8, Some(true)),
        (0xFF01, 4, Some(true)),
    ] {
        let mut g = sonix_group(0x5402);
        g.collections[0].usage_page = page;
        g.collections[0].input_len = width;
        g.collections[0].input_report_05 = has_report_05;
        assert!(select(&g).is_none());
    }
    let mut g = sonix_group(0x5402);
    g.collections.push(Collection {
        id: CollectionId(3),
        input_report_05: None,
        ..g.collections[0].clone()
    });
    assert!(select(&g).is_none());
    let g = sonix_group(0x5402);
    let selected = select(&g).unwrap();
    assert!(!selected.ready(&group(g.collections[0].clone())));
    assert!(!selected.ready(&group(g.collections[1].clone())));
    for pid in [
        0x5405, 0x5406, 0x5504, 0x3401, 0x3402, 0x3406, 0x3409, 0x3410,
    ] {
        assert!(select(&sonix_group(pid)).is_none());
    }
}

#[test]
fn sonix_feinmann_has_only_battery_one_shots_not_a_poll_interval() {
    let mut hub = hub();
    sonix_arrival(&mut hub, 0x5404, 1_000);
    sonix_ready_mailbox(&mut hub, 0, &[], 1_000);
    sonix_send(
        hub.handle(HubInput::Tick, 20),
        Some((ReportKind::GetFeature, 1_000)),
    );
    sonix_send(sonix_mailbox(&mut hub, 20, SONIX_OK), None);
    sonix_snapshot(&hub, 24, Charge::Unknown, Source::Query);
    assert_eq!(hub.snapshot()[0].poll_min_ms, None);
    sonix_send(sonix_input(&mut hub, 3_000, SONIX_UP), None);
    sonix_send(hub.handle(HubInput::Tick, 5_000), None);
    sonix_send(sonix_input(&mut hub, 70_000, SONIX_PULSE), None);
    sonix_send(
        hub.handle(HubInput::Resume, 70_000),
        Some((ReportKind::GetFeature, 71_000)),
    );
}

#[test]
fn sonix_slow_or_missing_set_completion_does_not_start_a_get() {
    let mut hub = hub();
    sonix_arrival(&mut hub, 0x5402, 1_000);
    let out = sonix_mailbox(&mut hub, 0, &[]);
    let id = sonix_send(out, Some((ReportKind::SetFeature, 1_000))).unwrap();
    sonix_send(hub.handle(HubInput::Tick, 20), None);
    sonix_send(hub.handle(HubInput::Tick, 450), None);
    sonix_complete_set(&mut hub, 450, RX, id);
    sonix_send(hub.handle(HubInput::Tick, 470), None);
    sonix_complete_set(&mut hub, 500, OTHER, id);
    sonix_send(hub.handle(HubInput::Tick, 519), None);
    sonix_send(
        hub.handle(HubInput::Tick, 520),
        Some((ReportKind::GetFeature, 1_000)),
    );
    sonix_send(sonix_mailbox(&mut hub, 520, SONIX_OK), None);
    sonix_snapshot(&hub, 24, Charge::Unknown, Source::Query);
    sonix_send(
        hub.handle(HubInput::RefreshNow, 600),
        Some((ReportKind::GetFeature, 1_600)),
    );
    let out = sonix_mailbox(&mut hub, 600, &[]);
    let new = sonix_send(out, Some((ReportKind::SetFeature, 1_600))).unwrap();
    sonix_complete_set(&mut hub, 601, OTHER, id);
    sonix_send(hub.handle(HubInput::Tick, 621), None);
    sonix_send(sonix_input(&mut hub, 625, SONIX_DOWN), None);
    sonix_complete_set(&mut hub, 626, OTHER, new);
    sonix_send(hub.handle(HubInput::Tick, 1_600), None);
    sonix_complete_set(&mut hub, 1_601, OTHER, new);
    sonix_send(hub.handle(HubInput::Tick, 10_000), None);
    assert_eq!(hub.next_deadline(), None);
}

#[test]
fn sonix_missing_successful_set_completion_times_out_without_a_get() {
    let mut hub = hub();
    sonix_arrival(&mut hub, 0x5402, 1_000);
    let out = sonix_mailbox(&mut hub, 0, &[]);
    let id = sonix_send(out, Some((ReportKind::SetFeature, 1_000))).unwrap();
    sonix_send(hub.handle(HubInput::Tick, 999), None);
    sonix_send(hub.handle(HubInput::Tick, 1_000), None);
    sonix_complete_set(&mut hub, 1_000, OTHER, id);
    sonix_send(hub.handle(HubInput::Tick, 1_020), None);
    assert_eq!(hub.next_deadline(), None);
}

#[test]
fn sonix_ignores_a_retained_05_but_ends_on_a_new_05() {
    let mut hub = hub();
    sonix_arrival(&mut hub, 0x5402, 1_000);
    sonix_send(sonix_input(&mut hub, 0, SONIX_PUSH), None);
    sonix_ready_mailbox(&mut hub, 0, SONIX_ASLEEP, 1_000);
    for (at, reply, want) in [
        (20, SONIX_ASLEEP, Presence::Online),
        (40, SONIX_PENDING, Presence::Online),
        (60, SONIX_ASLEEP, Presence::Asleep),
    ] {
        sonix_send(
            hub.handle(HubInput::Tick, at),
            Some((ReportKind::GetFeature, 1_000)),
        );
        sonix_send(sonix_mailbox(&mut hub, at, reply), None);
        assert_eq!(hub.snapshot()[0].presence, want);
    }
    sonix_snapshot(&hub, 81, Charge::Charging, Source::Push);
    assert_eq!(hub.next_deadline(), None);
}

#[test]
fn sonix_successful_arrival_reply_validates_link_without_an_edge() {
    let mut hub = hub();
    sonix_arrival(&mut hub, 0x5402, 1_000);
    sonix_ready_mailbox(&mut hub, 0, &[], 1_000);
    sonix_send(
        hub.handle(HubInput::Tick, 20),
        Some((ReportKind::GetFeature, 1_000)),
    );
    sonix_send(sonix_mailbox(&mut hub, 20, SONIX_OK), None);
    sonix_send(hub.handle(HubInput::Tick, 2_020), None);
    sonix_send(sonix_input(&mut hub, 60_019, SONIX_PULSE), None);
    sonix_send(hub.handle(HubInput::Tick, 60_020), None);
    sonix_send(
        sonix_input(&mut hub, 60_020, SONIX_PULSE),
        Some((ReportKind::GetFeature, 61_020)),
    );
}

#[test]
fn sonix_resend_requires_the_same_preflight_answer_not_just_a_foreign_echo() {
    let mut hub = hub();
    sonix_arrival(&mut hub, 0x5402, 1_000);
    sonix_ready_mailbox(&mut hub, 0, SONIX_FOREIGN, 1_000);
    const OTHER_ANSWER: &[u8] = &[0, 1, 0x08, 0x81, 2, 0, 0, 42];
    for (at, reply) in [
        (20, SONIX_PENDING),
        (40, OTHER_ANSWER),
        (60, OTHER_ANSWER),
        (80, OTHER_ANSWER),
        (100, SONIX_FOREIGN),
        (120, SONIX_FOREIGN),
    ] {
        sonix_send(
            hub.handle(HubInput::Tick, at),
            Some((ReportKind::GetFeature, 1_000)),
        );
        sonix_send(sonix_mailbox(&mut hub, at, reply), None);
    }
    sonix_send(
        hub.handle(HubInput::Tick, 140),
        Some((ReportKind::GetFeature, 1_000)),
    );
    sonix_ready_mailbox(&mut hub, 140, SONIX_FOREIGN, 1_000);
}

#[test]
fn sonix_link_only_rearrival_does_not_replace_the_cached_battery_sample() {
    let mut hub = hub();
    sonix_arrival(&mut hub, 0x5402, 1_000);
    sonix_send(sonix_input(&mut hub, 10, SONIX_PUSH), None);
    sonix_send(hub.handle(HubInput::GroupRemoved(GroupId(1)), 50), None);
    let mut returned = sonix_group(0x5402);
    returned.id = GroupId(2);
    sonix_send(
        hub.handle(HubInput::GroupArrived(returned), 60),
        Some((ReportKind::GetFeature, 1_060)),
    );
    sonix_send(sonix_input(&mut hub, 70, SONIX_UP), None);
    let state = hub.snapshot().remove(0);
    assert_eq!(state.level, Some(Level::Percent(81)));
    assert_eq!(state.updated_ms, 10);
    assert_eq!(state.source, Source::Push);
    assert_eq!(state.presence, Presence::Online);
    assert_eq!(state.charge, Charge::Unknown);
}

#[test]
fn sonix_push_proves_link_so_later_awake_pulse_is_not_dropped() {
    let mut hub = hub();
    sonix_arrival(&mut hub, 0x5402, 1_000);
    sonix_send(hub.handle(HubInput::Tick, 1_000), None);
    sonix_send(sonix_input(&mut hub, 2_000, SONIX_PUSH), None);
    sonix_snapshot(&hub, 81, Charge::Charging, Source::Push);
    sonix_send(
        sonix_input(&mut hub, 602_000, SONIX_PULSE),
        Some((ReportKind::GetFeature, 603_000)),
    );
}

fn corsair_void_group(pid: u16, output_len: u16) -> HidGroup {
    HidGroup {
        id: GroupId(1),
        collections: vec![
            Collection {
                id: OTHER,
                vid: 0x1B1C,
                pid,
                usage_page: 0xFF00,
                usage: 1,
                interface: Some(0),
                input_len: 64,
                input_report_05: None,
                output_len: 64,
                feature_len: 0,
                product: String::new(),
            },
            Collection {
                id: RX,
                vid: 0x1B1C,
                pid,
                usage_page: 0xFFC5,
                usage: 1,
                interface: Some(3),
                input_len: 5,
                input_report_05: None,
                output_len,
                feature_len: 0,
                product: String::new(),
            },
        ],
    }
}

#[test]
fn corsair_void_legacy_probe_pushes_charging_and_disconnect() {
    for (pid, output_len, expected_name) in [
        (0x0A55, 3, "Corsair Void Wireless family"),
        (0x0A4F, 2, "Corsair HS70 Wireless family"),
    ] {
        let mut hub = hub();
        let group = corsair_void_group(pid, output_len);
        let selected = hub
            .select_group(&group, |_, _| panic!("no metadata gate"))
            .expect("corsair void collection");
        assert_eq!(selected.command_report_id(), Some(0xC9));
        assert!(selected.reads(RX) && selected.sends(RX) && !selected.opens(OTHER));

        assert!(hub.handle(HubInput::GroupArrived(group), 0).is_empty());
        assert_eq!(hub.next_deadline(), Some(100));
        let mut expected_req = vec![0u8; usize::from(output_len)];
        expected_req[..2].copy_from_slice(&[0xC9, 0x64]);
        assert_eq!(
            hub.handle(HubInput::Tick, 100),
            [HubOutput::Send {
                collection: RX,
                kind: ReportKind::Output,
                bytes: expected_req.clone(),
                deadline: None,
                set_id: None,
            }]
        );

        assert!(
            hub.handle(
                HubInput::Report {
                    collection: RX,
                    origin: ReportOrigin::Input,
                    bytes: vec![0x64, 0x00, 101, 177, 1],
                },
                105,
            )
            .is_empty()
        );

        let out = hub.handle(
            HubInput::Report {
                collection: RX,
                origin: ReportOrigin::Input,
                bytes: vec![0x64, 0x00, 0x80 | 74, 177, 1],
            },
            110,
        );
        assert_eq!(out, [HubOutput::StateChanged]);
        let state = &hub.snapshot()[0];
        assert_eq!(state.name, expected_name);
        assert_eq!(state.kind, DeviceKind::Headset);
        assert_eq!(state.via, Via::Receiver);
        assert_eq!(state.level, Some(Level::Percent(74)));
        assert_eq!(state.charge, Charge::Discharging);
        assert_eq!(state.presence, Presence::Online);
        assert_eq!(state.source, Source::Query);
        assert!(state.reports_changes);

        let out = hub.handle(
            HubInput::Report {
                collection: RX,
                origin: ReportOrigin::Input,
                bytes: vec![0x64, 0x00, 100, 16, 5],
            },
            5_000,
        );
        assert_eq!(out, [HubOutput::StateChanged]);
        let state = &hub.snapshot()[0];
        assert_eq!(state.via, Via::Usb);
        assert_eq!(state.level, Some(Level::Percent(74)));
        assert_eq!(state.charge, Charge::Charging);
        assert_eq!(state.source, Source::Push);

        let out = hub.handle(
            HubInput::Report {
                collection: RX,
                origin: ReportOrigin::Input,
                bytes: vec![0x64, 0x00, 100, 177, 4],
            },
            6_000,
        );
        assert_eq!(out, [HubOutput::StateChanged]);
        let state = &hub.snapshot()[0];
        assert_eq!(state.level, Some(Level::Percent(100)));
        assert_eq!(state.charge, Charge::Full);

        let out = hub.handle(
            HubInput::Report {
                collection: RX,
                origin: ReportOrigin::Input,
                bytes: vec![0x64, 0x00, 0, 51, 0],
            },
            7_000,
        );
        assert_eq!(out, [HubOutput::StateChanged]);
        let state = &hub.snapshot()[0];
        assert_eq!(state.presence, Presence::Offline);
        assert_eq!(state.level, Some(Level::Percent(100)));
        assert_eq!(hub.next_deadline(), None);

        assert_eq!(
            hub.handle(HubInput::RefreshNow, 10_000),
            [HubOutput::Send {
                collection: RX,
                kind: ReportKind::Output,
                bytes: expected_req,
                deadline: None,
                set_id: None,
            }]
        );
    }
}

#[test]
fn corsair_void_rejects_wrong_collections_and_malformed_frames() {
    let mut hub = hub();
    let mut wrong_iface = corsair_void_group(0x0A55, 3);
    wrong_iface.collections[1].interface = Some(0);
    assert!(hub.select_group(&wrong_iface, |_, _| None).is_none());

    let mut short_in = corsair_void_group(0x0A55, 3);
    short_in.collections[1].input_len = 4;
    assert!(hub.select_group(&short_in, |_, _| None).is_none());

    hub.handle(HubInput::GroupArrived(corsair_void_group(0x0A55, 3)), 0);
    for bad in [
        vec![0x64, 0, 50, 51, 0],
        vec![0x64, 0, 101, 177, 1],
        vec![0x64, 0, 50, 38, 1],
        vec![0x66, 0, 50, 177, 1],
        vec![0x64, 0, 50, 177],
    ] {
        assert!(
            hub.handle(
                HubInput::Report {
                    collection: RX,
                    origin: ReportOrigin::Input,
                    bytes: bad,
                },
                50,
            )
            .is_empty()
        );
    }
    assert!(hub.snapshot().is_empty());
}

fn compx17_group(vid: u16, pid: u16) -> HidGroup {
    HidGroup {
        id: GroupId(1),
        collections: vec![
            Collection {
                id: OTHER,
                vid,
                pid,
                usage_page: 1,
                usage: 2,
                interface: Some(0),
                input_len: 8,
                input_report_05: None,
                output_len: 0,
                feature_len: 0,
                product: String::new(),
            },
            Collection {
                id: RX,
                vid,
                pid,
                usage_page: 0xFF02,
                usage: 0x0002,
                interface: Some(1),
                input_len: 17,
                input_report_05: None,
                output_len: 17,
                feature_len: 0,
                product: String::new(),
            },
        ],
    }
}

fn compx17_frame(cmd: u8, payload: &[u8]) -> Vec<u8> {
    let mut frame = vec![0u8; 17];
    frame[0] = 0x08;
    frame[1] = cmd;
    frame[6..6 + payload.len()].copy_from_slice(payload);
    let sum = frame[..16]
        .iter()
        .fold(0u8, |acc, &byte| acc.wrapping_add(byte));
    frame[16] = 0x55u8.wrapping_sub(sum);
    frame
}

#[test]
fn compx17_online_probe_battery_read_voltage_charging_and_power_event() {
    let expected_online = vec![0x08, 0x03, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x4A];
    let expected_battery = vec![0x08, 0x04, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x49];

    let mut hub = hub();
    assert!(
        hub.handle(HubInput::GroupArrived(compx17_group(0x3554, 0xF508)), 0)
            .is_empty()
    );
    assert_eq!(
        hub.handle(HubInput::Tick, 100),
        [HubOutput::Send {
            collection: RX,
            kind: ReportKind::Output,
            bytes: expected_online.clone(),
            deadline: None,
            set_id: None,
        }]
    );

    assert_eq!(
        hub.handle(
            HubInput::Report {
                collection: RX,
                origin: ReportOrigin::Input,
                bytes: compx17_frame(0x03, &[1]),
            },
            110,
        ),
        [HubOutput::Send {
            collection: RX,
            kind: ReportKind::Output,
            bytes: expected_battery.clone(),
            deadline: None,
            set_id: None,
        }]
    );

    let out = hub.handle(
        HubInput::Report {
            collection: RX,
            origin: ReportOrigin::Input,
            bytes: compx17_frame(0x04, &[80, 0, 0x0F, 0xAD]),
        },
        120,
    );
    assert_eq!(out, [HubOutput::StateChanged]);
    let state = &hub.snapshot()[0];
    assert_eq!(state.name, "Pulsar X2 V2 / X2H / X2A / Xlite V3");
    assert_eq!(state.kind, DeviceKind::Mouse);
    assert_eq!(state.via, Via::Receiver);
    assert_eq!(state.level, Some(Level::Percent(80)));
    assert_eq!(state.millivolts, Some(4013));
    assert_eq!(state.charge, Charge::Discharging);
    assert_eq!(state.presence, Presence::Online);
    assert_eq!(state.source, Source::Query);

    assert!(
        hub.handle(
            HubInput::Report {
                collection: RX,
                origin: ReportOrigin::Input,
                bytes: compx17_frame(0x04, &[0, 0, 0, 0]),
            },
            5_000,
        )
        .is_empty()
    );
    assert_eq!(hub.snapshot()[0].level, Some(Level::Percent(80)));

    let mut power_event = vec![
        0x08, 0x0A, 0, 0, 0, 0x0A, 0x40, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xF9,
    ];
    assert!(
        hub.handle(
            HubInput::Report {
                collection: RX,
                origin: ReportOrigin::Input,
                bytes: power_event.clone(),
            },
            10_000,
        )
        .is_empty()
    );

    assert_eq!(
        hub.handle(
            HubInput::Report {
                collection: RX,
                origin: ReportOrigin::Input,
                bytes: power_event.clone(),
            },
            70_000,
        ),
        [HubOutput::Send {
            collection: RX,
            kind: ReportKind::Output,
            bytes: expected_online.clone(),
            deadline: None,
            set_id: None,
        }]
    );

    assert_eq!(
        hub.handle(
            HubInput::Report {
                collection: RX,
                origin: ReportOrigin::Input,
                bytes: compx17_frame(0x03, &[0]),
            },
            70_010,
        ),
        [HubOutput::StateChanged]
    );
    assert_eq!(hub.snapshot()[0].presence, Presence::Asleep);

    power_event[16] ^= 1;
    assert!(
        hub.handle(
            HubInput::Report {
                collection: RX,
                origin: ReportOrigin::Input,
                bytes: power_event,
            },
            200_000,
        )
        .is_empty()
    );

    let out = hub.handle(
        HubInput::Report {
            collection: RX,
            origin: ReportOrigin::Input,
            bytes: compx17_frame(0x04, &[100, 1, 0x10, 0x68]),
        },
        200_010,
    );
    assert_eq!(out, [HubOutput::StateChanged]);
    let state = &hub.snapshot()[0];
    assert_eq!(state.level, Some(Level::Percent(100)));
    assert_eq!(state.millivolts, Some(4200));
    assert_eq!(state.charge, Charge::Full);
    assert_eq!(state.presence, Presence::Online);
    assert_eq!(state.source, Source::Push);
}

#[test]
fn compx17_wired_cable_and_catalog_models_resolve() {
    for (vid, pid, expected_name, expected_via) in [
        (
            0x3554,
            0xF507,
            "Pulsar X2 V2 / X2H / X2A / Xlite V3",
            Via::Usb,
        ),
        (0x3710, 0x5406, "Pulsar X2 CrazyLight", Via::Receiver),
        (0x3710, 0x3414, "Pulsar X2 CrazyLight", Via::Usb),
        (0x3554, 0xF57C, "Kysona M600", Via::Receiver),
        (0x3554, 0xF58A, "VXE Dragonfly R1 Pro", Via::Receiver),
        (0x373B, 0x1085, "ATK VXE R1 SE+", Via::Receiver),
        (0x373B, 0x11B6, "ATK A9 Ultimate", Via::Usb),
        (0x373B, 0x11D9, "ATK A9 Ultimate", Via::Receiver),
        (0x3554, 0xF510, "LAMZU Atlantis Mini 4K", Via::Receiver),
        (0x3770, 0x0100, "Hitscan Hyperlight", Via::Usb),
        (0x3770, 0x0200, "Hitscan Hyperlight", Via::Receiver),
        (0x3554, 0xF55E, "Redragon M991 / K1NG", Via::Usb),
    ] {
        let mut hub = hub();
        hub.handle(HubInput::GroupArrived(compx17_group(vid, pid)), 0);
        assert_eq!(
            hub.handle(
                HubInput::Report {
                    collection: RX,
                    origin: ReportOrigin::Input,
                    bytes: compx17_frame(0x04, &[62, 1, 0x0F, 0x50]),
                },
                10,
            ),
            [HubOutput::StateChanged]
        );
        let state = &hub.snapshot()[0];
        assert_eq!(state.name, expected_name);
        assert_eq!(state.via, expected_via);
        assert_eq!(state.level, Some(Level::Percent(62)));
        assert_eq!(state.charge, Charge::Charging);
    }
}

#[test]
fn compx17_offline_power_wake_and_preregistration_power_event() {
    let mut hub = hub();
    assert!(
        hub.handle(HubInput::GroupArrived(compx17_group(0x3554, 0xF508)), 0)
            .is_empty()
    );
    let online_req = [0x08u8, 0x03, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x4A];
    let batt_req = [0x08u8, 0x04, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x49];
    assert_eq!(
        hub.handle(HubInput::Tick, 100),
        [HubOutput::Send {
            collection: RX,
            kind: ReportKind::Output,
            bytes: online_req.to_vec(),
            deadline: None,
            set_id: None,
        }]
    );
    assert!(
        hub.handle(
            HubInput::Report {
                collection: RX,
                origin: ReportOrigin::Input,
                bytes: compx17_frame(0x03, &[0]),
            },
            110,
        )
        .is_empty()
    );
    assert!(hub.snapshot().is_empty());

    assert!(
        hub.handle(
            HubInput::Report {
                collection: RX,
                origin: ReportOrigin::Input,
                bytes: compx17_frame(0x0A, &[0x40]),
            },
            5_000,
        )
        .is_empty()
    );
    assert_eq!(
        hub.handle(
            HubInput::Report {
                collection: RX,
                origin: ReportOrigin::Input,
                bytes: compx17_frame(0x0A, &[0x40]),
            },
            60_100,
        ),
        [HubOutput::Send {
            collection: RX,
            kind: ReportKind::Output,
            bytes: online_req.to_vec(),
            deadline: None,
            set_id: None,
        }]
    );
    assert_eq!(
        hub.handle(
            HubInput::Report {
                collection: RX,
                origin: ReportOrigin::Input,
                bytes: compx17_frame(0x03, &[1, 0, 0, 0, 0]),
            },
            60_110,
        ),
        [HubOutput::Send {
            collection: RX,
            kind: ReportKind::Output,
            bytes: batt_req.to_vec(),
            deadline: None,
            set_id: None,
        }]
    );
    assert_eq!(
        hub.handle(
            HubInput::Report {
                collection: RX,
                origin: ReportOrigin::Input,
                bytes: compx17_frame(0x04, &[77, 0, 0x0F, 0x60]),
            },
            60_120,
        ),
        [HubOutput::StateChanged]
    );
    assert_eq!(hub.snapshot()[0].level, Some(Level::Percent(77)));
    assert_eq!(hub.snapshot()[0].presence, Presence::Online);

    assert_eq!(
        hub.handle(HubInput::RefreshNow, 65_000),
        [HubOutput::Send {
            collection: RX,
            kind: ReportKind::Output,
            bytes: online_req.to_vec(),
            deadline: None,
            set_id: None,
        }]
    );
    assert_eq!(
        hub.handle(
            HubInput::Report {
                collection: RX,
                origin: ReportOrigin::Input,
                bytes: compx17_frame(0x03, &[0]),
            },
            65_010,
        ),
        [HubOutput::StateChanged]
    );
    assert_eq!(hub.snapshot()[0].presence, Presence::Asleep);

    let out = hub.handle(
        HubInput::Report {
            collection: RX,
            origin: ReportOrigin::Input,
            bytes: compx17_frame(0x0A, &[0x40]),
        },
        130_000,
    );
    assert!(out.contains(&HubOutput::StateChanged));
    assert!(out.contains(&HubOutput::Send {
        collection: RX,
        kind: ReportKind::Output,
        bytes: online_req.to_vec(),
        deadline: None,
        set_id: None,
    }));
    assert_eq!(hub.snapshot()[0].presence, Presence::Online);

    assert_eq!(
        hub.handle(
            HubInput::Report {
                collection: RX,
                origin: ReportOrigin::Input,
                bytes: compx17_frame(0x03, &[0]),
            },
            130_010,
        ),
        [HubOutput::StateChanged]
    );
    assert_eq!(hub.snapshot()[0].presence, Presence::Asleep);

    assert_eq!(
        hub.handle(HubInput::RefreshNow, 200_000),
        [HubOutput::Send {
            collection: RX,
            kind: ReportKind::Output,
            bytes: online_req.to_vec(),
            deadline: None,
            set_id: None,
        }]
    );
    let timeout = hub.next_deadline().expect("pending compx17 reply deadline");
    assert!(hub.handle(HubInput::Tick, timeout).is_empty());
    assert_eq!(hub.next_deadline(), None);
}

fn sony_inzone_event(event_id: u8, event_type: u8, tid: u16, payload: &[u8]) -> Vec<u8> {
    let hid_len = 12 + payload.len();
    let mut frame = vec![0u8; 64];
    frame[0] = 0x02;
    frame[1] = hid_len as u8;
    frame[2] = 0x04;
    frame[3] = 0xFF;
    frame[4] = (hid_len - 3) as u8;
    frame[5] = 0x00;
    frame[6] = 0x96;
    frame[7] = 0xC3;
    frame[8] = 0x14;
    frame[9] = event_id;
    frame[10] = event_type;
    frame[11] = (tid & 0xFF) as u8;
    frame[12] = (tid >> 8) as u8;
    frame[13..13 + payload.len()].copy_from_slice(payload);
    let sum = frame[5..=hid_len]
        .iter()
        .fold(0u8, |acc, &byte| acc.wrapping_add(byte));
    frame[hid_len + 1] = sum;
    frame
}

#[test]
fn sony_pulse3d_passive_reports_charging_and_disconnect() {
    let group = HidGroup {
        id: GroupId(1),
        collections: vec![Collection {
            id: RX,
            vid: 0x054C,
            pid: 0x0D5E,
            usage_page: 0xFF01,
            usage: 0x0020,
            interface: Some(3),
            input_len: 8,
            input_report_05: None,
            output_len: 0,
            feature_len: 0,
            product: String::new(),
        }],
    };
    let mut hub = hub();
    assert!(feed(&mut hub, HubInput::GroupArrived(group), 0).is_empty());
    assert!(feed(&mut hub, HubInput::Tick, 100).is_empty());
    assert!(feed(&mut hub, HubInput::RefreshNow, 500).is_empty());
    assert!(hub.snapshot().is_empty());

    assert_eq!(
        report(&mut hub, &[0xB0, 0, 0, 70, 0x08, 0, 0, 0], 1_000),
        [HubOutput::StateChanged]
    );
    let state = &hub.snapshot()[0];
    assert_eq!(state.name, "Sony PULSE 3D Wireless Headset");
    assert_eq!(state.kind, DeviceKind::Headset);
    assert_eq!(state.via, Via::Receiver);
    assert_eq!(state.level, Some(Level::Percent(70)));
    assert_eq!(state.charge, Charge::Discharging);
    assert_eq!(state.presence, Presence::Online);
    assert_eq!(state.source, Source::Push);

    assert_eq!(
        report(&mut hub, &[0xB0, 0, 0, 0x80, 0x08, 0, 0, 0], 2_000),
        [HubOutput::StateChanged]
    );
    let state = &hub.snapshot()[0];
    assert_eq!(state.level, Some(Level::Percent(70)));
    assert_eq!(state.charge, Charge::Charging);

    assert_eq!(
        report(&mut hub, &[0xB0, 0, 0, 70, 0x00, 0, 0, 0], 3_000),
        [HubOutput::StateChanged]
    );
    assert_eq!(hub.snapshot()[0].presence, Presence::Offline);
}

#[test]
fn sony_inzone_h5_and_h9_ii_query_push_and_link_events() {
    let mut expected_req = vec![0u8; 64];
    expected_req[..14].copy_from_slice(&[
        0x02, 0x0C, 0x01, 0x00, 0xFC, 0x08, 0x96, 0xC3, 0x41, 0x04, 0x01, 0x02, 0x00, 0xA1,
    ]);

    for (pid, iface, usage, expected_name) in [
        (0x0EBF, 5, 0x0001, "Sony INZONE H5"),
        (0x0FA8, 5, 0x0001, "Sony INZONE H9 II"),
    ] {
        let group = HidGroup {
            id: GroupId(1),
            collections: vec![Collection {
                id: RX,
                vid: 0x054C,
                pid,
                usage_page: 0xFF04,
                usage,
                interface: Some(iface),
                input_len: 64,
                input_report_05: None,
                output_len: 64,
                feature_len: 0,
                product: String::new(),
            }],
        };
        let mut hub = hub();
        assert!(hub.handle(HubInput::GroupArrived(group), 0).is_empty());
        assert_eq!(
            hub.handle(HubInput::Tick, 100),
            [HubOutput::Send {
                collection: RX,
                kind: ReportKind::Output,
                bytes: expected_req.clone(),
                deadline: None,
                set_id: None,
            }]
        );

        let mut bad_hci_len = sony_inzone_event(0x04, 0x10, 2, &[0, 82]);
        bad_hci_len[4] = 0;
        assert!(
            hub.handle(
                HubInput::Report {
                    collection: RX,
                    origin: ReportOrigin::Input,
                    bytes: bad_hci_len,
                },
                104,
            )
            .is_empty()
        );

        let mut bad_crc = sony_inzone_event(0x04, 0x10, 2, &[0, 82]);
        bad_crc[15] ^= 1;
        assert!(
            hub.handle(
                HubInput::Report {
                    collection: RX,
                    origin: ReportOrigin::Input,
                    bytes: bad_crc,
                },
                105,
            )
            .is_empty()
        );
        assert!(
            hub.handle(
                HubInput::Report {
                    collection: RX,
                    origin: ReportOrigin::Input,
                    bytes: sony_inzone_event(0x04, 0x10, 2, &[0, 101]),
                },
                106,
            )
            .is_empty()
        );
        assert!(
            hub.handle(
                HubInput::Report {
                    collection: RX,
                    origin: ReportOrigin::Input,
                    bytes: sony_inzone_event(0x04, 0x10, 2, &[2, 82]),
                },
                107,
            )
            .is_empty()
        );

        assert_eq!(
            hub.handle(
                HubInput::Report {
                    collection: RX,
                    origin: ReportOrigin::Input,
                    bytes: sony_inzone_event(0x04, 0x10, 2, &[0, 82]),
                },
                110,
            ),
            [HubOutput::StateChanged]
        );
        let state = &hub.snapshot()[0];
        assert_eq!(state.name, expected_name);
        assert_eq!(state.kind, DeviceKind::Headset);
        assert_eq!(state.via, Via::Receiver);
        assert_eq!(state.level, Some(Level::Percent(82)));
        assert_eq!(state.charge, Charge::Discharging);
        assert_eq!(state.presence, Presence::Online);
        assert_eq!(state.source, Source::Query);

        assert_eq!(
            hub.handle(
                HubInput::Report {
                    collection: RX,
                    origin: ReportOrigin::Input,
                    bytes: sony_inzone_event(0x04, 0xA0, 1, &[1, 100]),
                },
                5_000,
            ),
            [HubOutput::StateChanged]
        );
        let state = &hub.snapshot()[0];
        assert_eq!(state.level, Some(Level::Percent(100)));
        assert_eq!(state.charge, Charge::Full);
        assert_eq!(state.source, Source::Push);

        assert_eq!(
            hub.handle(
                HubInput::Report {
                    collection: RX,
                    origin: ReportOrigin::Input,
                    bytes: sony_inzone_event(0x01, 0xA0, 1, &[0]),
                },
                6_000,
            ),
            [HubOutput::StateChanged]
        );
        assert_eq!(hub.snapshot()[0].presence, Presence::Offline);

        assert_eq!(
            hub.handle(
                HubInput::Report {
                    collection: RX,
                    origin: ReportOrigin::Input,
                    bytes: sony_inzone_event(0x01, 0xA0, 1, &[1]),
                },
                7_000,
            ),
            [
                HubOutput::Send {
                    collection: RX,
                    kind: ReportKind::Output,
                    bytes: expected_req.clone(),
                    deadline: None,
                    set_id: None,
                },
                HubOutput::StateChanged,
            ]
        );

        assert_eq!(
            hub.handle(
                HubInput::Report {
                    collection: RX,
                    origin: ReportOrigin::Input,
                    bytes: sony_inzone_event(0x04, 0x10, 2, &[1, 90]),
                },
                7_010,
            ),
            [HubOutput::StateChanged]
        );
        let state = &hub.snapshot()[0];
        assert_eq!(state.presence, Presence::Online);
        assert_eq!(state.level, Some(Level::Percent(90)));
        assert_eq!(state.charge, Charge::Charging);
        assert_eq!(state.source, Source::Query);

        assert_eq!(
            hub.handle(HubInput::RefreshNow, 7_500),
            [HubOutput::Send {
                collection: RX,
                kind: ReportKind::Output,
                bytes: expected_req.clone(),
                deadline: None,
                set_id: None,
            }]
        );
        assert_eq!(
            hub.handle(
                HubInput::Report {
                    collection: RX,
                    origin: ReportOrigin::Input,
                    bytes: sony_inzone_event(0x04, 0x10, 2, &[0, 0xFF]),
                },
                7_510,
            ),
            [HubOutput::StateChanged]
        );
        assert_eq!(hub.snapshot()[0].presence, Presence::Offline);
        assert_eq!(
            hub.handle(
                HubInput::Report {
                    collection: RX,
                    origin: ReportOrigin::Input,
                    bytes: sony_inzone_event(0x04, 0x10, 2, &[0, 82]),
                },
                7_520,
            ),
            [HubOutput::StateChanged]
        );
        assert_eq!(hub.snapshot()[0].presence, Presence::Online);
        assert_eq!(hub.snapshot()[0].source, Source::Push);

        assert_eq!(
            hub.handle(
                HubInput::Report {
                    collection: RX,
                    origin: ReportOrigin::Input,
                    bytes: sony_inzone_event(0x01, 0xA0, 1, &[0]),
                },
                8_000,
            ),
            [HubOutput::StateChanged]
        );
        assert_eq!(hub.snapshot()[0].presence, Presence::Offline);

        assert_eq!(
            hub.handle(
                HubInput::Report {
                    collection: RX,
                    origin: ReportOrigin::Input,
                    bytes: sony_inzone_event(0x01, 0xA0, 1, &[1]),
                },
                9_000,
            ),
            [
                HubOutput::Send {
                    collection: RX,
                    kind: ReportKind::Output,
                    bytes: expected_req.clone(),
                    deadline: None,
                    set_id: None,
                },
                HubOutput::StateChanged,
            ]
        );
        assert_eq!(hub.snapshot()[0].presence, Presence::Online);

        assert!(
            hub.handle(
                HubInput::Report {
                    collection: RX,
                    origin: ReportOrigin::Input,
                    bytes: sony_inzone_event(0x01, 0xA0, 1, &[1]),
                },
                9_010,
            )
            .is_empty()
        );

        assert_eq!(
            hub.handle(
                HubInput::Report {
                    collection: RX,
                    origin: ReportOrigin::Input,
                    bytes: sony_inzone_event(0x01, 0xA0, 1, &[0]),
                },
                9_020,
            ),
            [HubOutput::StateChanged]
        );
        assert_eq!(hub.snapshot()[0].presence, Presence::Offline);
    }

    let offline_start = HidGroup {
        id: GroupId(9),
        collections: vec![Collection {
            id: RX,
            vid: 0x054C,
            pid: 0x0EBF,
            usage_page: 0xFF04,
            usage: 0x0001,
            interface: Some(5),
            input_len: 64,
            input_report_05: None,
            output_len: 64,
            feature_len: 0,
            product: String::new(),
        }],
    };
    let mut hub = hub();
    assert!(
        hub.handle(HubInput::GroupArrived(offline_start), 0)
            .is_empty()
    );
    assert_eq!(
        hub.handle(HubInput::Tick, 100),
        [HubOutput::Send {
            collection: RX,
            kind: ReportKind::Output,
            bytes: expected_req.clone(),
            deadline: None,
            set_id: None,
        }]
    );
    assert!(
        hub.handle(
            HubInput::Report {
                collection: RX,
                origin: ReportOrigin::Input,
                bytes: sony_inzone_event(0x04, 0x10, 2, &[0, 0xFF]),
            },
            110,
        )
        .is_empty()
    );
    assert!(hub.snapshot().is_empty());

    assert_eq!(
        hub.handle(
            HubInput::Report {
                collection: RX,
                origin: ReportOrigin::Input,
                bytes: sony_inzone_event(0x01, 0xA0, 1, &[1]),
            },
            5_000,
        ),
        [HubOutput::Send {
            collection: RX,
            kind: ReportKind::Output,
            bytes: expected_req,
            deadline: None,
            set_id: None,
        }]
    );
    assert!(
        hub.handle(
            HubInput::Report {
                collection: RX,
                origin: ReportOrigin::Input,
                bytes: sony_inzone_event(0x01, 0xA0, 1, &[1]),
            },
            5_005,
        )
        .is_empty()
    );
    assert_eq!(
        hub.handle(
            HubInput::Report {
                collection: RX,
                origin: ReportOrigin::Input,
                bytes: sony_inzone_event(0x04, 0x10, 2, &[0, 75]),
            },
            5_010,
        ),
        [HubOutput::StateChanged]
    );
    assert_eq!(hub.snapshot()[0].level, Some(Level::Percent(75)));
    assert_eq!(hub.snapshot()[0].source, Source::Query);
}

#[test]
fn evision1a_vgn_and_atk_keyboards_query_sleep_and_product_gate() {
    for (vid, pid, product, expected_name, expected_prefix) in [
        (
            0x373Bu16,
            0x1028u16,
            "",
            "VGN S87 Wireless Keyboard",
            [0x04u8, 0x00, 0x00, 0x1A, 0x06],
        ),
        (
            0x373B,
            0x1012,
            "",
            "ATK Z87 Wireless Keyboard",
            [0x04, 0x01, 0x00, 0x1A, 0x00],
        ),
        (
            0x320F,
            0x5088,
            "ATK V75X Wireless",
            "ATK V75X Wireless Keyboard",
            [0x04, 0x01, 0x00, 0x1A, 0x00],
        ),
        (
            0x320F,
            0x5088,
            "VGN V98Pro",
            "VGN V98Pro Wireless Keyboard",
            [0x04, 0x00, 0x00, 0x1A, 0x06],
        ),
    ] {
        let group = HidGroup {
            id: GroupId(1),
            collections: vec![Collection {
                id: RX,
                vid,
                pid,
                usage_page: 0xFF1C,
                usage: 0x0092,
                interface: Some(1),
                input_len: 64,
                input_report_05: None,
                output_len: 64,
                feature_len: 0,
                product: product.to_string(),
            }],
        };
        let mut expected_req = vec![0u8; 64];
        expected_req[..5].copy_from_slice(&expected_prefix);

        let mut hub = hub();
        assert!(hub.handle(HubInput::GroupArrived(group), 0).is_empty());
        assert_eq!(
            hub.handle(HubInput::Tick, 100),
            [HubOutput::Send {
                collection: RX,
                kind: ReportKind::Output,
                bytes: expected_req.clone(),
                deadline: None,
                set_id: None,
            }]
        );

        assert!(
            hub.handle(
                HubInput::Report {
                    collection: RX,
                    origin: ReportOrigin::Input,
                    bytes: expected_req.clone(),
                },
                105,
            )
            .is_empty()
        );

        let mut zero_reply = vec![0u8; 64];
        zero_reply[0] = 0x04;
        zero_reply[1..=2].copy_from_slice(&expected_prefix[1..=2]);
        zero_reply[3] = 0x1A;
        assert!(
            hub.handle(
                HubInput::Report {
                    collection: RX,
                    origin: ReportOrigin::Input,
                    bytes: zero_reply,
                },
                106,
            )
            .is_empty()
        );

        let mut reply = vec![0u8; 64];
        reply[..5].copy_from_slice(&expected_prefix);
        reply[8] = 93;
        reply[9] = 0;
        assert_eq!(
            hub.handle(
                HubInput::Report {
                    collection: RX,
                    origin: ReportOrigin::Input,
                    bytes: reply.clone(),
                },
                110,
            ),
            [HubOutput::StateChanged]
        );
        let state = &hub.snapshot()[0];
        assert_eq!(state.name, expected_name);
        assert_eq!(state.kind, DeviceKind::Keyboard);
        assert_eq!(state.via, Via::Receiver);
        assert_eq!(state.level, Some(Level::Percent(93)));
        assert_eq!(state.charge, Charge::Discharging);
        assert_eq!(state.presence, Presence::Online);
        assert_eq!(state.source, Source::Query);

        let mut asleep = vec![0u8; 64];
        asleep[0] = 0x04;
        asleep[1..=2].copy_from_slice(&expected_prefix[1..=2]);
        asleep[3] = 0xFF;
        asleep[4] = 0x06;
        assert_eq!(
            hub.handle(
                HubInput::Report {
                    collection: RX,
                    origin: ReportOrigin::Input,
                    bytes: asleep,
                },
                2_000,
            ),
            [HubOutput::StateChanged]
        );
        assert_eq!(hub.snapshot()[0].presence, Presence::Asleep);
        assert_eq!(hub.snapshot()[0].level, Some(Level::Percent(93)));
        assert_eq!(hub.next_deadline(), None);
        assert!(hub.handle(HubInput::Tick, 600_000).is_empty());

        assert_eq!(
            hub.handle(HubInput::RefreshNow, 610_000),
            [HubOutput::Send {
                collection: RX,
                kind: ReportKind::Output,
                bytes: expected_req.clone(),
                deadline: None,
                set_id: None,
            }]
        );
        assert_eq!(
            hub.handle(
                HubInput::Report {
                    collection: RX,
                    origin: ReportOrigin::Input,
                    bytes: reply,
                },
                610_020,
            ),
            [HubOutput::StateChanged]
        );
        assert_eq!(hub.snapshot()[0].presence, Presence::Online);
    }

    let wired_vgn = HidGroup {
        id: GroupId(8),
        collections: vec![Collection {
            id: RX,
            vid: 0x373B,
            pid: 0x1029,
            usage_page: 0xFF1C,
            usage: 0x0092,
            interface: Some(1),
            input_len: 64,
            input_report_05: None,
            output_len: 64,
            feature_len: 0,
            product: "VGN S87".to_string(),
        }],
    };
    let mut wired_hub = Hub::new(Catalog::builtin(), Policy::default());
    assert!(
        wired_hub
            .handle(HubInput::GroupArrived(wired_vgn), 0)
            .is_empty()
    );
    let mut expected_vgn_req = vec![0u8; 64];
    expected_vgn_req[..5].copy_from_slice(&[0x04, 0x00, 0x00, 0x1A, 0x06]);
    assert_eq!(
        wired_hub.handle(HubInput::Tick, 100),
        [HubOutput::Send {
            collection: RX,
            kind: ReportKind::Output,
            bytes: expected_vgn_req.clone(),
            deadline: None,
            set_id: None,
        }]
    );
    let mut wired_reply = vec![0u8; 64];
    wired_reply[..5].copy_from_slice(&[0x04, 0x00, 0x00, 0x1A, 0x06]);
    wired_reply[8] = 88;
    wired_reply[9] = 1;
    assert_eq!(
        wired_hub.handle(
            HubInput::Report {
                collection: RX,
                origin: ReportOrigin::Input,
                bytes: wired_reply,
            },
            120,
        ),
        [HubOutput::StateChanged]
    );
    assert_eq!(wired_hub.snapshot()[0].via, Via::Usb);
    assert_eq!(wired_hub.snapshot()[0].level, Some(Level::Percent(88)));
    assert_eq!(wired_hub.snapshot()[0].charge, Charge::Charging);

    let unknown_320f = HidGroup {
        id: GroupId(9),
        collections: vec![Collection {
            id: RX,
            vid: 0x320F,
            pid: 0x5088,
            usage_page: 0xFF1C,
            usage: 0x0092,
            interface: Some(1),
            input_len: 64,
            input_report_05: None,
            output_len: 64,
            feature_len: 0,
            product: "Unrelated Gaming Keyboard".to_string(),
        }],
    };
    let hub = hub();
    assert!(
        hub.select_group(&unknown_320f, |_, _| Some(false))
            .is_none()
    );

    let vgn_group = HidGroup {
        id: GroupId(10),
        collections: vec![Collection {
            id: RX,
            vid: 0x373B,
            pid: 0x1028,
            usage_page: 0xFF1C,
            usage: 0x0092,
            interface: Some(1),
            input_len: 64,
            input_report_05: None,
            output_len: 64,
            feature_len: 0,
            product: "VGN S87".to_string(),
        }],
    };
    let mut settle_hub = Hub::new(Catalog::builtin(), Policy::default());
    assert!(
        settle_hub
            .handle(HubInput::GroupArrived(vgn_group.clone()), 0)
            .is_empty()
    );
    let mut early_asleep = vec![0u8; 64];
    early_asleep[0] = 0x04;
    early_asleep[3] = 0xFF;
    early_asleep[4] = 0x06;
    assert!(
        settle_hub
            .handle(
                HubInput::Report {
                    collection: RX,
                    origin: ReportOrigin::Input,
                    bytes: early_asleep,
                },
                50,
            )
            .is_empty()
    );
    assert!(settle_hub.handle(HubInput::Tick, 100).is_empty());
    assert_eq!(settle_hub.next_deadline(), None);

    let mut retry_hub = Hub::new(Catalog::builtin(), Policy::default());
    assert!(
        retry_hub
            .handle(HubInput::GroupArrived(vgn_group), 0)
            .is_empty()
    );
    assert_eq!(
        retry_hub.handle(HubInput::Tick, 100),
        [HubOutput::Send {
            collection: RX,
            kind: ReportKind::Output,
            bytes: expected_vgn_req.clone(),
            deadline: None,
            set_id: None,
        }]
    );
    let timeout = retry_hub
        .next_deadline()
        .expect("pending evision reply deadline");
    assert!(retry_hub.handle(HubInput::Tick, timeout).is_empty());
    assert_eq!(retry_hub.next_deadline(), None);
    assert_eq!(
        retry_hub.handle(HubInput::RefreshNow, 5_000),
        [HubOutput::Send {
            collection: RX,
            kind: ReportKind::Output,
            bytes: expected_vgn_req,
            deadline: None,
            set_id: None,
        }]
    );
    let mut late_reply = vec![0u8; 64];
    late_reply[0] = 0x04;
    late_reply[3] = 0x1A;
    late_reply[8] = 81;
    late_reply[9] = 0;
    assert_eq!(
        retry_hub.handle(
            HubInput::Report {
                collection: RX,
                origin: ReportOrigin::Input,
                bytes: late_reply,
            },
            5_020,
        ),
        [HubOutput::StateChanged]
    );
    assert_eq!(retry_hub.snapshot()[0].level, Some(Level::Percent(81)));
}

#[test]
fn steelseries_mouse_steps_and_gen2_replay() {
    const CMD: CollectionId = CollectionId(1);
    const EVT: CollectionId = CollectionId(2);

    let aerox3 = HidGroup {
        id: GroupId(10),
        collections: vec![
            Collection {
                id: CMD,
                vid: 0x1038,
                pid: 0x1838,
                usage_page: 0xFFC0,
                usage: 0x0001,
                interface: Some(3),
                input_len: 65,
                input_report_05: None,
                output_len: 65,
                feature_len: 0,
                product: "SteelSeries Aerox 3 Wireless".to_string(),
            },
            Collection {
                id: EVT,
                vid: 0x1038,
                pid: 0x1838,
                usage_page: 0xFFC1,
                usage: 0x0001,
                interface: Some(4),
                input_len: 65,
                input_report_05: None,
                output_len: 0,
                feature_len: 0,
                product: "SteelSeries Aerox 3 Wireless".to_string(),
            },
        ],
    };

    let mut hub = hub();
    assert!(hub.handle(HubInput::GroupArrived(aerox3), 0).is_empty());

    let mut expected_d2 = vec![0u8; 65];
    expected_d2[1] = 0xD2;
    assert_eq!(
        hub.handle(HubInput::Tick, 100),
        [HubOutput::Send {
            collection: CMD,
            kind: ReportKind::Output,
            bytes: expected_d2.clone(),
            deadline: None,
            set_id: None,
        }]
    );

    for bad in [
        [0x00u8, 0x61, 0x00, 0x31, 0x31],
        [0x00, 0xD2, 0x00, 0x00, 0x00],
        [0x00, 0xD2, 0x7F, 0x00, 0x00],
        [0x00, 0xD2, 0xFF, 0x00, 0x00],
    ] {
        let mut frame = vec![0u8; 65];
        frame[..5].copy_from_slice(&bad);
        assert!(
            hub.handle(
                HubInput::Report {
                    collection: CMD,
                    origin: ReportOrigin::Input,
                    bytes: frame,
                },
                120,
            )
            .is_empty()
        );
    }

    let mut reply_95 = vec![0u8; 65];
    reply_95[1] = 0xD2;
    reply_95[2] = 0x14;
    assert_eq!(
        hub.handle(
            HubInput::Report {
                collection: CMD,
                origin: ReportOrigin::Input,
                bytes: reply_95,
            },
            150,
        ),
        [HubOutput::StateChanged]
    );
    let snap = hub.snapshot();
    assert_eq!(snap.len(), 1);
    assert_eq!(snap[0].name, "SteelSeries Aerox 3 Wireless");
    assert_eq!(snap[0].kind, DeviceKind::Mouse);
    assert_eq!(snap[0].via, Via::Receiver);
    assert_eq!(snap[0].level, Some(Level::Percent(95)));
    assert_eq!(snap[0].charge, Charge::Discharging);
    assert_eq!(snap[0].presence, Presence::Online);
    assert_eq!(snap[0].source, Source::Query);

    let mut asleep = vec![0u8; 65];
    asleep[1] = 0x40;
    asleep[2] = 0xFF;
    assert_eq!(
        hub.handle(
            HubInput::Report {
                collection: CMD,
                origin: ReportOrigin::Input,
                bytes: asleep,
            },
            5_000,
        ),
        [HubOutput::StateChanged]
    );
    assert_eq!(hub.snapshot()[0].presence, Presence::Asleep);
    assert_eq!(hub.snapshot()[0].level, Some(Level::Percent(95)));
    assert!(hub.handle(HubInput::RefreshNow, 10_000).is_empty());
    assert!(hub.handle(HubInput::Resume, 20_000).is_empty());

    let mut evt_wake = vec![0u8; 65];
    evt_wake[1] = 0xBC;
    evt_wake[2] = 0x01;
    let out = hub.handle(
        HubInput::Report {
            collection: EVT,
            origin: ReportOrigin::Input,
            bytes: evt_wake,
        },
        400_000,
    );
    assert!(out.contains(&HubOutput::StateChanged));
    assert!(out.contains(&HubOutput::Send {
        collection: CMD,
        kind: ReportKind::Output,
        bytes: expected_d2,
        deadline: None,
        set_id: None,
    }));

    let mut evt_batt = vec![0u8; 65];
    evt_batt[1] = 0x12;
    evt_batt[2] = 0x13;
    assert_eq!(
        hub.handle(
            HubInput::Report {
                collection: EVT,
                origin: ReportOrigin::Input,
                bytes: evt_batt,
            },
            400_050,
        ),
        [HubOutput::StateChanged]
    );
    assert_eq!(hub.snapshot()[0].level, Some(Level::Percent(90)));
    assert_eq!(hub.snapshot()[0].source, Source::Push);

    let mut charging_full = vec![0u8; 65];
    charging_full[1] = 0x92;
    charging_full[2] = 0x95;
    assert_eq!(
        hub.handle(
            HubInput::Report {
                collection: CMD,
                origin: ReportOrigin::Input,
                bytes: charging_full,
            },
            400_100,
        ),
        [HubOutput::StateChanged]
    );
    assert_eq!(hub.snapshot()[0].level, Some(Level::Percent(100)));
    assert_eq!(hub.snapshot()[0].charge, Charge::Full);
    assert_eq!(hub.snapshot()[0].source, Source::Query);

    let mut evt_sleep = vec![0u8; 65];
    evt_sleep[1] = 0xBC;
    evt_sleep[2] = 0x00;
    assert_eq!(
        hub.handle(
            HubInput::Report {
                collection: EVT,
                origin: ReportOrigin::Input,
                bytes: evt_sleep,
            },
            405_000,
        ),
        [HubOutput::StateChanged]
    );
    assert_eq!(hub.snapshot()[0].presence, Presence::Asleep);
    assert_eq!(hub.snapshot()[0].poll_min_ms, Some(300_000));
    let mut late_cmd = vec![0u8; 65];
    late_cmd[1] = 0xD2;
    late_cmd[2] = 0x10;
    assert!(
        hub.handle(
            HubInput::Report {
                collection: CMD,
                origin: ReportOrigin::Input,
                bytes: late_cmd,
            },
            405_010,
        )
        .is_empty()
    );
    assert_eq!(hub.snapshot()[0].presence, Presence::Asleep);

    let gen2_cable = HidGroup {
        id: GroupId(11),
        collections: vec![Collection {
            id: CMD,
            vid: 0x1038,
            pid: 0x1892,
            usage_page: 0xFFC0,
            usage: 0x0001,
            interface: Some(3),
            input_len: 65,
            input_report_05: None,
            output_len: 65,
            feature_len: 0,
            product: "SteelSeries Aerox 3 Wireless Gen 2".to_string(),
        }],
    };
    let mut gen2_hub = Hub::new(Catalog::builtin(), Policy::default());
    assert!(
        gen2_hub
            .handle(HubInput::GroupArrived(gen2_cable), 0)
            .is_empty()
    );
    let mut expected_92 = vec![0u8; 65];
    expected_92[1] = 0x92;
    assert_eq!(
        gen2_hub.handle(HubInput::Tick, 100),
        [HubOutput::Send {
            collection: CMD,
            kind: ReportKind::Output,
            bytes: expected_92,
            deadline: None,
            set_id: None,
        }]
    );

    let mut unmeasured = vec![0u8; 65];
    unmeasured[1] = 0x92;
    unmeasured[2] = 0x01;
    unmeasured[3] = 0xFF;
    assert!(
        gen2_hub
            .handle(
                HubInput::Report {
                    collection: CMD,
                    origin: ReportOrigin::Input,
                    bytes: unmeasured,
                },
                120,
            )
            .is_empty()
    );

    let mut gen2_charging = vec![0u8; 65];
    gen2_charging[1] = 0x92;
    gen2_charging[2] = 0x01;
    gen2_charging[3] = 78;
    assert_eq!(
        gen2_hub.handle(
            HubInput::Report {
                collection: CMD,
                origin: ReportOrigin::Input,
                bytes: gen2_charging,
            },
            150,
        ),
        [HubOutput::StateChanged]
    );
    let snap = gen2_hub.snapshot();
    assert_eq!(snap.len(), 1);
    assert_eq!(snap[0].name, "SteelSeries Aerox 3 Wireless Gen 2");
    assert_eq!(snap[0].via, Via::Usb);
    assert_eq!(snap[0].level, Some(Level::Percent(78)));
    assert_eq!(snap[0].charge, Charge::Charging);
    assert_eq!(snap[0].source, Source::Query);
    assert_eq!(snap[0].poll_min_ms, None);

    let aerox3_early = HidGroup {
        id: GroupId(12),
        collections: vec![
            Collection {
                id: CMD,
                vid: 0x1038,
                pid: 0x1838,
                usage_page: 0xFFC0,
                usage: 0x0001,
                interface: Some(3),
                input_len: 65,
                input_report_05: None,
                output_len: 65,
                feature_len: 0,
                product: "SteelSeries Aerox 3 Wireless".to_string(),
            },
            Collection {
                id: EVT,
                vid: 0x1038,
                pid: 0x1838,
                usage_page: 0xFFC1,
                usage: 0x0001,
                interface: Some(4),
                input_len: 65,
                input_report_05: None,
                output_len: 65,
                feature_len: 0,
                product: "SteelSeries Aerox 3 Wireless".to_string(),
            },
        ],
    };
    let mut expected_d2_early = vec![0u8; 65];
    expected_d2_early[1] = 0xD2;

    let mut early_sleep_hub = Hub::new(Catalog::builtin(), Policy::default());
    assert!(
        early_sleep_hub
            .handle(HubInput::GroupArrived(aerox3_early.clone()), 0)
            .is_empty()
    );
    let mut bc_sleep = vec![0u8; 65];
    bc_sleep[1] = 0xBC;
    bc_sleep[2] = 0x00;
    assert!(
        early_sleep_hub
            .handle(
                HubInput::Report {
                    collection: EVT,
                    origin: ReportOrigin::Input,
                    bytes: bc_sleep.clone(),
                },
                50,
            )
            .is_empty()
    );
    assert!(early_sleep_hub.handle(HubInput::Tick, 100).is_empty());
    assert!(
        early_sleep_hub
            .handle(HubInput::RefreshNow, 5_000)
            .is_empty()
    );

    let mut early_wake_hub = Hub::new(Catalog::builtin(), Policy::default());
    assert!(
        early_wake_hub
            .handle(HubInput::GroupArrived(aerox3_early), 0)
            .is_empty()
    );
    assert!(
        early_wake_hub
            .handle(
                HubInput::Report {
                    collection: EVT,
                    origin: ReportOrigin::Input,
                    bytes: bc_sleep,
                },
                30,
            )
            .is_empty()
    );
    let mut bc_wake = vec![0u8; 65];
    bc_wake[1] = 0xBC;
    bc_wake[2] = 0x01;
    assert!(
        early_wake_hub
            .handle(
                HubInput::Report {
                    collection: EVT,
                    origin: ReportOrigin::Input,
                    bytes: bc_wake,
                },
                60,
            )
            .is_empty()
    );
    assert_eq!(
        early_wake_hub.handle(HubInput::Tick, 100),
        [HubOutput::Send {
            collection: CMD,
            kind: ReportKind::Output,
            bytes: expected_d2_early.clone(),
            deadline: None,
            set_id: None,
        }]
    );

    let aerox5 = HidGroup {
        id: GroupId(13),
        collections: vec![Collection {
            id: CMD,
            vid: 0x1038,
            pid: 0x1852,
            usage_page: 0xFFC0,
            usage: 0x0001,
            interface: Some(3),
            input_len: 65,
            input_report_05: None,
            output_len: 65,
            feature_len: 0,
            product: "SteelSeries Aerox 5 Wireless".to_string(),
        }],
    };
    let mut recover_hub = Hub::new(Catalog::builtin(), Policy::default());
    assert!(
        recover_hub
            .handle(HubInput::GroupArrived(aerox5.clone()), 0)
            .is_empty()
    );
    assert_eq!(
        recover_hub.handle(HubInput::Tick, 100),
        [HubOutput::Send {
            collection: CMD,
            kind: ReportKind::Output,
            bytes: expected_d2_early.clone(),
            deadline: None,
            set_id: None,
        }]
    );
    let timeout = recover_hub
        .next_deadline()
        .expect("pending steelseries reply deadline");
    assert!(recover_hub.handle(HubInput::Tick, timeout).is_empty());
    assert_eq!(recover_hub.next_deadline(), None);
    assert_eq!(
        recover_hub.handle(HubInput::RefreshNow, 5_000),
        [HubOutput::Send {
            collection: CMD,
            kind: ReportKind::Output,
            bytes: expected_d2_early.clone(),
            deadline: None,
            set_id: None,
        }]
    );

    let mut asleep_40ff_hub = Hub::new(Catalog::builtin(), Policy::default());
    assert!(
        asleep_40ff_hub
            .handle(HubInput::GroupArrived(aerox5), 0)
            .is_empty()
    );
    assert_eq!(
        asleep_40ff_hub.handle(HubInput::Tick, 100),
        [HubOutput::Send {
            collection: CMD,
            kind: ReportKind::Output,
            bytes: expected_d2_early.clone(),
            deadline: None,
            set_id: None,
        }]
    );
    let mut rx_asleep = vec![0u8; 65];
    rx_asleep[1] = 0x40;
    rx_asleep[2] = 0xFF;
    assert!(
        asleep_40ff_hub
            .handle(
                HubInput::Report {
                    collection: CMD,
                    origin: ReportOrigin::Input,
                    bytes: rx_asleep,
                },
                120,
            )
            .is_empty()
    );
    assert_eq!(asleep_40ff_hub.next_deadline(), None);
    assert!(asleep_40ff_hub.handle(HubInput::Tick, 600_000).is_empty());
    assert_eq!(
        asleep_40ff_hub.handle(HubInput::RefreshNow, 605_000),
        [HubOutput::Send {
            collection: CMD,
            kind: ReportKind::Output,
            bytes: expected_d2_early,
            deadline: None,
            set_id: None,
        }]
    );
}

#[test]
fn hyperx_legacy_hp_06ffbb_and_ngenuity2_replay() {
    const CMD: CollectionId = CollectionId(1);

    let cloud2_hp = HidGroup {
        id: GroupId(12),
        collections: vec![Collection {
            id: CMD,
            vid: 0x03F0,
            pid: 0x0696,
            usage_page: 0xFF90,
            usage: 0x0303,
            interface: Some(0),
            input_len: 20,
            input_report_05: None,
            output_len: 52,
            feature_len: 0,
            product: "HyperX Cloud II Wireless".to_string(),
        }],
    };
    let mut hp_hub = hub();
    assert!(
        hp_hub
            .handle(HubInput::GroupArrived(cloud2_hp), 0)
            .is_empty()
    );

    let mut req_charge = vec![0u8; 52];
    req_charge[..4].copy_from_slice(&[0x06, 0xFF, 0xBB, 0x03]);
    let mut req_batt = vec![0u8; 52];
    req_batt[..4].copy_from_slice(&[0x06, 0xFF, 0xBB, 0x02]);

    assert_eq!(
        hp_hub.handle(HubInput::Tick, 100),
        [HubOutput::Send {
            collection: CMD,
            kind: ReportKind::Output,
            bytes: req_charge.clone(),
            deadline: None,
            set_id: None,
        }]
    );

    let mut charge_reply = vec![0u8; 20];
    charge_reply[..5].copy_from_slice(&[0x06, 0xFF, 0xBB, 0x03, 0x01]);
    assert_eq!(
        hp_hub.handle(
            HubInput::Report {
                collection: CMD,
                origin: ReportOrigin::Input,
                bytes: charge_reply,
            },
            120,
        ),
        [HubOutput::Send {
            collection: CMD,
            kind: ReportKind::Output,
            bytes: req_batt.clone(),
            deadline: None,
            set_id: None,
        }]
    );

    let mut bad_batt = vec![0u8; 20];
    bad_batt[..8].copy_from_slice(&[0x06, 0xFF, 0xBB, 0x02, 0x00, 0x0F, 0x70, 101]);
    assert!(
        hp_hub
            .handle(
                HubInput::Report {
                    collection: CMD,
                    origin: ReportOrigin::Input,
                    bytes: bad_batt,
                },
                130,
            )
            .is_empty()
    );

    let mut batt_reply = vec![0u8; 20];
    batt_reply[..8].copy_from_slice(&[0x06, 0xFF, 0xBB, 0x02, 0x00, 0x0F, 0x70, 84]);
    assert_eq!(
        hp_hub.handle(
            HubInput::Report {
                collection: CMD,
                origin: ReportOrigin::Input,
                bytes: batt_reply,
            },
            150,
        ),
        [HubOutput::StateChanged]
    );
    let snap = hp_hub.snapshot();
    assert_eq!(snap.len(), 1);
    assert_eq!(snap[0].name, "HyperX Cloud II Wireless (HP)");
    assert_eq!(snap[0].kind, DeviceKind::Headset);
    assert_eq!(snap[0].via, Via::Receiver);
    assert_eq!(snap[0].level, Some(Level::Percent(84)));
    assert_eq!(snap[0].millivolts, Some(0x0F70));
    assert_eq!(snap[0].charge, Charge::Charging);
    assert_eq!(snap[0].source, Source::Query);

    assert_eq!(
        hp_hub.handle(HubInput::Tick, 300_200),
        [HubOutput::Send {
            collection: CMD,
            kind: ReportKind::Output,
            bytes: req_charge.clone(),
            deadline: None,
            set_id: None,
        }]
    );
    let mut discharging_reply = vec![0u8; 20];
    discharging_reply[..5].copy_from_slice(&[0x06, 0xFF, 0xBB, 0x03, 0x00]);
    let poll_out = hp_hub.handle(
        HubInput::Report {
            collection: CMD,
            origin: ReportOrigin::Input,
            bytes: discharging_reply,
        },
        300_220,
    );
    assert!(poll_out.contains(&HubOutput::StateChanged));
    assert!(poll_out.contains(&HubOutput::Send {
        collection: CMD,
        kind: ReportKind::Output,
        bytes: req_batt.clone(),
        deadline: None,
        set_id: None,
    }));
    let timeout = hp_hub.next_deadline().expect("pending hp battery deadline");
    assert!(hp_hub.handle(HubInput::Tick, timeout).is_empty());
    assert_eq!(hp_hub.next_deadline(), None);
    let after_timeout = hp_hub.snapshot();
    assert_eq!(after_timeout[0].level, Some(Level::Percent(84)));
    assert_eq!(after_timeout[0].charge, Charge::Discharging);
    assert!(hp_hub.handle(HubInput::Tick, 900_000).is_empty());

    assert_eq!(
        hp_hub.handle(HubInput::RefreshNow, 910_000),
        [HubOutput::Send {
            collection: CMD,
            kind: ReportKind::Output,
            bytes: req_charge.clone(),
            deadline: None,
            set_id: None,
        }]
    );
    let mut off_chg = vec![0u8; 20];
    off_chg[..5].copy_from_slice(&[0x06, 0xFF, 0xBB, 0x03, 0x00]);
    let off_step = hp_hub.handle(
        HubInput::Report {
            collection: CMD,
            origin: ReportOrigin::Input,
            bytes: off_chg.clone(),
        },
        910_010,
    );
    assert!(off_step.contains(&HubOutput::Send {
        collection: CMD,
        kind: ReportKind::Output,
        bytes: req_batt.clone(),
        deadline: None,
        set_id: None,
    }));
    let mut off_batt = vec![0u8; 20];
    off_batt[..8].copy_from_slice(&[0x06, 0xFF, 0xBB, 0x02, 0x00, 0x00, 0x00, 0x00]);
    assert_eq!(
        hp_hub.handle(
            HubInput::Report {
                collection: CMD,
                origin: ReportOrigin::Input,
                bytes: off_batt.clone(),
            },
            910_020,
        ),
        [HubOutput::StateChanged]
    );
    assert_eq!(hp_hub.snapshot()[0].presence, Presence::Offline);
    assert_eq!(hp_hub.snapshot()[0].level, Some(Level::Percent(84)));

    assert_eq!(
        hp_hub.handle(HubInput::RefreshNow, 920_000),
        [HubOutput::Send {
            collection: CMD,
            kind: ReportKind::Output,
            bytes: req_charge.clone(),
            deadline: None,
            set_id: None,
        }]
    );
    assert_eq!(
        hp_hub.handle(
            HubInput::Report {
                collection: CMD,
                origin: ReportOrigin::Input,
                bytes: off_chg,
            },
            920_010,
        ),
        [HubOutput::Send {
            collection: CMD,
            kind: ReportKind::Output,
            bytes: req_batt,
            deadline: None,
            set_id: None,
        }]
    );
    assert_eq!(hp_hub.snapshot()[0].presence, Presence::Offline);
    assert!(
        hp_hub
            .handle(
                HubInput::Report {
                    collection: CMD,
                    origin: ReportOrigin::Input,
                    bytes: off_batt,
                },
                920_020,
            )
            .is_empty()
    );
    assert_eq!(hp_hub.snapshot()[0].presence, Presence::Offline);

    let stinger2 = HidGroup {
        id: GroupId(16),
        collections: vec![
            Collection {
                id: CollectionId(99),
                vid: 0x03F0,
                pid: 0x0D93,
                usage_page: 0xFF90,
                usage: 0x0303,
                interface: Some(0),
                input_len: 20,
                input_report_05: None,
                output_len: 52,
                feature_len: 0,
                product: "HyperX Cloud Stinger 2 Wireless".to_string(),
            },
            Collection {
                id: CMD,
                vid: 0x03F0,
                pid: 0x0D93,
                usage_page: 0xFF90,
                usage: 0x0303,
                interface: Some(3),
                input_len: 20,
                input_report_05: None,
                output_len: 52,
                feature_len: 0,
                product: "HyperX Cloud Stinger 2 Wireless".to_string(),
            },
        ],
    };
    let mut stinger_hub = Hub::new(Catalog::builtin(), Policy::default());
    assert!(
        stinger_hub
            .handle(HubInput::GroupArrived(stinger2), 0)
            .is_empty()
    );
    assert_eq!(
        stinger_hub.handle(HubInput::Tick, 100),
        [HubOutput::Send {
            collection: CMD,
            kind: ReportKind::Output,
            bytes: req_charge,
            deadline: None,
            set_id: None,
        }]
    );

    let dart = HidGroup {
        id: GroupId(13),
        collections: vec![Collection {
            id: CMD,
            vid: 0x0951,
            pid: 0x16E1,
            usage_page: 0xFF00,
            usage: 0x0001,
            interface: Some(2),
            input_len: 65,
            input_report_05: None,
            output_len: 65,
            feature_len: 0,
            product: "HyperX Pulsefire Dart".to_string(),
        }],
    };
    let mut dart_hub = Hub::new(Catalog::builtin(), Policy::default());
    assert!(dart_hub.handle(HubInput::GroupArrived(dart), 0).is_empty());

    let mut req_conn = vec![0u8; 65];
    req_conn[1] = 0x46;
    let mut req_hb = vec![0u8; 65];
    req_hb[1] = 0x51;

    assert_eq!(
        dart_hub.handle(HubInput::Tick, 100),
        [HubOutput::Send {
            collection: CMD,
            kind: ReportKind::Output,
            bytes: req_conn.clone(),
            deadline: None,
            set_id: None,
        }]
    );

    let mut conn_awake = vec![0u8; 65];
    conn_awake[..6].copy_from_slice(&[0x00, 0x46, 0x00, 0x00, 0x01, 0x01]);
    assert_eq!(
        dart_hub.handle(
            HubInput::Report {
                collection: CMD,
                origin: ReportOrigin::Input,
                bytes: conn_awake.clone(),
            },
            120,
        ),
        [HubOutput::Send {
            collection: CMD,
            kind: ReportKind::Output,
            bytes: req_hb.clone(),
            deadline: None,
            set_id: None,
        }]
    );

    let mut anomaly = vec![0u8; 65];
    anomaly[..6].copy_from_slice(&[0x00, 0x51, 0x00, 0x02, 0xEC, 0x05]);
    assert!(
        dart_hub
            .handle(
                HubInput::Report {
                    collection: CMD,
                    origin: ReportOrigin::Input,
                    bytes: anomaly,
                },
                130,
            )
            .is_empty()
    );

    let mut hb_reply = vec![0u8; 65];
    hb_reply[..9].copy_from_slice(&[0x00, 0x51, 0x00, 0x00, 0x03, 0x39, 0x01, 0x0F, 0x84]);
    assert_eq!(
        dart_hub.handle(
            HubInput::Report {
                collection: CMD,
                origin: ReportOrigin::Input,
                bytes: hb_reply.clone(),
            },
            150,
        ),
        [HubOutput::StateChanged]
    );
    let snap = dart_hub.snapshot();
    assert_eq!(snap.len(), 1);
    assert_eq!(snap[0].name, "HyperX Pulsefire Dart");
    assert_eq!(snap[0].kind, DeviceKind::Mouse);
    assert_eq!(snap[0].via, Via::Receiver);
    assert_eq!(snap[0].level, Some(Level::Percent(57)));
    assert_eq!(snap[0].millivolts, Some(3972));
    assert_eq!(snap[0].charge, Charge::Charging);
    assert_eq!(snap[0].source, Source::Query);
    assert_eq!(snap[0].poll_min_ms, None);

    let mut evt_sleep = vec![0u8; 65];
    evt_sleep[..6].copy_from_slice(&[0x00, 0xFF, 0x03, 0x01, 0x00, 0x00]);
    assert_eq!(
        dart_hub.handle(
            HubInput::Report {
                collection: CMD,
                origin: ReportOrigin::Input,
                bytes: evt_sleep.clone(),
            },
            5_000,
        ),
        [HubOutput::StateChanged]
    );
    assert_eq!(dart_hub.snapshot()[0].presence, Presence::Asleep);
    assert!(dart_hub.handle(HubInput::RefreshNow, 10_000).is_empty());
    assert!(dart_hub.handle(HubInput::Resume, 20_000).is_empty());

    let mut evt_wake = vec![0u8; 65];
    evt_wake[..6].copy_from_slice(&[0x00, 0xFF, 0x03, 0x01, 0x00, 0x01]);
    let out = dart_hub.handle(
        HubInput::Report {
            collection: CMD,
            origin: ReportOrigin::Input,
            bytes: evt_wake.clone(),
        },
        400_000,
    );
    assert!(out.contains(&HubOutput::StateChanged));
    assert!(out.contains(&HubOutput::Send {
        collection: CMD,
        kind: ReportKind::Output,
        bytes: req_conn.clone(),
        deadline: None,
        set_id: None,
    }));

    assert_eq!(
        dart_hub.handle(
            HubInput::Report {
                collection: CMD,
                origin: ReportOrigin::Input,
                bytes: conn_awake,
            },
            400_020,
        ),
        [HubOutput::Send {
            collection: CMD,
            kind: ReportKind::Output,
            bytes: req_hb,
            deadline: None,
            set_id: None,
        }]
    );
    assert_eq!(
        dart_hub.handle(
            HubInput::Report {
                collection: CMD,
                origin: ReportOrigin::Input,
                bytes: evt_sleep,
            },
            400_030,
        ),
        [HubOutput::StateChanged]
    );
    assert_eq!(dart_hub.snapshot()[0].presence, Presence::Asleep);
    assert!(
        dart_hub
            .handle(
                HubInput::Report {
                    collection: CMD,
                    origin: ReportOrigin::Input,
                    bytes: hb_reply,
                },
                400_040,
            )
            .is_empty()
    );
    assert_eq!(dart_hub.snapshot()[0].presence, Presence::Asleep);
    let wake_after_late = dart_hub.handle(
        HubInput::Report {
            collection: CMD,
            origin: ReportOrigin::Input,
            bytes: evt_wake,
        },
        800_000,
    );
    assert!(wake_after_late.contains(&HubOutput::StateChanged));
    assert!(wake_after_late.contains(&HubOutput::Send {
        collection: CMD,
        kind: ReportKind::Output,
        bytes: req_conn.clone(),
        deadline: None,
        set_id: None,
    }));

    let dart_cable = HidGroup {
        id: GroupId(14),
        collections: vec![Collection {
            id: CMD,
            vid: 0x0951,
            pid: 0x16E2,
            usage_page: 0xFF13,
            usage: 0x0001,
            interface: Some(1),
            input_len: 65,
            input_report_05: None,
            output_len: 65,
            feature_len: 0,
            product: "HyperX Pulsefire Dart".to_string(),
        }],
    };
    let mut cable_hub = Hub::new(Catalog::builtin(), Policy::default());
    assert!(
        cable_hub
            .handle(HubInput::GroupArrived(dart_cable), 0)
            .is_empty()
    );
    let mut expected_hb = vec![0u8; 65];
    expected_hb[1] = 0x51;
    assert_eq!(
        cable_hub.handle(HubInput::Tick, 100),
        [HubOutput::Send {
            collection: CMD,
            kind: ReportKind::Output,
            bytes: expected_hb,
            deadline: None,
            set_id: None,
        }]
    );
    let mut cable_reply = vec![0u8; 65];
    cable_reply[..9].copy_from_slice(&[0x00, 0x51, 0x00, 0x00, 0x03, 0x50, 0x01, 0x10, 0x04]);
    assert_eq!(
        cable_hub.handle(
            HubInput::Report {
                collection: CMD,
                origin: ReportOrigin::Input,
                bytes: cable_reply,
            },
            150,
        ),
        [HubOutput::StateChanged]
    );
    assert_eq!(cable_hub.snapshot()[0].via, Via::Usb);
    assert_eq!(cable_hub.snapshot()[0].level, Some(Level::Percent(80)));
    assert_eq!(cable_hub.snapshot()[0].charge, Charge::Charging);
    assert!(cable_hub.handle(HubInput::Tick, 1_000_000).is_empty());

    let dart_asleep_start = HidGroup {
        id: GroupId(15),
        collections: vec![Collection {
            id: CMD,
            vid: 0x0951,
            pid: 0x16E1,
            usage_page: 0xFF00,
            usage: 0x0001,
            interface: Some(2),
            input_len: 65,
            input_report_05: None,
            output_len: 65,
            feature_len: 0,
            product: "HyperX Pulsefire Dart".to_string(),
        }],
    };
    let mut asleep_hub = Hub::new(Catalog::builtin(), Policy::default());
    assert!(
        asleep_hub
            .handle(HubInput::GroupArrived(dart_asleep_start), 0)
            .is_empty()
    );
    assert_eq!(
        asleep_hub.handle(HubInput::Tick, 100),
        [HubOutput::Send {
            collection: CMD,
            kind: ReportKind::Output,
            bytes: req_conn.clone(),
            deadline: None,
            set_id: None,
        }]
    );
    let mut conn_asleep = vec![0u8; 65];
    conn_asleep[..6].copy_from_slice(&[0x00, 0x46, 0x00, 0x00, 0x01, 0x00]);
    assert!(
        asleep_hub
            .handle(
                HubInput::Report {
                    collection: CMD,
                    origin: ReportOrigin::Input,
                    bytes: conn_asleep,
                },
                120,
            )
            .is_empty()
    );
    assert!(asleep_hub.handle(HubInput::RefreshNow, 5_000).is_empty());
    assert!(asleep_hub.handle(HubInput::Resume, 6_000).is_empty());

    let mut wake_evt = vec![0u8; 65];
    wake_evt[..6].copy_from_slice(&[0x00, 0xFF, 0x03, 0x01, 0x00, 0x01]);
    assert_eq!(
        asleep_hub.handle(
            HubInput::Report {
                collection: CMD,
                origin: ReportOrigin::Input,
                bytes: wake_evt,
            },
            10_000,
        ),
        [HubOutput::Send {
            collection: CMD,
            kind: ReportKind::Output,
            bytes: req_conn,
            deadline: None,
            set_id: None,
        }]
    );
}

#[test]
fn corsair_bragi_headset_hw_get_push_and_offline_replay() {
    const CMD: CollectionId = CollectionId(1);

    let virtuoso_xt = HidGroup {
        id: GroupId(14),
        collections: vec![Collection {
            id: CMD,
            vid: 0x1B1C,
            pid: 0x0A64,
            usage_page: 0xFF42,
            usage: 0x0001,
            interface: Some(3),
            input_len: 64,
            input_report_05: None,
            output_len: 64,
            feature_len: 0,
            product: "Corsair Virtuoso RGB Wireless XT".to_string(),
        }],
    };
    let mut bragi_hub = hub();
    assert!(
        bragi_hub
            .handle(HubInput::GroupArrived(virtuoso_xt), 0)
            .is_empty()
    );

    let mut req_charge = vec![0u8; 64];
    req_charge[..4].copy_from_slice(&[0x02, 0x09, 0x02, 0x10]);
    let mut req_batt = vec![0u8; 64];
    req_batt[..4].copy_from_slice(&[0x02, 0x09, 0x02, 0x0F]);

    assert_eq!(
        bragi_hub.handle(HubInput::Tick, 100),
        [HubOutput::Send {
            collection: CMD,
            kind: ReportKind::Output,
            bytes: req_charge.clone(),
            deadline: None,
            set_id: None,
        }]
    );

    let mut vol_evt = vec![0u8; 64];
    vol_evt[0] = 0x0E;
    assert!(
        bragi_hub
            .handle(
                HubInput::Report {
                    collection: CMD,
                    origin: ReportOrigin::Input,
                    bytes: vol_evt,
                },
                110,
            )
            .is_empty()
    );

    let mut chg_reply = vec![0u8; 64];
    chg_reply[..5].copy_from_slice(&[0x01, 0x01, 0x02, 0x00, 0x02]);
    assert_eq!(
        bragi_hub.handle(
            HubInput::Report {
                collection: CMD,
                origin: ReportOrigin::Input,
                bytes: chg_reply.clone(),
            },
            120,
        ),
        [HubOutput::Send {
            collection: CMD,
            kind: ReportKind::Output,
            bytes: req_batt.clone(),
            deadline: None,
            set_id: None,
        }]
    );

    let mut bogus_batt = vec![0u8; 64];
    bogus_batt[..6].copy_from_slice(&[0x01, 0x01, 0x02, 0x00, 0xFF, 0x0F]);
    assert!(
        bragi_hub
            .handle(
                HubInput::Report {
                    collection: CMD,
                    origin: ReportOrigin::Input,
                    bytes: bogus_batt,
                },
                130,
            )
            .is_empty()
    );

    let mut batt_reply = vec![0u8; 64];
    batt_reply[..6].copy_from_slice(&[0x01, 0x01, 0x02, 0x00, 0xCA, 0x03]);
    assert_eq!(
        bragi_hub.handle(
            HubInput::Report {
                collection: CMD,
                origin: ReportOrigin::Input,
                bytes: batt_reply.clone(),
            },
            150,
        ),
        [HubOutput::StateChanged]
    );
    let snap = bragi_hub.snapshot();
    assert_eq!(snap.len(), 1);
    assert_eq!(snap[0].name, "Corsair Virtuoso RGB Wireless XT");
    assert_eq!(snap[0].kind, DeviceKind::Headset);
    assert_eq!(snap[0].via, Via::Receiver);
    assert_eq!(snap[0].level, Some(Level::Percent(97)));
    assert_eq!(snap[0].charge, Charge::Discharging);
    assert_eq!(snap[0].presence, Presence::Online);
    assert_eq!(snap[0].source, Source::Query);

    assert!(bragi_hub.handle(HubInput::RefreshNow, 5_000).is_empty());
    assert!(bragi_hub.handle(HubInput::Resume, 6_000).is_empty());

    let mut notify_batt = vec![0u8; 64];
    notify_batt[..7].copy_from_slice(&[0x03, 0x01, 0x01, 0x0F, 0x00, 0xAC, 0x03]);
    assert_eq!(
        bragi_hub.handle(
            HubInput::Report {
                collection: CMD,
                origin: ReportOrigin::Input,
                bytes: notify_batt,
            },
            7_000,
        ),
        [HubOutput::StateChanged]
    );
    assert_eq!(bragi_hub.snapshot()[0].level, Some(Level::Percent(94)));
    assert_eq!(bragi_hub.snapshot()[0].source, Source::Push);

    let key = bragi_hub.snapshot()[0].key.clone();
    assert_eq!(
        bragi_hub.handle(HubInput::Activity(key.clone()), 700_000),
        [HubOutput::Send {
            collection: CMD,
            kind: ReportKind::Output,
            bytes: req_charge.clone(),
            deadline: None,
            set_id: None,
        }]
    );
    assert_eq!(
        bragi_hub.handle(
            HubInput::Report {
                collection: CMD,
                origin: ReportOrigin::Input,
                bytes: chg_reply,
            },
            700_010,
        ),
        [HubOutput::Send {
            collection: CMD,
            kind: ReportKind::Output,
            bytes: req_batt.clone(),
            deadline: None,
            set_id: None,
        }]
    );
    let mut notify_chg = vec![0u8; 64];
    notify_chg[..6].copy_from_slice(&[0x03, 0x01, 0x01, 0x10, 0x00, 0x01]);
    assert_eq!(
        bragi_hub.handle(
            HubInput::Report {
                collection: CMD,
                origin: ReportOrigin::Input,
                bytes: notify_chg,
            },
            700_020,
        ),
        [HubOutput::StateChanged]
    );
    assert_eq!(bragi_hub.snapshot()[0].charge, Charge::Charging);
    assert_eq!(
        bragi_hub.handle(
            HubInput::Report {
                collection: CMD,
                origin: ReportOrigin::Input,
                bytes: batt_reply.clone(),
            },
            700_030,
        ),
        [HubOutput::StateChanged]
    );
    assert_eq!(bragi_hub.snapshot()[0].level, Some(Level::Percent(97)));
    assert_eq!(bragi_hub.snapshot()[0].charge, Charge::Charging);

    assert_eq!(
        bragi_hub.handle(HubInput::Activity(key.clone()), 1_400_000),
        [HubOutput::Send {
            collection: CMD,
            kind: ReportKind::Output,
            bytes: req_charge,
            deadline: None,
            set_id: None,
        }]
    );
    let mut offline_reply = vec![0u8; 64];
    offline_reply[..4].copy_from_slice(&[0x01, 0x01, 0x02, 0x05]);
    assert_eq!(
        bragi_hub.handle(
            HubInput::Report {
                collection: CMD,
                origin: ReportOrigin::Input,
                bytes: offline_reply.clone(),
            },
            1_400_050,
        ),
        [HubOutput::StateChanged]
    );
    assert_eq!(bragi_hub.snapshot()[0].presence, Presence::Offline);
    assert!(bragi_hub.handle(HubInput::RefreshNow, 1_450_000).is_empty());
    assert!(bragi_hub.handle(HubInput::Resume, 1_460_000).is_empty());
    assert_eq!(bragi_hub.keys_of(GroupId(14)), vec![key.clone()]);
    assert_eq!(bragi_hub.audio_ready_at(&key), None);
    assert!(
        bragi_hub
            .handle(HubInput::Activity(key.clone()), 2_000_000)
            .is_empty()
    );

    let mut passive_batt_wake = vec![0u8; 64];
    passive_batt_wake[..7].copy_from_slice(&[0x03, 0x01, 0x01, 0x0F, 0x00, 0x52, 0x03]);
    assert_eq!(
        bragi_hub.handle(
            HubInput::Report {
                collection: CMD,
                origin: ReportOrigin::Input,
                bytes: passive_batt_wake,
            },
            2_005_000,
        ),
        [HubOutput::StateChanged]
    );
    let recovered = bragi_hub.snapshot();
    assert_eq!(recovered[0].presence, Presence::Online);
    assert_eq!(recovered[0].level, Some(Level::Percent(85)));
    assert_eq!(recovered[0].source, Source::Push);
    assert!(bragi_hub.audio_ready_at(&key).is_some());

    let offline_start = HidGroup {
        id: GroupId(15),
        collections: vec![Collection {
            id: CMD,
            vid: 0x1B1C,
            pid: 0x0A64,
            usage_page: 0xFF42,
            usage: 0x0001,
            interface: Some(3),
            input_len: 64,
            input_report_05: None,
            output_len: 64,
            feature_len: 0,
            product: "Corsair Virtuoso RGB Wireless XT".to_string(),
        }],
    };
    let mut audio_hub = Hub::new(Catalog::builtin(), Policy::default());
    assert!(
        audio_hub
            .handle(HubInput::GroupArrived(offline_start), 0)
            .is_empty()
    );
    assert_eq!(
        audio_hub.handle(HubInput::Tick, 100),
        [HubOutput::Send {
            collection: CMD,
            kind: ReportKind::Output,
            bytes: vec![
                0x02, 0x09, 0x02, 0x10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            ],
            deadline: None,
            set_id: None,
        }]
    );
    assert!(
        audio_hub
            .handle(
                HubInput::Report {
                    collection: CMD,
                    origin: ReportOrigin::Input,
                    bytes: offline_reply,
                },
                120,
            )
            .is_empty()
    );
    assert!(audio_hub.snapshot().is_empty());
    assert!(audio_hub.keys_of(GroupId(15)).is_empty());
    assert!(audio_hub.handle(HubInput::RefreshNow, 5_000).is_empty());
    assert!(audio_hub.handle(HubInput::Resume, 6_000).is_empty());

    let mut passive_start_wake = vec![0u8; 64];
    passive_start_wake[..7].copy_from_slice(&[0x03, 0x01, 0x01, 0x0F, 0x00, 0x20, 0x03]);
    assert_eq!(
        audio_hub.handle(
            HubInput::Report {
                collection: CMD,
                origin: ReportOrigin::Input,
                bytes: passive_start_wake,
            },
            7_000,
        ),
        [HubOutput::StateChanged]
    );
    assert_eq!(audio_hub.snapshot()[0].level, Some(Level::Percent(80)));
    assert_eq!(audio_hub.snapshot()[0].source, Source::Push);
    assert_eq!(
        audio_hub.keys_of(GroupId(15)),
        vec![audio_hub.snapshot()[0].key.clone()]
    );

    let cable_xt = HidGroup {
        id: GroupId(16),
        collections: vec![Collection {
            id: CMD,
            vid: 0x1B1C,
            pid: 0x0A62,
            usage_page: 0xFF42,
            usage: 0x0001,
            interface: Some(3),
            input_len: 64,
            input_report_05: None,
            output_len: 64,
            feature_len: 0,
            product: "Corsair Virtuoso RGB Wireless XT".to_string(),
        }],
    };
    let mut cable_hub = Hub::new(Catalog::builtin(), Policy::default());
    assert!(
        cable_hub
            .handle(HubInput::GroupArrived(cable_xt), 0)
            .is_empty()
    );
    let mut direct_charge = vec![0u8; 64];
    direct_charge[..4].copy_from_slice(&[0x02, 0x08, 0x02, 0x10]);
    let mut direct_batt = vec![0u8; 64];
    direct_batt[..4].copy_from_slice(&[0x02, 0x08, 0x02, 0x0F]);
    assert_eq!(
        cable_hub.handle(HubInput::Tick, 100),
        [HubOutput::Send {
            collection: CMD,
            kind: ReportKind::Output,
            bytes: direct_charge.clone(),
            deadline: None,
            set_id: None,
        }]
    );
    let mut direct_chg_reply = vec![0u8; 64];
    direct_chg_reply[..5].copy_from_slice(&[0x01, 0x00, 0x02, 0x00, 0x01]);
    assert_eq!(
        cable_hub.handle(
            HubInput::Report {
                collection: CMD,
                origin: ReportOrigin::Input,
                bytes: direct_chg_reply,
            },
            110,
        ),
        [HubOutput::Send {
            collection: CMD,
            kind: ReportKind::Output,
            bytes: direct_batt.clone(),
            deadline: None,
            set_id: None,
        }]
    );
    let mut direct_batt_reply = vec![0u8; 64];
    direct_batt_reply[..6].copy_from_slice(&[0x01, 0x00, 0x02, 0x00, 0x20, 0x03]);
    assert_eq!(
        cable_hub.handle(
            HubInput::Report {
                collection: CMD,
                origin: ReportOrigin::Input,
                bytes: direct_batt_reply,
            },
            120,
        ),
        [HubOutput::StateChanged]
    );
    assert_eq!(cable_hub.snapshot()[0].via, Via::Usb);
    assert_eq!(cable_hub.snapshot()[0].level, Some(Level::Percent(80)));
    assert_eq!(cable_hub.snapshot()[0].charge, Charge::Charging);

    assert_eq!(
        cable_hub.handle(HubInput::RefreshNow, 5_000),
        [HubOutput::Send {
            collection: CMD,
            kind: ReportKind::Output,
            bytes: direct_charge.clone(),
            deadline: None,
            set_id: None,
        }]
    );
    assert!(cable_hub.handle(HubInput::RefreshNow, 5_010).is_empty());

    let mut direct_discharging = vec![0u8; 64];
    direct_discharging[..5].copy_from_slice(&[0x01, 0x00, 0x02, 0x00, 0x02]);
    assert_eq!(
        cable_hub.handle(
            HubInput::Report {
                collection: CMD,
                origin: ReportOrigin::Input,
                bytes: direct_discharging,
            },
            5_020,
        ),
        [HubOutput::Send {
            collection: CMD,
            kind: ReportKind::Output,
            bytes: direct_batt.clone(),
            deadline: None,
            set_id: None,
        }]
    );
    let mut direct_batt_90 = vec![0u8; 64];
    direct_batt_90[..6].copy_from_slice(&[0x01, 0x00, 0x02, 0x00, 0x84, 0x03]);
    assert_eq!(
        cable_hub.handle(
            HubInput::Report {
                collection: CMD,
                origin: ReportOrigin::Input,
                bytes: direct_batt_90,
            },
            5_030,
        ),
        [HubOutput::StateChanged]
    );
    assert_eq!(cable_hub.snapshot()[0].level, Some(Level::Percent(90)));
    assert_eq!(cable_hub.snapshot()[0].charge, Charge::Discharging);

    assert_eq!(
        cable_hub.handle(HubInput::RefreshNow, 10_000),
        [HubOutput::Send {
            collection: CMD,
            kind: ReportKind::Output,
            bytes: direct_charge.clone(),
            deadline: None,
            set_id: None,
        }]
    );
    let mut direct_offline = vec![0u8; 64];
    direct_offline[..4].copy_from_slice(&[0x01, 0x00, 0x02, 0x05]);
    assert_eq!(
        cable_hub.handle(
            HubInput::Report {
                collection: CMD,
                origin: ReportOrigin::Input,
                bytes: direct_offline,
            },
            10_010,
        ),
        [HubOutput::StateChanged]
    );
    assert_eq!(cable_hub.snapshot()[0].presence, Presence::Offline);

    assert_eq!(
        cable_hub.handle(HubInput::RefreshNow, 15_000),
        [HubOutput::Send {
            collection: CMD,
            kind: ReportKind::Output,
            bytes: direct_charge.clone(),
            deadline: None,
            set_id: None,
        }]
    );
    let mut direct_chg_recover = vec![0u8; 64];
    direct_chg_recover[..5].copy_from_slice(&[0x01, 0x00, 0x02, 0x00, 0x01]);
    assert_eq!(
        cable_hub.handle(
            HubInput::Report {
                collection: CMD,
                origin: ReportOrigin::Input,
                bytes: direct_chg_recover,
            },
            15_010,
        ),
        [HubOutput::Send {
            collection: CMD,
            kind: ReportKind::Output,
            bytes: direct_batt,
            deadline: None,
            set_id: None,
        }]
    );
    let mut direct_batt_85 = vec![0u8; 64];
    direct_batt_85[..6].copy_from_slice(&[0x01, 0x00, 0x02, 0x00, 0x52, 0x03]);
    assert_eq!(
        cable_hub.handle(
            HubInput::Report {
                collection: CMD,
                origin: ReportOrigin::Input,
                bytes: direct_batt_85,
            },
            15_020,
        ),
        [HubOutput::StateChanged]
    );
    assert_eq!(cable_hub.snapshot()[0].presence, Presence::Online);
    assert_eq!(cable_hub.snapshot()[0].level, Some(Level::Percent(85)));
    assert_eq!(cable_hub.snapshot()[0].charge, Charge::Charging);

    assert_eq!(
        cable_hub.handle(HubInput::RefreshNow, 20_000),
        [HubOutput::Send {
            collection: CMD,
            kind: ReportKind::Output,
            bytes: direct_charge,
            deadline: None,
            set_id: None,
        }]
    );
    let timeout = cable_hub
        .next_deadline()
        .expect("pending bragi reply deadline");
    assert!(cable_hub.handle(HubInput::Tick, timeout).is_empty());
    assert_ne!(cable_hub.next_deadline(), Some(timeout));

    let passive_xt = HidGroup {
        id: GroupId(17),
        collections: vec![Collection {
            id: CMD,
            vid: 0x1B1C,
            pid: 0x0A64,
            usage_page: 0xFF42,
            usage: 0x0001,
            interface: Some(3),
            input_len: 64,
            input_report_05: None,
            output_len: 64,
            feature_len: 0,
            product: "Corsair Virtuoso RGB Wireless XT".to_string(),
        }],
    };
    let mut passive_hub = Hub::new(Catalog::builtin(), Policy::default());
    assert!(
        passive_hub
            .handle(HubInput::GroupArrived(passive_xt), 0)
            .is_empty()
    );
    let mut settle_chg = vec![0u8; 64];
    settle_chg[..6].copy_from_slice(&[0x03, 0x01, 0x01, 0x10, 0x00, 0x01]);
    assert!(
        passive_hub
            .handle(
                HubInput::Report {
                    collection: CMD,
                    origin: ReportOrigin::Input,
                    bytes: settle_chg,
                },
                50,
            )
            .is_empty()
    );
    let mut slot1_charge = vec![0u8; 64];
    slot1_charge[..4].copy_from_slice(&[0x02, 0x09, 0x02, 0x10]);
    assert_eq!(
        passive_hub.handle(HubInput::Tick, 100),
        [HubOutput::Send {
            collection: CMD,
            kind: ReportKind::Output,
            bytes: slot1_charge,
            deadline: None,
            set_id: None,
        }]
    );
    let mut push_batt_80 = vec![0u8; 64];
    push_batt_80[..7].copy_from_slice(&[0x03, 0x01, 0x01, 0x0F, 0x00, 0x20, 0x03]);
    assert_eq!(
        passive_hub.handle(
            HubInput::Report {
                collection: CMD,
                origin: ReportOrigin::Input,
                bytes: push_batt_80,
            },
            120,
        ),
        [HubOutput::StateChanged]
    );
    assert_eq!(passive_hub.snapshot()[0].level, Some(Level::Percent(80)));
    assert_eq!(passive_hub.snapshot()[0].charge, Charge::Charging);
    assert_eq!(passive_hub.snapshot()[0].source, Source::Push);
}
