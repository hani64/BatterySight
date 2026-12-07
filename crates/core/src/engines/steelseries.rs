use crate::catalog::{CollectionSelector, DeviceEntry, EngineKind, SteelseriesReport};
use crate::engine::{Action, BytePattern, Engine, WriteRule};
use crate::hid::{
    Collection, CollectionId, CollectionRole, GroupId, HidGroup, ReportKind, ReportOrigin,
};
use crate::model::{Charge, DeviceKey, DeviceKind, DeviceUpdate, Level, Presence, Source, Via};
use crate::scheduler::{Capabilities, Grant, GrantId, Trigger};
use crate::time::Ms;

use super::Match;

pub(super) const COMMAND_ROLE: CollectionRole = CollectionRole(1);
const CAPS: Capabilities = Capabilities {
    pushes_battery: true,
    query_wakes: false,
    audio: false,
    awake_signal: false,
    charging: false,
    min_query_gap_ms: 0,
};

pub const REPLY_MS: Ms = 2_000;

pub const STATION_SETTLE_MS: Ms = 5_000;

const DONGLE_SETTLE_MS: Ms = 1_500;

const fn b0<const N: usize>(id: u8) -> [u8; N] {
    let mut bytes = [0; N];
    bytes[0] = id;
    bytes[1] = 0xB0;
    bytes
}

const DONGLE_B0: [u8; 65] = b0(0);
const STATION_06_B0: [u8; 64] = b0(6);
const STATION_01_B0: [u8; 64] = b0(1);

const fn rule(bytes: &'static [u8]) -> [WriteRule; 1] {
    [WriteRule::Bytes {
        role: COMMAND_ROLE,
        kind: ReportKind::Output,
        wire_len: bytes.len(),
        pattern: BytePattern::Exact(bytes),
    }]
}

impl SteelseriesReport {
    fn station(self) -> bool {
        matches!(self, Self::Station06Steps | Self::Station01Percent)
    }

    fn events_on_command(self) -> bool {
        self.station() || self == Self::Arctis7Plus
    }

    fn request(self) -> &'static [u8] {
        match self {
            Self::Station06Steps => &STATION_06_B0,
            Self::Station01Percent => &STATION_01_B0,
            _ => &DONGLE_B0,
        }
    }

    fn status_len(self) -> u16 {
        match self {
            Self::GameBuds => 8,
            _ if self.station() => 16,
            _ => 6,
        }
    }

    fn event_len(self) -> u16 {
        match self {
            Self::GameBuds => 6,
            _ if self.station() => 5,
            _ => 3,
        }
    }

    fn level(self, raw: u8) -> Option<Level> {
        let percent = match self {
            Self::Nova7Steps | Self::Arctis7Plus if raw <= 4 => raw * 25,
            Self::Station06Steps if raw <= 8 => (u16::from(raw) * 100 / 8) as u8,
            Self::Nova7Percent | Self::Nova5Percent | Self::Station01Percent if raw <= 100 => raw,
            _ => return None,
        };
        Some(Level::Percent(percent))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Link(u8);

impl Link {
    const DOWN: Self = Self(0);

    fn headset(up: bool) -> Self {
        Self(u8::from(up))
    }

    fn buds(left: u8, right: u8) -> Option<Self> {
        if left > 3 || right > 3 {
            return None;
        }
        Some(Self(u8::from(left == 3) | (u8::from(right == 3) << 1)))
    }

    fn up(self) -> bool {
        self != Self::DOWN
    }

    fn bud_active(self, index: usize) -> bool {
        self.0 & (1 << index) != 0
    }
}

fn dongle_charge(value: u8) -> Option<Charge> {
    Some(match value {
        0 => Charge::Unknown,
        1 => Charge::Charging,
        2 => Charge::NotCharging,
        3 => Charge::Discharging,
        _ => return None,
    })
}

fn radio_link(value: u8) -> Option<Link> {
    match value {
        1 | 2 | 4 | 8 => Some(Link::headset(value == 8)),
        _ => None,
    }
}

fn station_status_charge(value: u8) -> Option<Charge> {
    Some(match value {
        1 => Charge::Unknown,
        2 => Charge::Charging,
        4 => Charge::Full,
        8 => Charge::Discharging,
        _ => return None,
    })
}

enum SpareSlot {
    Empty,
    Docked(Level),
}

fn spare_slot(report: SteelseriesReport, raw: u8) -> Option<SpareSlot> {
    if raw == 0 {
        Some(SpareSlot::Empty)
    } else {
        report.level(raw).map(SpareSlot::Docked)
    }
}

fn unique_collection<'a>(
    group: &'a HidGroup,
    selector: &CollectionSelector,
    mut eligible: impl FnMut(&Collection) -> bool,
    product: &mut impl FnMut(usize, &CollectionSelector) -> Option<bool>,
) -> Match<&'a Collection> {
    let mut chosen = None;
    for (index, collection) in group.collections.iter().enumerate() {
        if eligible(collection) && selector.matches_descriptor(collection) {
            if selector.product.is_some() {
                match product(index, selector) {
                    Some(true) => {}
                    Some(false) => continue,
                    None => return Match::Denied,
                }
            }
            if chosen.replace(collection).is_some() {
                return Match::Denied;
            }
        }
    }
    chosen.map_or(Match::Absent, Match::Unique)
}

struct Arrival {
    grant: GrantId,
    expires: Ms,
}

pub(super) struct SteelseriesEngine {
    group_key: DeviceKey,
    key: DeviceKey,
    spare_key: DeviceKey,
    spare_name: String,
    report: SteelseriesReport,
    command: CollectionId,
    events: Option<CollectionId>,
    arrival: Option<Arrival>,
    settle_until: Ms,
    reply_until: Option<Ms>,
    link: Option<Link>,
    bud_levels: [Option<u8>; 2],
    pending_dongle_charge: Option<Charge>,
    registered: bool,
    spare_registered: bool,
}

impl SteelseriesEngine {
    pub(super) fn match_collections(
        group: &HidGroup,
        entry: &DeviceEntry,
        product: &mut impl FnMut(usize, &CollectionSelector) -> Option<bool>,
    ) -> Match<(CollectionId, Option<CollectionId>, u8)> {
        let Some((report, command, events)) = Self::config(entry) else {
            return Match::Absent;
        };
        let command =
            match unique_collection(group, command, |c| Self::command_width(c, report), product) {
                Match::Unique(c) => c.id,
                Match::Absent => return Match::Absent,
                Match::Denied => return Match::Denied,
            };
        let events = match unique_collection(
            group,
            events,
            |c| c.input_len >= report.event_len(),
            product,
        ) {
            Match::Unique(c) if c.id != command => Some(c.id),
            Match::Absent => None,
            _ => return Match::Denied,
        };
        Match::Unique((command, events, report.request()[0]))
    }

    fn config(
        entry: &DeviceEntry,
    ) -> Option<(SteelseriesReport, &CollectionSelector, &CollectionSelector)> {
        let command = entry.send.as_ref()?;
        let events = entry.receive.as_ref()?;
        if entry.engine != EngineKind::Steelseries
            || entry.vid != 0x1038
            || [command, events].iter().any(|selector| {
                selector.usage_page.is_none()
                    || selector.usage.is_none()
                    || selector.interface.is_none()
            })
        {
            return None;
        }
        Some((entry.steelseries?, command, events))
    }

    fn command_width(c: &Collection, report: SteelseriesReport) -> bool {
        c.input_len >= report.status_len() && usize::from(c.output_len) == report.request().len()
    }

    pub(super) fn from_selection(
        group: GroupId,
        command: &Collection,
        events: Option<&Collection>,
        entry: &DeviceEntry,
    ) -> Option<Self> {
        let (report, command_selector, event_selector) = Self::config(entry)?;
        if command.vid != entry.vid
            || !entry.pids.contains(&command.pid)
            || !command_selector.matches_descriptor(command)
            || !Self::command_width(command, report)
            || events.is_some_and(|c| {
                c.vid != command.vid
                    || c.pid != command.pid
                    || c.id == command.id
                    || !event_selector.matches_descriptor(c)
                    || c.input_len < report.event_len()
            })
        {
            return None;
        }
        Some(Self {
            group_key: DeviceKey(format!("steelseries-group:{}", group.0)),
            key: DeviceKey(format!("steelseries:{:04x}", command.pid)),
            spare_key: DeviceKey(format!("steelseries:{:04x}:spare", command.pid)),
            spare_name: format!("{} (Spare)", entry.name),
            report,
            command: command.id,
            events: events.map(|c| c.id),
            arrival: None,
            settle_until: 0,
            reply_until: None,
            link: None,
            bud_levels: [None; 2],
            pending_dongle_charge: None,
            registered: false,
            spare_registered: false,
        })
    }

    pub(super) fn is_fallback_key(key: &DeviceKey) -> bool {
        key.0.starts_with("steelseries:")
    }

    fn request(&mut self, grant: GrantId, now: Ms) -> Vec<Action> {
        self.reply_until = Some(now.saturating_add(REPLY_MS));
        vec![Action::Send {
            grant,
            collection: self.command,
            kind: ReportKind::Output,
            bytes: self.report.request().to_vec(),
            deadline: None,
        }]
    }

    fn update(
        &mut self,
        up: bool,
        level: Option<Level>,
        charge: Option<Charge>,
        source: Source,
    ) -> Vec<Action> {
        if !up && !self.registered {
            return Vec::new();
        }
        let charge = charge.or(self.pending_dongle_charge.take());

        if self.registered && (!up || (level.is_none() && charge.is_none())) {
            return vec![Action::Presence {
                key: self.key.clone(),
                presence: if up {
                    Presence::Online
                } else {
                    Presence::Offline
                },
            }];
        }
        let mut update = DeviceUpdate {
            key: self.key.clone(),
            name: None,
            kind: None,
            via: None,
            level,
            millivolts: None,
            charge,
            presence: Some(Presence::Online),
            source,
        };
        if self.registered {
            vec![Action::Update(update)]
        } else {
            self.registered = true;
            update.kind = Some(DeviceKind::Headset);
            update.via = Some(Via::Receiver);
            vec![Action::Register {
                key: self.key.clone(),
                caps: CAPS,
                initial: update,
                wpid: None,
            }]
        }
    }

    fn spare_update(&mut self, slot: SpareSlot, source: Source) -> Vec<Action> {
        let SpareSlot::Docked(level) = slot else {
            if self.spare_registered {
                self.spare_registered = false;
                return vec![Action::Unregister(self.spare_key.clone())];
            }
            return Vec::new();
        };
        let charge = match level {
            Level::Percent(100) => Charge::Full,
            _ => Charge::Charging,
        };
        let mut update = DeviceUpdate {
            key: self.spare_key.clone(),
            name: None,
            kind: None,
            via: None,
            level: Some(level),
            millivolts: None,
            charge: Some(charge),
            presence: Some(Presence::Online),
            source,
        };
        if self.spare_registered {
            vec![Action::Update(update)]
        } else {
            self.spare_registered = true;
            update.name = Some(self.spare_name.clone());
            update.kind = Some(DeviceKind::Other);
            update.via = Some(Via::Usb);
            vec![Action::Register {
                key: self.spare_key.clone(),
                caps: CAPS,
                initial: update,
                wpid: None,
            }]
        }
    }

    fn note_link(&mut self, link: Link) {
        self.link = Some(link);
        if !link.up() {
            self.pending_dongle_charge = None;
        }
    }

    fn sampled_bud_level(&self) -> Option<Level> {
        self.bud_levels
            .into_iter()
            .flatten()
            .min()
            .map(Level::Percent)
    }

    fn sample_buds(&mut self, link: Link, left: u8, right: u8) -> Option<Level> {
        self.bud_levels = [
            link.bud_active(0).then_some(left),
            link.bud_active(1).then_some(right),
        ];
        self.sampled_bud_level()
    }

    fn link_event(&mut self, link: Link) -> Vec<Action> {
        let previous = self.link;
        if previous == Some(link) {
            return Vec::new();
        }
        self.note_link(link);
        let mut actions = if self.report == SteelseriesReport::GameBuds {
            self.buds_link_changed(link)
        } else {
            self.update(link.up(), None, None, Source::Push)
        };
        if link.up() && previous == Some(Link::DOWN) {
            actions.push(Action::Connected(self.group_key.clone()));
        }
        actions
    }

    fn buds_link_changed(&mut self, link: Link) -> Vec<Action> {
        let old_level = self.sampled_bud_level();

        for (index, level) in self.bud_levels.iter_mut().enumerate() {
            if !link.bud_active(index) {
                *level = None;
            }
        }
        let level = self.sampled_bud_level();

        if link.up() && (level.is_none() || level == old_level) {
            return Vec::new();
        }
        self.update(link.up(), level, None, Source::Push)
    }

    fn status(&mut self, bytes: &[u8], now: Ms) -> Option<Vec<Action>> {
        if bytes.len() < usize::from(self.report.status_len()) {
            return None;
        }
        let (link, level, charge, spare) = match self.report {
            SteelseriesReport::GameBuds => {
                let link = Link::buds(bytes[4], bytes[5])?;
                let (left, right) = (bytes[6], bytes[7]);
                if left > 100 || right > 100 {
                    return None;
                }
                (
                    link,
                    self.sample_buds(link, left, right),
                    Charge::Unknown,
                    None,
                )
            }
            report if report.station() => {
                let link = radio_link(bytes[14])?;
                let level = if link.up() {
                    Some(report.level(bytes[6])?)
                } else if bytes[6] == 0xFF {
                    None
                } else {
                    Some(report.level(bytes[6])?)
                };
                (
                    link,
                    level,
                    station_status_charge(bytes[15])?,
                    spare_slot(report, bytes[7]),
                )
            }
            report => {
                let conn = bytes[2];
                if conn > 3 {
                    return None;
                }
                let offset = if report == SteelseriesReport::Nova5Percent {
                    4
                } else {
                    3
                };
                (
                    Link::headset(conn == 3),
                    Some(report.level(bytes[offset])?),
                    dongle_charge(bytes[offset + 1])?,
                    None,
                )
            }
        };
        self.note_link(link);
        let source = if self.reply_until.take().is_some_and(|until| now <= until) {
            Source::Query
        } else {
            Source::Push
        };

        let mut actions = self.update(link.up(), level, Some(charge), source);
        if let Some(spare) = spare {
            actions.extend(self.spare_update(spare, source));
        }
        Some(actions)
    }

    fn dongle_event(&mut self, bytes: &[u8]) -> Option<Vec<Action>> {
        let &[0, op, value, ..] = bytes else {
            return None;
        };
        if self.report == SteelseriesReport::GameBuds {
            return match *bytes {
                [0, 0xB5, _, _, left, right, ..] => Some(self.link_event(Link::buds(left, right)?)),
                [0, 0xB7, left @ 0..=100, right @ 0..=100, ..] => {
                    let link = self.link.filter(|link| link.up())?;
                    let level = self.sample_buds(link, left, right)?;
                    Some(self.update(true, Some(level), None, Source::Push))
                }
                _ => None,
            };
        }
        match op {
            0xB9 if value <= 3 => Some(self.link_event(Link::headset(value == 3))),
            0xB7 if self.link != Some(Link::DOWN) => {
                Some(self.update(true, Some(self.report.level(value)?), None, Source::Push))
            }
            0xBB if self.link != Some(Link::DOWN) => {
                let charge = dongle_charge(value)?;
                if !self.registered {
                    self.pending_dongle_charge = Some(charge);
                    return Some(Vec::new());
                }
                Some(self.update(true, None, Some(charge), Source::Push))
            }
            _ => None,
        }
    }

    fn station_event(&mut self, bytes: &[u8]) -> Option<Vec<Action>> {
        match *bytes {
            [0x07, 0xB5, _, _, link, ..] => Some(self.link_event(radio_link(link)?)),
            [0x07, 0xB7, raw, spare_raw, state, ..] => {
                let mut actions = Vec::new();
                let charge = if state == 4 {
                    Some(Charge::NotCharging)
                } else {
                    station_status_charge(state)
                };
                if let (Some(level), Some(charge)) = (self.report.level(raw), charge)
                    && self.link != Some(Link::DOWN)
                    && !(self.link.is_none() && !self.registered && charge == Charge::Unknown)
                {
                    actions.extend(self.update(true, Some(level), Some(charge), Source::Push));
                }
                if let Some(spare) = spare_slot(self.report, spare_raw) {
                    actions.extend(self.spare_update(spare, Source::Push));
                }
                Some(actions)
            }
            _ => None,
        }
    }
}

impl Engine for SteelseriesEngine {
    fn group_key(&self) -> DeviceKey {
        self.group_key.clone()
    }

    fn group_one_shots(&self) -> bool {
        true
    }

    fn on_grant(&mut self, grant: &Grant, now: Ms) -> Vec<Action> {
        if grant.subject != self.group_key {
            return Vec::new();
        }
        match grant.trigger {
            Trigger::Arrival => {
                let settle = if self.report.station() {
                    STATION_SETTLE_MS
                } else {
                    DONGLE_SETTLE_MS
                };
                self.settle_until = now.saturating_add(settle);
                self.arrival = (grant.max_requests > 0 && self.settle_until <= grant.expires_ms)
                    .then_some(Arrival {
                        grant: grant.id,
                        expires: grant.expires_ms,
                    });
                Vec::new()
            }
            Trigger::Connected | Trigger::Resume | Trigger::RefreshNow
                if now >= self.settle_until && grant.max_requests > 0 =>
            {
                self.arrival = None;
                self.request(grant.id, now)
            }
            _ => Vec::new(),
        }
    }

    fn on_report(
        &mut self,
        collection: CollectionId,
        origin: ReportOrigin,
        bytes: &[u8],
        now: Ms,
    ) -> Vec<Action> {
        if origin != ReportOrigin::Input {
            return Vec::new();
        }
        let command = collection == self.command;
        if command && bytes.starts_with(&self.report.request()[..2]) {
            return self.status(bytes, now).unwrap_or_default();
        }
        if !((command && self.report.events_on_command()) || self.events == Some(collection)) {
            return Vec::new();
        }
        if self.report.station() {
            self.station_event(bytes)
        } else {
            self.dongle_event(bytes)
        }
        .unwrap_or_default()
    }

    fn on_tick(&mut self, now: Ms) -> Vec<Action> {
        if now >= self.settle_until
            && let Some(pending) = self.arrival.take()
            && now <= pending.expires
        {
            return self.request(pending.grant, now);
        }
        Vec::new()
    }

    fn next_deadline(&self) -> Option<Ms> {
        self.arrival.as_ref().map(|_| self.settle_until)
    }

    fn allowed_writes(&self) -> &'static [WriteRule] {
        const DONGLE: [WriteRule; 1] = rule(&DONGLE_B0);
        const STATION_06: [WriteRule; 1] = rule(&STATION_06_B0);
        const STATION_01: [WriteRule; 1] = rule(&STATION_01_B0);
        match self.report {
            SteelseriesReport::Station06Steps => &STATION_06,
            SteelseriesReport::Station01Percent => &STATION_01,
            _ => &DONGLE,
        }
    }

    fn collection_role(&self, collection: CollectionId) -> Option<CollectionRole> {
        (collection == self.command).then_some(COMMAND_ROLE)
    }
}
