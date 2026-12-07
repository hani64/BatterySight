use crate::catalog::{CollectionSelector, DeviceEntry, EngineKind, SonyHeadsetReport};
use crate::engine::{Action, BytePattern, Engine, WriteRule};
use crate::hid::{
    Collection, CollectionId, CollectionRole, GroupId, HidGroup, ReportKind, ReportOrigin,
};
use crate::model::{Charge, DeviceKey, DeviceKind, DeviceUpdate, Level, Presence, Source, Via};
use crate::scheduler::{Capabilities, Grant, GrantId, Trigger};
use crate::time::Ms;

use super::Match;

pub(super) const COMMAND_ROLE: CollectionRole = CollectionRole(1);
pub(super) const INZONE_REPORT_ID: u8 = 0x02;

const SONY_VID: u16 = 0x054C;
const PULSE3D_REPORT_ID: u8 = 0xB0;
const PULSE3D_REPORT_LEN: usize = 8;
const PULSE3D_LEVEL_CHARGING: u8 = 0x80;
const PULSE3D_FLAG_CONNECTED: u8 = 0x08;

const INZONE_REPORT_LEN: usize = 64;
const INZONE_HCI_COMMAND: u8 = 0x01;
const INZONE_HCI_EVENT: u8 = 0x04;
const INZONE_EVENT_CODE: u8 = 0xFF;
const INZONE_OPCODE_LO: u8 = 0x00;
const INZONE_OPCODE_HI: u8 = 0xFC;
const INZONE_KEY_LO: u8 = 0x96;
const INZONE_KEY_HI: u8 = 0xC3;
const INZONE_ADDR_PC: u8 = 0x01;
const INZONE_ADDR_PC_TO_RX: u8 = 0x41;
const INZONE_EID_LINK: u8 = 0x01;
const INZONE_EID_BATTERY: u8 = 0x04;
const INZONE_ETYPE_GET: u8 = 0x01;
const INZONE_ETYPE_RET: u8 = 0x10;
const INZONE_ETYPE_NTFY: u8 = 0x20;
const INZONE_ETYPE_NTFY_ACTIVE: u8 = 0xA0;
const INZONE_QUERY_TID: u16 = 2;

const SETTLE_MS: Ms = 100;
const REPLY_MS: Ms = 2_000;

const INZONE_BATTERY_GET: [u8; INZONE_REPORT_LEN] = {
    let mut buf = [0u8; INZONE_REPORT_LEN];
    buf[0] = INZONE_REPORT_ID;
    buf[1] = 12;
    buf[2] = INZONE_HCI_COMMAND;
    buf[3] = INZONE_OPCODE_LO;
    buf[4] = INZONE_OPCODE_HI;
    buf[5] = 8;
    buf[6] = INZONE_KEY_LO;
    buf[7] = INZONE_KEY_HI;
    buf[8] = INZONE_ADDR_PC_TO_RX;
    buf[9] = INZONE_EID_BATTERY;
    buf[10] = INZONE_ETYPE_GET;
    buf[11] = (INZONE_QUERY_TID & 0xFF) as u8;
    buf[12] = (INZONE_QUERY_TID >> 8) as u8;
    let mut sum = 0u8;
    let mut i = 6;
    while i <= 12 {
        sum = sum.wrapping_add(buf[i]);
        i += 1;
    }
    buf[13] = sum;
    buf
};

const INZONE_WRITE_RULES: [WriteRule; 1] = [WriteRule::Bytes {
    role: COMMAND_ROLE,
    kind: ReportKind::Output,
    wire_len: INZONE_REPORT_LEN,
    pattern: BytePattern::Exact(&INZONE_BATTERY_GET),
}];

const CAPS: Capabilities = Capabilities {
    pushes_battery: true,
    query_wakes: false,
    audio: false,
    awake_signal: false,
    charging: false,
    min_query_gap_ms: 0,
};

struct Arrival {
    grant: GrantId,
    expires: Ms,
}

pub(super) struct SonyHeadsetEngine {
    group_key: DeviceKey,
    key: DeviceKey,
    report: SonyHeadsetReport,
    collection: CollectionId,
    arrival: Option<Arrival>,
    settle_until: Ms,
    reply_until: Option<Ms>,
    registered: bool,
    online: bool,
}

impl SonyHeadsetEngine {
    fn config(entry: &DeviceEntry) -> Option<(SonyHeadsetReport, &CollectionSelector)> {
        if entry.engine != EngineKind::SonyHeadset || entry.vid != SONY_VID {
            return None;
        }
        let report = entry.sony?;
        let selector = match report {
            SonyHeadsetReport::Pulse3d => {
                if entry.send.is_some() {
                    return None;
                }
                entry.receive.as_ref()?
            }
            SonyHeadsetReport::Inzone => {
                if entry.receive.is_some() {
                    return None;
                }
                entry.send.as_ref()?
            }
        };
        if selector.usage_page.is_none() || selector.usage.is_none() || selector.interface.is_none()
        {
            return None;
        }
        Some((report, selector))
    }

    fn matches(report: SonyHeadsetReport, selector: &CollectionSelector, c: &Collection) -> bool {
        let len_ok = match report {
            SonyHeadsetReport::Pulse3d => usize::from(c.input_len) >= PULSE3D_REPORT_LEN,
            SonyHeadsetReport::Inzone => {
                usize::from(c.input_len) == INZONE_REPORT_LEN
                    && usize::from(c.output_len) == INZONE_REPORT_LEN
            }
        };
        len_ok && selector.matches_descriptor(c)
    }

    pub(super) fn match_collection(
        group: &HidGroup,
        entry: &DeviceEntry,
        product: &mut impl FnMut(usize, &CollectionSelector) -> Option<bool>,
    ) -> Match<(CollectionId, Option<u8>)> {
        let Some((report, selector)) = Self::config(entry) else {
            return Match::Absent;
        };
        let mut matched = None;
        for (index, collection) in group.collections.iter().enumerate() {
            if !Self::matches(report, selector, collection) {
                continue;
            }
            if selector.product.is_some() {
                match product(index, selector) {
                    Some(true) => {}
                    Some(false) => continue,
                    None => return Match::Denied,
                }
            }
            if matched.replace(collection.id).is_some() {
                return Match::Denied;
            }
        }
        let report_id = match report {
            SonyHeadsetReport::Pulse3d => None,
            SonyHeadsetReport::Inzone => Some(INZONE_REPORT_ID),
        };
        matched.map_or(Match::Absent, |id| Match::Unique((id, report_id)))
    }

    pub(super) fn from_selection(
        group: GroupId,
        collection: &Collection,
        entry: &DeviceEntry,
    ) -> Option<Self> {
        let (report, selector) = Self::config(entry)?;
        if collection.vid != entry.vid
            || !entry.pids.contains(&collection.pid)
            || !Self::matches(report, selector, collection)
        {
            return None;
        }
        Some(Self {
            group_key: DeviceKey(format!("sony-group:{}", group.0)),
            key: DeviceKey(format!("sony:{:04x}", collection.pid)),
            report,
            collection: collection.id,
            arrival: None,
            settle_until: 0,
            reply_until: None,
            registered: false,
            online: false,
        })
    }

    pub(super) fn is_fallback_key(key: &DeviceKey) -> bool {
        key.0.starts_with("sony:")
    }

    fn request(&mut self, grant: GrantId, now: Ms) -> Vec<Action> {
        self.reply_until = Some(now.saturating_add(REPLY_MS));
        vec![Action::Send {
            grant,
            collection: self.collection,
            kind: ReportKind::Output,
            bytes: INZONE_BATTERY_GET.to_vec(),
            deadline: None,
        }]
    }

    fn emit_online(&mut self, level: Option<u8>, charge: Charge, source: Source) -> Vec<Action> {
        self.online = true;
        let registering = !self.registered;
        let update = DeviceUpdate {
            key: self.key.clone(),
            name: None,
            kind: registering.then_some(DeviceKind::Headset),
            via: registering.then_some(Via::Receiver),
            level: level.map(Level::Percent),
            millivolts: None,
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

    fn emit_offline(&mut self) -> Vec<Action> {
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

    fn decode_pulse3d(&mut self, bytes: &[u8]) -> Vec<Action> {
        if bytes.len() < PULSE3D_REPORT_LEN || bytes[0] != PULSE3D_REPORT_ID {
            return Vec::new();
        }
        let connected = (bytes[4] & PULSE3D_FLAG_CONNECTED) != 0;
        if !connected {
            return self.emit_offline();
        }
        let raw_level = bytes[3];
        let (level, charge) = if raw_level == PULSE3D_LEVEL_CHARGING {
            (None, Charge::Charging)
        } else if raw_level <= 100 {
            (Some(raw_level), Charge::Discharging)
        } else {
            return Vec::new();
        };
        self.emit_online(level, charge, Source::Push)
    }

    fn decode_inzone(&mut self, bytes: &[u8], now: Ms) -> Vec<Action> {
        if bytes.len() != INZONE_REPORT_LEN || bytes[0] != INZONE_REPORT_ID {
            return Vec::new();
        }
        let hid_len = usize::from(bytes[1]);
        if !(12..=INZONE_REPORT_LEN - 2).contains(&hid_len) {
            return Vec::new();
        }
        if bytes[2] != INZONE_HCI_EVENT
            || bytes[3] != INZONE_EVENT_CODE
            || usize::from(bytes[4]) != hid_len - 3
            || bytes[5] != 0
            || bytes[6] != INZONE_KEY_LO
            || bytes[7] != INZONE_KEY_HI
            || (bytes[8] >> 4) != INZONE_ADDR_PC
        {
            return Vec::new();
        }
        let sum = bytes[5..=hid_len]
            .iter()
            .fold(0u8, |acc, &byte| acc.wrapping_add(byte));
        if sum != bytes[hid_len + 1] {
            return Vec::new();
        }
        let event_id = bytes[9];
        let event_type = bytes[10];
        if !matches!(
            event_type,
            INZONE_ETYPE_RET | INZONE_ETYPE_NTFY | INZONE_ETYPE_NTFY_ACTIVE
        ) {
            return Vec::new();
        }
        let tid = u16::from_le_bytes([bytes[11], bytes[12]]);
        let payload = &bytes[13..=hid_len];

        match event_id {
            INZONE_EID_BATTERY if payload.len() >= 2 => {
                let charger = payload[0];
                let percent = payload[1];
                if percent == 0xFF {
                    if event_type == INZONE_ETYPE_RET && tid == INZONE_QUERY_TID {
                        self.reply_until = None;
                    }
                    return self.emit_offline();
                }
                if percent > 100 {
                    return Vec::new();
                }
                let charge = match (charger, percent) {
                    (0, _) => Charge::Discharging,
                    (1, 100) => Charge::Full,
                    (1, _) => Charge::Charging,
                    _ => return Vec::new(),
                };
                let source = if event_type == INZONE_ETYPE_RET
                    && tid == INZONE_QUERY_TID
                    && self.reply_until.take().is_some_and(|until| now < until)
                {
                    Source::Query
                } else {
                    Source::Push
                };
                self.emit_online(Some(percent), charge, source)
            }
            INZONE_EID_LINK if !payload.is_empty() => match payload[0] {
                0 => self.emit_offline(),
                1 if !self.online => {
                    self.online = true;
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

impl Engine for SonyHeadsetEngine {
    fn group_key(&self) -> DeviceKey {
        self.group_key.clone()
    }

    fn group_one_shots(&self) -> bool {
        self.report == SonyHeadsetReport::Inzone
    }

    fn on_grant(&mut self, grant: &Grant, now: Ms) -> Vec<Action> {
        if self.report != SonyHeadsetReport::Inzone {
            return Vec::new();
        }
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
                });
                Vec::new()
            }
            Trigger::Resume | Trigger::RefreshNow | Trigger::Connected
                if now >= self.settle_until =>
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
        if collection != self.collection || origin != ReportOrigin::Input {
            return Vec::new();
        }
        match self.report {
            SonyHeadsetReport::Pulse3d => self.decode_pulse3d(bytes),
            SonyHeadsetReport::Inzone => self.decode_inzone(bytes, now),
        }
    }

    fn on_tick(&mut self, now: Ms) -> Vec<Action> {
        if self.reply_until.is_some_and(|until| now >= until) {
            self.reply_until = None;
        }
        if self.report == SonyHeadsetReport::Inzone
            && now >= self.settle_until
            && let Some(arrival) = self.arrival.take()
            && now <= arrival.expires
        {
            return self.request(arrival.grant, now);
        }
        Vec::new()
    }

    fn next_deadline(&self) -> Option<Ms> {
        let mut next = None;
        if self.arrival.is_some() {
            next = Some(self.settle_until);
        }
        if let Some(until) = self.reply_until {
            next = Some(next.map_or(until, |cur: Ms| cur.min(until)));
        }
        next
    }

    fn allowed_writes(&self) -> &'static [WriteRule] {
        match self.report {
            SonyHeadsetReport::Pulse3d => &[],
            SonyHeadsetReport::Inzone => &INZONE_WRITE_RULES,
        }
    }

    fn collection_role(&self, collection: CollectionId) -> Option<CollectionRole> {
        (self.report == SonyHeadsetReport::Inzone && collection == self.collection)
            .then_some(COMMAND_ROLE)
    }
}
