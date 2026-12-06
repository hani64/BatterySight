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
pub(super) const REQUEST_REPORT_ID: u8 = 0xC9;

const CORSAIR_VID: u16 = 0x1B1C;
const REQUEST_PREFIX: [u8; 2] = [REQUEST_REPORT_ID, 0x64];
const MIN_OUTPUT_LEN: u16 = 2;
const MAX_OUTPUT_LEN: u16 = 64;
const MIN_INPUT_LEN: u16 = 5;
const SETTLE_MS: Ms = 100;
const REPLY_MS: Ms = 2_000;

const CAPS: Capabilities = Capabilities {
    pushes_battery: true,
    query_wakes: false,
    audio: false,
    awake_signal: false,
    charging: false,
    min_query_gap_ms: 0,
};

const fn make_rules() -> [WriteRule; (MAX_OUTPUT_LEN - MIN_OUTPUT_LEN + 1) as usize] {
    let mut rules = [WriteRule::Bytes {
        role: COMMAND_ROLE,
        kind: ReportKind::Output,
        wire_len: MIN_OUTPUT_LEN as usize,
        pattern: BytePattern::ZeroPadded(&REQUEST_PREFIX),
    }; (MAX_OUTPUT_LEN - MIN_OUTPUT_LEN + 1) as usize];
    let mut i = 0;
    while i < rules.len() {
        rules[i] = WriteRule::Bytes {
            role: COMMAND_ROLE,
            kind: ReportKind::Output,
            wire_len: (MIN_OUTPUT_LEN as usize) + i,
            pattern: BytePattern::ZeroPadded(&REQUEST_PREFIX),
        };
        i += 1;
    }
    rules
}

const WRITE_RULES: [WriteRule; (MAX_OUTPUT_LEN - MIN_OUTPUT_LEN + 1) as usize] = make_rules();

struct Arrival {
    grant: GrantId,
    expires: Ms,
}

pub(super) struct CorsairVoidEngine {
    group_key: DeviceKey,
    key: DeviceKey,
    command: CollectionId,
    output_len: u16,
    arrival: Option<Arrival>,
    settle_until: Ms,
    reply_until: Option<Ms>,
    registered: bool,
    online: bool,
    last_via: Option<Via>,
}

impl CorsairVoidEngine {
    fn config(entry: &DeviceEntry) -> Option<&CollectionSelector> {
        let command = entry.send.as_ref()?;
        if entry.engine != EngineKind::CorsairVoid
            || entry.vid != CORSAIR_VID
            || entry.receive.is_some()
            || command.usage_page.is_none()
            || command.usage.is_none()
            || command.interface.is_none()
        {
            return None;
        }
        Some(command)
    }

    fn matches(selector: &CollectionSelector, c: &Collection) -> bool {
        c.input_len >= MIN_INPUT_LEN
            && (MIN_OUTPUT_LEN..=MAX_OUTPUT_LEN).contains(&c.output_len)
            && selector.matches_descriptor(c)
    }

    pub(super) fn match_collection(
        group: &HidGroup,
        entry: &DeviceEntry,
        product: &mut impl FnMut(usize, &CollectionSelector) -> Option<bool>,
    ) -> Match<(CollectionId, u8)> {
        let Some(selector) = Self::config(entry) else {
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
        command.map_or(Match::Absent, |id| Match::Unique((id, REQUEST_REPORT_ID)))
    }

    pub(super) fn from_selection(
        group: GroupId,
        command: &Collection,
        entry: &DeviceEntry,
    ) -> Option<Self> {
        let selector = Self::config(entry)?;
        if command.vid != entry.vid
            || !entry.pids.contains(&command.pid)
            || !Self::matches(selector, command)
        {
            return None;
        }
        Some(Self {
            group_key: DeviceKey(format!("corsair-void-group:{}", group.0)),
            key: DeviceKey(format!("corsair-void:{:04x}", command.pid)),
            command: command.id,
            output_len: command.output_len,
            arrival: None,
            settle_until: 0,
            reply_until: None,
            registered: false,
            online: false,
            last_via: None,
        })
    }

    pub(super) fn is_fallback_key(key: &DeviceKey) -> bool {
        key.0.starts_with("corsair-void:")
    }

    fn request(&mut self, grant: GrantId, now: Ms) -> Vec<Action> {
        self.reply_until = Some(now.saturating_add(REPLY_MS));
        let mut bytes = vec![0u8; usize::from(self.output_len)];
        bytes[..REQUEST_PREFIX.len()].copy_from_slice(&REQUEST_PREFIX);
        vec![Action::Send {
            grant,
            collection: self.command,
            kind: ReportKind::Output,
            bytes,
            deadline: None,
        }]
    }

    fn decode(&mut self, bytes: &[u8], now: Ms) -> Vec<Action> {
        let &[0x64, _, cap_and_mic, conn, status, ..] = bytes else {
            return Vec::new();
        };
        if status == 0 || matches!(conn, 49 | 51 | 52) {
            self.reply_until = None;
            let was_online = self.online;
            self.online = false;
            if self.registered && was_online {
                return vec![Action::Presence {
                    key: self.key.clone(),
                    presence: Presence::Offline,
                }];
            }
            return Vec::new();
        }
        if !matches!(conn, 16 | 177) {
            return Vec::new();
        }
        let (level, charge) = match status {
            5 => (None, Charge::Charging),
            4 => (Some(Level::Percent(100)), Charge::Full),
            1..=3 => {
                let cap = cap_and_mic & 0x7F;
                if cap > 100 {
                    return Vec::new();
                }
                (Some(Level::Percent(cap)), Charge::Discharging)
            }
            _ => return Vec::new(),
        };
        let source = if self.reply_until.take().is_some_and(|until| now <= until) {
            Source::Query
        } else {
            Source::Push
        };
        let via = if conn == 16 { Via::Usb } else { Via::Receiver };
        self.online = true;
        let registering = !self.registered;
        let emit_via = registering || self.last_via != Some(via);
        self.last_via = Some(via);
        let update = DeviceUpdate {
            key: self.key.clone(),
            name: None,
            kind: registering.then_some(DeviceKind::Headset),
            via: emit_via.then_some(via),
            level,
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

impl Engine for CorsairVoidEngine {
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
        let idx = usize::from(self.output_len - MIN_OUTPUT_LEN);
        &WRITE_RULES[idx..=idx]
    }

    fn collection_role(&self, collection: CollectionId) -> Option<CollectionRole> {
        (collection == self.command).then_some(COMMAND_ROLE)
    }
}
