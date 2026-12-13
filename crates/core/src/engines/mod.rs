mod compx17;
mod corsair_bragi;
mod corsair_void;
mod evision1a;
pub mod hidpp;
mod hyperx;
mod hyperx_legacy;
pub mod rapoo;
mod sonix;
mod sony;
pub mod steelseries;
mod steelseries_mouse;

use crate::catalog::{Catalog, CollectionSelector, DeviceEntry, EngineKind};
use crate::engine::Engine;
use crate::hid::{Collection, CollectionId, CollectionRole, GroupId, HidGroup};
use crate::model::DeviceKey;

use compx17::Compx17Engine;
use corsair_bragi::CorsairBragiEngine;
use corsair_void::CorsairVoidEngine;
use evision1a::Evision1aEngine;
use hidpp::HidppEngine;
use hyperx::HyperxEngine;
use hyperx_legacy::HyperxLegacyEngine;
use rapoo::RapooEngine;
use sonix::SonixEngine;
use sony::SonyHeadsetEngine;
use steelseries::SteelseriesEngine;
use steelseries_mouse::SteelseriesMouseEngine;

pub(crate) use sonix::OPERATION_BUDGET as SONIX_OPERATION_BUDGET;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    group: GroupId,
    direct: Option<usize>,
    roles: Roles,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Roles {
    Hidpp {
        receive: Vec<CollectionId>,
        command: CollectionId,
        report_id: u8,
    },
    Rapoo {
        receive: CollectionId,
    },
    Steelseries {
        command: CollectionId,
        events: Option<CollectionId>,
        report_id: u8,
    },
    Hyperx {
        command: CollectionId,
        report_id: u8,
    },
    Sonix {
        command: CollectionId,
        events: Option<CollectionId>,
    },
    CorsairVoid {
        command: CollectionId,
        report_id: u8,
    },
    Compx17 {
        command: CollectionId,
        report_id: u8,
    },
    SonyHeadset {
        collection: CollectionId,
        report_id: Option<u8>,
    },
    Evision1a {
        command: CollectionId,
        report_id: u8,
    },
    SteelseriesMouse {
        command: CollectionId,
        events: Option<CollectionId>,
        report_id: u8,
    },
    HyperxLegacy {
        command: CollectionId,
        report_id: u8,
    },
    CorsairBragi {
        command: CollectionId,
        report_id: u8,
    },
}

impl Selection {
    pub fn reads(&self, id: CollectionId) -> bool {
        match &self.roles {
            Roles::Hidpp { receive, .. } => receive.contains(&id),
            Roles::Rapoo { receive } => id == *receive,
            Roles::Steelseries {
                command, events, ..
            }
            | Roles::SteelseriesMouse {
                command, events, ..
            } => id == *command || Some(id) == *events,
            Roles::Hyperx { command, .. }
            | Roles::CorsairVoid { command, .. }
            | Roles::Compx17 { command, .. }
            | Roles::Evision1a { command, .. }
            | Roles::HyperxLegacy { command, .. }
            | Roles::CorsairBragi { command, .. } => id == *command,
            Roles::SonyHeadset { collection, .. } => id == *collection,
            Roles::Sonix { events, .. } => Some(id) == *events,
        }
    }

    pub fn opens(&self, id: CollectionId) -> bool {
        self.sends(id) || self.reads(id)
    }

    pub fn sends(&self, id: CollectionId) -> bool {
        self.send_role(id).is_some()
    }

    pub fn kind(&self) -> EngineKind {
        match self.roles {
            Roles::Hidpp { .. } => EngineKind::Hidpp,
            Roles::Rapoo { .. } => EngineKind::Rapoo,
            Roles::Steelseries { .. } => EngineKind::Steelseries,
            Roles::Hyperx { .. } => EngineKind::Hyperx,
            Roles::Sonix { .. } => EngineKind::Sonix,
            Roles::CorsairVoid { .. } => EngineKind::CorsairVoid,
            Roles::Compx17 { .. } => EngineKind::Compx17,
            Roles::SonyHeadset { .. } => EngineKind::SonyHeadset,
            Roles::Evision1a { .. } => EngineKind::Evision1a,
            Roles::SteelseriesMouse { .. } => EngineKind::SteelseriesMouse,
            Roles::HyperxLegacy { .. } => EngineKind::HyperxLegacy,
            Roles::CorsairBragi { .. } => EngineKind::CorsairBragi,
        }
    }

    pub fn direct(&self) -> Option<usize> {
        self.direct
    }

    pub fn command_report_id(&self) -> Option<u8> {
        match self.roles {
            Roles::Hidpp { report_id, .. }
            | Roles::Steelseries { report_id, .. }
            | Roles::Hyperx { report_id, .. }
            | Roles::CorsairVoid { report_id, .. }
            | Roles::Compx17 { report_id, .. }
            | Roles::Evision1a { report_id, .. }
            | Roles::SteelseriesMouse { report_id, .. }
            | Roles::HyperxLegacy { report_id, .. }
            | Roles::CorsairBragi { report_id, .. } => Some(report_id),
            Roles::Sonix { .. } => Some(sonix::FEATURE_ID),
            Roles::SonyHeadset { report_id, .. } => report_id,
            Roles::Rapoo { .. } => None,
        }
    }

    pub(crate) fn send_role(&self, id: CollectionId) -> Option<CollectionRole> {
        match self.roles {
            Roles::Hidpp { command, .. } if id == command => Some(hidpp::engine::COMMAND_ROLE),
            Roles::Steelseries { command, .. } if id == command => Some(steelseries::COMMAND_ROLE),
            Roles::Hyperx { command, .. } if id == command => Some(hyperx::COMMAND_ROLE),
            Roles::Sonix { command, .. } if id == command => Some(sonix::COMMAND_ROLE),
            Roles::CorsairVoid { command, .. } if id == command => Some(corsair_void::COMMAND_ROLE),
            Roles::Compx17 { command, .. } if id == command => Some(compx17::COMMAND_ROLE),
            Roles::SonyHeadset {
                collection,
                report_id: Some(_),
            } if id == collection => Some(sony::COMMAND_ROLE),
            Roles::Evision1a { command, .. } if id == command => Some(evision1a::COMMAND_ROLE),
            Roles::SteelseriesMouse { command, .. } if id == command => {
                Some(steelseries_mouse::COMMAND_ROLE)
            }
            Roles::HyperxLegacy { command, .. } if id == command => {
                Some(hyperx_legacy::COMMAND_ROLE)
            }
            Roles::CorsairBragi { command, .. } if id == command => {
                Some(corsair_bragi::COMMAND_ROLE)
            }
            _ => None,
        }
    }

    pub fn ready(&self, group: &HidGroup) -> bool {
        group.id == self.group
            && match &self.roles {
                Roles::Hidpp {
                    receive, command, ..
                } => {
                    group.collections.iter().any(|c| c.id == *command)
                        && group.collections.iter().any(|c| receive.contains(&c.id))
                }
                Roles::Rapoo { receive } => group.collections.iter().any(|c| c.id == *receive),
                Roles::Steelseries { command, .. }
                | Roles::Hyperx { command, .. }
                | Roles::CorsairVoid { command, .. }
                | Roles::Compx17 { command, .. }
                | Roles::Evision1a { command, .. }
                | Roles::SteelseriesMouse { command, .. }
                | Roles::HyperxLegacy { command, .. }
                | Roles::CorsairBragi { command, .. } => {
                    group.collections.iter().any(|c| c.id == *command)
                }
                Roles::SonyHeadset { collection, .. } => {
                    group.collections.iter().any(|c| c.id == *collection)
                }
                Roles::Sonix { command, events } => {
                    group.collections.iter().any(|c| c.id == *command)
                        && events
                            .is_none_or(|events| group.collections.iter().any(|c| c.id == events))
                }
            }
    }

    pub(crate) fn engine(&self, group: &HidGroup, catalog: &Catalog) -> Option<Box<dyn Engine>> {
        match self.roles {
            Roles::Hidpp { .. } => Some(Box::new(self.hidpp(group, catalog)?)),
            Roles::Rapoo { receive } => {
                if group.id != self.group {
                    return None;
                }
                let entry = catalog.devices().get(self.direct?)?;
                let rx = group.collections.iter().find(|c| c.id == receive)?;
                Some(Box::new(RapooEngine::from_selection(group.id, rx, entry)?))
            }
            Roles::Steelseries {
                command, events, ..
            } => {
                if group.id != self.group {
                    return None;
                }
                let entry = catalog.devices().get(self.direct?)?;
                let command = group.collections.iter().find(|c| c.id == command)?;
                let events = group.collections.iter().find(|c| Some(c.id) == events);
                Some(Box::new(SteelseriesEngine::from_selection(
                    group.id, command, events, entry,
                )?))
            }
            Roles::Hyperx { command, .. } => {
                if group.id != self.group {
                    return None;
                }
                let entry = catalog.devices().get(self.direct?)?;
                let command = group.collections.iter().find(|c| c.id == command)?;
                Some(Box::new(HyperxEngine::from_selection(
                    group.id, command, entry,
                )?))
            }
            Roles::Sonix { command, events } => {
                if !self.ready(group) {
                    return None;
                }
                let entry = catalog.devices().get(self.direct?)?;
                let command = group.collections.iter().find(|c| c.id == command)?;
                let events = group.collections.iter().find(|c| Some(c.id) == events);
                Some(Box::new(SonixEngine::from_selection(
                    group.id, command, events, entry,
                )?))
            }
            Roles::CorsairVoid { command, .. } => {
                if group.id != self.group {
                    return None;
                }
                let entry = catalog.devices().get(self.direct?)?;
                let command = group.collections.iter().find(|c| c.id == command)?;
                Some(Box::new(CorsairVoidEngine::from_selection(
                    group.id, command, entry,
                )?))
            }
            Roles::Compx17 { command, .. } => {
                if group.id != self.group {
                    return None;
                }
                let entry = catalog.devices().get(self.direct?)?;
                let command = group.collections.iter().find(|c| c.id == command)?;
                Some(Box::new(Compx17Engine::from_selection(
                    group.id, command, entry,
                )?))
            }
            Roles::SonyHeadset { collection, .. } => {
                if group.id != self.group {
                    return None;
                }
                let entry = catalog.devices().get(self.direct?)?;
                let collection = group.collections.iter().find(|c| c.id == collection)?;
                Some(Box::new(SonyHeadsetEngine::from_selection(
                    group.id, collection, entry,
                )?))
            }
            Roles::Evision1a { command, .. } => {
                if group.id != self.group {
                    return None;
                }
                let entry = catalog.devices().get(self.direct?)?;
                let command = group.collections.iter().find(|c| c.id == command)?;
                Some(Box::new(Evision1aEngine::from_selection(
                    group.id, command, entry,
                )?))
            }
            Roles::SteelseriesMouse {
                command, events, ..
            } => {
                if group.id != self.group {
                    return None;
                }
                let entry = catalog.devices().get(self.direct?)?;
                let command = group.collections.iter().find(|c| c.id == command)?;
                let events = group.collections.iter().find(|c| Some(c.id) == events);
                Some(Box::new(SteelseriesMouseEngine::from_selection(
                    group.id, command, events, entry,
                )?))
            }
            Roles::HyperxLegacy { command, .. } => {
                if group.id != self.group {
                    return None;
                }
                let entry = catalog.devices().get(self.direct?)?;
                let command = group.collections.iter().find(|c| c.id == command)?;
                Some(Box::new(HyperxLegacyEngine::from_selection(
                    group.id, command, entry,
                )?))
            }
            Roles::CorsairBragi { command, .. } => {
                if group.id != self.group {
                    return None;
                }
                let entry = catalog.devices().get(self.direct?)?;
                let command = group.collections.iter().find(|c| c.id == command)?;
                Some(Box::new(CorsairBragiEngine::from_selection(
                    group.id, command, entry,
                )?))
            }
        }
    }

    pub(crate) fn hidpp(&self, group: &HidGroup, catalog: &Catalog) -> Option<HidppEngine> {
        if !self.ready(group) {
            return None;
        }
        let Roles::Hidpp {
            receive,
            command,
            report_id,
        } = &self.roles
        else {
            return None;
        };
        let out = group.collections.iter().find(|c| c.id == *command)?;
        let quirks = self
            .direct
            .and_then(|index| catalog.devices().get(index))
            .map(|d| &d.quirks);
        Some(HidppEngine::from_selection(
            group,
            (*report_id, out),
            receive,
            quirks,
        ))
    }
}

pub fn wants(group: &HidGroup, catalog: &Catalog) -> bool {
    select(group, catalog).is_some()
}

pub fn reads(group: &HidGroup, collection: &Collection, catalog: &Catalog) -> bool {
    group.collections.contains(collection)
        && select(group, catalog).is_some_and(|matched| matched.reads(collection.id))
}

pub(crate) fn select(group: &HidGroup, catalog: &Catalog) -> Option<Selection> {
    select_with(group, catalog, |index, selector| {
        let name = &group.collections[index].product;
        (!name.is_empty()).then(|| selector.matches_product(name))
    })
}

pub(crate) fn select_with(
    group: &HidGroup,
    catalog: &Catalog,
    mut product: impl FnMut(usize, &CollectionSelector) -> Option<bool>,
) -> Option<Selection> {
    let (vid, pid) = usb_ids(group)?;

    let mut direct = catalog.direct_entries(vid, pid).peekable();
    if direct.peek().is_some() {
        let mut selected = None;
        for (index, entry) in direct {
            match match_roles(group, Some((index, entry)), &mut product) {
                Match::Absent => {}
                Match::Denied => return None,
                Match::Unique(candidate) => {
                    if selected.is_some() {
                        return None;
                    }
                    selected = Some(candidate);
                }
            }
        }

        return selected;
    }

    catalog.family(vid, EngineKind::Hidpp)?;
    match match_roles(group, None, &mut product) {
        Match::Unique(selection) => Some(selection),
        Match::Absent | Match::Denied => None,
    }
}

fn usb_ids(group: &HidGroup) -> Option<(u16, u16)> {
    let first = group.collections.first()?;
    let ids = (first.vid, first.pid);
    group
        .collections
        .iter()
        .all(|c| (c.vid, c.pid) == ids)
        .then_some(ids)
}

enum Match<T> {
    Absent,

    Denied,
    Unique(T),
}

fn match_roles(
    group: &HidGroup,
    direct: Option<(usize, &DeviceEntry)>,
    product: &mut impl FnMut(usize, &CollectionSelector) -> Option<bool>,
) -> Match<Selection> {
    if let Some((index, entry)) = direct
        && entry.engine == EngineKind::Rapoo
    {
        return match RapooEngine::match_receive(group, entry, product) {
            Match::Unique(rx) => Match::Unique(Selection {
                group: group.id,
                direct: Some(index),
                roles: Roles::Rapoo { receive: rx.id },
            }),
            Match::Absent => Match::Absent,
            Match::Denied => Match::Denied,
        };
    }
    if let Some((index, entry)) = direct
        && entry.engine == EngineKind::Steelseries
    {
        return match SteelseriesEngine::match_collections(group, entry, product) {
            Match::Unique((command, events, report_id)) => Match::Unique(Selection {
                group: group.id,
                direct: Some(index),
                roles: Roles::Steelseries {
                    command,
                    events,
                    report_id,
                },
            }),
            Match::Absent => Match::Absent,
            Match::Denied => Match::Denied,
        };
    }
    if let Some((index, entry)) = direct
        && entry.engine == EngineKind::Hyperx
    {
        return match HyperxEngine::match_collection(group, entry, product) {
            Match::Unique((command, report_id)) => Match::Unique(Selection {
                group: group.id,
                direct: Some(index),
                roles: Roles::Hyperx { command, report_id },
            }),
            Match::Absent => Match::Absent,
            Match::Denied => Match::Denied,
        };
    }
    if let Some((index, entry)) = direct
        && entry.engine == EngineKind::Sonix
    {
        return match SonixEngine::match_collections(group, entry, product) {
            Match::Unique((command, events)) => Match::Unique(Selection {
                group: group.id,
                direct: Some(index),
                roles: Roles::Sonix { command, events },
            }),
            Match::Absent => Match::Absent,
            Match::Denied => Match::Denied,
        };
    }
    if let Some((index, entry)) = direct
        && entry.engine == EngineKind::CorsairVoid
    {
        return match CorsairVoidEngine::match_collection(group, entry, product) {
            Match::Unique((command, report_id)) => Match::Unique(Selection {
                group: group.id,
                direct: Some(index),
                roles: Roles::CorsairVoid { command, report_id },
            }),
            Match::Absent => Match::Absent,
            Match::Denied => Match::Denied,
        };
    }
    if let Some((index, entry)) = direct
        && entry.engine == EngineKind::Compx17
    {
        return match Compx17Engine::match_collection(group, entry, product) {
            Match::Unique((command, report_id)) => Match::Unique(Selection {
                group: group.id,
                direct: Some(index),
                roles: Roles::Compx17 { command, report_id },
            }),
            Match::Absent => Match::Absent,
            Match::Denied => Match::Denied,
        };
    }
    if let Some((index, entry)) = direct
        && entry.engine == EngineKind::SonyHeadset
    {
        return match SonyHeadsetEngine::match_collection(group, entry, product) {
            Match::Unique((collection, report_id)) => Match::Unique(Selection {
                group: group.id,
                direct: Some(index),
                roles: Roles::SonyHeadset {
                    collection,
                    report_id,
                },
            }),
            Match::Absent => Match::Absent,
            Match::Denied => Match::Denied,
        };
    }
    if let Some((index, entry)) = direct
        && entry.engine == EngineKind::Evision1a
    {
        return match Evision1aEngine::match_collection(group, entry, product) {
            Match::Unique((command, report_id)) => Match::Unique(Selection {
                group: group.id,
                direct: Some(index),
                roles: Roles::Evision1a { command, report_id },
            }),
            Match::Absent => Match::Absent,
            Match::Denied => Match::Denied,
        };
    }
    if let Some((index, entry)) = direct
        && entry.engine == EngineKind::SteelseriesMouse
    {
        return match SteelseriesMouseEngine::match_collections(group, entry, product) {
            Match::Unique((command, events, report_id)) => Match::Unique(Selection {
                group: group.id,
                direct: Some(index),
                roles: Roles::SteelseriesMouse {
                    command,
                    events,
                    report_id,
                },
            }),
            Match::Absent => Match::Absent,
            Match::Denied => Match::Denied,
        };
    }
    if let Some((index, entry)) = direct
        && entry.engine == EngineKind::HyperxLegacy
    {
        return match HyperxLegacyEngine::match_collection(group, entry, product) {
            Match::Unique((command, report_id)) => Match::Unique(Selection {
                group: group.id,
                direct: Some(index),
                roles: Roles::HyperxLegacy { command, report_id },
            }),
            Match::Absent => Match::Absent,
            Match::Denied => Match::Denied,
        };
    }
    if let Some((index, entry)) = direct
        && entry.engine == EngineKind::CorsairBragi
    {
        return match CorsairBragiEngine::match_collection(group, entry, product) {
            Match::Unique((command, report_id)) => Match::Unique(Selection {
                group: group.id,
                direct: Some(index),
                roles: Roles::CorsairBragi { command, report_id },
            }),
            Match::Absent => Match::Absent,
            Match::Denied => Match::Denied,
        };
    }

    let receive = direct.and_then(|(_, entry)| entry.receive.as_ref());
    let send = direct.and_then(|(_, entry)| entry.send.as_ref());
    let eligible = |c: &Collection, selector: Option<&CollectionSelector>| {
        selector.is_none_or(|selector| selector.matches_descriptor(c))
    };
    let report = HidppEngine::command_report;
    let rx = |c: &Collection| {
        let compatible = if receive.is_some() {
            HidppEngine::receives(c)
        } else {
            report(c).is_some()
        };
        compatible && eligible(c, receive)
    };
    let tx = |c: &Collection| report(c).filter(|_| eligible(c, send));

    if !group.collections.iter().any(rx) || !group.collections.iter().any(|c| tx(c).is_some()) {
        return Match::Absent;
    }
    let mut product_ok = |index, selector: Option<&CollectionSelector>| match selector {
        Some(selector) if selector.product.is_some() => product(index, selector),
        _ => Some(true),
    };

    let mut receiving = Vec::new();
    for (index, c) in group.collections.iter().enumerate().filter(|(_, c)| rx(c)) {
        match product_ok(index, receive) {
            Some(true) => receiving.push(c.id),
            Some(false) => {}
            None => return Match::Denied,
        }
    }
    if receiving.is_empty() {
        return Match::Absent;
    }

    let mut command = None;
    let mut tied = false;
    for (index, c) in group.collections.iter().enumerate() {
        let Some(report_id) = tx(c) else { continue };
        match product_ok(index, send) {
            Some(true) => {}
            Some(false) => continue,
            None => return Match::Denied,
        }
        match command {
            Some((_, current)) if current == report_id => tied = true,
            Some((_, current)) if current < report_id => {}
            _ => {
                command = Some((c.id, report_id));
                tied = false;
            }
        }
    }
    let Some((command, report_id)) = command else {
        return Match::Absent;
    };
    if tied || (receive.is_some() && receiving.len() > 1) {
        return Match::Denied;
    }
    Match::Unique(Selection {
        group: group.id,
        direct: direct.map(|(index, _)| index),
        roles: Roles::Hidpp {
            receive: receiving,
            command,
            report_id,
        },
    })
}

pub fn shared_key(key: &DeviceKey) -> bool {
    HidppEngine::is_fallback_key(key)
        || RapooEngine::is_fallback_key(key)
        || SteelseriesEngine::is_fallback_key(key)
        || HyperxEngine::is_fallback_key(key)
        || SonixEngine::is_fallback_key(key)
        || CorsairVoidEngine::is_fallback_key(key)
        || Compx17Engine::is_fallback_key(key)
        || SonyHeadsetEngine::is_fallback_key(key)
        || Evision1aEngine::is_fallback_key(key)
        || SteelseriesMouseEngine::is_fallback_key(key)
        || HyperxLegacyEngine::is_fallback_key(key)
        || CorsairBragiEngine::is_fallback_key(key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hub::{Hub, HubInput, HubOutput};
    use crate::scheduler::Policy;

    fn group(vid: u16, usage_page: u16, usage: u16, len: u16) -> HidGroup {
        HidGroup {
            id: GroupId(1),
            collections: vec![Collection {
                id: CollectionId(1),
                vid,
                pid: 0xC547,
                usage_page,
                usage,
                interface: None,
                input_len: len,
                input_report_05: None,
                output_len: len,
                feature_len: 0,
                product: String::new(),
            }],
        }
    }

    const DIRECT: &str = r#"
[[device]]
name = "Synthetic gated device"
vid = 0x046D
pids = [0xBEEF]
kind = "headset"
engine = "hidpp"
status = "hardware-tested"
source = "synthetic descriptor fixture"
receive = { usage_page = 0xFF00, usage = 2, interface = 3, input_len = 20, output_len = 20, feature_len = 0 }
send = { usage_page = 0xFF00, usage = 1, interface = 4, output_len = 7, product = "FiXtUrE" }
"#;

    const FAMILY: &str = r#"
[[family]]
vid = 0x046D
engine = "hidpp"
status = "source-verified"
source = "Linux hid-logitech-hidpp"
"#;

    #[test]
    fn overlapping_direct_entries_do_not_fall_through_to_family() {
        let mut g = group(0x046D, 0xFF00, 0x0002, 20);
        g.collections[0].pid = 0xBEEF;
        let ungated: String = DIRECT
            .lines()
            .filter(|line| !line.starts_with("receive") && !line.starts_with("send"))
            .collect::<Vec<_>>()
            .join("\n");
        let conflicting = ungated.replace("Synthetic gated device", "Conflicting device");
        let catalog = Catalog::parse(&format!("{FAMILY}{ungated}\n{conflicting}")).unwrap();
        assert!(!wants(&g, &catalog));
        assert!(
            Hub::new(catalog, Policy::default())
                .handle(HubInput::GroupArrived(g), 0)
                .is_empty()
        );
    }

    fn gated_group() -> HidGroup {
        let mut g = group(0x046D, 0xFF00, 0x0002, 20);
        g.collections[0].pid = 0xBEEF;
        g.collections[0].interface = Some(3);
        let mut tx = group(0x046D, 0xFF00, 0x0001, 7).collections.remove(0);
        tx.id = CollectionId(2);
        tx.pid = 0xBEEF;
        tx.interface = Some(4);
        g.collections.push(tx);
        g
    }

    #[test]
    fn exact_direct_match_requires_both_collection_roles() {
        let catalog = Catalog::parse(&format!("{FAMILY}{DIRECT}")).unwrap();
        let mut g = gated_group();
        assert!(!wants(&g, &catalog), "missing product name");
        g.collections[1].product = "The fixture USB device".into();
        assert!(wants(&g, &catalog));
        assert!(reads(&g, &g.collections[0], &catalog));
        assert!(
            !reads(&g, &g.collections[1], &catalog),
            "send-only collection"
        );
        for (description, alter) in [
            (
                "usage page",
                (|c: &mut Collection| c.usage_page = 0x000C) as fn(&mut Collection),
            ),
            ("usage", |c: &mut Collection| c.usage = 1),
            ("interface", |c: &mut Collection| c.interface = Some(4)),
            ("missing interface", |c: &mut Collection| c.interface = None),
            ("input length", |c: &mut Collection| c.input_len = 7),
            ("output length", |c: &mut Collection| c.output_len = 7),
            ("feature length", |c: &mut Collection| c.feature_len = 1),
        ] {
            let mut wrong = g.clone();
            alter(&mut wrong.collections[0]);
            assert!(!wants(&wrong, &catalog), "{description}");
        }
        g.collections[1].product = "Different model".into();
        assert!(
            !wants(&g, &catalog),
            "wrong product does not fall back to family"
        );
    }

    #[test]
    fn equally_eligible_explicit_receive_collections_deny_selection() {
        let catalog = Catalog::parse(&format!("{FAMILY}{DIRECT}")).unwrap();
        let mut g = gated_group();
        g.collections[1].product = "Fixture USB device".into();
        assert!(wants(&g, &catalog));
        let mut second_rx = g.collections[0].clone();
        second_rx.id = CollectionId(3);
        g.collections.push(second_rx);
        assert!(!wants(&g, &catalog), "an explicit RX role must be unique");
    }

    #[test]
    fn cached_product_is_requested_only_for_a_descriptor_candidate() {
        let catalog = Catalog::parse(&format!("{FAMILY}{DIRECT}")).unwrap();
        let mut g = gated_group();
        g.collections[0].interface = None;
        assert!(
            select_with(&g, &catalog, |_, _| panic!(
                "no eligible receive collection"
            ))
            .is_none()
        );
        g.collections[0].interface = Some(3);
        let selection = select_with(&g, &catalog, |index, selector| {
            assert_eq!(index, 1, "only the command collection needs a name");
            Some(selector.matches_product("Fixture from PnP"))
        });
        assert!(selection.is_some());
    }

    #[test]
    fn preselected_command_is_not_replaced_or_regated_after_open() {
        let catalog = Catalog::parse(&format!("{FAMILY}{DIRECT}")).unwrap();
        let mut hub = Hub::new(catalog, Policy::default());
        let mut g = gated_group();
        let selection = hub
            .select_group(&g, |_, selector| {
                Some(selector.matches_product("Fixture from PnP"))
            })
            .unwrap();
        g.collections[1].product = "Legacy USB Receiver".into();
        let command = g.collections[1].id;
        let out = hub.handle(
            HubInput::MatchedGroupArrived(g.clone(), selection.clone()),
            0,
        );
        assert_eq!(
            out,
            [HubOutput::Send {
                collection: command,
                kind: crate::hid::ReportKind::Output,
                bytes: vec![0x10, 0xFF, 0x81, 0, 0, 0, 0],
                deadline: None,
                set_id: None,
            }]
        );

        g.collections.pop();
        assert!(
            hub.handle(HubInput::MatchedGroupArrived(g, selection), 0)
                .is_empty()
        );
    }

    #[test]
    fn wants_logitech_hidpp_without_product() {
        let catalog = Catalog::parse(FAMILY).unwrap();
        assert!(wants(&group(0x046D, 0xFF00, 0x0001, 7), &catalog));
        assert!(wants(&group(0x046D, 0xFF43, 0x0202, 20), &catalog));
    }

    #[test]
    fn does_not_want_other_groups() {
        let catalog = Catalog::parse(FAMILY).unwrap();
        assert!(!wants(&group(0x1234, 0xFF00, 0x0001, 7), &catalog));
        assert!(!wants(&group(0x046D, 0x0001, 0x0002, 7), &catalog));
    }

    #[test]
    fn reads_only_hidpp_collections() {
        let catalog = Catalog::parse(FAMILY).unwrap();
        let mut g = group(0x046D, 0xFF00, 0x0001, 7);
        for (index, (page, usage, len, expected)) in [
            (0xFF00, 0x0002, 20, true),
            (0xFF43, 0x0202, 20, true),
            (0x000C, 0x0001, 3, false),
            (0x0001, 0x0005, 20, false),
            (0xFF00, 0x0001, 20, false),
        ]
        .into_iter()
        .enumerate()
        {
            let mut collection = group(0x046D, page, usage, len).collections.remove(0);
            collection.id = CollectionId(index as u32 + 2);
            g.collections.push(collection);
            assert_eq!(reads(&g, g.collections.last().unwrap(), &catalog), expected);
        }
        assert!(reads(&g, &g.collections[0], &catalog));
    }

    #[test]
    fn hyperx_allowlists_only_variant_reads_on_the_numbered_output_role() {
        use crate::engine::write_allowed;
        use crate::hid::ReportKind;
        use crate::scheduler::GrantId;

        let catalog = Catalog::builtin();
        for (pid, page, usage, width, prefix, commands) in [
            (0x05B7, 0xFF13, 1, 62, &[0x66][..], [0x82, 0x89, 0x8A]),
            (
                0x098D,
                0xFF43,
                0x0202,
                31,
                &[0x21, 0xBB][..],
                [3, 0x0B, 0x0C],
            ),
        ] {
            let mut g = group(0x03F0, page, usage, width);
            let collection = &mut g.collections[0];
            collection.pid = pid;
            collection.interface = Some(3);
            let id = collection.id;
            let selection = select(&g, &catalog).expect("documented collection");
            let engine = selection.engine(&g, &catalog).unwrap();
            let role = selection.send_role(id).unwrap();
            let allowed = |role, kind, bytes: &[u8]| {
                write_allowed(&*engine, role, kind, bytes, GrantId(1)).is_some()
            };
            let mut bytes = vec![0; usize::from(width)];
            bytes[..prefix.len()].copy_from_slice(prefix);
            for command in u8::MIN..=u8::MAX {
                bytes[prefix.len()] = command;
                assert_eq!(
                    allowed(role, ReportKind::Output, &bytes),
                    commands.contains(&command),
                    "{pid:04X}/{command:02X}"
                );
            }
            bytes[prefix.len()] = commands[0];
            assert!(!allowed(role, ReportKind::GetFeature, &bytes));
            assert!(!allowed(role, ReportKind::SetFeature, &bytes));
            assert!(!allowed(CollectionRole(2), ReportKind::Output, &bytes));
            assert!(!allowed(
                role,
                ReportKind::Output,
                &bytes[..bytes.len() - 1]
            ));
            bytes[prefix.len() + 1] = 1;
            assert!(!allowed(role, ReportKind::Output, &bytes));
        }
    }

    #[test]
    fn hyperx_universal_allowlists_only_the_unrouted_50_02_and_52_01_outputs() {
        use crate::engine::write_allowed;
        use crate::hid::ReportKind;
        use crate::scheduler::GrantId;

        let mut group = group(0x03F0, 0xFF13, 0xFF00, 64);
        let collection = &mut group.collections[0];
        collection.pid = 0x08BE;
        collection.interface = Some(2);
        let id = collection.id;
        let catalog = Catalog::builtin();
        let selection = select(&group, &catalog).expect("documented collection");
        let engine = selection.engine(&group, &catalog).unwrap();
        let role = selection.send_role(id).unwrap();
        let allowed = |role, kind, bytes: &[u8]| {
            write_allowed(&*engine, role, kind, bytes, GrantId(1)).is_some()
        };

        let mut bytes = [0; 64];
        for command in u8::MIN..=u8::MAX {
            bytes[0] = command;
            for subreport in u8::MIN..=u8::MAX {
                bytes[1] = subreport;
                assert_eq!(
                    allowed(role, ReportKind::Output, &bytes),
                    matches!((command, subreport), (0x50, 2) | (0x52, 1)),
                );
            }
        }
        for prefix in [[0x50, 2], [0x52, 1]] {
            bytes = [0; 64];
            bytes[..2].copy_from_slice(&prefix);
            assert!(!allowed(role, ReportKind::GetFeature, &bytes));
            assert!(!allowed(role, ReportKind::SetFeature, &bytes));
            assert!(!allowed(CollectionRole(2), ReportKind::Output, &bytes));
            assert!(!allowed(role, ReportKind::Output, &bytes[..63]));
            bytes[63] = 1;
            assert!(!allowed(role, ReportKind::Output, &bytes));
        }

        let mut haste_group = self::group(0x03F0, 0xFF00, 1, 64);
        haste_group.collections[0].pid = 0x0F98;
        haste_group.collections[0].interface = Some(2);
        let haste_id = haste_group.collections[0].id;
        let haste_sel = select(&haste_group, &catalog).expect("documented haste collection");
        let haste_engine = haste_sel.engine(&haste_group, &catalog).unwrap();
        let haste_role = haste_sel.send_role(haste_id).unwrap();
        let mut haste_bytes = [0; 64];
        haste_bytes[..2].copy_from_slice(&[0x50, 2]);
        assert!(
            write_allowed(
                &*haste_engine,
                haste_role,
                ReportKind::Output,
                &haste_bytes,
                GrantId(1)
            )
            .is_some()
        );
        haste_bytes[..2].copy_from_slice(&[0x52, 1]);
        assert!(
            write_allowed(
                &*haste_engine,
                haste_role,
                ReportKind::Output,
                &haste_bytes,
                GrantId(1)
            )
            .is_none()
        );
    }

    #[test]
    fn hyperx_ngenuity3_allowlists_only_get_reads_and_never_set_writes() {
        use crate::engine::write_allowed;
        use crate::hid::ReportKind;
        use crate::scheduler::GrantId;

        let catalog = Catalog::builtin();
        for pid in [0x06BE, 0x02CC] {
            let mut g = group(0x03F0, 0x01C0, 1, 64);
            g.collections[0].pid = pid;
            let id = g.collections[0].id;
            let selection = select(&g, &catalog).expect("documented collection");
            let engine = selection.engine(&g, &catalog).unwrap();
            let role = selection.send_role(id).unwrap();
            let allowed = |role, kind, bytes: &[u8]| {
                write_allowed(&*engine, role, kind, bytes, GrantId(1)).is_some()
            };

            let mut bytes = [0; 64];
            bytes[..5].copy_from_slice(&[0x0C, 0x02, 0x03, 0x01, 0x00]);
            for opcode in u8::MIN..=u8::MAX {
                bytes[5] = opcode;
                assert_eq!(
                    allowed(role, ReportKind::Output, &bytes),
                    matches!(opcode, 0x02 | 0x06 | 0x48),
                    "{pid:04X}/GET/{opcode:02X}"
                );
            }
            bytes[3] = 0x00;
            for opcode in u8::MIN..=u8::MAX {
                bytes[5] = opcode;
                assert!(
                    !allowed(role, ReportKind::Output, &bytes),
                    "{pid:04X}/SET/{opcode:02X}"
                );
            }
            for opcode in [0x02, 0x06, 0x48] {
                bytes = [0; 64];
                bytes[..6].copy_from_slice(&[0x0C, 0x02, 0x03, 0x01, 0x00, opcode]);
                assert!(!allowed(role, ReportKind::GetFeature, &bytes));
                assert!(!allowed(role, ReportKind::SetFeature, &bytes));
                assert!(!allowed(CollectionRole(2), ReportKind::Output, &bytes));
                assert!(!allowed(role, ReportKind::Output, &bytes[..63]));
                bytes[4] = 1;
                assert!(!allowed(role, ReportKind::Output, &bytes));
                bytes[4] = 0;
                bytes[6] = 1;
                assert!(!allowed(role, ReportKind::Output, &bytes));
            }
        }
    }

    #[test]
    fn sonix_allowlist_is_exactly_report_zero_mailbox_and_battery() {
        use crate::engine::write_allowed;
        use crate::hid::ReportKind;
        use crate::scheduler::GrantId;

        let mut group = group(0x3710, 0xFFFF, 1, 0);
        let collection = &mut group.collections[0];
        collection.pid = 0x5404;
        collection.interface = Some(3);
        collection.feature_len = 65;
        let id = collection.id;
        let catalog = Catalog::builtin();
        let selection = select(&group, &catalog).expect("documented collection");
        let engine = selection.engine(&group, &catalog).unwrap();
        let role = selection.send_role(id).unwrap();
        let allowed = |role, kind, bytes: &[u8]| {
            write_allowed(&*engine, role, kind, bytes, GrantId(1)).is_some()
        };

        assert_eq!(engine.allowed_writes().len(), 2);
        for (kind, prefix) in [
            (ReportKind::GetFeature, [0, 0, 0, 0, 0]),
            (ReportKind::SetFeature, [0, 0, 0x08, 0x81, 1]),
        ] {
            let mut bytes = [0; 65];
            bytes[..5].copy_from_slice(&prefix);
            if kind == ReportKind::SetFeature {
                bytes[63] = 0x8A;
            }
            assert!(allowed(role, kind, &bytes));
            assert!(!allowed(CollectionRole(2), kind, &bytes));
            assert!(!allowed(role, kind, &bytes[..64]));
            assert!(!allowed(role, ReportKind::Output, &bytes));
            for index in 0..bytes.len() {
                bytes[index] ^= 1;
                assert!(!allowed(role, kind, &bytes), "changed byte {index}");
                bytes[index] ^= 1;
            }
        }
        for (cat, reg, sub, checksum) in [
            (8, 1, 1, 10),
            (1, 0x84, 4, 0x89),
            (8, 0x85, 3, 0x90),
            (8, 0x83, 1, 0x8C),
        ] {
            let mut bytes = [0; 65];
            bytes[2..5].copy_from_slice(&[cat, reg, sub]);
            bytes[63] = checksum;
            assert!(!allowed(role, ReportKind::SetFeature, &bytes));
        }
    }

    #[test]
    fn compx17_allowlist_is_exactly_online_and_battery() {
        use crate::engine::write_allowed;
        use crate::hid::ReportKind;
        use crate::scheduler::GrantId;

        let mut group = group(0x3554, 0xFF02, 2, 17);
        let collection = &mut group.collections[0];
        collection.pid = 0xF508;
        collection.interface = Some(1);
        collection.input_len = 17;
        collection.output_len = 17;
        let id = collection.id;
        let catalog = Catalog::builtin();
        let selection = select(&group, &catalog).expect("documented collection");
        let engine = selection.engine(&group, &catalog).unwrap();
        let role = selection.send_role(id).unwrap();
        let allowed = |role, kind, bytes: &[u8]| {
            write_allowed(&*engine, role, kind, bytes, GrantId(1)).is_some()
        };

        assert_eq!(engine.allowed_writes().len(), 2);
        for (cmd, checksum) in [(0x03u8, 0x4Au8), (0x04, 0x49)] {
            let mut bytes = [0u8; 17];
            bytes[0] = 0x08;
            bytes[1] = cmd;
            bytes[16] = checksum;
            assert!(allowed(role, ReportKind::Output, &bytes));
            assert!(!allowed(CollectionRole(2), ReportKind::Output, &bytes));
            assert!(!allowed(role, ReportKind::GetFeature, &bytes));
            assert!(!allowed(role, ReportKind::SetFeature, &bytes));
            assert!(!allowed(role, ReportKind::Output, &bytes[..16]));
            for index in 0..bytes.len() {
                bytes[index] ^= 1;
                assert!(!allowed(role, ReportKind::Output, &bytes), "byte {index}");
                bytes[index] ^= 1;
            }
        }
        for cmd in [0x01u8, 0x02, 0x07, 0x08, 0x09, 0x0F] {
            let mut bytes = [0u8; 17];
            bytes[0] = 0x08;
            bytes[1] = cmd;
            bytes[16] = 0x55u8.wrapping_sub(0x08u8.wrapping_add(cmd));
            assert!(!allowed(role, ReportKind::Output, &bytes));
        }
    }

    #[test]
    fn sony_pulse3d_is_passive_and_inzone_allowlists_only_battery_get() {
        use crate::engine::write_allowed;
        use crate::hid::ReportKind;
        use crate::scheduler::GrantId;

        let catalog = Catalog::builtin();

        let mut pulse = group(0x054C, 0xFF01, 0x0020, 8);
        pulse.collections[0].pid = 0x0D5E;
        pulse.collections[0].interface = Some(3);
        pulse.collections[0].input_len = 8;
        pulse.collections[0].output_len = 0;
        let pulse_sel = select(&pulse, &catalog).expect("pulse 3d collection");
        assert!(pulse_sel.reads(pulse.collections[0].id));
        assert!(!pulse_sel.sends(pulse.collections[0].id));
        assert_eq!(pulse_sel.command_report_id(), None);
        let pulse_engine = pulse_sel.engine(&pulse, &catalog).unwrap();
        assert!(pulse_engine.allowed_writes().is_empty());

        let mut inzone = group(0x054C, 0xFF04, 0x0001, 64);
        inzone.collections[0].pid = 0x0EBF;
        inzone.collections[0].interface = Some(5);
        inzone.collections[0].input_len = 64;
        inzone.collections[0].output_len = 64;
        let id = inzone.collections[0].id;
        let inzone_sel = select(&inzone, &catalog).expect("inzone h5 collection");
        let inzone_engine = inzone_sel.engine(&inzone, &catalog).unwrap();
        let role = inzone_sel.send_role(id).unwrap();
        let allowed = |role, kind, bytes: &[u8]| {
            write_allowed(&*inzone_engine, role, kind, bytes, GrantId(1)).is_some()
        };

        assert_eq!(inzone_engine.allowed_writes().len(), 1);
        let mut get_batt = [0u8; 64];
        get_batt[..14].copy_from_slice(&[
            0x02, 0x0C, 0x01, 0x00, 0xFC, 0x08, 0x96, 0xC3, 0x41, 0x04, 0x01, 0x02, 0x00, 0xA1,
        ]);
        assert!(allowed(role, ReportKind::Output, &get_batt));
        assert!(!allowed(CollectionRole(2), ReportKind::Output, &get_batt));
        assert!(!allowed(role, ReportKind::SetFeature, &get_batt));
        assert!(!allowed(role, ReportKind::GetFeature, &get_batt));
        assert!(!allowed(role, ReportKind::Output, &get_batt[..63]));
        for index in 0..get_batt.len() {
            get_batt[index] ^= 1;
            assert!(
                !allowed(role, ReportKind::Output, &get_batt),
                "byte {index}"
            );
            get_batt[index] ^= 1;
        }
    }

    #[test]
    fn evision1a_allowlist_is_exact_1a_query_only() {
        use crate::engine::write_allowed;
        use crate::hid::ReportKind;
        use crate::scheduler::GrantId;

        let catalog = Catalog::builtin();
        for (pid, expected_prefix) in [
            (0x1028u16, [0x04u8, 0x00, 0x00, 0x1A, 0x06]),
            (0x1012u16, [0x04u8, 0x01, 0x00, 0x1A, 0x00]),
        ] {
            let mut g = group(0x373B, 0xFF1C, 0x0092, 64);
            g.collections[0].pid = pid;
            g.collections[0].input_len = 64;
            g.collections[0].output_len = 64;
            let id = g.collections[0].id;
            let sel = select(&g, &catalog).expect("evision collection");
            let engine = sel.engine(&g, &catalog).unwrap();
            let role = sel.send_role(id).unwrap();
            let allowed = |role, kind, bytes: &[u8]| {
                write_allowed(&*engine, role, kind, bytes, GrantId(1)).is_some()
            };

            assert_eq!(engine.allowed_writes().len(), 1);
            let mut req = [0u8; 64];
            req[..5].copy_from_slice(&expected_prefix);
            assert!(allowed(role, ReportKind::Output, &req));
            assert!(!allowed(CollectionRole(2), ReportKind::Output, &req));
            assert!(!allowed(role, ReportKind::SetFeature, &req));
            assert!(!allowed(role, ReportKind::GetFeature, &req));
            assert!(!allowed(role, ReportKind::Output, &req[..63]));
            for cmd in [0x01u8, 0x02, 0x06, 0x0B, 0x0D] {
                let mut bad = req;
                bad[3] = cmd;
                assert!(!allowed(role, ReportKind::Output, &bad));
            }
        }
    }

    #[test]
    fn steelseries_mouse_allowlist_is_exact_d2_or_92_only() {
        use crate::engine::write_allowed;
        use crate::hid::ReportKind;
        use crate::scheduler::GrantId;

        let catalog = Catalog::builtin();
        for (pid, expected_cmd) in [
            (0x1838u16, 0xD2u8),
            (0x183Au16, 0x92u8),
            (0x1890u16, 0xD2u8),
            (0x1892u16, 0x92u8),
        ] {
            let mut g = group(0x1038, 0xFFC0, 0x0001, 65);
            g.collections[0].pid = pid;
            g.collections[0].interface = Some(3);
            g.collections[0].input_len = 65;
            g.collections[0].output_len = 65;
            let id = g.collections[0].id;
            let sel = select(&g, &catalog).expect("steelseries mouse collection");
            let engine = sel.engine(&g, &catalog).unwrap();
            let role = sel.send_role(id).unwrap();
            let allowed = |role, kind, bytes: &[u8]| {
                write_allowed(&*engine, role, kind, bytes, GrantId(1)).is_some()
            };

            assert_eq!(engine.allowed_writes().len(), 1);
            let mut req = [0u8; 65];
            req[1] = expected_cmd;
            assert!(allowed(role, ReportKind::Output, &req));
            assert!(!allowed(CollectionRole(2), ReportKind::Output, &req));
            assert!(!allowed(role, ReportKind::SetFeature, &req));
            assert!(!allowed(role, ReportKind::GetFeature, &req));
            assert!(!allowed(role, ReportKind::Output, &req[..64]));
            for forbidden in [0x01u8, 0x11, 0x28, 0x29, 0x3B, 0x51, 0x61, 0x68, 0x69] {
                let mut bad = req;
                bad[1] = forbidden;
                assert!(!allowed(role, ReportKind::Output, &bad));
            }
            let other = if expected_cmd == 0xD2 { 0x92 } else { 0xD2 };
            let mut wrong_mode = req;
            wrong_mode[1] = other;
            assert!(!allowed(role, ReportKind::Output, &wrong_mode));
        }
    }

    #[test]
    fn hyperx_legacy_allowlist_is_exact_read_frames_only() {
        use crate::engine::write_allowed;
        use crate::hid::ReportKind;
        use crate::scheduler::GrantId;

        let catalog = Catalog::builtin();

        let mut hp = group(0x03F0, 0xFF90, 0x0303, 52);
        hp.collections[0].pid = 0x0696;
        hp.collections[0].interface = Some(0);
        hp.collections[0].input_len = 20;
        hp.collections[0].output_len = 52;
        let hp_id = hp.collections[0].id;
        let hp_sel = select(&hp, &catalog).expect("hp 06ffbb collection");
        let hp_engine = hp_sel.engine(&hp, &catalog).unwrap();
        let hp_role = hp_sel.send_role(hp_id).unwrap();
        assert_eq!(hp_engine.allowed_writes().len(), 2);
        for cmd in [0x02u8, 0x03] {
            let mut req = [0u8; 52];
            req[0] = 0x06;
            req[1] = 0xFF;
            req[2] = 0xBB;
            req[3] = cmd;
            assert!(
                write_allowed(&*hp_engine, hp_role, ReportKind::Output, &req, GrantId(1)).is_some()
            );
            assert!(
                write_allowed(
                    &*hp_engine,
                    hp_role,
                    ReportKind::SetFeature,
                    &req,
                    GrantId(1)
                )
                .is_none()
            );
        }
        for forbidden in [0x01u8, 0x22] {
            let mut bad = [0u8; 52];
            bad[0] = 0x06;
            bad[1] = 0xFF;
            bad[2] = 0xBB;
            bad[3] = forbidden;
            assert!(
                write_allowed(&*hp_engine, hp_role, ReportKind::Output, &bad, GrantId(1)).is_none()
            );
        }

        let mut dart = group(0x0951, 0xFF00, 0x0001, 65);
        dart.collections[0].pid = 0x16E1;
        dart.collections[0].interface = Some(2);
        dart.collections[0].input_len = 65;
        dart.collections[0].output_len = 65;
        let dart_id = dart.collections[0].id;
        let dart_sel = select(&dart, &catalog).expect("ngenuity2 receiver");
        let dart_engine = dart_sel.engine(&dart, &catalog).unwrap();
        let dart_role = dart_sel.send_role(dart_id).unwrap();
        assert_eq!(dart_engine.allowed_writes().len(), 2);
        for cmd in [0x46u8, 0x51] {
            let mut req = [0u8; 65];
            req[1] = cmd;
            assert!(
                write_allowed(
                    &*dart_engine,
                    dart_role,
                    ReportKind::Output,
                    &req,
                    GrantId(1)
                )
                .is_some()
            );
        }
        for forbidden in [0xD0u8, 0xD1, 0xD2, 0xDE] {
            let mut bad = [0u8; 65];
            bad[1] = forbidden;
            assert!(
                write_allowed(
                    &*dart_engine,
                    dart_role,
                    ReportKind::Output,
                    &bad,
                    GrantId(1)
                )
                .is_none()
            );
        }
    }

    #[test]
    fn corsair_bragi_allowlist_is_hw_mode_get_only() {
        use crate::engine::write_allowed;
        use crate::hid::ReportKind;
        use crate::scheduler::GrantId;

        let catalog = Catalog::builtin();
        for (pid, iface, route) in [
            (0x0A64u16, 3u8, 0x09u8),
            (0x0A62, 3, 0x08),
            (0x0A3D, 3, 0x09),
            (0x2A08, 4, 0x09),
        ] {
            let mut g = group(0x1B1C, 0xFF42, 0x0001, 64);
            g.collections[0].pid = pid;
            g.collections[0].interface = Some(iface);
            g.collections[0].input_len = 64;
            g.collections[0].output_len = 64;
            let id = g.collections[0].id;
            let sel = select(&g, &catalog).expect("corsair bragi collection");
            let engine = sel.engine(&g, &catalog).unwrap();
            let role = sel.send_role(id).unwrap();
            assert_eq!(engine.allowed_writes().len(), 2);
            for prop in [0x0Fu8, 0x10] {
                let mut req = [0u8; 64];
                req[0] = 0x02;
                req[1] = route;
                req[2] = 0x02;
                req[3] = prop;
                assert!(
                    write_allowed(&*engine, role, ReportKind::Output, &req, GrantId(1)).is_some()
                );
                assert!(
                    write_allowed(&*engine, role, ReportKind::SetFeature, &req, GrantId(1))
                        .is_none()
                );
            }
            let mut sw_mode = [0u8; 64];
            sw_mode[..6].copy_from_slice(&[0x02, route, 0x01, 0x03, 0x00, 0x02]);
            assert!(
                write_allowed(&*engine, role, ReportKind::Output, &sw_mode, GrantId(1)).is_none()
            );
            let mut keepalive = [0u8; 64];
            keepalive[..3].copy_from_slice(&[0x02, route, 0x12]);
            assert!(
                write_allowed(&*engine, role, ReportKind::Output, &keepalive, GrantId(1)).is_none()
            );
        }
    }
}
