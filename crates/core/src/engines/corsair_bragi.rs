use crate::catalog::{CollectionSelector, CorsairBragiMode, DeviceEntry, EngineKind};
use crate::engine::{Action, BytePattern, Engine, WriteRule};
use crate::hid::{
    Collection, CollectionId, CollectionRole, GroupId, HidGroup, ReportKind, ReportOrigin,
};
use crate::model::{Charge, DeviceKey, DeviceKind, DeviceUpdate, Level, Presence, Source, Via};
use crate::scheduler::{Capabilities, Grant, GrantId, Trigger};
use crate::time::Ms;

use super::Match;

pub(super) const COMMAND_ROLE: CollectionRole = CollectionRole(1);
pub(super) const REPORT_ID_OUT: u8 = 0x02;

const REPORT_ID_IN: u8 = 0x01;
const REPORT_ID_NOTIFY: u8 = 0x03;
const REPORT_LEN: usize = 64;
const ROUTE_DIRECT: u8 = 0x08;
const ROUTE_SLOT1: u8 = 0x09;
const CMD_GET: u8 = 0x02;
const NOTIFY_EVENT: u8 = 0x01;
const PROP_BATTERY: u8 = 0x0F;
const PROP_CHARGE: u8 = 0x10;
const STATUS_OK: u8 = 0x00;
const STATUS_NOT_SUPPORTED: u8 = 0x05;
const SETTLE_MS: Ms = 100;
const REPLY_MS: Ms = 2_000;
const MIN_QUERY_GAP_MS: Ms = 300_000;

const fn bragi_get(route: u8, prop: u8) -> [u8; REPORT_LEN] {
    let mut buf = [0u8; REPORT_LEN];
    buf[0] = REPORT_ID_OUT;
    buf[1] = route;
    buf[2] = CMD_GET;
    buf[3] = prop;
    buf
}

const SLOT1_CHARGE_REQ: [u8; REPORT_LEN] = bragi_get(ROUTE_SLOT1, PROP_CHARGE);
const SLOT1_BATTERY_REQ: [u8; REPORT_LEN] = bragi_get(ROUTE_SLOT1, PROP_BATTERY);
const DIRECT_CHARGE_REQ: [u8; REPORT_LEN] = bragi_get(ROUTE_DIRECT, PROP_CHARGE);
const DIRECT_BATTERY_REQ: [u8; REPORT_LEN] = bragi_get(ROUTE_DIRECT, PROP_BATTERY);

const SLOT1_WRITE_RULES: [WriteRule; 2] = [
    WriteRule::Bytes {
        role: COMMAND_ROLE,
        kind: ReportKind::Output,
        wire_len: REPORT_LEN,
        pattern: BytePattern::Exact(&SLOT1_CHARGE_REQ),
    },
    WriteRule::Bytes {
        role: COMMAND_ROLE,
        kind: ReportKind::Output,
        wire_len: REPORT_LEN,
        pattern: BytePattern::Exact(&SLOT1_BATTERY_REQ),
    },
];

const DIRECT_WRITE_RULES: [WriteRule; 2] = [
    WriteRule::Bytes {
        role: COMMAND_ROLE,
        kind: ReportKind::Output,
        wire_len: REPORT_LEN,
        pattern: BytePattern::Exact(&DIRECT_CHARGE_REQ),
    },
    WriteRule::Bytes {
        role: COMMAND_ROLE,
        kind: ReportKind::Output,
        wire_len: REPORT_LEN,
        pattern: BytePattern::Exact(&DIRECT_BATTERY_REQ),
    },
];

const RECEIVER_CAPS: Capabilities = Capabilities {
    pushes_battery: false,
    query_wakes: true,
    audio: true,
    awake_signal: false,
    charging: false,
    min_query_gap_ms: MIN_QUERY_GAP_MS,
};

const CABLE_CAPS: Capabilities = Capabilities {
    pushes_battery: false,
    query_wakes: false,
    audio: false,
    awake_signal: false,
    charging: true,
    min_query_gap_ms: MIN_QUERY_GAP_MS,
};

impl CorsairBragiMode {
    fn uses_slot1(self) -> bool {
        matches!(self, Self::ReceiverSlot1 | Self::CableSlot1)
    }

    fn expected_source(self) -> u8 {
        if self.uses_slot1() { 1 } else { 0 }
    }

    fn charge_request(self) -> &'static [u8; REPORT_LEN] {
        if self.uses_slot1() {
            &SLOT1_CHARGE_REQ
        } else {
            &DIRECT_CHARGE_REQ
        }
    }

    fn battery_request(self) -> &'static [u8; REPORT_LEN] {
        if self.uses_slot1() {
            &SLOT1_BATTERY_REQ
        } else {
            &DIRECT_BATTERY_REQ
        }
    }

    fn via(self) -> Via {
        match self {
            Self::ReceiverSlot1 => Via::Receiver,
            Self::CableDirect | Self::CableSlot1 => Via::Usb,
        }
    }

    fn caps(self) -> Capabilities {
        match self {
            Self::ReceiverSlot1 => RECEIVER_CAPS,
            Self::CableDirect | Self::CableSlot1 => CABLE_CAPS,
        }
    }
}

fn decode_charge(val: u32) -> Option<Charge> {
    match val {
        1 => Some(Charge::Charging),
        2 => Some(Charge::Discharging),
        3 => Some(Charge::Full),
        _ => None,
    }
}

fn decode_tenths(raw: u32) -> Option<u8> {
    if !(1..=1000).contains(&raw) {
        return None;
    }
    Some((raw / 10) as u8)
}

struct Arrival {
    grant: GrantId,
    expires: Ms,
    budget: u16,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Charge,
    Battery,
}

struct Pending {
    grant: GrantId,
    expires: Ms,
    remaining: u16,
    phase: Phase,
    reply_until: Ms,
}

pub(super) struct CorsairBragiEngine {
    group_key: DeviceKey,
    key: DeviceKey,
    mode: CorsairBragiMode,
    command: CollectionId,
    arrival: Option<Arrival>,
    settle_until: Ms,
    pending: Option<Pending>,
    pending_charge: Option<Charge>,
    registered: bool,
    online: bool,
}

impl CorsairBragiEngine {
    fn config(entry: &DeviceEntry) -> Option<(CorsairBragiMode, &CollectionSelector)> {
        if entry.engine != EngineKind::CorsairBragi
            || entry.vid != 0x1B1C
            || entry.receive.is_some()
        {
            return None;
        }
        let mode = entry.corsair_bragi?;
        let command = entry.send.as_ref()?;
        if command.usage_page.is_none() || command.usage.is_none() || command.interface.is_none() {
            return None;
        }
        Some((mode, command))
    }

    fn matches(selector: &CollectionSelector, c: &Collection) -> bool {
        usize::from(c.input_len) == REPORT_LEN
            && usize::from(c.output_len) == REPORT_LEN
            && selector.matches_descriptor(c)
    }

    pub(super) fn match_collection(
        group: &HidGroup,
        entry: &DeviceEntry,
        product: &mut impl FnMut(usize, &CollectionSelector) -> Option<bool>,
    ) -> Match<(CollectionId, u8)> {
        let Some((_, selector)) = Self::config(entry) else {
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
        command.map_or(Match::Absent, |id| Match::Unique((id, REPORT_ID_OUT)))
    }

    pub(super) fn from_selection(
        group: GroupId,
        command: &Collection,
        entry: &DeviceEntry,
    ) -> Option<Self> {
        let (mode, selector) = Self::config(entry)?;
        if command.vid != entry.vid
            || !entry.pids.contains(&command.pid)
            || !Self::matches(selector, command)
        {
            return None;
        }
        Some(Self {
            group_key: DeviceKey(format!("corsair-bragi-group:{}", group.0)),
            key: DeviceKey(format!("corsair-bragi:{:04x}", command.pid)),
            mode,
            command: command.id,
            arrival: None,
            settle_until: 0,
            pending: None,
            pending_charge: None,
            registered: false,
            online: false,
        })
    }

    pub(super) fn is_fallback_key(key: &DeviceKey) -> bool {
        key.0.starts_with("corsair-bragi:")
    }

    fn start_query(&mut self, grant: GrantId, expires: Ms, budget: u16, now: Ms) -> Vec<Action> {
        if budget == 0 || now > expires {
            return Vec::new();
        }
        if self.pending.as_ref().is_some_and(|p| now <= p.reply_until) {
            return Vec::new();
        }
        if self.pending.take().is_some() {
            self.pending_charge = None;
        }
        let (phase, bytes) = if budget >= 2 {
            (Phase::Charge, self.mode.charge_request().to_vec())
        } else {
            (Phase::Battery, self.mode.battery_request().to_vec())
        };
        self.pending = Some(Pending {
            grant,
            expires,
            remaining: budget - 1,
            phase,
            reply_until: now.saturating_add(REPLY_MS),
        });
        vec![Action::Send {
            grant,
            collection: self.command,
            kind: ReportKind::Output,
            bytes,
            deadline: None,
        }]
    }

    fn advance_to_battery(&mut self, now: Ms) -> Vec<Action> {
        let Some(pending) = self.pending.as_mut() else {
            return Vec::new();
        };
        if pending.phase != Phase::Charge || pending.remaining == 0 || now > pending.expires {
            self.pending = None;
            return Vec::new();
        }
        let grant = pending.grant;
        pending.remaining -= 1;
        pending.phase = Phase::Battery;
        pending.reply_until = now.saturating_add(REPLY_MS);
        vec![Action::Send {
            grant,
            collection: self.command,
            kind: ReportKind::Output,
            bytes: self.mode.battery_request().to_vec(),
            deadline: None,
        }]
    }

    fn emit_offline(&mut self) -> Vec<Action> {
        self.pending = None;
        self.pending_charge = None;
        let was_online = self.online;
        self.online = false;
        if self.registered && was_online {
            vec![Action::Presence {
                key: self.key.clone(),
                presence: Presence::Offline,
            }]
        } else {
            Vec::new()
        }
    }

    fn emit_reading(
        &mut self,
        level: Option<Level>,
        charge: Option<Charge>,
        source: Source,
    ) -> Vec<Action> {
        self.online = true;
        let registering = !self.registered;
        let update = DeviceUpdate {
            key: self.key.clone(),
            name: None,
            kind: registering.then_some(DeviceKind::Headset),
            via: registering.then_some(self.mode.via()),
            level,
            millivolts: None,
            charge,
            presence: Some(Presence::Online),
            source,
        };
        if registering {
            self.registered = true;
            vec![Action::Register {
                key: self.key.clone(),
                caps: self.mode.caps(),
                initial: update,
                wpid: None,
            }]
        } else {
            vec![Action::Update(update)]
        }
    }

    fn decode_reply(&mut self, bytes: &[u8], now: Ms) -> Vec<Action> {
        if bytes[1] != self.mode.expected_source() || bytes[2] != CMD_GET {
            return Vec::new();
        }
        let Some(phase) = self
            .pending
            .as_ref()
            .filter(|p| now <= p.reply_until)
            .map(|p| p.phase)
        else {
            return Vec::new();
        };
        let status = bytes[3];
        if status == STATUS_NOT_SUPPORTED {
            return self.emit_offline();
        }
        if status != STATUS_OK {
            return Vec::new();
        }
        let val = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
        match phase {
            Phase::Charge => {
                let Some(charge) = decode_charge(val) else {
                    return Vec::new();
                };
                self.pending_charge = Some(charge);
                self.advance_to_battery(now)
            }
            Phase::Battery => {
                let Some(pct) = decode_tenths(val) else {
                    return Vec::new();
                };
                self.pending = None;
                let charge = self.pending_charge.take().map(|c| match (c, pct) {
                    (Charge::Charging, 100) => Charge::Full,
                    (other, _) => other,
                });
                self.emit_reading(Some(Level::Percent(pct)), charge, Source::Query)
            }
        }
    }

    fn decode_notify(&mut self, bytes: &[u8]) -> Vec<Action> {
        if bytes[1] != self.mode.expected_source() || bytes[2] != NOTIFY_EVENT || bytes[4] != 0 {
            return Vec::new();
        }
        match bytes[3] {
            PROP_BATTERY => {
                let raw = u32::from(u16::from_le_bytes([bytes[5], bytes[6]]));
                let Some(pct) = decode_tenths(raw) else {
                    return Vec::new();
                };
                let charge = self.pending_charge.take().map(|c| match (c, pct) {
                    (Charge::Charging, 100) => Charge::Full,
                    (other, _) => other,
                });
                self.emit_reading(Some(Level::Percent(pct)), charge, Source::Push)
            }
            PROP_CHARGE => {
                let Some(charge) = decode_charge(u32::from(bytes[5])) else {
                    return Vec::new();
                };
                if self.registered {
                    self.pending_charge = None;
                    self.emit_reading(None, Some(charge), Source::Push)
                } else {
                    self.pending_charge = Some(charge);
                    Vec::new()
                }
            }
            _ => Vec::new(),
        }
    }
}

impl Engine for CorsairBragiEngine {
    fn group_key(&self) -> DeviceKey {
        self.group_key.clone()
    }

    fn audio_discovery_gap_ms(&self) -> Option<Ms> {
        (self.mode == CorsairBragiMode::ReceiverSlot1).then_some(MIN_QUERY_GAP_MS)
    }

    fn on_grant(&mut self, grant: &Grant, now: Ms) -> Vec<Action> {
        let for_us = ((!self.registered || !self.online) && grant.subject == self.group_key)
            || (self.registered && grant.subject == self.key);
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
            Trigger::Resume | Trigger::RefreshNow | Trigger::Activity | Trigger::Awake
                if now >= self.settle_until =>
            {
                self.arrival = None;
                self.start_query(grant.id, grant.expires_ms, grant.max_requests, now)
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
        if origin != ReportOrigin::Input || collection != self.command || bytes.len() != REPORT_LEN
        {
            return Vec::new();
        }
        match bytes[0] {
            REPORT_ID_IN => self.decode_reply(bytes, now),
            REPORT_ID_NOTIFY => self.decode_notify(bytes),
            _ => Vec::new(),
        }
    }

    fn on_tick(&mut self, now: Ms) -> Vec<Action> {
        if self.pending.as_ref().is_some_and(|p| now > p.reply_until) {
            self.pending = None;
            self.pending_charge = None;
        }
        if let Some(arrival) = self.arrival.as_ref()
            && now >= self.settle_until
        {
            let grant = arrival.grant;
            let expires = arrival.expires;
            let budget = arrival.budget;
            self.arrival = None;
            return self.start_query(grant, expires, budget, now);
        }
        Vec::new()
    }

    fn next_deadline(&self) -> Option<Ms> {
        let settle = self.arrival.as_ref().map(|_| self.settle_until);
        let reply = self.pending.as_ref().map(|p| p.reply_until);
        match (settle, reply) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    fn collection_role(&self, collection: CollectionId) -> Option<CollectionRole> {
        (collection == self.command).then_some(COMMAND_ROLE)
    }

    fn allowed_writes(&self) -> &'static [WriteRule] {
        if self.mode.uses_slot1() {
            &SLOT1_WRITE_RULES
        } else {
            &DIRECT_WRITE_RULES
        }
    }
}
