#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CollectionId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GroupId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CollectionRole(pub u8);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReportKind {
    Output,
    SetFeature,
    GetFeature,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReportOrigin {
    Input,
    FeatureReply,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Collection {
    pub id: CollectionId,
    pub vid: u16,
    pub pid: u16,
    pub usage_page: u16,
    pub usage: u16,

    pub interface: Option<u8>,
    pub input_len: u16,

    pub input_report_05: Option<bool>,
    pub output_len: u16,
    pub feature_len: u16,

    pub product: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HidGroup {
    pub id: GroupId,
    pub collections: Vec<Collection>,
}
