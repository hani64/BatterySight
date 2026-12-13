use crate::catalog::{CollectionSelector, DeviceEntry, EngineKind, EvisionConfig, EvisionForm};
use crate::engine::{Action, BytePattern, Engine, WriteRule};
use crate::hid::{
    Collection, CollectionId, CollectionRole, GroupId, HidGroup, ReportKind, ReportOrigin,
};
use crate::model::{Charge, DeviceKey, DeviceKind, DeviceUpdate, Level, Presence, Source, Via};
use crate::scheduler::{Capabilities, Grant, GrantId, Trigger};
use crate::time::Ms;

use super::Match;

pub(super) const COMMAND_ROLE: CollectionRole = CollectionRole(1);
pub(super) const REPORT_ID: u8 = 0x04;

const REPORT_LEN: usize = 64;
const CMD_BATTERY: u8 = 0x1A;
const CMD_ASLEEP: u8 = 0xFF;
const SETTLE_MS: Ms = 100;
const REPLY_MS: Ms = 2_000;

const VGN_REQUEST: [u8; REPORT_LEN] = {
    let mut buf = [0u8; REPORT_LEN];
    buf[0] = REPORT_ID;
    buf[3] = CMD_BATTERY;
    buf[4] = 0x06;
    buf
};

const ATK_REQUEST: [u8; REPORT_LEN] = {
    let mut buf = [0u8; REPORT_LEN];
    buf[0] = REPORT_ID;
    buf[1] = 0x01;
    buf[3] = CMD_BATTERY;
    buf
};

const VGN_WRITE_RULES: [WriteRule; 1] = [WriteRule::Bytes {
    role: COMMAND_ROLE,
    kind: ReportKind::Output,
    wire_len: REPORT_LEN,
    pattern: BytePattern::Exact(&VGN_REQUEST),
}];

const ATK_WRITE_RULES: [WriteRule; 1] = [WriteRule::Bytes {
    role: COMMAND_ROLE,
    kind: ReportKind::Output,
    wire_len: REPORT_LEN,
    pattern: BytePattern::Exact(&ATK_REQUEST),
}];

const CAPS: Capabilities = Capabilities {
    pushes_battery: false,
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

pub(super) struct Evision1aEngine {
    group_key: DeviceKey,
    key: DeviceKey,
    command: CollectionId,
    form: EvisionForm,
    via: Via,
    arrival: Option<Arrival>,
    settle_until: Ms,
    reply_until: Option<Ms>,
    registered: bool,
    online: bool,
}

impl Evision1aEngine {
    fn config(entry: &DeviceEntry) -> Option<(&CollectionSelector, &EvisionConfig)> {
        if entry.engine != EngineKind::Evision1a || entry.receive.is_some() {
            return None;
        }
        let command = entry.send.as_ref()?;
        let config = entry.evision.as_ref()?;
        if command.usage_page.is_none() || command.usage.is_none() {
            return None;
        }
        Some((command, config))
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
        let (selector, config) = Self::config(entry)?;
        if command.vid != entry.vid
            || !entry.pids.contains(&command.pid)
            || !Self::matches(selector, command)
        {
            return None;
        }
        let via = if config.wired_pids.contains(&command.pid) {
            Via::Usb
        } else {
            Via::Receiver
        };
        Some(Self {
            group_key: DeviceKey(format!("evision1a-group:{}", group.0)),
            key: DeviceKey(format!("evision1a:{:04x}:{:04x}", command.vid, command.pid)),
            command: command.id,
            form: config.form,
            via,
            arrival: None,
            settle_until: 0,
            reply_until: None,
            registered: false,
            online: false,
        })
    }

    pub(super) fn is_fallback_key(key: &DeviceKey) -> bool {
        key.0.starts_with("evision1a:")
    }

    fn request_frame(&self) -> &'static [u8; REPORT_LEN] {
        match self.form {
            EvisionForm::Vgn => &VGN_REQUEST,
            EvisionForm::Atk => &ATK_REQUEST,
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
            bytes: self.request_frame().to_vec(),
            deadline: None,
        }]
    }

    fn decode(&mut self, bytes: &[u8], now: Ms) -> Vec<Action> {
        if bytes.len() != REPORT_LEN || bytes[0] != REPORT_ID {
            return Vec::new();
        }
        let expected = self.request_frame();
        if bytes == expected || bytes[1..=2] != expected[1..=2] {
            return Vec::new();
        }
        if bytes[3] == CMD_ASLEEP {
            self.reply_until = None;
            self.arrival = None;
            let was_online = self.online;
            self.online = false;
            if self.registered && was_online {
                return vec![Action::Asleep(self.key.clone())];
            }
            return Vec::new();
        }
        if bytes[3] != CMD_BATTERY || bytes[5] != 0 || bytes[6] != 0 {
            return Vec::new();
        }
        let pct = bytes[8];
        let state = bytes[9];
        if pct > 100 || state > 2 {
            return Vec::new();
        }
        if self.via == Via::Receiver && pct == 0 && state == 0 {
            return Vec::new();
        }
        let source = if self.reply_until.take().is_some_and(|until| now < until) {
            Source::Query
        } else {
            Source::Push
        };
        let charge = match (state, pct) {
            (1 | 2, 100) => Charge::Full,
            (1 | 2, _) => Charge::Charging,
            _ => Charge::Discharging,
        };
        self.online = true;
        let registering = !self.registered;
        let update = DeviceUpdate {
            key: self.key.clone(),
            name: None,
            kind: registering.then_some(DeviceKind::Keyboard),
            via: registering.then_some(self.via),
            level: Some(Level::Percent(pct)),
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
}

impl Engine for Evision1aEngine {
    fn group_key(&self) -> DeviceKey {
        self.group_key.clone()
    }

    fn group_one_shots(&self) -> bool {
        true
    }

    fn on_grant(&mut self, grant: &Grant, now: Ms) -> Vec<Action> {
        if grant.subject != self.group_key || now > grant.expires_ms || grant.max_requests == 0 {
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
            Trigger::Resume | Trigger::RefreshNow if now >= self.settle_until => {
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
        if collection != self.command || origin != ReportOrigin::Input {
            return Vec::new();
        }
        self.decode(bytes, now)
    }

    fn on_tick(&mut self, now: Ms) -> Vec<Action> {
        if self.reply_until.is_some_and(|until| now >= until) {
            self.reply_until = None;
        }
        if now >= self.settle_until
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
        match self.form {
            EvisionForm::Vgn => &VGN_WRITE_RULES,
            EvisionForm::Atk => &ATK_WRITE_RULES,
        }
    }

    fn collection_role(&self, collection: CollectionId) -> Option<CollectionRole> {
        (collection == self.command).then_some(COMMAND_ROLE)
    }
}
