use crate::catalog::{CollectionSelector, DeviceEntry, EngineKind, HyperxLegacyReport};
use crate::engine::{Action, BytePattern, Engine, WriteRule};
use crate::hid::{
    Collection, CollectionId, CollectionRole, GroupId, HidGroup, ReportKind, ReportOrigin,
};
use crate::model::{Charge, DeviceKey, DeviceKind, DeviceUpdate, Level, Presence, Source, Via};
use crate::scheduler::{Capabilities, Grant, GrantId, Trigger};
use crate::time::Ms;

use super::Match;

pub(super) const COMMAND_ROLE: CollectionRole = CollectionRole(1);

const HP_REPORT_ID: u8 = 0x06;
const HP_OUTPUT_LEN: usize = 52;
const HP_MIN_INPUT_LEN: u16 = 20;
const HP_CMD_BATTERY: u8 = 0x02;
const HP_CMD_CHARGE: u8 = 0x03;

const NG2_REPORT_ID: u8 = 0x00;
const NG2_REPORT_LEN: usize = 65;
const NG2_CMD_CONN: u8 = 0x46;
const NG2_CMD_BATTERY: u8 = 0x51;

const MIN_MV: u16 = 2_500;
const MAX_MV: u16 = 5_000;
const SETTLE_MS: Ms = 100;
const REPLY_MS: Ms = 2_000;
const MIN_QUERY_GAP_MS: Ms = 300_000;

const fn hp_frame(cmd: u8) -> [u8; HP_OUTPUT_LEN] {
    let mut buf = [0u8; HP_OUTPUT_LEN];
    buf[0] = HP_REPORT_ID;
    buf[1] = 0xFF;
    buf[2] = 0xBB;
    buf[3] = cmd;
    buf
}

const fn ng2_frame(cmd: u8) -> [u8; NG2_REPORT_LEN] {
    let mut buf = [0u8; NG2_REPORT_LEN];
    buf[0] = NG2_REPORT_ID;
    buf[1] = cmd;
    buf
}

const HP_CHARGE_REQ: [u8; HP_OUTPUT_LEN] = hp_frame(HP_CMD_CHARGE);
const HP_BATTERY_REQ: [u8; HP_OUTPUT_LEN] = hp_frame(HP_CMD_BATTERY);

const NG2_CONN_REQ: [u8; NG2_REPORT_LEN] = ng2_frame(NG2_CMD_CONN);
const NG2_BATTERY_REQ: [u8; NG2_REPORT_LEN] = ng2_frame(NG2_CMD_BATTERY);

const HP_WRITE_RULES: [WriteRule; 2] = [
    WriteRule::Bytes {
        role: COMMAND_ROLE,
        kind: ReportKind::Output,
        wire_len: HP_OUTPUT_LEN,
        pattern: BytePattern::Exact(&HP_CHARGE_REQ),
    },
    WriteRule::Bytes {
        role: COMMAND_ROLE,
        kind: ReportKind::Output,
        wire_len: HP_OUTPUT_LEN,
        pattern: BytePattern::Exact(&HP_BATTERY_REQ),
    },
];

const NG2_RECEIVER_WRITE_RULES: [WriteRule; 2] = [
    WriteRule::Bytes {
        role: COMMAND_ROLE,
        kind: ReportKind::Output,
        wire_len: NG2_REPORT_LEN,
        pattern: BytePattern::Exact(&NG2_CONN_REQ),
    },
    WriteRule::Bytes {
        role: COMMAND_ROLE,
        kind: ReportKind::Output,
        wire_len: NG2_REPORT_LEN,
        pattern: BytePattern::Exact(&NG2_BATTERY_REQ),
    },
];

const NG2_CABLE_WRITE_RULES: [WriteRule; 1] = [WriteRule::Bytes {
    role: COMMAND_ROLE,
    kind: ReportKind::Output,
    wire_len: NG2_REPORT_LEN,
    pattern: BytePattern::Exact(&NG2_BATTERY_REQ),
}];

const HP_CAPS: Capabilities = Capabilities {
    pushes_battery: false,
    query_wakes: false,
    audio: true,
    awake_signal: false,
    charging: true,
    min_query_gap_ms: MIN_QUERY_GAP_MS,
};

const NG2_RECEIVER_CAPS: Capabilities = Capabilities {
    pushes_battery: false,
    query_wakes: false,
    audio: false,
    awake_signal: false,
    charging: false,
    min_query_gap_ms: 0,
};

const NG2_CABLE_CAPS: Capabilities = Capabilities {
    pushes_battery: false,
    query_wakes: false,
    audio: false,
    awake_signal: false,
    charging: false,
    min_query_gap_ms: 0,
};

impl HyperxLegacyReport {
    fn report_id(self) -> u8 {
        match self {
            Self::Hp06ffbb => HP_REPORT_ID,
            Self::Ngenuity2Receiver | Self::Ngenuity2Cable => NG2_REPORT_ID,
        }
    }

    fn kind(self) -> DeviceKind {
        match self {
            Self::Hp06ffbb => DeviceKind::Headset,
            Self::Ngenuity2Receiver | Self::Ngenuity2Cable => DeviceKind::Mouse,
        }
    }

    fn via(self) -> Via {
        match self {
            Self::Hp06ffbb | Self::Ngenuity2Receiver => Via::Receiver,
            Self::Ngenuity2Cable => Via::Usb,
        }
    }

    fn caps(self) -> Capabilities {
        match self {
            Self::Hp06ffbb => HP_CAPS,
            Self::Ngenuity2Receiver => NG2_RECEIVER_CAPS,
            Self::Ngenuity2Cable => NG2_CABLE_CAPS,
        }
    }

    fn matches_width(self, c: &Collection) -> bool {
        match self {
            Self::Hp06ffbb => {
                c.input_len >= HP_MIN_INPUT_LEN && usize::from(c.output_len) == HP_OUTPUT_LEN
            }
            Self::Ngenuity2Receiver | Self::Ngenuity2Cable => {
                usize::from(c.input_len) == NG2_REPORT_LEN
                    && usize::from(c.output_len) == NG2_REPORT_LEN
            }
        }
    }
}

struct Arrival {
    grant: GrantId,
    expires: Ms,
    budget: u16,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    First,
    Battery,
}

struct Pending {
    grant: GrantId,
    expires: Ms,
    remaining: u16,
    phase: Phase,
    reply_until: Ms,
}

pub(super) struct HyperxLegacyEngine {
    group_key: DeviceKey,
    key: DeviceKey,
    report: HyperxLegacyReport,
    command: CollectionId,
    arrival: Option<Arrival>,
    settle_until: Ms,
    pending: Option<Pending>,
    pending_charge: Option<Charge>,
    registered: bool,
    online: bool,
    asleep: bool,
}

impl HyperxLegacyEngine {
    fn config(entry: &DeviceEntry) -> Option<(HyperxLegacyReport, &CollectionSelector)> {
        if entry.engine != EngineKind::HyperxLegacy || entry.receive.is_some() {
            return None;
        }
        let report = entry.hyperx_legacy?;
        let command = entry.send.as_ref()?;
        if command.usage_page.is_none() || command.usage.is_none() || command.interface.is_none() {
            return None;
        }
        Some((report, command))
    }

    pub(super) fn match_collection(
        group: &HidGroup,
        entry: &DeviceEntry,
        product: &mut impl FnMut(usize, &CollectionSelector) -> Option<bool>,
    ) -> Match<(CollectionId, u8)> {
        let Some((report, selector)) = Self::config(entry) else {
            return Match::Absent;
        };
        let mut command = None;
        for (index, collection) in group.collections.iter().enumerate() {
            if !report.matches_width(collection) || !selector.matches_descriptor(collection) {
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
        command.map_or(Match::Absent, |id| Match::Unique((id, report.report_id())))
    }

    pub(super) fn from_selection(
        group: GroupId,
        command: &Collection,
        entry: &DeviceEntry,
    ) -> Option<Self> {
        let (report, selector) = Self::config(entry)?;
        if command.vid != entry.vid
            || !entry.pids.contains(&command.pid)
            || !selector.matches_descriptor(command)
            || !report.matches_width(command)
        {
            return None;
        }
        Some(Self {
            group_key: DeviceKey(format!("hyperx-legacy-group:{}", group.0)),
            key: DeviceKey(format!(
                "hyperx-legacy:{:04x}:{:04x}",
                command.vid, command.pid
            )),
            report,
            command: command.id,
            arrival: None,
            settle_until: 0,
            pending: None,
            pending_charge: None,
            registered: false,
            online: false,
            asleep: false,
        })
    }

    pub(super) fn is_fallback_key(key: &DeviceKey) -> bool {
        key.0.starts_with("hyperx-legacy:")
    }

    fn start_query(&mut self, grant: GrantId, expires: Ms, budget: u16, now: Ms) -> Vec<Action> {
        if budget == 0 || now > expires {
            return Vec::new();
        }
        if self.pending.as_ref().is_some_and(|p| now < p.reply_until) {
            return Vec::new();
        }
        if self.pending.take().is_some() {
            self.pending_charge = None;
        }
        let (phase, bytes) = match self.report {
            HyperxLegacyReport::Hp06ffbb if budget >= 2 => (Phase::First, HP_CHARGE_REQ.to_vec()),
            HyperxLegacyReport::Hp06ffbb => (Phase::Battery, HP_BATTERY_REQ.to_vec()),
            HyperxLegacyReport::Ngenuity2Receiver if budget >= 2 => {
                (Phase::First, NG2_CONN_REQ.to_vec())
            }
            HyperxLegacyReport::Ngenuity2Receiver => return Vec::new(),
            HyperxLegacyReport::Ngenuity2Cable => (Phase::Battery, NG2_BATTERY_REQ.to_vec()),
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
        if pending.phase != Phase::First || pending.remaining == 0 || now > pending.expires {
            self.pending = None;
            return Vec::new();
        }
        let bytes = match self.report {
            HyperxLegacyReport::Hp06ffbb => HP_BATTERY_REQ.to_vec(),
            HyperxLegacyReport::Ngenuity2Receiver | HyperxLegacyReport::Ngenuity2Cable => {
                NG2_BATTERY_REQ.to_vec()
            }
        };
        let grant = pending.grant;
        pending.remaining -= 1;
        pending.phase = Phase::Battery;
        pending.reply_until = now.saturating_add(REPLY_MS);
        vec![Action::Send {
            grant,
            collection: self.command,
            kind: ReportKind::Output,
            bytes,
            deadline: None,
        }]
    }

    fn mark_asleep(&mut self) -> Vec<Action> {
        self.arrival = None;
        self.pending = None;
        self.asleep = true;
        let was_online = self.online;
        self.online = false;
        if self.registered && was_online {
            vec![Action::Asleep(self.key.clone())]
        } else {
            Vec::new()
        }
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
        millivolts: Option<u16>,
        charge: Option<Charge>,
        source: Source,
    ) -> Vec<Action> {
        self.online = true;
        self.asleep = false;
        let registering = !self.registered;
        let update = DeviceUpdate {
            key: self.key.clone(),
            name: None,
            kind: registering.then_some(self.report.kind()),
            via: registering.then_some(self.report.via()),
            level,
            millivolts,
            charge,
            presence: Some(Presence::Online),
            source,
        };
        if registering {
            self.registered = true;
            vec![Action::Register {
                key: self.key.clone(),
                caps: self.report.caps(),
                initial: update,
                wpid: None,
            }]
        } else {
            vec![Action::Update(update)]
        }
    }

    fn decode_hp(&mut self, bytes: &[u8], now: Ms) -> Vec<Action> {
        if bytes.len() < usize::from(HP_MIN_INPUT_LEN)
            || bytes[0] != HP_REPORT_ID
            || bytes[1] != 0xFF
            || bytes[2] != 0xBB
        {
            return Vec::new();
        }
        match bytes[3] {
            HP_CMD_CHARGE => {
                let charge = match bytes[4] {
                    0 => Charge::Discharging,
                    1 => Charge::Charging,
                    2 => Charge::Full,
                    3 => Charge::Unknown,
                    _ => return Vec::new(),
                };
                if self
                    .pending
                    .as_ref()
                    .is_some_and(|p| p.phase == Phase::First && now < p.reply_until)
                {
                    self.pending_charge = Some(charge);
                    let mut actions = if self.registered && self.online {
                        self.emit_reading(None, None, Some(charge), Source::Query)
                    } else {
                        Vec::new()
                    };
                    actions.extend(self.advance_to_battery(now));
                    return actions;
                }
                if self.registered && self.online {
                    self.pending_charge = None;
                    self.emit_reading(None, None, Some(charge), Source::Push)
                } else {
                    self.pending_charge = Some(charge);
                    Vec::new()
                }
            }
            HP_CMD_BATTERY => {
                let pct = bytes[7];
                if pct > 100 {
                    return Vec::new();
                }
                let raw_mv = u16::from_be_bytes([bytes[5], bytes[6]]);
                if pct == 0 && raw_mv == 0 {
                    return self.emit_offline();
                }
                let millivolts = (MIN_MV..=MAX_MV).contains(&raw_mv).then_some(raw_mv);
                let source = if self
                    .pending
                    .as_ref()
                    .is_some_and(|p| p.phase == Phase::Battery && now < p.reply_until)
                {
                    self.pending = None;
                    Source::Query
                } else {
                    Source::Push
                };
                let charge = self.pending_charge.take().map(|c| match (c, pct) {
                    (Charge::Charging, 100) => Charge::Full,
                    (other, _) => other,
                });
                self.emit_reading(Some(Level::Percent(pct)), millivolts, charge, source)
            }
            _ => Vec::new(),
        }
    }

    fn decode_ng2(&mut self, bytes: &[u8], now: Ms) -> Vec<Action> {
        if bytes.len() != NG2_REPORT_LEN || bytes[0] != NG2_REPORT_ID {
            return Vec::new();
        }
        match bytes[1] {
            NG2_CMD_CONN if bytes[2] == 0 && bytes[3] == 0 && matches!(bytes[4], 1 | 2) => {
                match bytes[5] {
                    0 => self.mark_asleep(),
                    1 => {
                        if self
                            .pending
                            .as_ref()
                            .is_some_and(|p| p.phase == Phase::First && now < p.reply_until)
                        {
                            self.advance_to_battery(now)
                        } else {
                            Vec::new()
                        }
                    }
                    _ => Vec::new(),
                }
            }
            NG2_CMD_BATTERY if bytes[2] == 0 && bytes[3] == 0 && bytes[4] >= 2 => {
                if self.report == HyperxLegacyReport::Ngenuity2Receiver && self.asleep {
                    return Vec::new();
                }
                let pct = bytes[5];
                let charge_raw = bytes[6];
                if pct == 0 || pct > 100 || charge_raw > 2 {
                    return Vec::new();
                }
                let charge = match (charge_raw, pct) {
                    (0, _) => Charge::Discharging,
                    (1, 100) | (2, _) => Charge::Full,
                    (1, _) => Charge::Charging,
                    _ => return Vec::new(),
                };
                let millivolts = if bytes[4] >= 3 {
                    let raw_mv = u16::from_be_bytes([bytes[7], bytes[8]]);
                    (MIN_MV..=MAX_MV).contains(&raw_mv).then_some(raw_mv)
                } else {
                    None
                };
                let source = if self
                    .pending
                    .as_ref()
                    .is_some_and(|p| p.phase == Phase::Battery && now < p.reply_until)
                {
                    self.pending = None;
                    Source::Query
                } else {
                    Source::Push
                };
                self.emit_reading(Some(Level::Percent(pct)), millivolts, Some(charge), source)
            }
            0xFF if bytes[2] == 0x03 => match bytes[5] {
                0 => self.mark_asleep(),
                1 if !self.online => {
                    self.online = true;
                    self.asleep = false;
                    let target = if self.registered {
                        self.key.clone()
                    } else {
                        self.group_key.clone()
                    };
                    vec![Action::Connected(target)]
                }
                _ => Vec::new(),
            },
            _ => Vec::new(),
        }
    }
}

impl Engine for HyperxLegacyEngine {
    fn group_key(&self) -> DeviceKey {
        self.group_key.clone()
    }

    fn group_one_shots(&self) -> bool {
        self.report == HyperxLegacyReport::Hp06ffbb
    }

    fn on_grant(&mut self, grant: &Grant, now: Ms) -> Vec<Action> {
        let for_us = (self.report == HyperxLegacyReport::Hp06ffbb
            && grant.subject == self.group_key)
            || (!self.registered && !self.asleep && grant.subject == self.group_key)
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
            Trigger::Resume
            | Trigger::RefreshNow
            | Trigger::Activity
            | Trigger::Awake
            | Trigger::Connected
                if now >= self.settle_until =>
            {
                self.arrival = None;
                self.start_query(grant.id, grant.expires_ms, grant.max_requests, now)
            }
            Trigger::Connected if self.settle_until <= grant.expires_ms => {
                self.arrival = Some(Arrival {
                    grant: grant.id,
                    expires: grant.expires_ms,
                    budget: grant.max_requests,
                });
                Vec::new()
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
        if origin != ReportOrigin::Input || collection != self.command {
            return Vec::new();
        }
        match self.report {
            HyperxLegacyReport::Hp06ffbb => self.decode_hp(bytes, now),
            HyperxLegacyReport::Ngenuity2Receiver | HyperxLegacyReport::Ngenuity2Cable => {
                self.decode_ng2(bytes, now)
            }
        }
    }

    fn on_tick(&mut self, now: Ms) -> Vec<Action> {
        if self.pending.as_ref().is_some_and(|p| now >= p.reply_until) {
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
        match self.report {
            HyperxLegacyReport::Hp06ffbb => &HP_WRITE_RULES,
            HyperxLegacyReport::Ngenuity2Receiver => &NG2_RECEIVER_WRITE_RULES,
            HyperxLegacyReport::Ngenuity2Cable => &NG2_CABLE_WRITE_RULES,
        }
    }
}
