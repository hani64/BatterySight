use crate::engines::hidpp::frame::{self, FIRST_REGISTER_SUB_ID, LONG, SHORT};
use crate::hid::{CollectionId, CollectionRole, ReportKind, ReportOrigin};
use crate::model::{DeviceKey, DeviceUpdate, Presence};
use crate::scheduler::{Capabilities, Grant, GrantId};
use crate::time::Ms;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FeatureSetId {
    pub grant: GrantId,
    pub issued_ms: Ms,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Send {
        grant: GrantId,
        collection: CollectionId,
        kind: ReportKind,
        bytes: Vec<u8>,
        deadline: Option<Ms>,
    },

    Register {
        key: DeviceKey,
        caps: Capabilities,
        initial: DeviceUpdate,
        wpid: Option<u16>,
    },

    Unregister(DeviceKey),

    Update(DeviceUpdate),

    Presence {
        key: DeviceKey,
        presence: Presence,
    },

    Asleep(DeviceKey),

    Connected(DeviceKey),

    Awake(DeviceKey),

    Rediscover,

    DiscoveryFailed {
        retry_at: Option<Ms>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BytePattern {
    Exact(&'static [u8]),
    ZeroPadded(&'static [u8]),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HidppTarget {
    Receiver,
    Device,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HidppDestination<'a> {
    Receiver,
    Device(Option<&'a DeviceKey>),
}

impl HidppDestination<'_> {
    fn target(self) -> HidppTarget {
        match self {
            Self::Receiver => HidppTarget::Receiver,
            Self::Device(_) => HidppTarget::Device,
        }
    }
}

pub(crate) enum WriteDestination<'a> {
    Collection,
    Group,
    Device(&'a DeviceKey),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HidppFeatureParams {
    Exact([u8; 3]),
    RootLookup(&'static [u16]),
    NameOffset,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HidppRegisterParams {
    Exact([u8; 3]),
    EnableNotification { byte: usize, mask: u8 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteRule {
    Bytes {
        role: CollectionRole,
        kind: ReportKind,
        wire_len: usize,
        pattern: BytePattern,
    },

    HidppFeature {
        role: CollectionRole,
        feature: u16,
        function: u8,
        params: HidppFeatureParams,
    },

    HidppRegister {
        role: CollectionRole,
        target: HidppTarget,
        sub_id: u8,
        address: u8,
        params: HidppRegisterParams,
    },
}

fn hidpp_fields(kind: ReportKind, bytes: &[u8]) -> Option<(u8, u8, u8, [u8; 3])> {
    if kind != ReportKind::Output {
        return None;
    }
    let &[report, index, command, address, a, b, c, ref padding @ ..] = bytes else {
        return None;
    };
    match (report, bytes.len()) {
        (SHORT, 7) => {}
        (LONG, 20) if padding.iter().all(|&byte| byte == 0) => {}
        _ => return None,
    }
    Some((index, command, address, [a, b, c]))
}

pub(crate) fn write_allowed<'a>(
    engine: &'a dyn Engine,
    role: CollectionRole,
    kind: ReportKind,
    bytes: &[u8],
    grant: GrantId,
) -> Option<WriteDestination<'a>> {
    let mut hidpp = None;
    let mut feature_id = None;
    for rule in engine.allowed_writes() {
        let candidate_role = match *rule {
            WriteRule::Bytes {
                role: candidate,
                kind: wanted,
                wire_len,
                pattern,
            } => {
                if candidate == role
                    && wanted == kind
                    && bytes.len() == wire_len
                    && match pattern {
                        BytePattern::Exact(wanted) => bytes == wanted,
                        BytePattern::ZeroPadded(prefix) => bytes
                            .strip_prefix(prefix)
                            .is_some_and(|tail| tail.iter().all(|&byte| byte == 0)),
                    }
                {
                    return Some(WriteDestination::Collection);
                }
                continue;
            }
            WriteRule::HidppFeature { role, .. } | WriteRule::HidppRegister { role, .. } => role,
        };
        if candidate_role != role {
            continue;
        }
        let Some((index, command, address, actual, destination)) =
            *hidpp.get_or_insert_with(|| {
                let (index, command, address, actual) = hidpp_fields(kind, bytes)?;
                let destination = engine.hidpp_destination(index)?;
                Some((index, command, address, actual, destination))
            })
        else {
            continue;
        };
        let matched = match *rule {
            WriteRule::HidppFeature {
                feature,
                function,
                params,
                ..
            } if destination.target() == HidppTarget::Device
                && command < FIRST_REGISTER_SUB_ID
                && frame::is_ours(address & 0x0F)
                && address >> 4 == function
                && *feature_id
                    .get_or_insert_with(|| engine.feature_id_for_index(index, command))
                    == Some(feature) =>
            {
                match params {
                    HidppFeatureParams::Exact(expected) => actual == expected,
                    HidppFeatureParams::RootLookup(ids) => {
                        actual[2] == 0 && ids.contains(&u16::from_be_bytes([actual[0], actual[1]]))
                    }
                    HidppFeatureParams::NameOffset => {
                        actual[1..] == [0, 0]
                            && engine.hidpp_name_offset(grant, index) == Some(actual[0])
                    }
                }
            }
            WriteRule::HidppRegister {
                target: wanted,
                sub_id,
                address: register,
                params,
                ..
            } if destination.target() == wanted && command == sub_id && address == register => {
                match params {
                    HidppRegisterParams::Exact(expected) => actual == expected,
                    HidppRegisterParams::EnableNotification { byte, mask } => engine
                        .hidpp_notification_read(grant, index)
                        .is_some_and(|mut read| {
                            let Some(flag) = read.get_mut(byte) else {
                                return false;
                            };
                            if *flag & mask != 0 {
                                return false;
                            }
                            *flag |= mask;
                            actual == read
                        }),
                }
            }
            _ => false,
        };
        if matched {
            return Some(match destination {
                HidppDestination::Device(Some(key)) => WriteDestination::Device(key),
                HidppDestination::Device(None) | HidppDestination::Receiver => {
                    WriteDestination::Group
                }
            });
        }
    }
    None
}

pub trait Engine {
    fn group_key(&self) -> DeviceKey;

    fn group_one_shots(&self) -> bool {
        false
    }

    fn audio_discovery_gap_ms(&self) -> Option<Ms> {
        None
    }

    fn on_grant(&mut self, grant: &Grant, now: Ms) -> Vec<Action>;
    fn on_report(
        &mut self,
        collection: CollectionId,
        origin: ReportOrigin,
        bytes: &[u8],
        now: Ms,
    ) -> Vec<Action>;

    fn on_feature_set_complete(
        &mut self,
        _collection: CollectionId,
        _id: FeatureSetId,
        _now: Ms,
    ) -> Vec<Action> {
        Vec::new()
    }

    fn on_write_not_sent(&mut self, _collection: CollectionId, _bytes: &[u8]) {}
    fn on_tick(&mut self, now: Ms) -> Vec<Action>;

    fn next_deadline(&self) -> Option<Ms>;

    fn allowed_writes(&self) -> &'static [WriteRule] {
        &[]
    }

    fn collection_role(&self, _collection: CollectionId) -> Option<CollectionRole> {
        None
    }

    fn hidpp_destination(&self, _device_index: u8) -> Option<HidppDestination<'_>> {
        None
    }

    fn feature_id_for_index(&self, _device_index: u8, _feature_index: u8) -> Option<u16> {
        None
    }

    fn hidpp_name_offset(&self, _grant: GrantId, _device_index: u8) -> Option<u8> {
        None
    }

    fn hidpp_notification_read(&self, _grant: GrantId, _device_index: u8) -> Option<[u8; 3]> {
        None
    }
}
