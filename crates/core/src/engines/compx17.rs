use crate::catalog::{CollectionSelector, DeviceEntry, EngineKind};
use crate::engine::{Action, BytePattern, Engine, WriteRule};
use crate::hid::{
    Collection, CollectionId, CollectionRole, GroupId, HidGroup, ReportKind, ReportOrigin,
};
use crate::model::{Charge, DeviceKey, DeviceKind, DeviceUpdate, Level, Presence, Source, Via};
use crate::scheduler::{Capabilities, Grant, GrantId, Trigger};
use crate::time::Ms;

use super::Match;

pub(super) const COMMAND_ROLE: CollectionRole = CollectionRole(1);
pub(super) const REPORT_ID: u8 = 0x08;

const REPORT_LEN: usize = 17;
const CMD_ONLINE: u8 = 0x03;
const CMD_BATTERY: u8 = 0x04;
const CMD_EVENT: u8 = 0x0A;
const EVENT_POWER: u8 = 0x40;
const CHECKSUM_SEED: u8 = 0x55;
const SETTLE_MS: Ms = 100;
const REPLY_MS: Ms = 2_000;
const MIN_QUERY_GAP_MS: Ms = 60_000;
const MIN_MV: u16 = 2_500;
const MAX_MV: u16 = 5_000;

const ONLINE_REQUEST: [u8; REPORT_LEN] = [
    REPORT_ID, CMD_ONLINE, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x4A,
];
const BATTERY_REQUEST: [u8; REPORT_LEN] = [
    REPORT_ID,
    CMD_BATTERY,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    0x49,
];

const WRITE_RULES: [WriteRule; 2] = [
    WriteRule::Bytes {
        role: COMMAND_ROLE,
        kind: ReportKind::Output,
        wire_len: REPORT_LEN,
        pattern: BytePattern::Exact(&ONLINE_REQUEST),
    },
    WriteRule::Bytes {
        role: COMMAND_ROLE,
        kind: ReportKind::Output,
        wire_len: REPORT_LEN,
        pattern: BytePattern::Exact(&BATTERY_REQUEST),
    },
];

const CAPS: Capabilities = Capabilities {
    pushes_battery: false,
    query_wakes: false,
    audio: false,
    awake_signal: true,
    charging: false,
    min_query_gap_ms: MIN_QUERY_GAP_MS,
};

struct Arrival {
    grant: GrantId,
    expires: Ms,
    budget: u16,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Online,
    Battery,
}

struct Pending {
    grant: GrantId,
    expires: Ms,
    remaining: u16,
    phase: Phase,
    reply_until: Ms,
}

pub(super) struct Compx17Engine {
    group_key: DeviceKey,
    key: DeviceKey,
    command: CollectionId,
    via: Via,
    arrival: Option<Arrival>,
    settle_until: Ms,
    pending: Option<Pending>,
    last_probe_ms: Option<Ms>,
    registered: bool,
}

impl Compx17Engine {
    fn config(entry: &DeviceEntry) -> Option<(&CollectionSelector, &[u16])> {
        let command = entry.send.as_ref()?;
        if entry.engine != EngineKind::Compx17
            || entry.receive.is_some()
            || command.usage_page.is_none()
            || command.usage.is_none()
            || command.interface.is_none()
        {
            return None;
        }
        let wired_pids = entry
            .compx17
            .as_ref()
            .map_or(&[][..], |cfg| cfg.wired_pids.as_slice());
        Some((command, wired_pids))
    }

    fn matches(selector: &CollectionSelector, c: &Collection) -> bool {
        c.input_len == REPORT_LEN as u16
            && c.output_len == REPORT_LEN as u16
            && selector.matches_descriptor(c)
    }

    pub(super) fn match_collection(
        group: &HidGroup,
        entry: &DeviceEntry,
        product: &mut impl FnMut(usize, &CollectionSelector) -> Option<bool>,
    ) -> Match<(CollectionId, u8)> {
        let Some((selector, _)) = Self::config(entry) else {
            return Match::Absent;
        };
        let mut command = None;
        for (index, collection) in group.collections.iter().enumerate() {
            if !Self::matches(selector, collection) {
                continue;
            }
            if selector.product.is_some() {
                match product(index, selector) {
                    Some(true) => {}
                    Some(false) => continue,
                    None => return Match::Denied,
                }
            }
            if command.replace(collection.id).is_some() {
                return Match::Denied;
            }
        }
        command.map_or(Match::Absent, |id| Match::Unique((id, REPORT_ID)))
    }

    pub(super) fn from_selection(
        group: GroupId,
        command: &Collection,
        entry: &DeviceEntry,
    ) -> Option<Self> {
        let (selector, wired_pids) = Self::config(entry)?;
        if command.vid != entry.vid
            || !entry.pids.contains(&command.pid)
            || !Self::matches(selector, command)
        {
            return None;
        }
        let via = if wired_pids.contains(&command.pid) {
            Via::Usb
        } else {
            Via::Receiver
        };
        Some(Self {
            group_key: DeviceKey(format!("compx17-group:{}", group.0)),
            key: DeviceKey(format!("compx17:{:04x}:{:04x}", command.vid, command.pid)),
            command: command.id,
            via,
            arrival: None,
            settle_until: 0,
            pending: None,
            last_probe_ms: None,
            registered: false,
        })
    }

    pub(super) fn is_fallback_key(key: &DeviceKey) -> bool {
        key.0.starts_with("compx17:")
    }

    fn begin_query(&mut self, grant: GrantId, expires: Ms, budget: u16, now: Ms) -> Vec<Action> {
        if budget == 0 || now >= expires {
            return Vec::new();
        }
        if self
            .pending
            .as_ref()
            .is_some_and(|p| now < p.reply_until && now < p.expires)
        {
            return Vec::new();
        }
        self.last_probe_ms = Some(now);
        self.pending = Some(Pending {
            grant,
            expires,
            remaining: budget - 1,
            phase: Phase::Online,
            reply_until: now.saturating_add(REPLY_MS).min(expires),
        });
        vec![Action::Send {
            grant,
            collection: self.command,
            kind: ReportKind::Output,
            bytes: ONLINE_REQUEST.to_vec(),
            deadline: None,
        }]
    }

    fn checksum_valid(bytes: &[u8]) -> bool {
        if bytes.len() < REPORT_LEN || bytes[0] != REPORT_ID {
            return false;
        }
        let sum = bytes[..REPORT_LEN - 1]
            .iter()
            .fold(0u8, |acc, &byte| acc.wrapping_add(byte));
        bytes[REPORT_LEN - 1] == CHECKSUM_SEED.wrapping_sub(sum)
    }

    fn handle_online(&mut self, bytes: &[u8], now: Ms) -> Vec<Action> {
        if bytes[6] == 0 {
            self.pending = None;
            if self.registered {
                return vec![Action::Asleep(self.key.clone())];
            }
            return Vec::new();
        }
        if bytes[6] != 1 {
            return Vec::new();
        }
        let Some(pending) = self.pending.as_mut() else {
            return Vec::new();
        };
        if pending.phase != Phase::Online
            || now >= pending.reply_until
            || now >= pending.expires
            || pending.remaining == 0
        {
            return Vec::new();
        }
        pending.phase = Phase::Battery;
        pending.remaining -= 1;
        pending.reply_until = now.saturating_add(REPLY_MS).min(pending.expires);
        let grant = pending.grant;
        vec![Action::Send {
            grant,
            collection: self.command,
            kind: ReportKind::Output,
            bytes: BATTERY_REQUEST.to_vec(),
            deadline: None,
        }]
    }

    fn handle_battery(&mut self, bytes: &[u8], now: Ms) -> Vec<Action> {
        let pct = bytes[6];
        let connected = bytes[7];
        if pct > 100 || connected > 1 {
            return Vec::new();
        }
        let source =
            if self.pending.as_ref().is_some_and(|p| {
                p.phase == Phase::Battery && now < p.reply_until && now < p.expires
            }) {
                self.pending = None;
                Source::Query
            } else {
                Source::Push
            };
        if self.via == Via::Receiver && pct == 0 && connected == 0 {
            return Vec::new();
        }
        let raw_mv = u16::from_be_bytes([bytes[8], bytes[9]]);
        let millivolts = (MIN_MV..=MAX_MV).contains(&raw_mv).then_some(raw_mv);
        let charge = match (connected == 1, pct) {
            (true, 100) => Charge::Full,
            (true, _) => Charge::Charging,
            (false, _) => Charge::Discharging,
        };
        let registering = !self.registered;
        let update = DeviceUpdate {
            key: self.key.clone(),
            name: None,
            kind: registering.then_some(DeviceKind::Mouse),
            via: registering.then_some(self.via),
            level: Some(Level::Percent(pct)),
            millivolts,
            charge: Some(charge),
            presence: Some(Presence::Online),
            source,
        };
        if registering {
            self.registered = true;
            vec![Action::Register {
                key: self.key.clone(),
                caps: CAPS,
                initial: update,
                wpid: None,
            }]
        } else {
            vec![Action::Update(update)]
        }
    }

    fn handle_event(&mut self, bytes: &[u8], now: Ms) -> Vec<Action> {
        if bytes[6] != EVENT_POWER {
            return Vec::new();
        }
        if self.registered {
            vec![Action::Awake(self.key.clone())]
        } else if self.pending.is_none()
            && self
                .last_probe_ms
                .is_none_or(|last| now >= last.saturating_add(MIN_QUERY_GAP_MS))
        {
            vec![Action::Connected(self.group_key.clone())]
        } else {
            Vec::new()
        }
    }
}

impl Engine for Compx17Engine {
    fn group_key(&self) -> DeviceKey {
        self.group_key.clone()
    }

    fn group_one_shots(&self) -> bool {
        true
    }

    fn on_grant(&mut self, grant: &Grant, now: Ms) -> Vec<Action> {
        let for_us =
            grant.subject == self.group_key || (self.registered && grant.subject == self.key);
        if !for_us || now > grant.expires_ms || grant.max_requests == 0 {
            return Vec::new();
        }
        match grant.trigger {
            Trigger::Arrival => {
                self.settle_until = now.saturating_add(SETTLE_MS);
                self.arrival = (self.settle_until <= grant.expires_ms).then_some(Arrival {
                    grant: grant.id,
                    expires: grant.expires_ms,
                    budget: grant.max_requests,
                });
                Vec::new()
            }
            Trigger::Resume | Trigger::RefreshNow | Trigger::Awake | Trigger::Connected
                if now >= self.settle_until =>
            {
                self.arrival = None;
                self.begin_query(grant.id, grant.expires_ms, grant.max_requests, now)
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
        if collection != self.command || origin != ReportOrigin::Input {
            return Vec::new();
        }
        if !Self::checksum_valid(bytes) || bytes[2] != 0 {
            return Vec::new();
        }
        match bytes[1] {
            CMD_ONLINE => self.handle_online(bytes, now),
            CMD_BATTERY => self.handle_battery(bytes, now),
            CMD_EVENT => self.handle_event(bytes, now),
            _ => Vec::new(),
        }
    }

    fn on_tick(&mut self, now: Ms) -> Vec<Action> {
        if self
            .pending
            .as_ref()
            .is_some_and(|p| now >= p.reply_until || now >= p.expires)
        {
            self.pending = None;
        }
        if now >= self.settle_until
            && let Some(arrival) = self.arrival.take()
            && now < arrival.expires
        {
            return self.begin_query(arrival.grant, arrival.expires, arrival.budget, now);
        }
        Vec::new()
    }

    fn next_deadline(&self) -> Option<Ms> {
        let mut next = None;
        if self.arrival.is_some() {
            next = Some(self.settle_until);
        }
        if let Some(pending) = &self.pending {
            let deadline = pending.reply_until.min(pending.expires);
            next = Some(next.map_or(deadline, |cur: Ms| cur.min(deadline)));
        }
        next
    }

    fn allowed_writes(&self) -> &'static [WriteRule] {
        &WRITE_RULES
    }

    fn collection_role(&self, collection: CollectionId) -> Option<CollectionRole> {
        (collection == self.command).then_some(COMMAND_ROLE)
    }
}
