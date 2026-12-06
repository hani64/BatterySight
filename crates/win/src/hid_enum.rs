use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU32, Ordering};

use batterysight_core::hid::{Collection, CollectionId, GroupId, HidGroup};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CM_Get_DevNode_PropertyW,
    CM_Get_Device_Interface_List_SizeW, CM_Get_Device_Interface_ListW,
    CM_Get_Device_Interface_PropertyW, CM_Get_Parent, CM_LOCATE_DEVNODE_NORMAL, CM_Locate_DevNodeW,
    CM_MapCrToWin32Err, CONFIGRET, CR_BUFFER_SMALL, CR_NO_SUCH_VALUE, CR_SUCCESS,
};
use windows::Win32::Devices::HumanInterfaceDevice::{
    GUID_DEVINTERFACE_HID, HIDD_ATTRIBUTES, HIDP_BUTTON_CAPS, HIDP_CAPS, HIDP_STATUS_SUCCESS,
    HIDP_VALUE_CAPS, HidD_FreePreparsedData, HidD_GetAttributes, HidD_GetPreparsedData,
    HidD_GetProductString, HidP_GetButtonCaps, HidP_GetCaps, HidP_GetValueCaps, HidP_Input,
    PHIDP_PREPARSED_DATA,
};
use windows::Win32::Devices::Properties::{
    DEVPKEY_Device_BusReportedDeviceDesc, DEVPKEY_Device_ContainerId, DEVPKEY_Device_InstanceId,
    DEVPROP_TYPE_GUID, DEVPROP_TYPE_STRING, DEVPROPTYPE,
};
use windows::Win32::Foundation::{CloseHandle, ERROR_GEN_FAILURE, HANDLE, WIN32_ERROR};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::core::{GUID, PCWSTR};

static NEXT_COLLECTION_ID: AtomicU32 = AtomicU32::new(1);
static NEXT_GROUP_ID: AtomicU32 = AtomicU32::new(1);

const LIST_ATTEMPTS: usize = 4;

const PRODUCT_LEN: usize = 128;

const INSTANCE_ID_LEN: usize = 201;

pub type ContainerId = [u8; 16];

const SYSTEM_CONTAINER: u128 = 0x0000_0000_0000_0000_FFFF_FFFF_FFFF_FFFF;

pub(crate) fn container_id(guid: &GUID) -> Option<ContainerId> {
    let id = guid.to_u128();
    (id != 0 && id != SYSTEM_CONTAINER).then(|| id.to_be_bytes())
}

pub(crate) fn container_hex(container: &ContainerId) -> String {
    let mut hex = String::with_capacity(2 * container.len());
    for byte in container {
        let _ = write!(hex, "{byte:02X}");
    }
    hex
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HidInterface {
    pub path: Vec<u16>,
    pub collection: Collection,

    pub container: Option<ContainerId>,

    pub(crate) node: Option<u32>,
}

pub fn enumerate() -> Option<Vec<HidInterface>> {
    let list = interface_list()?;
    Some(
        list.split(|&unit| unit == 0)
            .filter(|path| !path.is_empty())
            .filter_map(query)
            .collect(),
    )
}

pub fn physical_key(path: &str) -> String {
    let lower = path.to_lowercase();
    let mut segments = lower.splitn(4, '#');
    let (Some(_), Some(hardware), Some(instance), Some(_)) = (
        segments.next(),
        segments.next(),
        segments.next(),
        segments.next(),
    ) else {
        return String::new();
    };

    let mut key = String::with_capacity(hardware.len() + instance.len() + 1);
    for (index, part) in hardware.split('&').enumerate() {
        if index > 0 {
            if is_collection_part(part) {
                continue;
            }
            key.push('&');
        }
        key.push_str(part);
    }
    key.push('#');
    key.push_str(instance.rsplit_once('&').map_or(instance, |(head, _)| head));
    key
}

#[derive(PartialEq, Eq, Hash)]
enum PhysicalIdentity {
    Container(ContainerId),
    Path(String),
}

pub fn group(interfaces: Vec<HidInterface>) -> Vec<(HidGroup, Vec<HidInterface>)> {
    let missing: HashSet<_> = interfaces
        .iter()
        .filter(|interface| interface.container.is_none())
        .map(vid_pid)
        .collect();
    let mut fallback = HashMap::new();
    for interface in interfaces.iter().filter(|i| missing.contains(&vid_pid(i))) {
        if let Some(container) = interface.container {
            let path = physical_key(&path_string(&interface.path));
            if path.is_empty() {
                continue;
            }
            fallback
                .entry((vid_pid(interface), path))
                .and_modify(|known| {
                    if *known != Some(container) {
                        *known = None;
                    }
                })
                .or_insert(Some(container));
        }
    }
    let mut slots = HashMap::new();
    let mut groups: Vec<(HidGroup, Vec<HidInterface>)> = Vec::new();
    for interface in interfaces {
        let ids = vid_pid(&interface);
        let identity = if let Some(container) = interface.container {
            PhysicalIdentity::Container(container)
        } else {
            let key = (ids, physical_key(&path_string(&interface.path)));
            if let Some(Some(container)) = fallback.get(&key) {
                PhysicalIdentity::Container(*container)
            } else {
                PhysicalIdentity::Path(key.1)
            }
        };
        let key = (ids, identity);
        let slot = *slots.entry(key).or_insert_with(|| {
            let id = GroupId(NEXT_GROUP_ID.fetch_add(1, Ordering::Relaxed));
            let collections = Vec::new();
            groups.push((HidGroup { id, collections }, Vec::new()));
            groups.len() - 1
        });
        let (hid_group, members) = &mut groups[slot];
        hid_group.collections.push(interface.collection.clone());
        members.push(interface);
    }
    groups
}

fn vid_pid(interface: &HidInterface) -> (u16, u16) {
    (interface.collection.vid, interface.collection.pid)
}

fn path_string(path: &[u16]) -> String {
    let end = path
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(path.len());
    String::from_utf16_lossy(&path[..end])
}

fn interface_number(instance: &[u16]) -> Option<u8> {
    let mut components = instance.split(|&unit| unit == u16::from(b'\\'));
    let (bus, hardware, suffix) = (components.next()?, components.next()?, components.next()?);
    if bus.is_empty()
        || suffix.first() == Some(&0)
        || suffix.is_empty()
        || components.next().is_some()
    {
        return None;
    }
    let mut parts = hardware
        .split(|&unit| unit == u16::from(b'&'))
        .filter(|part| {
            part.get(..3).is_some_and(|prefix| {
                prefix.iter().zip(b"mi_").all(|(&unit, expected)| {
                    u8::try_from(unit).is_ok_and(|byte| byte.eq_ignore_ascii_case(expected))
                })
            })
        });
    let [_, _, _, hi, lo] = *parts.next()? else {
        return None;
    };
    if parts.next().is_some() {
        return None;
    }
    let digit = |unit| {
        char::from_u32(u32::from(unit))?
            .to_digit(16)
            .map(|n| n as u8)
    };
    Some(digit(hi)? * 16 + digit(lo)?)
}

fn is_collection_part(part: &str) -> bool {
    part.strip_prefix("col")
        .is_some_and(|digits| digits.len() == 2 && digits.bytes().all(|b| b.is_ascii_hexdigit()))
}

pub(crate) fn interface_list() -> Option<Vec<u16>> {
    for _ in 0..LIST_ATTEMPTS {
        let mut len = 0u32;

        let status = unsafe {
            CM_Get_Device_Interface_List_SizeW(
                &mut len,
                &GUID_DEVINTERFACE_HID,
                PCWSTR::null(),
                CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
            )
        };
        if status != CR_SUCCESS {
            return None;
        }
        let mut buffer = vec![0u16; len as usize];

        let status = unsafe {
            CM_Get_Device_Interface_ListW(
                &GUID_DEVINTERFACE_HID,
                PCWSTR::null(),
                &mut buffer,
                CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
            )
        };
        if status == CR_SUCCESS {
            return Some(buffer);
        }
        if status != CR_BUFFER_SMALL {
            return None;
        }
    }
    None
}

fn open_for_query(path: &[u16]) -> Option<OwnedHandle> {
    let handle = unsafe {
        CreateFileW(
            PCWSTR(path.as_ptr()),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
    }
    .ok()?;
    Some(OwnedHandle(handle))
}

fn query(path: &[u16]) -> Option<HidInterface> {
    let mut wide = Vec::with_capacity(path.len() + 1);
    wide.extend_from_slice(path);
    wide.push(0);
    let handle = open_for_query(&wide)?;

    let mut attributes = HIDD_ATTRIBUTES {
        Size: size_of::<HIDD_ATTRIBUTES>() as u32,
        ..Default::default()
    };

    if !unsafe { HidD_GetAttributes(handle.0, &mut attributes) } {
        return None;
    }

    let mut preparsed = PHIDP_PREPARSED_DATA::default();

    if !unsafe { HidD_GetPreparsedData(handle.0, &mut preparsed) } {
        return None;
    }
    let preparsed = PreparsedData(preparsed);
    let mut caps = HIDP_CAPS::default();

    if unsafe { HidP_GetCaps(preparsed.0, &mut caps) } != HIDP_STATUS_SUCCESS {
        return None;
    }

    let instance = instance_id(&wide);
    let interface = instance.as_ref().and_then(|id| interface_number(id));

    let input_report_05 = if attributes.VendorID == 0x3710
        && matches!(attributes.ProductID, 0x5402 | 0x5403)
        && interface == Some(1)
        && caps.UsagePage >= 0xFF00
        && caps.InputReportByteLength >= 5
    {
        declares_input_05(preparsed.0, &caps)
    } else {
        None
    };
    let node = instance.as_ref().and_then(locate_node);
    let container = node.and_then(|node| node_container(node).ok().flatten());
    Some(HidInterface {
        path: wide,
        collection: Collection {
            id: CollectionId(NEXT_COLLECTION_ID.fetch_add(1, Ordering::Relaxed)),
            vid: attributes.VendorID,
            pid: attributes.ProductID,
            usage_page: caps.UsagePage,
            usage: caps.Usage,
            interface,
            input_len: caps.InputReportByteLength,
            input_report_05,
            output_len: caps.OutputReportByteLength,
            feature_len: caps.FeatureReportByteLength,
            product: String::new(),
        },
        container,
        node,
    })
}

fn declares_input_05(preparsed: PHIDP_PREPARSED_DATA, caps: &HIDP_CAPS) -> Option<bool> {
    let mut count = caps.NumberInputValueCaps;
    if count != 0 {
        let mut values = vec![HIDP_VALUE_CAPS::default(); usize::from(count)];

        let status =
            unsafe { HidP_GetValueCaps(HidP_Input, values.as_mut_ptr(), &mut count, preparsed) };
        if status != HIDP_STATUS_SUCCESS {
            return None;
        }
        if values
            .get(..usize::from(count))?
            .iter()
            .any(|cap| cap.ReportID == 5)
        {
            return Some(true);
        }
    }
    let mut count = caps.NumberInputButtonCaps;
    if count == 0 {
        return Some(false);
    }
    let mut buttons = vec![HIDP_BUTTON_CAPS::default(); usize::from(count)];

    let status =
        unsafe { HidP_GetButtonCaps(HidP_Input, buttons.as_mut_ptr(), &mut count, preparsed) };
    if status != HIDP_STATUS_SUCCESS {
        return None;
    }
    Some(
        buttons
            .get(..usize::from(count))?
            .iter()
            .any(|cap| cap.ReportID == 5),
    )
}

fn instance_id(path: &[u16]) -> Option<[u16; INSTANCE_ID_LEN]> {
    let mut instance = [0u16; INSTANCE_ID_LEN];
    let mut kind = DEVPROPTYPE::default();

    let mut size = (size_of_val(&instance) - size_of::<u16>()) as u32;

    let status = unsafe {
        CM_Get_Device_Interface_PropertyW(
            PCWSTR(path.as_ptr()),
            &DEVPKEY_Device_InstanceId,
            &mut kind,
            Some(instance.as_mut_ptr().cast()),
            &mut size,
            0,
        )
    };
    if status != CR_SUCCESS || kind != DEVPROP_TYPE_STRING {
        return None;
    }
    Some(instance)
}

fn locate_node(instance: &[u16; INSTANCE_ID_LEN]) -> Option<u32> {
    let mut node = 0u32;

    let status = unsafe {
        CM_Locate_DevNodeW(
            &mut node,
            PCWSTR(instance.as_ptr()),
            CM_LOCATE_DEVNODE_NORMAL,
        )
    };
    (status == CR_SUCCESS).then_some(node)
}

pub(crate) fn interface_node(path: &[u16]) -> Option<u32> {
    locate_node(&instance_id(path)?)
}

pub(crate) fn node_container(node: u32) -> windows::core::Result<Option<ContainerId>> {
    let mut kind = DEVPROPTYPE::default();
    let mut guid = GUID::zeroed();
    let mut size = size_of::<GUID>() as u32;

    let status = unsafe {
        CM_Get_DevNode_PropertyW(
            node,
            &DEVPKEY_Device_ContainerId,
            &mut kind,
            Some((&raw mut guid).cast()),
            &mut size,
            0,
        )
    };
    if matches!(status, CR_NO_SUCH_VALUE | CR_BUFFER_SMALL) {
        return Ok(None);
    }
    cm_result(status)?;
    Ok(
        (kind == DEVPROP_TYPE_GUID && size as usize == size_of::<GUID>())
            .then(|| container_id(&guid))
            .flatten(),
    )
}

pub(crate) fn cm_result(status: CONFIGRET) -> windows::core::Result<()> {
    if status == CR_SUCCESS {
        return Ok(());
    }

    WIN32_ERROR(unsafe { CM_MapCrToWin32Err(status, ERROR_GEN_FAILURE.0) }).ok()
}

pub(crate) fn cached_product_name(interface: &HidInterface) -> Option<String> {
    let mut node = interface.node?;
    loop {
        let mut name = [0u16; PRODUCT_LEN];
        let mut size = size_of_val(&name) as u32;
        let mut kind = DEVPROPTYPE::default();

        let status = unsafe {
            CM_Get_DevNode_PropertyW(
                node,
                &DEVPKEY_Device_BusReportedDeviceDesc,
                &mut kind,
                Some(name.as_mut_ptr().cast()),
                &mut size,
                0,
            )
        };
        if status == CR_SUCCESS && kind == DEVPROP_TYPE_STRING && name[0] != 0 {
            return Some(path_string(&name));
        }
        let id = interface.container?;
        let mut parent = 0;

        if unsafe { CM_Get_Parent(&mut parent, node, 0) } != CR_SUCCESS
            || node_container(parent).ok().flatten() != Some(id)
        {
            return None;
        }
        node = parent;
    }
}

pub fn product_string(path: &[u16]) -> String {
    let terminated;
    let path = if path.last() == Some(&0) {
        path
    } else {
        terminated = [path, &[0]].concat();
        &terminated
    };
    let Some(handle) = open_for_query(path) else {
        return String::new();
    };
    let mut buffer = [0u16; PRODUCT_LEN];

    let ok = unsafe {
        HidD_GetProductString(
            handle.0,
            buffer.as_mut_ptr().cast(),
            size_of_val(&buffer) as u32,
        )
    };
    if ok {
        path_string(&buffer)
    } else {
        String::new()
    }
}

pub(crate) struct OwnedHandle(pub(crate) HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

struct PreparsedData(PHIDP_PREPARSED_DATA);

impl Drop for PreparsedData {
    fn drop(&mut self) {
        let _ = unsafe { HidD_FreePreparsedData(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use batterysight_core::hid::CollectionId;

    const C547_COL01: &str = r"\\?\hid#vid_046d&pid_c547&mi_02&col01#8&2a2b3c4d&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}";
    const C547_COL02: &str = r"\\?\hid#vid_046d&pid_c547&mi_02&col02#8&2a2b3c4d&0&0001#{4d1e55b2-f16f-11cf-88cb-001111000030}";
    const C547_OTHER: &str = r"\\?\hid#vid_046d&pid_c547&mi_02&col01#8&5e6f7a8b&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}";
    const ABA: &str =
        r"\\?\hid#vid_046d&pid_0aba&mi_03#7&1a2b3c4d&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}";

    fn iface(path: &str, vid: u16, pid: u16, usage: u16) -> HidInterface {
        let mut wide: Vec<u16> = path.encode_utf16().collect();
        wide.push(0);
        HidInterface {
            path: wide,
            collection: Collection {
                id: CollectionId(u32::from(usage)),
                vid,
                pid,
                usage_page: 0xFF00,
                usage,
                interface: None,
                input_len: 7,
                input_report_05: None,
                output_len: 7,
                feature_len: 0,
                product: String::new(),
            },
            container: None,
            node: None,
        }
    }

    fn usages(list: &[HidInterface]) -> Vec<u16> {
        list.iter().map(|i| i.collection.usage).collect()
    }

    #[test]
    fn interface_number_uses_only_a_complete_hex_instance_component() {
        for (instance, expected) in [
            (r"hId\VID_1234&PID_5678&Mi_03&COL01\opaque", Some(3)),
            (r"USB\VID_1234&PID_5678&mi_aF\opaque", Some(0xAF)),
            (r"HID\VID_1234&PID_5678\opaque&MI_03", None),
            (r"MI_03\VID_1234&PID_5678\opaque", None),
            (r"HID\VID_1234&PID_5678&XMI_03\opaque", None),
            (r"HID\VID_1234&PID_5678&MI_3\opaque", None),
            (r"HID\VID_1234&PID_5678&MI_003\opaque", None),
            (r"HID\VID_1234&PID_5678&MI_0Z\opaque", None),
            (r"HID\VID_1234&PID_5678&MI_+3\opaque", None),
            (r"HID\VID_1234&PID_5678&MI_03&MI_04\opaque", None),
            (r"HID\VID_1234&PID_5678\opaque", None),
            (r"HID\VID_1234&PID_5678&MI_03", None),
        ] {
            let wide: Vec<_> = instance.encode_utf16().chain([0]).collect();
            assert_eq!(interface_number(&wide), expected, "{instance}");
        }
    }

    #[test]
    fn null_container_is_no_container() {
        assert_eq!(container_id(&GUID::zeroed()), None);
    }

    #[test]
    fn physical_key_strips_col_and_instance_suffix() {
        let expected = "vid_046d&pid_c547&mi_02#8&2a2b3c4d&0";
        assert_eq!(physical_key(C547_COL01), expected);
        assert_eq!(physical_key(C547_COL02), expected);
    }

    #[test]
    fn physical_key_strips_hex_collection_suffix() {
        let col0a = C547_COL01.replace("&col01", "&col0a");
        assert_eq!(physical_key(&col0a), physical_key(C547_COL01));
    }

    #[test]
    fn physical_key_odd_shape_is_empty() {
        assert_eq!(physical_key("abc"), "");
        assert_eq!(
            physical_key(r"\\?\hid#vid_046d&pid_c547#8&2a2b3c4d&0&0000"),
            ""
        );
    }

    #[test]
    fn physical_key_lowercases() {
        let upper = r"\\?\HID#VID_046D&PID_C547&MI_02&Col01#8&2A2B3C4D&0&0000#{4D1E55B2-F16F-11CF-88CB-001111000030}";
        assert_eq!(physical_key(upper), "vid_046d&pid_c547&mi_02#8&2a2b3c4d&0");
    }

    #[test]
    fn physical_key_keeps_instance_without_ampersand() {
        assert_eq!(
            physical_key(r"\\?\hid#vid_1&pid_2#abc#{x}"),
            "vid_1&pid_2#abc"
        );
    }

    #[test]
    fn physical_key_does_not_strip_non_collection_parts() {
        assert_eq!(
            physical_key(r"\\?\hid#vid_1&pid_2&color#a&b#{x}"),
            "vid_1&pid_2&color#a"
        );
    }

    #[test]
    fn group_merges_collections_of_one_physical_device() {
        let groups = group(vec![
            iface(C547_COL01, 0x046D, 0xC547, 1),
            iface(ABA, 0x046D, 0x0ABA, 3),
            iface(C547_COL02, 0x046D, 0xC547, 2),
        ]);
        assert_eq!(groups.len(), 2);
        assert_eq!(usages(&groups[0].1), [1, 2]);
        assert_eq!(usages(&groups[1].1), [3]);
        for (hid_group, members) in &groups {
            let collections: Vec<Collection> =
                members.iter().map(|i| i.collection.clone()).collect();
            assert_eq!(hid_group.collections, collections);
        }
        assert_ne!(groups[0].0.id, groups[1].0.id);
    }

    #[test]
    fn group_splits_identical_receivers_by_physical_key() {
        let groups = group(vec![
            iface(C547_COL01, 0x046D, 0xC547, 1),
            iface(C547_OTHER, 0x046D, 0xC547, 2),
        ]);
        assert_eq!(groups.len(), 2);
        assert_eq!(usages(&groups[0].1), [1]);
        assert_eq!(usages(&groups[1].1), [2]);
    }

    #[test]
    fn group_merges_distinct_interfaces_in_the_same_container() {
        let mut rx = iface(C547_COL01, 0x046D, 0xC547, 1);
        let mut tx = iface(&C547_OTHER.replace("mi_02", "mi_03"), 0x046D, 0xC547, 2);
        rx.container = Some([1; 16]);
        tx.container = rx.container;
        rx.collection.interface = Some(2);
        tx.collection.interface = Some(3);
        let groups = group(vec![rx, tx]);
        assert_eq!(groups.len(), 1);
        assert_eq!(usages(&groups[0].1), [1, 2]);
        assert_eq!(groups[0].0.collections[0].interface, Some(2));
        assert_eq!(groups[0].0.collections[1].interface, Some(3));
    }

    #[test]
    fn group_never_merges_distinct_known_containers_with_the_same_fallback_key() {
        let mut first = iface(C547_COL01, 0x046D, 0xC547, 1);
        let mut second = iface(C547_COL02, 0x046D, 0xC547, 2);
        first.container = Some([1; 16]);
        second.container = Some([2; 16]);
        let groups = group(vec![first, second]);
        assert_eq!(groups.len(), 2);
        assert_eq!(usages(&groups[0].1), [1]);
        assert_eq!(usages(&groups[1].1), [2]);
    }

    #[test]
    fn group_joins_a_missing_container_to_the_unique_known_path_sibling() {
        let mut known = iface(C547_COL01, 0x046D, 0xC547, 1);
        let unknown = iface(C547_COL02, 0x046D, 0xC547, 2);
        known.container = Some([1; 16]);
        for interfaces in [vec![known.clone(), unknown.clone()], vec![unknown, known]] {
            let expected = usages(&interfaces);
            let groups = group(interfaces);
            assert_eq!(groups.len(), 1);
            assert_eq!(usages(&groups[0].1), expected);
        }
    }

    #[test]
    fn group_leaves_a_missing_container_separate_when_known_siblings_conflict() {
        let mut first = iface(C547_COL01, 0x046D, 0xC547, 1);
        let mut second = iface(C547_COL02, 0x046D, 0xC547, 2);
        let missing_path = C547_COL02.replace("col02", "col03").replace("0001", "0002");
        let missing = iface(&missing_path, 0x046D, 0xC547, 3);
        first.container = Some([1; 16]);
        second.container = Some([2; 16]);
        for interfaces in [
            vec![missing.clone(), first.clone(), second.clone()],
            vec![second, missing, first],
        ] {
            let expected = usages(&interfaces);
            let groups = group(interfaces);
            assert_eq!(groups.len(), 3);
            for ((_, members), usage) in groups.iter().zip(expected) {
                assert_eq!(usages(members), [usage]);
            }
        }
    }

    #[test]
    fn group_does_not_attach_empty_path_keys_to_known_containers() {
        let mut known = iface("odd-a", 0x1234, 0x5678, 1);
        let unknown = iface("odd-b", 0x1234, 0x5678, 2);
        known.container = Some([1; 16]);
        let groups = group(vec![known, unknown]);
        assert_eq!(groups.len(), 2);
    }

    #[test]
    fn group_splits_same_key_with_different_ids() {
        let groups = group(vec![
            iface(C547_COL01, 0x046D, 0xC547, 1),
            iface(C547_COL02, 0x046D, 0xC548, 2),
        ]);
        assert_eq!(groups.len(), 2);
    }

    #[test]
    fn group_with_empty_key_groups_by_vid_pid() {
        let groups = group(vec![
            iface("odd-a", 0x1234, 0x0001, 1),
            iface("odd-b", 0x1234, 0x0002, 2),
            iface("odd-c", 0x1234, 0x0001, 3),
        ]);
        assert_eq!(groups.len(), 2);
        assert_eq!(usages(&groups[0].1), [1, 3]);
        assert_eq!(usages(&groups[1].1), [2]);
    }

    #[test]
    fn group_of_nothing_is_empty() {
        assert!(group(Vec::new()).is_empty());
    }

    #[test]
    fn container_id_keeps_the_guid_text_order() {
        let guid = GUID::from_u128(0x0011_2233_4455_6677_8899_AABB_CCDD_EEFF);
        let id = container_id(&guid).unwrap();
        assert_eq!(id[0], 0x00);
        assert_eq!(id[15], 0xFF);
        assert_eq!(container_hex(&id), "00112233445566778899AABBCCDDEEFF");
    }

    #[test]
    fn system_container_is_no_container() {
        let system = GUID::from_u128(0x0000_0000_0000_0000_FFFF_FFFF_FFFF_FFFF);
        assert_eq!(container_id(&system), None);
    }

    #[test]
    #[ignore = "reads the HID devices of this machine"]
    fn print_enumeration() {
        for (hid_group, members) in group(enumerate().expect("enumeration failed")) {
            for member in &members {
                let c = &member.collection;
                println!(
                    "group {:>3}  {:04X}:{:04X}  {:04X}:{:04X}  in {:>3} out {:>3} feat {:>3}  {:?}  {}  container {}",
                    hid_group.id.0,
                    c.vid,
                    c.pid,
                    c.usage_page,
                    c.usage,
                    c.input_len,
                    c.output_len,
                    c.feature_len,
                    product_string(&member.path),
                    physical_key(&path_string(&member.path)),
                    member.container.as_ref().map_or("-".into(), container_hex),
                );
            }
        }
    }
}
