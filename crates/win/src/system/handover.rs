use std::collections::{BTreeMap, BTreeSet};

use batterysight_core::model::{DeviceKey, DeviceKind, DeviceState, Presence};
use batterysight_core::time::Ms;

use crate::system::{bluetooth, xbox};

const WINDOW_MS: Ms = 15_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Family {
    Bluetooth,
    Cable,
}

fn family(state: &DeviceState) -> Option<Family> {
    if bluetooth::container_of(&state.key).is_some() && state.kind == DeviceKind::Controller {
        Some(Family::Bluetooth)
    } else if xbox::is_pad_key(&state.key) {
        Some(Family::Cable)
    } else {
        None
    }
}

struct Event {
    key: DeviceKey,
    family: Family,
    at: Ms,
}

#[derive(Default)]
pub(crate) struct Handover {
    online: BTreeMap<DeviceKey, Family>,

    departed: Vec<Event>,
    arrived: Vec<Event>,

    hidden: BTreeSet<DeviceKey>,
}

impl Handover {
    pub(crate) fn apply(&mut self, states: &mut Vec<DeviceState>, now: Ms) {
        let recent = |event: &Event| now.saturating_sub(event.at) <= WINDOW_MS;
        self.departed.retain(recent);
        self.arrived.retain(recent);
        let online: BTreeMap<DeviceKey, Family> = states
            .iter()
            .filter(|state| state.presence == Presence::Online)
            .filter_map(|state| Some((state.key.clone(), family(state)?)))
            .collect();
        for (key, &family) in &self.online {
            if !online.contains_key(key) {
                self.arrived.retain(|event| event.key != *key);
                self.departed.push(Event {
                    key: key.clone(),
                    family,
                    at: now,
                });
            }
        }
        for (key, &family) in &online {
            if !self.online.contains_key(key) {
                self.hidden.remove(key);
                self.departed.retain(|event| event.key != *key);
                self.arrived.push(Event {
                    key: key.clone(),
                    family,
                    at: now,
                });
            }
        }
        self.online = online;
        let mut index = 0;
        while index < self.arrived.len() {
            let family = self.arrived[index].family;
            if let Some(departed) = self
                .departed
                .iter()
                .position(|event| event.family != family)
            {
                let departed = self.departed.remove(departed);
                self.arrived.remove(index);
                self.hidden.insert(departed.key);
            } else {
                index += 1;
            }
        }
        self.hidden
            .retain(|key| states.iter().any(|state| state.key == *key));
        states.retain(|state| {
            state.presence == Presence::Online || !self.hidden.contains(&state.key)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use batterysight_core::model::{
        Charge, DeviceKey, DeviceKind, DeviceState, Level, Presence, Source, Verification, Via,
    };

    const BT: &str = "bt:0123456789ABCDEF0123456789ABCDEF";
    const BT_2: &str = "bt:FEDCBA9876543210FEDCBA9876543210";
    const USB: &str = "pad:wgi:1";
    const USB_2: &str = "pad:wgi:2";

    fn row(key: &str, kind: DeviceKind, presence: Presence) -> DeviceState {
        DeviceState {
            key: DeviceKey(key.into()),
            name: "Example Controller".into(),
            kind,
            via: if key.starts_with("bt:") {
                Via::Bluetooth
            } else {
                Via::Usb
            },
            level: Some(Level::Percent(64)),
            millivolts: None,
            charge: Charge::Unknown,
            presence,
            updated_ms: 0,
            source: Source::Os,
            verification: Verification::SourceVerified,
            poll_min_ms: None,
            reports_changes: true,
        }
    }

    fn pad(key: &str, presence: Presence) -> DeviceState {
        row(key, DeviceKind::Controller, presence)
    }

    fn publish(
        handover: &mut Handover,
        mut states: Vec<DeviceState>,
        now: Ms,
    ) -> Vec<(String, Presence)> {
        handover.apply(&mut states, now);
        states
            .into_iter()
            .map(|state| (state.key.0, state.presence))
            .collect()
    }

    fn visible(rows: &[(&str, Presence)]) -> Vec<(String, Presence)> {
        rows.iter()
            .map(|&(key, presence)| (key.to_owned(), presence))
            .collect()
    }

    use Presence::{Offline, Online};

    #[test]
    fn bluetooth_to_usb_shows_one_row_throughout() {
        let mut handover = Handover::default();
        assert_eq!(
            publish(&mut handover, vec![pad(BT, Online)], 0),
            visible(&[(BT, Online)])
        );

        assert_eq!(
            publish(
                &mut handover,
                vec![pad(BT, Online), pad(USB, Online)],
                10_000
            ),
            visible(&[(BT, Online), (USB, Online)])
        );

        for now in [14_000, 40_000, 73_000] {
            assert_eq!(
                publish(&mut handover, vec![pad(BT, Offline), pad(USB, Online)], now),
                visible(&[(USB, Online)])
            );
        }
        assert_eq!(
            publish(&mut handover, vec![pad(USB, Online)], 74_000),
            visible(&[(USB, Online)])
        );
    }

    #[test]
    fn usb_to_bluetooth_shows_one_row_throughout() {
        let mut handover = Handover::default();
        publish(&mut handover, vec![pad(BT, Offline), pad(USB, Online)], 0);

        assert_eq!(
            publish(&mut handover, vec![pad(USB, Offline)], 100_000),
            visible(&[(USB, Offline)])
        );

        for now in [106_000, 130_000, 159_000] {
            assert_eq!(
                publish(&mut handover, vec![pad(BT, Online), pad(USB, Offline)], now),
                visible(&[(BT, Online)])
            );
        }
    }

    #[test]
    fn a_departure_without_a_successor_keeps_its_grace() {
        let mut handover = Handover::default();
        publish(&mut handover, vec![pad(BT, Online)], 0);
        for now in [5_000, 30_000, 64_000] {
            assert_eq!(
                publish(&mut handover, vec![pad(BT, Offline)], now),
                visible(&[(BT, Offline)])
            );
        }

        let headset = row(BT_2, DeviceKind::Headset, Online);
        assert_eq!(
            publish(&mut handover, vec![pad(BT, Offline), headset], 6_000),
            visible(&[(BT, Offline), (BT_2, Online)])
        );
    }

    #[test]
    fn a_usb_pad_arriving_long_after_the_bluetooth_one_left_is_not_paired() {
        let mut handover = Handover::default();
        publish(&mut handover, vec![pad(BT, Online)], 0);
        publish(&mut handover, vec![pad(BT, Offline)], 1_000);
        assert_eq!(
            publish(
                &mut handover,
                vec![pad(BT, Offline), pad(USB, Online)],
                40_000
            ),
            visible(&[(BT, Offline), (USB, Online)])
        );

        let mut handover = Handover::default();
        publish(&mut handover, vec![pad(USB, Online)], 0);
        publish(&mut handover, vec![pad(USB, Offline)], 1_000);
        assert_eq!(
            publish(
                &mut handover,
                vec![pad(BT, Online), pad(USB, Offline)],
                40_000
            ),
            visible(&[(BT, Online), (USB, Offline)])
        );
    }

    #[test]
    fn simultaneous_switches_pair_one_to_one() {
        let mut handover = Handover::default();
        publish(&mut handover, vec![pad(BT, Online), pad(BT_2, Online)], 0);

        let rows = publish(
            &mut handover,
            vec![pad(BT, Offline), pad(BT_2, Offline), pad(USB, Online)],
            2_000,
        );
        assert_eq!(rows.len(), 2);
        assert!(rows.contains(&(USB.to_owned(), Online)));

        assert_eq!(
            publish(
                &mut handover,
                vec![
                    pad(BT, Offline),
                    pad(BT_2, Offline),
                    pad(USB, Online),
                    pad(USB_2, Online)
                ],
                3_000,
            ),
            visible(&[(USB, Online), (USB_2, Online)])
        );

        assert_eq!(
            publish(
                &mut handover,
                vec![
                    pad(BT, Online),
                    pad(BT_2, Offline),
                    pad(USB, Online),
                    pad(USB_2, Online)
                ],
                4_000,
            ),
            visible(&[(BT, Online), (USB, Online), (USB_2, Online)])
        );
    }

    #[test]
    fn departing_arrived_device_cannot_hide_unrelated_later_departure() {
        let mut handover = Handover::default();
        publish(&mut handover, vec![pad(BT, Online)], 0);
        publish(
            &mut handover,
            vec![pad(BT, Online), pad(USB, Online)],
            20_000,
        );
        publish(
            &mut handover,
            vec![pad(BT, Online), pad(USB, Offline)],
            22_000,
        );
        assert_eq!(
            publish(
                &mut handover,
                vec![pad(BT, Offline), pad(USB, Offline)],
                23_500,
            ),
            visible(&[(BT, Offline), (USB, Offline)])
        );
    }
}
