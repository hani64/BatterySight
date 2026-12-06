use crate::engine::{HidppFeatureParams, HidppRegisterParams, HidppTarget, WriteRule};
use crate::hid::CollectionRole;
use crate::model::DeviceKind;

use super::frame::{self, Reply, ReplyAddress};

const GET_REGISTER: u8 = 0x81;
const SET_REGISTER: u8 = 0x80;
const REG_NOTIFICATIONS: u8 = 0x00;
pub(super) const REG_BATTERY_STATUS: u8 = 0x07;
pub(super) const REG_BATTERY_CHARGE: u8 = 0x0D;

const REG_RECEIVER_CONNECTION: u8 = 0x02;
const NOTIFY_DEVICES: u8 = 0x02;

const WIRELESS_NOTIFICATIONS: u8 = 0x01;

const BATTERY_NOTIFICATIONS: u8 = 0x10;

const ERR_INVALID_SUB_ID: u8 = 0x01;
const ERR_INVALID_ADDRESS: u8 = 0x02;

pub(super) const ERR_CONNECT_FAIL: u8 = 0x04;

pub(super) const ERR_UNKNOWN_DEVICE: u8 = 0x08;

pub(super) const ERR_RESOURCE_ERROR: u8 = 0x09;

pub(super) const PING_MARK: u8 = 0x5A;

const FEATURES: [u16; 6] = [0x0005, 0x0003, 0x1004, 0x1000, 0x1001, 0x1F20];
const NAME_FEATURE: usize = 0;
const UNIT_FEATURE: usize = 1;
const FIRST_BATTERY_FEATURE: usize = 2;

pub(super) const COMMAND: CollectionRole = CollectionRole(0);

pub(super) const WRITE_RULES: &[WriteRule] = &[
    feature_rule(0, 1, HidppFeatureParams::Exact([0, 0, PING_MARK])),
    feature_rule(0, 0, HidppFeatureParams::RootLookup(&FEATURES)),
    feature_read(0x0005, 0),
    feature_rule(0x0005, 1, HidppFeatureParams::NameOffset),
    feature_read(0x0005, 2),
    feature_read(0x0003, 0),
    feature_read(0x1004, 1),
    feature_read(0x1000, 0),
    feature_read(0x1001, 0),
    feature_read(0x1F20, 0),
    register_read(HidppTarget::Receiver, REG_NOTIFICATIONS),
    register_read(HidppTarget::Device, REG_NOTIFICATIONS),
    register_read(HidppTarget::Device, REG_BATTERY_STATUS),
    register_read(HidppTarget::Device, REG_BATTERY_CHARGE),
    register_rule(
        HidppTarget::Receiver,
        SET_REGISTER,
        REG_NOTIFICATIONS,
        HidppRegisterParams::EnableNotification {
            byte: 1,
            mask: WIRELESS_NOTIFICATIONS,
        },
    ),
    register_rule(
        HidppTarget::Device,
        SET_REGISTER,
        REG_NOTIFICATIONS,
        HidppRegisterParams::EnableNotification {
            byte: 0,
            mask: BATTERY_NOTIFICATIONS,
        },
    ),
    register_rule(
        HidppTarget::Receiver,
        SET_REGISTER,
        REG_RECEIVER_CONNECTION,
        HidppRegisterParams::Exact([NOTIFY_DEVICES, 0, 0]),
    ),
];

const fn feature_rule(feature: u16, function: u8, params: HidppFeatureParams) -> WriteRule {
    WriteRule::HidppFeature {
        role: COMMAND,
        feature,
        function,
        params,
    }
}

const fn feature_read(feature: u16, function: u8) -> WriteRule {
    feature_rule(feature, function, HidppFeatureParams::Exact([0; 3]))
}

const fn register_rule(
    target: HidppTarget,
    sub_id: u8,
    address: u8,
    params: HidppRegisterParams,
) -> WriteRule {
    WriteRule::HidppRegister {
        role: COMMAND,
        target,
        sub_id,
        address,
        params,
    }
}

const fn register_read(target: HidppTarget, address: u8) -> WriteRule {
    register_rule(
        target,
        GET_REGISTER,
        address,
        HidppRegisterParams::Exact([0; 3]),
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Decoder {
    Unified,

    LevelStatus,

    Voltage,

    Adc,

    Reg0D,

    Reg07,
}

impl Decoder {
    fn for_feature(i: usize) -> Self {
        match FEATURES[i] {
            0x1004 => Self::Unified,
            0x1000 => Self::LevelStatus,
            0x1001 => Self::Voltage,
            _ => Self::Adc,
        }
    }

    pub(super) fn feature_id(self) -> Option<u16> {
        match self {
            Self::Unified => Some(0x1004),
            Self::LevelStatus => Some(0x1000),
            Self::Voltage => Some(0x1001),
            Self::Adc => Some(0x1F20),
            Self::Reg0D | Self::Reg07 => None,
        }
    }

    pub(super) fn read(self, fi: u8) -> Request {
        match self {
            Self::Unified => Request::feature(fi, 1, [0; 3]),
            Self::LevelStatus | Self::Voltage | Self::Adc => Request::feature(fi, 0, [0; 3]),
            Self::Reg0D => Request::get(REG_BATTERY_CHARGE),
            Self::Reg07 => Request::get(REG_BATTERY_STATUS),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Request {
    Feature {
        fi: u8,
        function: u8,
        params: [u8; 3],
    },
    Register {
        sub_id: u8,
        address: u8,
        params: [u8; 3],
    },
}

impl Request {
    fn feature(fi: u8, function: u8, params: [u8; 3]) -> Self {
        Self::Feature {
            fi,
            function,
            params,
        }
    }

    fn get(address: u8) -> Self {
        Self::Register {
            sub_id: GET_REGISTER,
            address,
            params: [0; 3],
        }
    }

    fn set(address: u8, params: [u8; 3]) -> Self {
        Self::Register {
            sub_id: SET_REGISTER,
            address,
            params,
        }
    }

    pub(super) fn bytes(self, report_id: u8, index: u8, sw_id: u8) -> Vec<u8> {
        match self {
            Self::Feature {
                fi,
                function,
                params,
            } => frame::fap_as(report_id, index, fi, function, sw_id, &params),
            Self::Register {
                sub_id,
                address,
                params,
            } => frame::request(report_id, index, sub_id, address, &params),
        }
    }

    pub(super) fn reply(self, bytes: &[u8], from: ReplyAddress, sw_id: u8) -> Reply<'_> {
        match self {
            Self::Feature { fi, function, .. } => {
                frame::match_fap_as(bytes, from, fi, function, sw_id)
            }
            Self::Register {
                sub_id, address, ..
            } => frame::match_register(bytes, from, sub_id, address),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    GetNotifications,

    SetNotifications([u8; 3]),

    NotifyDevices,
    Ping,

    Feature(usize),
    NameLength,
    Name,
    Kind,
    UnitId,

    GetReg00,

    SetReg00([u8; 3]),

    Battery,

    Read,
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct IdentityFeatures {
    name: u8,
    unit: u8,
}

#[derive(Debug, Default)]
pub(super) struct Found {
    pub(super) identity: IdentityFeatures,
    pub(super) battery: Option<(Decoder, u8)>,
    name_len: usize,
    pub(super) name: Vec<u8>,
    pub(super) kind: Option<DeviceKind>,
    pub(super) unit: u32,
}

impl IdentityFeatures {
    pub(super) fn resolve(self, index: u8, battery: Option<(Decoder, u8)>) -> Option<u16> {
        let mut features = [
            Some((self.name, FEATURES[NAME_FEATURE])),
            Some((self.unit, FEATURES[UNIT_FEATURE])),
            battery.and_then(|(decoder, fi)| Some((fi, decoder.feature_id()?))),
        ]
        .into_iter()
        .flatten()
        .filter_map(|(fi, feature)| (fi == index).then_some(feature));
        let feature = features.next()?;

        features.next().is_none().then_some(feature)
    }
}

impl Found {
    pub(super) fn name_offset(&self) -> Option<u8> {
        u8::try_from(self.name.len()).ok()
    }

    fn after_features(&self) -> Step {
        if self.identity.name != 0 {
            Step::NameLength
        } else {
            self.after_kind()
        }
    }

    fn after_kind(&self) -> Step {
        if self.identity.unit != 0 {
            Step::UnitId
        } else {
            Step::Battery
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Next<'a> {
    Ask(Step),

    Discovered(&'a [u8]),

    Done,
}

fn device_kind(t: u8) -> DeviceKind {
    match t {
        0 | 2 => DeviceKind::Keyboard,
        3..=5 => DeviceKind::Mouse,
        8 => DeviceKind::Headset,
        0x0B | 0x0C => DeviceKind::Controller,
        _ => DeviceKind::Other,
    }
}

fn enable_flag(mut read: [u8; 3], byte: usize, mask: u8) -> [u8; 3] {
    read[byte] |= mask;
    read
}

pub(super) fn request(step: Step, f: &Found) -> Option<Request> {
    Some(match step {
        Step::GetNotifications | Step::GetReg00 => Request::get(REG_NOTIFICATIONS),
        Step::SetNotifications(read) => Request::set(
            REG_NOTIFICATIONS,
            enable_flag(read, 1, WIRELESS_NOTIFICATIONS),
        ),
        Step::SetReg00(read) => Request::set(
            REG_NOTIFICATIONS,
            enable_flag(read, 0, BATTERY_NOTIFICATIONS),
        ),
        Step::NotifyDevices => Request::set(REG_RECEIVER_CONNECTION, [NOTIFY_DEVICES, 0, 0]),
        Step::Ping => Request::feature(0, 1, [0, 0, PING_MARK]),
        Step::Feature(i) => {
            let [hi, lo] = FEATURES[i].to_be_bytes();
            Request::feature(0, 0, [hi, lo, 0])
        }
        Step::NameLength => Request::feature(f.identity.name, 0, [0; 3]),
        Step::Name => Request::feature(f.identity.name, 1, [f.name_offset()?, 0, 0]),
        Step::Kind => Request::feature(f.identity.name, 2, [0; 3]),
        Step::UnitId => Request::feature(f.identity.unit, 0, [0; 3]),
        Step::Battery => {
            let (decoder, fi) = f.battery?;
            decoder.read(fi)
        }
        Step::Read => return None,
    })
}

pub(super) fn advance<'a>(step: Step, f: &mut Found, reply: Reply<'a>) -> Next<'a> {
    if let Reply::Err10(ERR_CONNECT_FAIL | ERR_UNKNOWN_DEVICE | ERR_RESOURCE_ERROR) = reply {
        return Next::Done;
    }
    match step {
        Step::GetNotifications => match reply {
            Reply::Ok(&[a, b, c, ..]) if b & WIRELESS_NOTIFICATIONS == 0 => {
                Next::Ask(Step::SetNotifications([a, b, c]))
            }

            _ => Next::Done,
        },
        Step::SetNotifications(_) | Step::NotifyDevices | Step::Read => Next::Done,
        Step::Ping => match reply {
            Reply::Ok(&[major, ..]) if major >= 2 => Next::Ask(Step::Feature(NAME_FEATURE)),

            Reply::Ok(_) | Reply::Err10(ERR_INVALID_SUB_ID) => {
                f.battery = Some((Decoder::Reg0D, 0));
                Next::Ask(Step::GetReg00)
            }

            _ => Next::Done,
        },
        Step::Feature(i) => {
            let fi = match reply {
                Reply::Ok(&[fi, ..]) => fi,
                _ => 0,
            };
            match i {
                NAME_FEATURE => {
                    f.identity.name = fi;
                    Next::Ask(Step::Feature(UNIT_FEATURE))
                }
                UNIT_FEATURE => {
                    f.identity.unit = fi;
                    Next::Ask(Step::Feature(FIRST_BATTERY_FEATURE))
                }
                _ if fi != 0 => {
                    f.battery = Some((Decoder::for_feature(i), fi));
                    Next::Ask(f.after_features())
                }
                _ if i + 1 < FEATURES.len() => Next::Ask(Step::Feature(i + 1)),

                _ => Next::Done,
            }
        }
        Step::NameLength => match reply {
            Reply::Ok(&[len, ..]) if len > 0 => {
                f.name_len = len.into();
                Next::Ask(Step::Name)
            }
            _ => Next::Ask(Step::Kind),
        },
        Step::Name => {
            if let Reply::Ok(p) = reply {
                let take = (f.name_len - f.name.len()).min(p.len());
                f.name.extend_from_slice(&p[..take]);
                if take > 0 && f.name.len() < f.name_len {
                    return Next::Ask(Step::Name);
                }
            }
            Next::Ask(Step::Kind)
        }
        Step::Kind => {
            if let Reply::Ok(&[t, ..]) = reply {
                f.kind = Some(device_kind(t));
            }
            Next::Ask(f.after_kind())
        }
        Step::UnitId => {
            if let Reply::Ok(&[_, u0, u1, u2, u3, ..]) = reply {
                f.unit = u32::from_be_bytes([u0, u1, u2, u3]);
            }
            Next::Ask(Step::Battery)
        }
        Step::GetReg00 => match reply {
            Reply::Ok(&[a, b, c, ..]) if a & BATTERY_NOTIFICATIONS == 0 => {
                Next::Ask(Step::SetReg00([a, b, c]))
            }
            _ => Next::Ask(Step::Battery),
        },
        Step::SetReg00(_) => Next::Ask(Step::Battery),
        Step::Battery => match reply {
            Reply::Err10(ERR_INVALID_ADDRESS) if f.battery == Some((Decoder::Reg0D, 0)) => {
                f.battery = Some((Decoder::Reg07, 0));
                Next::Ask(Step::Battery)
            }
            Reply::Ok(p) => Next::Discovered(p),
            _ => Next::Done,
        },
    }
}
