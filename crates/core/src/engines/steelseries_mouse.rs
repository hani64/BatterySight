use crate::catalog::{CollectionSelector, DeviceEntry, EngineKind, SteelseriesMouseReport};
use crate::engine::{Action, BytePattern, Engine, WriteRule};
use crate::hid::{
    Collection, CollectionId, CollectionRole, GroupId, HidGroup, ReportKind, ReportOrigin,
};
use crate::model::{Charge, DeviceKey, DeviceKind, DeviceUpdate, Level, Presence, Source, Via};
use crate::scheduler::{Capabilities, Grant, GrantId, Trigger};
use crate::time::Ms;

use super::Match;

pub(super) const COMMAND_ROLE: CollectionRole = CollectionRole(1);
pub(super) const REPORT_ID: u8 = 0x00;

const REPORT_LEN: usize = 65;
const MIN_STATUS_LEN: u16 = 5;
const MIN_EVENT_LEN: u16 = 3;
const CMD_RECEIVER: u8 = 0xD2;
const CMD_CABLE: u8 = 0x92;
const EVT_WAKE_SLEEP: u8 = 0xBC;
const EVT_BATTERY: u8 = 0x12;
const SETTLE_MS: Ms = 100;
const REPLY_MS: Ms = 1_500;
const MIN_QUERY_GAP_MS: Ms = 300_000;

const fn request_frame(cmd: u8) -> [u8; REPORT_LEN] {
    let mut buf = [0u8; REPORT_LEN];
    buf[0] = REPORT_ID;
    buf[1] = cmd;
    buf
}

const RECEIVER_REQUEST: [u8; REPORT_LEN] = request_frame(CMD_RECEIVER);
const CABLE_REQUEST: [u8; REPORT_LEN] = request_frame(CMD_CABLE);

const RECEIVER_WRITE_RULES: [WriteRule; 1] = [WriteRule::Bytes {
    role: COMMAND_ROLE,
    kind: ReportKind::Output,
    wire_len: REPORT_LEN,
    pattern: BytePattern::Exact(&RECEIVER_REQUEST),
}];

const CABLE_WRITE_RULES: [WriteRule; 1] = [WriteRule::Bytes {
    role: COMMAND_ROLE,
    kind: ReportKind::Output,
    wire_len: REPORT_LEN,
    pattern: BytePattern::Exact(&CABLE_REQUEST),
}];

const EVENT_RECEIVER_CAPS: Capabilities = Capabilities {
    pushes_battery: false,
    query_wakes: true,
    audio: false,
    awake_signal: true,
    charging: false,
    min_query_gap_ms: MIN_QUERY_GAP_MS,
};

const POLL_ONLY_CAPS: Capabilities = Capabilities {
    pushes_battery: false,
    query_wakes: false,
    audio: false,
    awake_signal: false,
    charging: false,
    min_query_gap_ms: 0,
};

impl SteelseriesMouseReport {
    fn is_receiver(self) -> bool {
        matches!(self, Self::StepsReceiver | Self::Gen2Receiver)
    }

    fn is_steps(self) -> bool {
        matches!(self, Self::StepsReceiver | Self::StepsCable)
    }

    fn request(self) -> &'static [u8; REPORT_LEN] {
        if self.is_receiver() {
            &RECEIVER_REQUEST
        } else {
            &CABLE_REQUEST
        }
    }

    fn via(self) -> Via {
        if self.is_receiver() {
            Via::Receiver
        } else {
            Via::Usb
        }
    }
}

fn decode_steps(raw: u8) -> Option<(u8, Charge)> {
    if raw == 0xFF {
        return None;
    }
    let charging = raw & 0x80 != 0;
    let step = raw & 0x7F;
    if !(1..=21).contains(&step) {
        return None;
    }
    let percent = (step - 1) * 5;
    let charge = if charging {
        if percent == 100 {
            Charge::Full
        } else {
            Charge::Charging
        }
    } else {
        Charge::Discharging
    };
    Some((percent, charge))
}

fn decode_gen2(status: u8, percent: u8, trailer: u8) -> Option<(u8, Charge)> {
    if percent > 100 || trailer != 0 {
        return None;
    }
    let charge = match status {
        0 => Charge::Discharging,
        1 => Charge::Charging,
        2 => Charge::Full,
        _ => return None,
    };
    Some((percent, charge))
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

pub(super) struct SteelseriesMouseEngine {
    group_key: DeviceKey,
    key: DeviceKey,
    report: SteelseriesMouseReport,
    command: CollectionId,
    events: Option<CollectionId>,
    arrival: Option<Arrival>,
    settle_until: Ms,
    reply_until: Option<Ms>,
    registered: bool,
    online: bool,
    asleep: bool,
}

impl SteelseriesMouseEngine {
    fn config(
        entry: &DeviceEntry,
    ) -> Option<(
        SteelseriesMouseReport,
        &CollectionSelector,
        Option<&CollectionSelector>,
    )> {
        if entry.engine != EngineKind::SteelseriesMouse || entry.vid != 0x1038 {
            return None;
        }
        let report = entry.steelseries_mouse?;
        let command = entry.send.as_ref()?;
        if command.usage_page.is_none() || command.usage.is_none() || command.interface.is_none() {
            return None;
        }
        if let Some(events) = entry.receive.as_ref()
            && (events.usage_page.is_none() || events.usage.is_none() || events.interface.is_none())
        {
            return None;
        }
        Some((report, command, entry.receive.as_ref()))
    }

    fn command_width(c: &Collection) -> bool {
        c.input_len >= MIN_STATUS_LEN && usize::from(c.output_len) == REPORT_LEN
    }

    pub(super) fn match_collections(
        group: &HidGroup,
        entry: &DeviceEntry,
        product: &mut impl FnMut(usize, &CollectionSelector) -> Option<bool>,
    ) -> Match<(CollectionId, Option<CollectionId>, u8)> {
        let Some((_, command_sel, events_sel)) = Self::config(entry) else {
            return Match::Absent;
        };
        let command = match unique_collection(group, command_sel, Self::command_width, product) {
            Match::Unique(c) => c.id,
            Match::Absent => return Match::Absent,
            Match::Denied => return Match::Denied,
        };
        let events = match events_sel {
            Some(selector) => {
                match unique_collection(group, selector, |c| c.input_len >= MIN_EVENT_LEN, product)
                {
                    Match::Unique(c) if c.id != command => Some(c.id),
                    Match::Absent => None,
                    _ => return Match::Denied,
                }
            }
            None => None,
        };
        Match::Unique((command, events, REPORT_ID))
    }

    pub(super) fn from_selection(
        group: GroupId,
        command: &Collection,
        events: Option<&Collection>,
        entry: &DeviceEntry,
    ) -> Option<Self> {
        let (report, command_sel, events_sel) = Self::config(entry)?;
        if command.vid != entry.vid
            || !entry.pids.contains(&command.pid)
            || !command_sel.matches_descriptor(command)
            || !Self::command_width(command)
        {
            return None;
        }
        if let Some(ev) = events {
            let selector = events_sel?;
            if ev.vid != command.vid
                || ev.pid != command.pid
                || ev.id == command.id
                || !selector.matches_descriptor(ev)
                || ev.input_len < MIN_EVENT_LEN
            {
                return None;
            }
        }
        Some(Self {
            group_key: DeviceKey(format!("steelseries-mouse-group:{}", group.0)),
            key: DeviceKey(format!("steelseries-mouse:{:04x}", command.pid)),
            report,
            command: command.id,
            events: events.map(|c| c.id),
            arrival: None,
            settle_until: 0,
            reply_until: None,
            registered: false,
            online: false,
            asleep: false,
        })
    }

    pub(super) fn is_fallback_key(key: &DeviceKey) -> bool {
        key.0.starts_with("steelseries-mouse:")
    }

    fn caps(&self) -> Capabilities {
        if self.events.is_some() {
            EVENT_RECEIVER_CAPS
        } else {
            POLL_ONLY_CAPS
        }
    }

    fn request(&mut self, grant: GrantId, now: Ms) -> Vec<Action> {
        if self.reply_until.is_some_and(|until| now < until) {
            return Vec::new();
        }
        self.reply_until = Some(now.saturating_add(REPLY_MS));
        vec![Action::Send {
            grant,
            collection: self.command,
            kind: ReportKind::Output,
            bytes: self.report.request().to_vec(),
            deadline: None,
        }]
    }

    fn mark_asleep(&mut self) -> Vec<Action> {
        self.arrival = None;
        self.reply_until = None;
        self.asleep = true;
        let was_online = self.online;
        self.online = false;
        if self.registered && was_online {
            vec![Action::Asleep(self.key.clone())]
        } else {
            Vec::new()
        }
    }

    fn emit_reading(&mut self, percent: u8, charge: Charge, source: Source) -> Vec<Action> {
        self.online = true;
        self.asleep = false;
        let registering = !self.registered;
        let update = DeviceUpdate {
            key: self.key.clone(),
            name: None,
            kind: registering.then_some(DeviceKind::Mouse),
            via: registering.then_some(self.report.via()),
            level: Some(Level::Percent(percent)),
            millivolts: None,
            charge: Some(charge),
            presence: Some(Presence::Online),
            source,
        };
        if registering {
            self.registered = true;
            vec![Action::Register {
                key: self.key.clone(),
                caps: self.caps(),
                initial: update,
                wpid: None,
            }]
        } else {
            vec![Action::Update(update)]
        }
    }

    fn decode_command(&mut self, bytes: &[u8], now: Ms) -> Vec<Action> {
        if bytes.len() < usize::from(MIN_STATUS_LEN) || bytes[0] != REPORT_ID {
            return Vec::new();
        }
        if self.report.is_receiver() && bytes[1] == 0x40 && bytes[2] == 0xFF {
            return self.mark_asleep();
        }
        if self.events.is_some() && self.asleep {
            return Vec::new();
        }
        let echo_ok = if self.report.is_receiver() {
            matches!(bytes[1], CMD_RECEIVER | CMD_CABLE)
        } else {
            bytes[1] == CMD_CABLE
        };
        if !echo_ok {
            return Vec::new();
        }
        let decoded = if self.report.is_steps() {
            decode_steps(bytes[2])
        } else {
            decode_gen2(bytes[2], bytes[3], bytes[4])
        };
        let Some((percent, charge)) = decoded else {
            return Vec::new();
        };
        let source = if self.reply_until.take().is_some_and(|until| now < until) {
            Source::Query
        } else {
            Source::Push
        };
        self.emit_reading(percent, charge, source)
    }

    fn decode_event(&mut self, bytes: &[u8]) -> Vec<Action> {
        if bytes.len() < usize::from(MIN_EVENT_LEN) || bytes[0] != REPORT_ID {
            return Vec::new();
        }
        match bytes[1] {
            EVT_WAKE_SLEEP => match bytes[2] {
                0x00 => self.mark_asleep(),
                0x01 => {
                    let was_online = self.online;
                    self.online = true;
                    self.asleep = false;
                    if !self.registered && !was_online {
                        vec![Action::Connected(self.group_key.clone())]
                    } else if self.registered && !was_online {
                        vec![
                            Action::Presence {
                                key: self.key.clone(),
                                presence: Presence::Online,
                            },
                            Action::Awake(self.key.clone()),
                        ]
                    } else {
                        Vec::new()
                    }
                }
                _ => Vec::new(),
            },
            EVT_BATTERY if self.report.is_steps() => {
                let Some((percent, charge)) = decode_steps(bytes[2]) else {
                    return Vec::new();
                };
                self.emit_reading(percent, charge, Source::Push)
            }
            _ => Vec::new(),
        }
    }
}

impl Engine for SteelseriesMouseEngine {
    fn group_key(&self) -> DeviceKey {
        self.group_key.clone()
    }

    fn group_one_shots(&self) -> bool {
        self.events.is_none()
    }

    fn on_grant(&mut self, grant: &Grant, now: Ms) -> Vec<Action> {
        let for_us = (self.events.is_none() && grant.subject == self.group_key)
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
                self.request(grant.id, now)
            }
            Trigger::Connected if self.settle_until <= grant.expires_ms => {
                self.arrival = Some(Arrival {
                    grant: grant.id,
                    expires: grant.expires_ms,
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
        if origin != ReportOrigin::Input {
            return Vec::new();
        }
        if collection == self.command {
            self.decode_command(bytes, now)
        } else if self.events == Some(collection) {
            self.decode_event(bytes)
        } else {
            Vec::new()
        }
    }

    fn on_tick(&mut self, now: Ms) -> Vec<Action> {
        if self.reply_until.is_some_and(|until| now >= until) {
            self.reply_until = None;
        }
        if let Some(arrival) = self.arrival.as_ref()
            && now >= self.settle_until
        {
            let grant = arrival.grant;
            let expires = arrival.expires;
            self.arrival = None;
            if now <= expires {
                return self.request(grant, now);
            }
        }
        Vec::new()
    }

    fn next_deadline(&self) -> Option<Ms> {
        let settle = self.arrival.as_ref().map(|_| self.settle_until);
        match (settle, self.reply_until) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    fn collection_role(&self, collection: CollectionId) -> Option<CollectionRole> {
        (collection == self.command).then_some(COMMAND_ROLE)
    }

    fn allowed_writes(&self) -> &'static [WriteRule] {
        if self.report.is_receiver() {
            &RECEIVER_WRITE_RULES
        } else {
            &CABLE_WRITE_RULES
        }
    }
}
