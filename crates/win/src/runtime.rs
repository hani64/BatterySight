use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::convert::Infallible;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use batterysight_core::catalog::{Catalog, EngineKind};
use batterysight_core::engines::Selection;
use batterysight_core::hid::{CollectionId, GroupId, HidGroup, ReportKind, ReportOrigin};
use batterysight_core::hub::{Hub, HubInput, HubOutput};
use batterysight_core::model::{DeviceKey, DeviceState, Presence};
use batterysight_core::scheduler::Policy;
use batterysight_core::time::Ms;
use windows::Win32::Foundation::E_UNEXPECTED;

use crate::audio::{self, Mta};
use crate::hid_enum::{self, ContainerId, HidInterface};
use crate::notify::{
    RadioNotify, register_bluetooth_interfaces, register_hid_notifications, watch_local_radios,
};
use crate::power::register_power;
use crate::reactor::{FeatureFailure, OsEvent, Poster, Reactor, clock_ms as now_ms};
use crate::system::handover::Handover;
use crate::system::{bluetooth, xbox};
use crate::trace::{Direction, Trace};

const STOP_TIMEOUT: Duration = Duration::from_secs(2);

pub struct Snapshot(pub Arc<Mutex<Vec<DeviceState>>>);

pub struct RuntimeHandle {
    pub snapshot: Snapshot,
    poster: Poster,
    commands: Sender<Command>,

    finished: Receiver<Infallible>,
    thread: Option<JoinHandle<()>>,
}

enum Command {
    RefreshNow,
    SetIntervals(HashMap<DeviceKey, Ms>),
    Stop,
}

impl RuntimeHandle {
    pub fn refresh_now(&self) {
        self.command(Command::RefreshNow);
    }

    pub fn set_intervals(&self, gaps: HashMap<DeviceKey, Ms>) {
        self.command(Command::SetIntervals(gaps));
    }

    pub fn stop(mut self) {
        self.command(Command::Stop);
        if self.finished.recv_timeout(STOP_TIMEOUT) == Err(RecvTimeoutError::Disconnected)
            && let Some(thread) = self.thread.take()
        {
            let _ = thread.join();
        }
    }

    fn command(&self, command: Command) {
        if self.commands.send(command).is_ok() {
            self.poster.post(OsEvent::Wake);
        }
    }
}

impl Drop for RuntimeHandle {
    fn drop(&mut self) {
        self.command(Command::Stop);
    }
}

pub fn start(on_change: Box<dyn Fn() + Send>) -> windows::core::Result<RuntimeHandle> {
    let states = Arc::new(Mutex::new(Vec::new()));
    let shared = Arc::clone(&states);
    let (commands, received) = mpsc::channel();
    let (finished_tx, finished) = mpsc::channel::<Infallible>();
    let (ready_tx, ready) = mpsc::sync_channel(1);
    let thread = thread::Builder::new()
        .name("batterysight-device".into())
        .spawn(move || {
            device_thread(&ready_tx, &received, shared, on_change);
            drop(finished_tx);
        })?;
    let poster = ready
        .recv()
        .map_err(|_| windows::core::Error::from_hresult(E_UNEXPECTED))??;
    Ok(RuntimeHandle {
        snapshot: Snapshot(states),
        poster,
        commands,
        finished,
        thread: Some(thread),
    })
}

fn device_thread(
    ready: &SyncSender<windows::core::Result<Poster>>,
    commands: &Receiver<Command>,
    states: Arc<Mutex<Vec<DeviceState>>>,
    on_change: Box<dyn Fn() + Send>,
) {
    let _mta = match Mta::enter() {
        Ok(mta) => mta,
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    let setup = Reactor::new().and_then(|reactor| {
        let notify = register_hid_notifications(reactor.poster())?;
        let power = register_power(reactor.poster())?;
        Ok((reactor, notify, power))
    });
    let (reactor, _notify, _power) = match setup {
        Ok(setup) => setup,
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    let _ = ready.send(Ok(reactor.poster()));
    let _bluetooth_interfaces = register_bluetooth_interfaces(&reactor.poster());
    let radios = watch_local_radios(&reactor.poster());

    let _controllers = xbox::Watch::start(&reactor.poster()).ok();

    let _audio = audio::start(reactor.poster())
        .inspect_err(|_| {
            reactor
                .poster()
                .post(OsEvent::AudioUnavailable { stage: "thread" });
        })
        .ok();
    Device {
        hub: Hub::new(Catalog::builtin(), Policy::default()),
        radios,
        reactor,
        groups: Vec::new(),
        replacements: BTreeSet::new(),
        products: HashMap::new(),
        guard: ReadFailureGuard::default(),
        release_at: None,
        held: BTreeMap::new(),
        audio: AudioActivity::default(),
        bluetooth: bluetooth::Source::default(),
        xbox: xbox::Source::default(),
        handover: Handover::default(),
        hid_containers: BTreeMap::new(),
        trace: Trace::open(),
        states,
        on_change,
    }
    .run(commands);
}

type PathSet = BTreeSet<String>;

#[derive(PartialEq, Eq)]
struct SelectionSignature {
    kind: EngineKind,
    direct: Option<usize>,
    report_id: Option<u8>,

    roles: Vec<PathWidths>,
}

#[derive(PartialEq, Eq)]
struct PathWidths {
    receive: Option<u16>,

    send: Option<(u16, u16)>,
}

struct PendingArrival {
    group: HidGroup,
    members: Vec<HidInterface>,
    selection: Selection,
    signature: SelectionSignature,
}

struct ScannedGroup {
    paths: PathSet,
    pending: Option<PendingArrival>,
}

struct Opened {
    id: GroupId,
    paths: PathSet,
    signature: SelectionSignature,

    collections: Vec<CollectionId>,

    container: Option<ContainerId>,
}

struct Device {
    hub: Hub,
    radios: Vec<RadioNotify>,
    reactor: Reactor,
    groups: Vec<Opened>,

    replacements: BTreeSet<PathSet>,

    products: HashMap<String, String>,

    guard: ReadFailureGuard,

    release_at: Option<Ms>,

    held: BTreeMap<PathSet, Ms>,
    audio: AudioActivity,
    bluetooth: bluetooth::Source,
    xbox: xbox::Source,

    handover: Handover,

    hid_containers: BTreeMap<DeviceKey, ContainerId>,
    trace: Option<Trace>,
    states: Arc<Mutex<Vec<DeviceState>>>,
    on_change: Box<dyn Fn() + Send>,
}

#[derive(Default)]
struct AudioActivity {
    active: BTreeSet<ContainerId>,

    silent: HashMap<ContainerId, Silence>,
}

struct Silence {
    until: Ms,

    wait: Ms,
}

impl AudioActivity {
    fn set(&mut self, container: ContainerId, active: bool) {
        if active {
            self.active.insert(container);
        } else {
            self.active.remove(&container);
            self.silent.remove(&container);
        }
    }

    fn silent_at(&mut self, container: ContainerId, now: Ms) {
        let wait = self
            .silent
            .get(&container)
            .map_or(SILENT_RECHECK_MS, |silence| {
                silence.wait.saturating_mul(2).min(SILENT_RECHECK_MAX_MS)
            });
        let until = now.saturating_add(wait);
        self.silent.insert(container, Silence { until, wait });
    }
}

impl Device {
    fn run(mut self, commands: &Receiver<Command>) {
        self.rescan();
        self.bluetooth.request(now_ms(), false);
        self.xbox.request();
        loop {
            let now = now_ms();
            if self
                .hub
                .next_deadline()
                .is_some_and(|deadline| now >= deadline)
            {
                self.feed(HubInput::Tick, now);
            }
            if self.release_due(now) {
                self.rescan();
            }
            if self.activity_deadline().is_some_and(|at| now >= at) {
                self.check_activity(now, audio::peak);
            }
            if self.bluetooth.take_due(now) {
                self.rescan_bluetooth();
            }
            if self.xbox.take_due(now) {
                self.poll_xbox();
            }

            let events = self.reactor.wait(self.deadline(), now_ms());
            let mut rescan = false;
            for event in events {
                rescan |= self.on_event(event);
            }
            if rescan {
                self.rescan();
            }
            loop {
                match commands.try_recv() {
                    Ok(Command::RefreshNow) => {
                        self.guard.clear();
                        self.rescan();
                        self.rearm_bluetooth();
                        self.xbox.hid_changed();
                        self.feed(HubInput::RefreshNow, now_ms());
                    }
                    Ok(Command::SetIntervals(gaps)) => {
                        self.feed(HubInput::SetIntervals(gaps), now_ms());
                    }
                    Ok(Command::Stop) | Err(TryRecvError::Disconnected) => return,
                    Err(TryRecvError::Empty) => break,
                }
            }
        }
    }

    fn on_event(&mut self, event: OsEvent) -> bool {
        match event {
            OsEvent::Report { collection, bytes } => {
                if let Some(trace) = &mut self.trace {
                    trace.record(Direction::In, collection, &bytes);
                }
                if let Some(group) = self
                    .groups
                    .iter()
                    .find(|group| group.collections.contains(&collection))
                {
                    self.guard.on_report(&group.paths);
                }
                self.feed(
                    HubInput::Report {
                        collection,
                        origin: ReportOrigin::Input,
                        bytes,
                    },
                    now_ms(),
                );
                false
            }
            OsEvent::FeatureReply {
                collection,
                bytes,
                deadline,
            } => {
                let now = now_ms();
                if now >= deadline {
                    if let Some(trace) = &mut self.trace {
                        trace.feature_failed(
                            collection,
                            ReportKind::GetFeature,
                            FeatureFailure::TimedOut,
                        );
                    }
                    return false;
                }
                if let Some(trace) = &mut self.trace {
                    trace.record(Direction::FeatureReply, collection, &bytes);
                }
                self.feed(
                    HubInput::Report {
                        collection,
                        origin: ReportOrigin::FeatureReply,
                        bytes,
                    },
                    now,
                );
                false
            }
            OsEvent::FeatureSetComplete {
                collection,
                id,
                deadline,
            } => {
                let now = now_ms();
                if now < deadline {
                    self.feed(HubInput::FeatureSetComplete { collection, id }, now);
                }
                false
            }
            OsEvent::FeatureFailed {
                collection,
                kind,
                reason,
            } => {
                if let Some(trace) = &mut self.trace {
                    trace.feature_failed(collection, kind, reason);
                }
                false
            }
            OsEvent::ReadFailed { collection } => {
                let failed = self
                    .groups
                    .iter()
                    .position(|group| group.collections.contains(&collection));
                failed.is_some_and(|index| {
                    let gone = self.remove(index);
                    self.guard.on_failure(gone.paths, now_ms()) == AfterFailure::Reopen
                })
            }
            OsEvent::InterfaceRemoved { path } => {
                self.bluetooth.request(now_ms(), false);
                self.xbox.hid_changed();
                let path = path_key(&path);
                let awaiting = self.replacements.len();
                self.replacements.retain(|paths| !paths.contains(&path));
                let cancelled = self.replacements.len() != awaiting;
                let removed = self
                    .groups
                    .iter()
                    .position(|group| group.paths.contains(&path));
                removed.is_some_and(|index| {
                    let gone = self.remove(index);
                    self.guard.on_removed(gone.paths, now_ms());
                    true
                }) || cancelled
            }
            OsEvent::InterfaceArrived => {
                self.bluetooth.request(now_ms(), true);
                self.xbox.hid_changed();
                self.guard.on_arrival(now_ms());
                true
            }
            OsEvent::BluetoothInterface { radio, arrived } => {
                if radio {
                    self.rearm_bluetooth();
                }
                self.bluetooth.request(now_ms(), arrived);
                false
            }
            OsEvent::BluetoothLink { connected } => {
                self.bluetooth.request(now_ms(), connected);
                false
            }
            OsEvent::Resume => {
                self.guard.clear();
                self.rescan();
                self.rearm_bluetooth();
                self.xbox.hid_changed();
                self.feed(HubInput::Resume, now_ms());
                false
            }
            OsEvent::AudioActive { container, active } => {
                if let Some(trace) = &mut self.trace {
                    trace.audio(&container, active);
                }
                self.audio.set(container, active);
                false
            }
            OsEvent::AudioUnavailable { stage } => {
                if let Some(trace) = &mut self.trace {
                    trace.audio_unavailable(stage);
                }
                false
            }
            OsEvent::GameControllers => {
                self.xbox.hid_changed();
                false
            }
            OsEvent::WriteFailed { .. } | OsEvent::Wake => false,
        }
    }

    fn rescan(&mut self) {
        self.apply_scan(hid_enum::enumerate(), now_ms());
    }

    fn rearm_bluetooth(&mut self) {
        self.radios = watch_local_radios(&self.reactor.poster());
        self.bluetooth.request(now_ms(), false);
    }

    fn rescan_bluetooth(&mut self) {
        let scanned = bluetooth::scan_with_status();
        let now = now_ms();
        let inputs = self.bluetooth.reconcile_scan(scanned, now, &self.hub);
        self.apply_system(inputs, now);
    }

    #[cfg(test)]
    fn apply_bluetooth_scan(
        &mut self,
        scanned: windows::core::Result<Vec<bluetooth::Observation>>,
        now: Ms,
    ) {
        let inputs = self.bluetooth.reconcile(scanned, now, &self.hub);
        self.apply_system(inputs, now);
    }

    fn poll_xbox(&mut self) {
        let polled = self.xbox.poll(hid_enum::interface_list);
        let now = now_ms();
        let inputs = self.xbox.reconcile(polled, xbox::read_xinput, now);
        self.apply_system(inputs, now);
    }

    fn apply_system(&mut self, inputs: Vec<HubInput>, now: Ms) {
        let mut changed = false;
        for input in inputs {
            changed |= self
                .hub
                .handle(input, now)
                .contains(&HubOutput::StateChanged);
        }
        if changed {
            self.publish();
        }
    }

    fn deadline(&self) -> Option<Ms> {
        [
            self.hub.next_deadline(),
            self.release_at,
            self.activity_deadline(),
            self.bluetooth.deadline(),
            self.xbox.deadline(),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    fn release_due(&mut self, now: Ms) -> bool {
        let due = self.release_at.is_some_and(|at| now >= at);
        if due {
            self.release_at = None;
        }
        due
    }

    fn activity_candidates(&self) -> Vec<(ContainerId, DeviceKey, Ms)> {
        let mut candidates = Vec::new();
        if self.audio.active.is_empty() {
            return candidates;
        }
        for group in &self.groups {
            let Some(container) = group.container else {
                continue;
            };
            if !self.audio.active.contains(&container) {
                continue;
            }
            for key in self.hub.keys_of(group.id) {
                if let Some(ready) = self.hub.audio_ready_at(&key) {
                    candidates.push((container, key, ready));
                }
            }
        }
        candidates
    }

    fn activity_check_at(&self, container: &ContainerId, ready: Ms) -> Ms {
        let silent_until = self
            .audio
            .silent
            .get(container)
            .map(|silence| silence.until);
        ready.max(silent_until.unwrap_or(0))
    }

    fn activity_deadline(&self) -> Option<Ms> {
        self.activity_candidates()
            .iter()
            .map(|(container, _, ready)| self.activity_check_at(container, *ready))
            .min()
    }

    fn check_activity(&mut self, now: Ms, peak: impl Fn(&ContainerId) -> Option<f32>) {
        let due: Vec<(ContainerId, DeviceKey)> = self
            .activity_candidates()
            .into_iter()
            .filter(|(container, _, ready)| now >= self.activity_check_at(container, *ready))
            .map(|(container, key, _)| (container, key))
            .collect();
        let mut containers: Vec<ContainerId> =
            due.iter().map(|(container, _)| *container).collect();
        containers.sort_unstable();
        containers.dedup();
        for container in containers {
            let level = peak(&container);
            if audible(level) {
                self.audio.silent.remove(&container);
            } else {
                self.audio.silent_at(container, now);
            }
            for (_, key) in due.iter().filter(|(of, _)| *of == container) {
                let ready = self.hub.audio_ready_at(key);
                if activity_due(ready, now, self.audio.active.contains(&container), level) {
                    self.feed(HubInput::Activity(key.clone()), now);
                }
            }
        }
    }

    fn apply_scan(&mut self, scanned: Option<Vec<HidInterface>>, now: Ms) {
        self.apply_scan_with(scanned, now, hid_enum::cached_product_name);
    }

    fn apply_scan_with(
        &mut self,
        scanned: Option<Vec<HidInterface>>,
        now: Ms,
        mut cached_name: impl FnMut(&HidInterface) -> Option<String>,
    ) {
        let Some(scanned) = scanned else {
            return;
        };
        let mut scanned: Vec<_> = hid_enum::group(scanned)
            .into_iter()
            .map(|(group, members)| {
                let mut names = HashMap::new();
                let selection = self.hub.select_group(&group, |index, selector| {
                    let name = names
                        .entry(index)
                        .or_insert_with(|| cached_name(&members[index]))
                        .as_deref()?;
                    Some(selector.matches_product(name))
                });
                let mut paths: Vec<_> = members
                    .iter()
                    .enumerate()
                    .map(|(index, member)| (path_key(&member.path), index))
                    .collect();
                paths.sort_unstable_by(|(a, _), (b, _)| a.cmp(b));
                let pending = selection.map(|selection| {
                    let signature = SelectionSignature {
                        kind: selection.kind(),
                        direct: selection.direct(),
                        report_id: selection.command_report_id(),
                        roles: paths
                            .iter()
                            .map(|&(_, index)| {
                                let c = &group.collections[index];
                                PathWidths {
                                    receive: selection.reads(c.id).then_some(c.input_len),
                                    send: selection
                                        .sends(c.id)
                                        .then_some((c.output_len, c.feature_len)),
                                }
                            })
                            .collect(),
                    };
                    PendingArrival {
                        group,
                        members,
                        selection,
                        signature,
                    }
                });
                ScannedGroup {
                    paths: paths.into_iter().map(|(path, _)| path).collect(),
                    pending,
                }
            })
            .collect();
        self.replacements
            .retain(|paths| scanned.iter().any(|scan| &scan.paths == paths));

        for index in (0..self.groups.len()).rev() {
            let old = &self.groups[index];
            let Some(scan) = scanned.iter_mut().find(|scan| scan.paths == old.paths) else {
                let gone = self.remove(index);
                self.guard.on_removed(gone.paths, now);
                continue;
            };
            if scan
                .pending
                .as_ref()
                .is_some_and(|pending| pending.signature == old.signature)
            {
                scan.pending = None;
            } else {
                let gone = self.remove(index);
                self.replacements.insert(gone.paths);
            }
        }
        self.release_at = None;
        let mut held = BTreeMap::new();
        for ScannedGroup { paths, pending } in scanned {
            let Some(pending) = pending else { continue };
            if self.replacements.remove(&paths) {
                self.arrive(pending, paths, true, now);
                continue;
            }
            match self.guard.admission(&paths, now) {
                Admission::Open => self.arrive(pending, paths, false, now),
                Admission::Closed => {}
                Admission::HeldUntil(at) => {
                    if self.held.get(&paths) != Some(&at)
                        && let Some(trace) = &mut self.trace
                    {
                        trace.held(&paths, at.saturating_sub(now));
                    }
                    self.release_at = Some(self.release_at.map_or(at, |release| release.min(at)));
                    held.insert(paths, at);
                }
            }
        }
        self.held = held;
    }

    fn arrive(&mut self, pending: PendingArrival, paths: PathSet, replacement: bool, now: Ms) {
        let PendingArrival {
            mut group,
            members,
            selection,
            signature,
        } = pending;
        let container = members.iter().find_map(|member| member.container);
        group.collections.clear();
        for mut member in members
            .into_iter()
            .filter(|m| selection.opens(m.collection.id))
        {
            if selection.kind() == EngineKind::Hidpp {
                member.collection.product =
                    cached_product(&mut self.products, path_key(&member.path), || {
                        hid_enum::product_string(&member.path)
                    });
            }
            let read = selection.reads(member.collection.id);
            let write = selection.sends(member.collection.id);
            if self
                .reactor
                .open(group.id, &member, read, write)
                .unwrap_or(false)
            {
                group.collections.push(member.collection);
            }
        }
        if !selection.ready(&group) {
            self.reactor.close_group(group.id);
            if let Some(trace) = &mut self.trace {
                trace.open_failed(&paths);
            }
            return;
        }
        if self.held.contains_key(&paths)
            && let Some(trace) = &mut self.trace
        {
            trace.released(&paths);
        }
        if !replacement {
            self.guard.on_open(&paths, now);
        }
        self.groups.push(Opened {
            id: group.id,
            paths,
            signature,
            collections: group.collections.iter().map(|c| c.id).collect(),
            container,
        });
        self.feed(HubInput::MatchedGroupArrived(group, selection), now_ms());
    }

    fn remove(&mut self, index: usize) -> Opened {
        let gone = self.groups.remove(index);
        self.reactor.close_group(gone.id);
        self.feed(HubInput::GroupRemoved(gone.id), now_ms());
        gone
    }

    fn feed(&mut self, input: HubInput, now: Ms) {
        let mut changed = false;
        let mut not_sent = Vec::new();
        for output in self.hub.handle(input, now) {
            match output {
                HubOutput::Send {
                    collection,
                    kind,
                    bytes,
                    deadline,
                    set_id,
                } => {
                    let (started, direction) = match (kind, deadline, set_id) {
                        (ReportKind::Output, _, _) => {
                            (self.reactor.write(collection, &bytes), Direction::Out)
                        }
                        (ReportKind::SetFeature, Some(at), Some(id)) => (
                            self.reactor.feature_set(collection, &bytes, at, id),
                            Direction::FeatureSet,
                        ),
                        (ReportKind::SetFeature, Some(at), None) => (
                            self.reactor.feature(collection, kind, &bytes, at),
                            Direction::FeatureSet,
                        ),
                        (ReportKind::GetFeature, Some(at), _) => (
                            self.reactor.feature(collection, kind, &bytes, at),
                            Direction::FeatureGet,
                        ),
                        (_, None, _) => unreachable!("admitted feature requests have a deadline"),
                    };
                    if !started {
                        not_sent.push(HubInput::WriteNotSent { collection, bytes });
                    } else if let Some(trace) = &mut self.trace {
                        trace.record(direction, collection, &bytes);
                    }
                }
                HubOutput::WriteRefused {
                    kind,
                    collection,
                    reason,
                } => {
                    if let Some(trace) = &mut self.trace {
                        trace.write_refused(kind, collection, reason);
                    }
                }
                HubOutput::StateChanged => changed = true,
                HubOutput::DiscoveryFailed { group, retry_at } => {
                    if let Some(trace) = &mut self.trace {
                        trace.discovery_failed(&group, retry_at.map(|at| at.saturating_sub(now)));
                    }
                }
            }
        }

        for input in not_sent {
            self.feed(input, now);
        }
        if changed {
            self.publish();
        }
    }

    fn publish(&mut self) {
        let mut snapshot = self.hub.snapshot();

        let mut cached: BTreeMap<_, _> = snapshot
            .iter()
            .filter_map(|state| {
                Some((
                    bluetooth::container_of(&state.key)?,
                    (state.presence, None, false),
                ))
            })
            .collect();
        self.hid_containers.retain(|key, _| {
            snapshot
                .binary_search_by(|state| state.key.cmp(key))
                .is_ok()
        });
        for state in &snapshot {
            let owner = self.hub.device_owner(&state.key);
            if let Some(owner) = owner {
                if let Some(container) = self
                    .groups
                    .iter()
                    .find(|group| group.id == owner)
                    .and_then(|group| group.container)
                {
                    if let Some(last) = self.hid_containers.get_mut(&state.key) {
                        *last = container;
                    } else {
                        self.hid_containers.insert(state.key.clone(), container);
                    }
                } else {
                    self.hid_containers.remove(&state.key);
                }
            }
            if let Some(container) = self.hid_containers.get(&state.key)
                && let Some((_, hid, _)) = cached.get_mut(container)
            {
                let live = owner.is_some() && state.presence == Presence::Online;
                *hid = Some(hid.unwrap_or(false) || live);
            }
        }
        let mut published = self.states.lock().unwrap_or_else(PoisonError::into_inner);
        for state in published.iter() {
            if let Some(container) = bluetooth::container_of(&state.key)
                && let Some((_, _, was_visible)) = cached.get_mut(&container)
            {
                *was_visible = true;
            }
        }

        cached.retain(|_, (presence, hid, was_visible)| {
            *hid != Some(true) && (*presence == Presence::Online || hid.is_none() || *was_visible)
        });
        snapshot.retain(|state| {
            if let Some(container) = bluetooth::container_of(&state.key) {
                cached.contains_key(&container)
            } else {
                !self
                    .hid_containers
                    .get(&state.key)
                    .is_some_and(|container| cached.contains_key(container))
            }
        });
        self.xbox.hide_replaced(&mut snapshot);
        self.handover.apply(&mut snapshot, now_ms());
        if *published != snapshot {
            *published = snapshot;
            drop(published);
            (self.on_change)();
        }
    }
}

fn path_key(path: &[u16]) -> String {
    let end = path
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(path.len());
    String::from_utf16_lossy(&path[..end]).to_lowercase()
}

fn cached_product(
    products: &mut HashMap<String, String>,
    key: String,
    read: impl FnOnce() -> String,
) -> String {
    if let Some(product) = products.get(&key) {
        return product.clone();
    }
    let product = read();
    if !product.is_empty() {
        products.insert(key, product.clone());
    }
    product
}

const SILENT_RECHECK_MS: Ms = 15_000;

const SILENT_RECHECK_MAX_MS: Ms = 300_000;

const AUDIBLE_PEAK: f32 = 0.001;

fn audible(peak: Option<f32>) -> bool {
    peak.is_some_and(|level| level >= AUDIBLE_PEAK)
}

fn activity_due(ready_at: Option<Ms>, now: Ms, active: bool, peak: Option<f32>) -> bool {
    active && audible(peak) && ready_at.is_some_and(|at| now >= at)
}

#[derive(Debug, PartialEq, Eq)]
enum AfterFailure {
    Reopen,

    StayClosed,
}

#[derive(Debug, PartialEq, Eq)]
enum Admission {
    Open,

    Closed,

    HeldUntil(Ms),
}

const REOPEN_LIMIT: usize = 3;

const REOPEN_WINDOW: Ms = 60_000;

fn in_window(at: Ms, now: Ms) -> bool {
    now.saturating_sub(at) < REOPEN_WINDOW
}

#[derive(Default)]
struct ReadFailureGuard {
    groups: HashMap<PathSet, Failures>,
}

#[derive(Default)]
struct Failures {
    failed_at: Ms,

    pending: bool,

    closed: bool,

    reopens: Vec<Ms>,
}

impl Failures {
    fn recent_reopens(&self, now: Ms) -> &[Ms] {
        let start = self
            .reopens
            .iter()
            .position(|&at| in_window(at, now))
            .unwrap_or(self.reopens.len());
        &self.reopens[start..]
    }
}

impl ReadFailureGuard {
    fn on_report(&mut self, paths: &PathSet) {
        if let Some(failures) = self.groups.get_mut(paths) {
            failures.pending = false;
        }
    }

    fn on_failure(&mut self, paths: PathSet, now: Ms) -> AfterFailure {
        let failures = self.groups.entry(paths).or_default();
        failures.failed_at = now;
        let back_to_back = std::mem::replace(&mut failures.pending, true);
        if back_to_back || failures.recent_reopens(now).len() >= REOPEN_LIMIT {
            failures.closed = true;
            AfterFailure::StayClosed
        } else {
            AfterFailure::Reopen
        }
    }

    fn on_removed(&mut self, paths: PathSet, now: Ms) {
        self.groups.entry(paths).or_default().failed_at = now;
    }

    fn admission(&self, paths: &PathSet, now: Ms) -> Admission {
        let Some(failures) = self.groups.get(paths) else {
            return Admission::Open;
        };
        if failures.closed {
            return Admission::Closed;
        }
        let recent = failures.recent_reopens(now);
        match recent.len().checked_sub(REOPEN_LIMIT) {
            Some(index) => Admission::HeldUntil(recent[index] + REOPEN_WINDOW),
            None => Admission::Open,
        }
    }

    fn on_open(&mut self, paths: &PathSet, now: Ms) {
        if let Some(failures) = self.groups.get_mut(paths)
            && in_window(failures.failed_at, now)
        {
            failures.reopens.retain(|&at| in_window(at, now));
            failures.reopens.push(now);
        }
    }

    fn on_arrival(&mut self, now: Ms) {
        self.groups.retain(|_, failures| {
            failures.pending = false;
            failures.closed = false;
            in_window(failures.failed_at, now)
                || failures
                    .reopens
                    .last()
                    .is_some_and(|&at| in_window(at, now))
        });
    }

    fn clear(&mut self) {
        self.groups.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    use batterysight_core::engine::{Action, Engine};
    use batterysight_core::hid::Collection;
    use batterysight_core::model::{DeviceUpdate, Level, Presence, Source};
    use batterysight_core::scheduler::{Capabilities, DEFAULT_INTERVAL_MS, Grant, Trigger};
    use windows::Win32::Storage::FileSystem::{PIPE_ACCESS_DUPLEX, PIPE_ACCESS_OUTBOUND};

    use crate::reactor::tests::Server;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    fn set(paths: &[&str]) -> PathSet {
        paths.iter().map(|p| (*p).to_owned()).collect()
    }

    #[test]
    fn path_key_lowercases_and_stops_at_nul() {
        let path = r"\\?\HID#VID_046D&PID_C547&MI_02&Col01#8&2A2B&0&0000#{4D1E}";
        assert_eq!(
            path_key(&wide(path)),
            r"\\?\hid#vid_046d&pid_c547&mi_02&col01#8&2a2b&0&0000#{4d1e}"
        );
        let unterminated: Vec<u16> = "AbC".encode_utf16().collect();
        assert_eq!(path_key(&unterminated), "abc");
    }

    fn reopen(guard: &mut ReadFailureGuard, group: &PathSet, at: Ms) {
        assert_eq!(
            guard.admission(group, at),
            Admission::Open,
            "refused at {at}"
        );
        guard.on_open(group, at);
    }

    fn fail_and_reopen(guard: &mut ReadFailureGuard, group: &PathSet, at: Ms) {
        assert_eq!(guard.on_failure(group.clone(), at), AfterFailure::Reopen);
        reopen(guard, group, at);
        guard.on_report(group);
    }

    #[test]
    fn failures_separated_by_a_report_reopen() {
        let group = set(&["a"]);
        let mut guard = ReadFailureGuard::default();
        fail_and_reopen(&mut guard, &group, 0);
        fail_and_reopen(&mut guard, &group, 1);
    }

    #[test]
    fn back_to_back_failures_stay_closed() {
        let group = set(&["a"]);
        let other = set(&["b"]);
        let mut guard = ReadFailureGuard::default();
        assert_eq!(guard.on_failure(group.clone(), 0), AfterFailure::Reopen);
        guard.on_report(&other);
        assert_eq!(guard.on_failure(group.clone(), 1), AfterFailure::StayClosed);
        assert_eq!(guard.admission(&group, 1), Admission::Closed);
        assert_eq!(guard.admission(&other, 1), Admission::Open);
    }

    #[test]
    fn clear_allows_reopening() {
        let group = set(&["a"]);
        let mut guard = ReadFailureGuard::default();
        guard.on_failure(group.clone(), 0);
        guard.on_failure(group.clone(), 1);
        guard.clear();
        fail_and_reopen(&mut guard, &group, 2);
    }

    #[test]
    fn reopens_capped_per_minute() {
        let group = set(&["a"]);
        let mut guard = ReadFailureGuard::default();
        for at in [0, 2_000, 4_000] {
            fail_and_reopen(&mut guard, &group, at);
        }
        assert_eq!(
            guard.on_failure(group.clone(), 6_000),
            AfterFailure::StayClosed
        );
        assert_eq!(guard.admission(&group, 6_000), Admission::Closed);
        guard.clear();
        fail_and_reopen(&mut guard, &group, 61_000);
    }

    #[test]
    fn reopens_spread_over_more_than_a_minute_are_not_capped() {
        let group = set(&["a"]);
        let mut guard = ReadFailureGuard::default();
        for at in [0, 20_000, 40_000, 60_000, 80_000] {
            fail_and_reopen(&mut guard, &group, at);
        }
    }

    #[test]
    fn clear_resets_the_window() {
        let group = set(&["a"]);
        let mut guard = ReadFailureGuard::default();
        for at in [0, 2_000, 4_000] {
            fail_and_reopen(&mut guard, &group, at);
        }
        guard.clear();
        for at in [7_000, 8_000, 9_000] {
            fail_and_reopen(&mut guard, &group, at);
        }
        assert_eq!(
            guard.on_failure(group.clone(), 10_000),
            AfterFailure::StayClosed
        );
    }

    #[test]
    fn cap_is_per_path_set() {
        let capped = set(&["a"]);
        let other = set(&["b"]);
        let mut guard = ReadFailureGuard::default();
        for at in [0, 1_000, 2_000] {
            fail_and_reopen(&mut guard, &capped, at);
        }
        assert_eq!(
            guard.on_failure(capped.clone(), 3_000),
            AfterFailure::StayClosed
        );
        for at in [4_000, 5_000, 6_000] {
            fail_and_reopen(&mut guard, &other, at);
        }
    }

    #[test]
    fn checking_spends_no_reopen() {
        let group = set(&["a"]);
        let mut guard = ReadFailureGuard::default();
        assert_eq!(guard.on_failure(group.clone(), 0), AfterFailure::Reopen);
        for at in 0..5 {
            assert_eq!(guard.admission(&group, at), Admission::Open);
        }
        guard.on_report(&group);
        for at in [1_000, 2_000, 3_000] {
            fail_and_reopen(&mut guard, &group, at);
        }
    }

    fn fail_and_rearrive(guard: &mut ReadFailureGuard, group: &PathSet, at: Ms) -> Admission {
        guard.on_failure(group.clone(), at);
        guard.on_arrival(at + 1_000);
        let admission = guard.admission(group, at + 1_000);
        if admission == Admission::Open {
            guard.on_open(group, at + 1_000);
        }
        admission
    }

    #[test]
    fn reopens_by_rearrival_are_capped() {
        let group = set(&["a"]);
        let mut guard = ReadFailureGuard::default();
        for at in [0, 2_000, 4_000] {
            let admission = fail_and_rearrive(&mut guard, &group, at);
            assert_eq!(admission, Admission::Open, "refused at {at}");
        }

        let held = Admission::HeldUntil(61_000);
        assert_eq!(fail_and_rearrive(&mut guard, &group, 6_000), held);
        guard.on_arrival(59_000);
        assert_eq!(guard.admission(&group, 59_000), held);
        assert_eq!(guard.admission(&group, 61_000), Admission::Open);
    }

    #[test]
    fn resume_lifts_the_rearrival_cap_at_once() {
        let group = set(&["a"]);
        let mut guard = ReadFailureGuard::default();
        for at in [0, 2_000, 4_000] {
            assert_eq!(fail_and_rearrive(&mut guard, &group, at), Admission::Open);
        }
        assert_ne!(
            fail_and_rearrive(&mut guard, &group, 6_000),
            Admission::Open
        );
        guard.clear();
        assert_eq!(guard.admission(&group, 8_000), Admission::Open);
    }

    #[test]
    fn removal_then_arrival_is_capped() {
        let group = set(&["a"]);
        let mut guard = ReadFailureGuard::default();
        for at in [0, 2_000, 4_000] {
            guard.on_removed(group.clone(), at);
            guard.on_arrival(at + 1_000);
            reopen(&mut guard, &group, at + 1_000);
        }
        guard.on_removed(group.clone(), 6_000);
        guard.on_arrival(7_000);
        assert_eq!(guard.admission(&group, 7_000), Admission::HeldUntil(61_000));
    }

    #[test]
    fn arrivals_without_failures_are_never_capped() {
        let fresh = set(&["fresh"]);
        let capped = set(&["capped"]);
        let mut guard = ReadFailureGuard::default();
        for at in [0, 2_000, 4_000] {
            assert_eq!(fail_and_rearrive(&mut guard, &capped, at), Admission::Open);
        }
        for at in 0..10 {
            guard.on_arrival(at);
            reopen(&mut guard, &fresh, at);
        }
    }

    #[test]
    fn arrivals_after_an_old_failure_are_not_counted() {
        let group = set(&["a"]);
        let mut guard = ReadFailureGuard::default();
        fail_and_reopen(&mut guard, &group, 0);
        for at in [60_000, 61_000, 62_000, 63_000] {
            guard.on_arrival(at);
            reopen(&mut guard, &group, at);
        }
    }

    #[test]
    fn arrival_forgets_groups_outside_the_window() {
        let mut guard = ReadFailureGuard::default();
        guard.on_removed(set(&["a"]), 0);
        guard.on_arrival(59_999);
        assert_eq!(guard.groups.len(), 1);
        guard.on_arrival(60_000);
        assert!(guard.groups.is_empty());
    }

    fn dongle_device() -> (Device, Server, HidInterface, PathSet) {
        let (server, pipe) = Server::new(PIPE_ACCESS_DUPLEX);
        let hidpp = dongle_member(pipe, 0xFF43, 0x0202, 20);
        let paths: PathSet = [path_key(&hidpp.path)].into();
        let mut device = device();
        let product = "PRO X Wireless Gaming Headset".to_owned();
        device.products.insert(path_key(&hidpp.path), product);
        (device, server, hidpp, paths)
    }

    fn cap(guard: &mut ReadFailureGuard, paths: &PathSet, base: Ms) {
        for at in [0, 2_000, 4_000] {
            assert_eq!(fail_and_rearrive(guard, paths, base + at), Admission::Open);
        }
        guard.on_failure(paths.clone(), base + 6_000);
    }

    #[test]
    fn arrival_keeps_a_capped_group_closed() {
        let (mut device, _server, hidpp, paths) = dongle_device();
        let base = now_ms();
        cap(&mut device.guard, &paths, base);

        assert!(device.on_event(OsEvent::InterfaceArrived));
        device.apply_scan(Some(vec![hidpp]), base + 7_000);
        assert!(device.groups.is_empty());
    }

    #[test]
    fn held_back_group_opens_when_its_window_frees() {
        let (mut device, _server, hidpp, paths) = dongle_device();
        let base = now_ms();
        cap(&mut device.guard, &paths, base);
        device.guard.on_arrival(base + 7_000);
        let release = base + 61_000;

        device.apply_scan(Some(vec![hidpp.clone()]), base + 7_000);
        assert!(device.groups.is_empty());
        assert_eq!(device.deadline(), Some(release));
        assert!(!device.release_due(release - 1));
        assert!(device.release_due(release));
        assert_eq!(device.deadline(), None, "release is one-shot");

        device.apply_scan(Some(vec![hidpp]), release);
        assert_eq!(device.groups.len(), 1);
    }

    fn temp_trace(name: &str) -> (Trace, std::path::PathBuf) {
        let path = std::env::temp_dir().join(format!(
            "batterysight-test-{name}-{}.log",
            std::process::id()
        ));
        let file = std::fs::File::create(&path).unwrap();
        (Trace::to_file(file), path)
    }

    #[test]
    fn held_back_group_is_traced_until_released() {
        let (mut device, _server, hidpp, paths) = dongle_device();
        let (trace, log) = temp_trace("held");
        device.trace = Some(trace);
        let path = paths.first().unwrap().clone();
        let base = now_ms();
        cap(&mut device.guard, &paths, base);
        device.guard.on_arrival(base + 7_000);

        device.apply_scan(Some(vec![hidpp.clone()]), base + 7_000);

        device.apply_scan(Some(vec![hidpp.clone()]), base + 8_000);
        let release = base + 61_000;
        assert!(device.release_due(release));
        device.apply_scan(Some(vec![hidpp]), release);
        assert_eq!(device.groups.len(), 1);

        let text = std::fs::read_to_string(&log).unwrap();
        let _ = std::fs::remove_file(&log);

        let words: Vec<Vec<&str>> = text
            .lines()
            .map(|line| line.split(' ').skip(1).collect::<Vec<_>>())
            .filter(|words| matches!(words.first(), Some(&("held" | "released"))))
            .collect();
        assert_eq!(words.len(), 2, "{text}");
        assert_eq!(words[0][..3], ["held", path.as_str(), "until"], "{text}");
        let held_at: u64 = text.split(' ').next().unwrap().parse().unwrap();
        let until: u64 = words[0][3].parse().unwrap();
        assert_eq!(until - held_at, 54_000, "{text}");
        assert_eq!(words[1], ["released", path.as_str()], "{text}");
    }

    #[test]
    fn held_back_group_that_fails_to_open_is_traced_but_not_released() {
        let (mut device, server, hidpp, paths) = dongle_device();
        let (trace, log) = temp_trace("open-failed");
        device.trace = Some(trace);
        let path = paths.first().unwrap().clone();
        let base = now_ms();
        cap(&mut device.guard, &paths, base);
        device.guard.on_arrival(base + 7_000);
        device.apply_scan(Some(vec![hidpp.clone()]), base + 7_000);

        drop(server);
        device.apply_scan(Some(vec![hidpp]), base + 61_000);
        assert!(device.groups.is_empty());

        let text = std::fs::read_to_string(&log).unwrap();
        let _ = std::fs::remove_file(&log);
        let words: Vec<Vec<&str>> = text
            .lines()
            .map(|line| line.split(' ').skip(1).collect())
            .collect();
        assert_eq!(words.len(), 2, "{text}");
        assert_eq!(words[0][..2], ["held", path.as_str()], "{text}");
        assert_eq!(words[1], ["open", "failed", path.as_str()], "{text}");
    }

    #[test]
    fn failed_discovery_is_traced() {
        let mut device = device();
        let (trace, log) = temp_trace("discovery");
        device.trace = Some(trace);
        let group = HidGroup {
            id: GroupId(9),
            collections: vec![Collection {
                id: CollectionId(u32::MAX),
                vid: 0x046D,
                pid: 0x0ABA,
                usage_page: 0xFF43,
                usage: 0x0202,
                interface: None,
                input_len: 20,
                input_report_05: None,
                output_len: 20,
                feature_len: 0,
                product: "PRO X Wireless Gaming Headset".into(),
            }],
        };

        device.feed(HubInput::GroupArrived(group), 0);
        device.feed(HubInput::Tick, 4_000);

        let text = std::fs::read_to_string(&log).unwrap();
        let _ = std::fs::remove_file(&log);
        let words: Vec<&str> = text.trim_end().split(' ').collect();
        assert_eq!(
            words[1..5],
            ["discovery", "logi-group:0ABA:9", "failed,", "retry"],
            "{text}"
        );
        let at: u64 = words[0].parse().unwrap();
        let retry_at: u64 = words[6].parse().unwrap();
        assert_eq!(retry_at - at, 2_000, "{text}");
    }

    #[test]
    fn absent_held_back_group_sets_no_deadline() {
        let (mut device, _server, hidpp, paths) = dongle_device();
        let base = now_ms();
        cap(&mut device.guard, &paths, base);
        device.guard.on_arrival(base + 7_000);
        device.apply_scan(Some(vec![hidpp]), base + 7_000);
        assert!(device.deadline().is_some());

        device.apply_scan(Some(Vec::new()), base + 8_000);
        assert_eq!(device.deadline(), None);
    }

    #[test]
    fn failed_open_spends_no_reopen() {
        let (mut device, server, hidpp, paths) = dongle_device();
        drop(server);
        let base = now_ms();
        assert_eq!(
            device.guard.on_failure(paths.clone(), base),
            AfterFailure::Reopen
        );
        for at in 1..=4 {
            device.apply_scan(Some(vec![hidpp.clone()]), base + at);
            assert!(device.groups.is_empty());
        }
        assert_eq!(device.guard.admission(&paths, base + 5), Admission::Open);
    }

    #[test]
    fn removing_an_opened_group_records_a_failure() {
        let mut device = device();
        for path in ["a", "b"] {
            device.groups.push(opened_fixture(u32::MAX, path, None));
        }

        assert!(device.on_event(OsEvent::InterfaceRemoved { path: wide("A") }));
        device.apply_scan(Some(Vec::new()), now_ms());

        assert!(device.guard.groups.contains_key(&set(&["a"])));
        assert!(device.guard.groups.contains_key(&set(&["b"])));
    }

    fn device() -> Device {
        Device {
            hub: Hub::new(Catalog::builtin(), Policy::default()),
            radios: Vec::new(),
            reactor: Reactor::new().unwrap(),
            groups: Vec::new(),
            replacements: BTreeSet::new(),
            products: HashMap::new(),
            guard: ReadFailureGuard::default(),
            release_at: None,
            held: BTreeMap::new(),
            audio: AudioActivity::default(),
            bluetooth: bluetooth::Source::default(),
            xbox: xbox::Source::default(),
            handover: Handover::default(),
            hid_containers: BTreeMap::new(),
            trace: None,
            states: Arc::new(Mutex::new(Vec::new())),
            on_change: Box::new(|| {}),
        }
    }

    fn opened_fixture(id: u32, path: &str, container: Option<ContainerId>) -> Opened {
        Opened {
            id: GroupId(id),
            paths: set(&[path]),
            signature: SelectionSignature {
                kind: EngineKind::Hidpp,
                direct: None,
                report_id: Some(0x10),
                roles: Vec::new(),
            },
            collections: Vec::new(),
            container,
        }
    }

    fn dongle_member(pipe: HidInterface, usage_page: u16, usage: u16, len: u16) -> HidInterface {
        HidInterface {
            path: pipe.path,
            collection: Collection {
                id: pipe.collection.id,
                vid: 0x046D,
                pid: 0x0ABA,
                usage_page,
                usage,
                interface: None,
                input_len: len,
                input_report_05: None,
                output_len: len,
                feature_len: 0,
                product: String::new(),
            },
            container: None,
            node: None,
        }
    }

    #[test]
    fn only_collections_an_engine_reads_are_opened() {
        let (_hidpp_server, hidpp) = Server::new(PIPE_ACCESS_DUPLEX);
        let (_consumer_server, consumer) = Server::new(PIPE_ACCESS_DUPLEX);
        let hidpp = dongle_member(hidpp, 0xFF43, 0x0202, 20);
        let consumer = dongle_member(consumer, 0x000C, 0x0001, 3);
        let (hidpp_id, consumer_id) = (hidpp.collection.id, consumer.collection.id);
        let mut device = device();

        for member in [&hidpp, &consumer] {
            let product = "PRO X Wireless Gaming Headset".to_owned();
            device.products.insert(path_key(&member.path), product);
        }

        device.apply_scan(Some(vec![consumer, hidpp]), now_ms());

        assert_eq!(device.groups.len(), 1);
        assert_eq!(device.groups[0].collections, [hidpp_id]);
        assert!(
            !device.reactor.write(consumer_id, &[0x03]),
            "consumer control opened"
        );
    }

    #[test]
    fn only_collections_an_engine_reads_are_opened_with_input_armed() {
        let (rx_server, rx) = Server::new(PIPE_ACCESS_OUTBOUND);
        let (tx_server, tx) = Server::new(PIPE_ACCESS_DUPLEX);
        let mut rx = dongle_member(rx, 0xFF00, 2, 20);
        let mut tx = dongle_member(tx, 0xFF00, 1, 7);
        rx.collection.output_len = 0;
        for (member, interface) in [(&mut rx, 3), (&mut tx, 4)] {
            member.collection.pid = 0xBEEF;
            member.collection.interface = Some(interface);
            member.container = Some([1; 16]);
        }
        let ids = [rx.collection.id, tx.collection.id];
        let catalog = Catalog::parse(
            r#"
[[device]]
name = "Synthetic device"
vid = 0x046D
pids = [0xBEEF]
kind = "mouse"
engine = "hidpp"
status = "source-verified"
source = "synthetic HID++ collection-role fixture"
receive = { interface = 3, usage = 2, input_len = 20 }
send = { interface = 4, usage = 1, output_len = 7 }
"#,
        )
        .unwrap();
        let mut device = device();
        device.hub = Hub::new(catalog, Policy::default());
        for member in [&rx, &tx] {
            device
                .products
                .insert(path_key(&member.path), "Fixture".into());
        }
        device.apply_scan(Some(vec![rx, tx]), now_ms());
        assert_eq!(device.groups.len(), 1);
        assert_eq!(device.groups[0].collections, ids);

        tx_server.send(&[0x10, 1]);
        rx_server.send(&[0x11, 2]);
        let now = now_ms();
        assert_eq!(
            device.reactor.wait(Some(now + 1_000), now),
            [OsEvent::Report {
                collection: ids[0],
                bytes: vec![0x11, 2],
            }]
        );
        assert!(device.reactor.wait(Some(0), 0).is_empty());
    }

    #[test]
    fn only_collections_an_engine_reads_are_opened_after_cached_product_gate() {
        let (mut device, _server, mut hidpp, _) = dongle_device();
        hidpp.collection.pid = 0xBEEF;
        let id = hidpp.collection.id;
        let catalog = Catalog::parse(
            r#"
[[device]]
name = "Synthetic device"
vid = 0x046D
pids = [0xBEEF]
kind = "headset"
engine = "hidpp"
status = "source-verified"
source = "synthetic cached-product fixture"
receive = { usage_page = 0xFF43, usage = 0x0202, product = "Gaming Headset" }
"#,
        )
        .unwrap();
        device.hub = Hub::new(catalog, Policy::default());

        device.apply_scan(Some(vec![hidpp]), now_ms());
        assert!(device.groups.is_empty());
        assert!(!device.reactor.write(id, &[0x11]));
    }

    #[test]
    fn read_only_required_command_does_not_admit_the_group() {
        let (_server, pipe) = Server::new(PIPE_ACCESS_OUTBOUND);
        let hidpp = dongle_member(pipe, 0xFF43, 0x0202, 20);
        let mut device = device();
        device
            .products
            .insert(path_key(&hidpp.path), "Synthetic headset".into());
        let id = hidpp.collection.id;
        device.apply_scan(Some(vec![hidpp]), now_ms());
        assert!(device.groups.is_empty(), "command handle was read-only");
        let now = now_ms();
        assert!(
            device
                .reactor
                .wait(Some(now), now)
                .iter()
                .all(|event| event != &OsEvent::WriteFailed { collection: id }),
            "discovery tried to use a read-only handle"
        );
    }

    #[test]
    fn rapoo_opens_only_its_read_only_status_collection() {
        let (rx_server, rx) = Server::new(PIPE_ACCESS_OUTBOUND);
        let (_sibling_server, sibling) = Server::new(PIPE_ACCESS_DUPLEX);
        let mut rx = dongle_member(rx, 0xFF00, 2, 7);
        let mut sibling = dongle_member(sibling, 0xFF00, 2, 10);
        for member in [&mut rx, &mut sibling] {
            (member.collection.vid, member.collection.pid) = (0x24AE, 0x1205);
            member.container = Some([1; 16]);
        }
        let id = rx.collection.id;
        let mut device = device();
        device.apply_scan(Some(vec![sibling, rx]), now_ms());
        assert_eq!(
            device.groups.len(),
            1,
            "the RX path permits only a read open"
        );
        assert_eq!(device.groups[0].collections, [id]);

        let status = [0xBB, 0xB0, 0x51, 0x20, 3, 1, 98];
        rx_server.send(&status);
        let now = now_ms();
        let events = device.reactor.wait(Some(now + 1_000), now);
        assert_eq!(
            events,
            [OsEvent::Report {
                collection: id,
                bytes: status.to_vec(),
            }]
        );
        for event in events {
            assert!(!device.on_event(event));
        }
        assert_eq!(device.hub.snapshot()[0].level, Some(Level::Percent(98)));
        assert!(!device.reactor.write(id, &status));
    }

    #[test]
    fn rescan_keeps_unchanged_roles_with_fresh_ids() {
        let (mut device, _server, mut hidpp, _) = dongle_device();
        let (_control_server, control) = Server::new(PIPE_ACCESS_DUPLEX);
        let mut control = dongle_member(control, 0x000C, 1, 3);
        let base = now_ms();
        device.apply_scan(Some(vec![hidpp.clone(), control.clone()]), base);
        let old_id = device.groups[0].id;
        let old_collection = hidpp.collection.id;
        hidpp.collection.id = CollectionId(u32::MAX);
        control.collection.id = CollectionId(u32::MAX - 1);
        control.collection.input_len = 10;
        control.collection.output_len = 11;
        control.collection.feature_len = 12;
        device.apply_scan(Some(vec![control, hidpp]), base + 1);
        assert_eq!(device.groups.len(), 1);
        assert_eq!(device.groups[0].id, old_id);
        assert_eq!(device.groups[0].collections, [old_collection]);
    }

    #[test]
    fn rescan_replaces_changed_roles_without_spending_reopen_budget() {
        let (_old_server, old) = Server::new(PIPE_ACCESS_DUPLEX);
        let (_new_server, new) = Server::new(PIPE_ACCESS_DUPLEX);
        let mut old = dongle_member(old, 0xFF43, 0x0202, 20);
        let mut new = dongle_member(new, 0x000C, 1, 20);
        old.container = Some([1; 16]);
        new.container = old.container;
        let mut device = device();
        for member in [&old, &new] {
            device
                .products
                .insert(path_key(&member.path), "Synthetic headset".into());
        }
        let base = now_ms();
        device.apply_scan(Some(vec![old.clone(), new.clone()]), base);
        let old_id = device.groups[0].id;
        let old_collection = old.collection.id;
        let paths = device.groups[0].paths.clone();

        cap(&mut device.guard, &paths, base);
        let reopen_log = device.guard.groups[&paths].reopens.clone();

        (old.collection.usage_page, old.collection.usage) = (0x000C, 1);
        (new.collection.usage_page, new.collection.usage) = (0xFF43, 0x0202);
        old.collection.id = CollectionId(u32::MAX - 1);
        new.collection.id = CollectionId(u32::MAX);
        let replacement = new.collection.id;
        device.apply_scan(Some(vec![new, old]), base + 8_000);

        assert_eq!(device.groups.len(), 1);
        assert_ne!(device.groups[0].id, old_id, "the stale group was reused");
        assert_eq!(device.groups[0].collections, [replacement]);
        assert!(!device.reactor.write(old_collection, &[0x11]));
        assert_eq!(device.guard.groups[&paths].reopens, reopen_log);
        assert_eq!(device.guard.groups[&paths].failed_at, base + 6_000);
        assert_eq!(device.deadline(), device.hub.next_deadline());
    }

    const PRODUCT_GATED_ALPHA: &str = r#"
[[device]]
name = "Synthetic Alpha"
vid = 0x046D
pids = [0xBEEF]
kind = "headset"
engine = "hidpp"
status = "source-verified"
source = "synthetic product-gate fixture"
receive = { usage_page = 0xFF43, usage = 0x0202, product = "Alpha" }
"#;

    fn product_gated_device(catalog: &str) -> (Device, Server, HidInterface, PathSet) {
        let (mut device, server, mut hidpp, paths) = dongle_device();
        hidpp.collection.pid = 0xBEEF;
        device.hub = Hub::new(Catalog::parse(catalog).unwrap(), Policy::default());
        (device, server, hidpp, paths)
    }

    fn product_scan(device: &mut Device, hidpp: &HidInterface, name: Option<&str>, at: Ms) {
        device.apply_scan_with(Some(vec![hidpp.clone()]), at, |_| name.map(str::to_owned));
    }

    #[test]
    fn rescan_replaces_the_catalog_entry_when_only_cached_product_changes() {
        let alpha = PRODUCT_GATED_ALPHA;
        let beta = alpha.replace("Alpha", "Beta");
        let (mut device, server, mut hidpp, paths) =
            product_gated_device(&format!("{alpha}{beta}"));
        let base = now_ms();
        product_scan(&mut device, &hidpp, Some("Cached Alpha"), base);
        let old = device.groups[0].id;
        let old_collection = hidpp.collection.id;
        hidpp.collection.id = CollectionId(u32::MAX);
        product_scan(&mut device, &hidpp, Some("Cached Alpha"), base + 1);
        assert_eq!(
            device.groups[0].id, old,
            "fresh IDs must not reopen handles"
        );

        server.listen_again();
        product_scan(&mut device, &hidpp, Some("Cached Beta"), base + 2);
        assert_ne!(device.groups[0].id, old);
        assert_eq!(device.groups[0].collections, [hidpp.collection.id]);
        assert!(!device.reactor.write(old_collection, &[0x11]));
        assert!(!device.guard.groups.contains_key(&paths));

        product_scan(&mut device, &hidpp, None, base + 3);
        assert!(device.groups.is_empty(), "the denied route remained open");
        assert!(!device.reactor.write(hidpp.collection.id, &[0x11]));
        assert!(!device.guard.groups.contains_key(&paths));
    }

    #[test]
    fn rescan_preserves_replacement_across_product_denials_and_failed_enumeration() {
        let (mut device, server, mut hidpp, paths) = product_gated_device(PRODUCT_GATED_ALPHA);
        let base = now_ms();
        product_scan(&mut device, &hidpp, Some("Alpha"), base);
        let old = device.groups[0].id;
        cap(&mut device.guard, &paths, base);
        let reopens = device.guard.groups[&paths].reopens.clone();

        server.listen_again();
        product_scan(&mut device, &hidpp, None, base + 7_000);
        assert!(device.groups.is_empty());
        device.apply_scan(None, base + 7_001);
        product_scan(&mut device, &hidpp, None, base + 7_002);
        hidpp.collection.id = CollectionId(u32::MAX);
        product_scan(&mut device, &hidpp, Some("Alpha"), base + 7_003);

        assert_eq!(
            device.groups.len(),
            1,
            "the I/O cap blocked metadata restoration"
        );
        assert_ne!(device.groups[0].id, old);
        assert_eq!(device.groups[0].collections, [hidpp.collection.id]);
        assert_eq!(device.guard.groups[&paths].reopens, reopens);
        assert_eq!(device.guard.groups[&paths].failed_at, base + 6_000);
    }

    #[test]
    fn rescan_does_not_exempt_a_return_after_an_actual_departure() {
        for notify_removal in [false, true] {
            let (mut device, server, hidpp, paths) = product_gated_device(PRODUCT_GATED_ALPHA);
            let base = now_ms();
            product_scan(&mut device, &hidpp, Some("Alpha"), base);
            cap(&mut device.guard, &paths, base);
            server.listen_again();
            product_scan(&mut device, &hidpp, None, base + 7_000);
            assert!(device.groups.is_empty());
            if notify_removal {
                assert!(device.on_event(OsEvent::InterfaceRemoved {
                    path: hidpp.path.clone(),
                }));
            } else {
                device.apply_scan(Some(Vec::new()), base + 7_001);
            }
            device.guard.on_arrival(base + 7_002);
            product_scan(&mut device, &hidpp, Some("Alpha"), base + 7_003);

            assert!(
                device.groups.is_empty(),
                "a returning device bypassed the I/O cap"
            );
            assert_eq!(device.release_at, Some(base + 1_000 + REOPEN_WINDOW));
        }
    }

    #[test]
    fn rescan_uses_normal_admission_after_a_failed_replacement_open() {
        let (mut device, server, hidpp, paths) = product_gated_device(PRODUCT_GATED_ALPHA);
        let base = now_ms();
        product_scan(&mut device, &hidpp, Some("Alpha"), base);
        cap(&mut device.guard, &paths, base);
        device.guard.on_arrival(base + 7_000);
        product_scan(&mut device, &hidpp, None, base + 7_001);
        drop(server);

        product_scan(&mut device, &hidpp, Some("Alpha"), base + 7_002);
        assert!(device.groups.is_empty());
        assert_eq!(device.release_at, None);

        product_scan(&mut device, &hidpp, Some("Alpha"), base + 7_003);
        assert!(device.groups.is_empty());
        assert_eq!(device.release_at, Some(base + 1_000 + REOPEN_WINDOW));
    }

    #[test]
    fn rescan_replaces_framing_and_buffer_widths_on_the_same_paths() {
        let (mut device, server, mut hidpp, _) = dongle_device();
        hidpp.collection.usage_page = 0xFF00;
        hidpp.collection.usage = 1;
        hidpp.collection.input_len = 7;
        hidpp.collection.output_len = 7;
        let base = now_ms();
        device.apply_scan(Some(vec![hidpp.clone()]), base);
        let mut old = device.groups[0].id;
        let first = server.receive();
        assert_eq!((first[0], first.len()), (0x10, 7));

        hidpp.collection.usage = 2;
        hidpp.collection.input_len = 20;
        hidpp.collection.output_len = 20;
        for (scan, input, feature) in [(1, 20, 0), (2, 21, 0), (3, 21, 4)] {
            server.listen_again();
            hidpp.collection.id = CollectionId(u32::MAX - scan);
            hidpp.collection.input_len = input;
            hidpp.collection.feature_len = feature;
            device.apply_scan(Some(vec![hidpp.clone()]), base + u64::from(scan));
            assert_eq!(device.groups.len(), 1);
            assert_ne!(device.groups[0].id, old, "scan {scan} kept stale framing");
            old = device.groups[0].id;
            let report = server.receive();
            assert_eq!((report[0], report.len()), (0x11, 20));
        }
    }

    #[test]
    fn failed_enumeration_keeps_every_group() {
        let mut device = device();
        device.groups.push(opened_fixture(u32::MAX, "a", None));

        device.apply_scan(None, now_ms());
        assert_eq!(device.groups.len(), 1);

        device.apply_scan(Some(Vec::new()), now_ms());
        assert!(device.groups.is_empty());
    }

    #[test]
    fn empty_product_string_is_not_cached() {
        let mut products = HashMap::new();
        let key = || "path".to_owned();
        assert_eq!(cached_product(&mut products, key(), String::new), "");
        assert_eq!(
            cached_product(&mut products, key(), || "USB Receiver".into()),
            "USB Receiver"
        );
        assert_eq!(
            cached_product(&mut products, key(), || panic!("read again")),
            "USB Receiver"
        );
    }

    #[test]
    fn activity_due_needs_audible_audio_and_a_ready_device() {
        assert!(!activity_due(Some(0), 0, false, Some(0.2)), "inactive");
        assert!(!activity_due(Some(0), 0, true, Some(0.0)), "silent");

        assert!(
            !activity_due(Some(0), 0, true, Some(1.6e-6)),
            "near-silence"
        );
        assert!(activity_due(Some(0), 0, true, Some(0.001)), "-60 dBFS");
        assert!(!activity_due(Some(0), 0, true, None), "no meter");
        assert!(
            !activity_due(None, 0, true, Some(0.2)),
            "refused: asleep or pushes"
        );
        assert!(activity_due(Some(0), 0, true, Some(0.2)));
        assert!(!activity_due(Some(300_000), 299_999, true, Some(0.2)));
        assert!(activity_due(Some(300_000), 300_000, true, Some(0.2)));
    }

    const GAP: Ms = 300_000;

    struct Registering {
        key: DeviceKey,
        caps: Capabilities,
        presence: Option<Presence>,
        grants: Rc<RefCell<Vec<Trigger>>>,
    }

    impl Engine for Registering {
        fn group_key(&self) -> DeviceKey {
            DeviceKey(format!("group:{}", self.key.0))
        }

        fn on_grant(&mut self, grant: &Grant, _now: Ms) -> Vec<Action> {
            self.grants.borrow_mut().push(grant.trigger);
            if grant.trigger != Trigger::Arrival {
                return Vec::new();
            }
            vec![Action::Register {
                key: self.key.clone(),
                caps: self.caps,
                initial: DeviceUpdate {
                    key: self.key.clone(),
                    name: None,
                    kind: None,
                    via: None,
                    level: None,
                    millivolts: None,
                    charge: None,
                    presence: self.presence,
                    source: Source::Query,
                },
                wpid: None,
            }]
        }

        fn on_report(&mut self, _: CollectionId, _: ReportOrigin, _: &[u8], _: Ms) -> Vec<Action> {
            Vec::new()
        }

        fn on_tick(&mut self, _: Ms) -> Vec<Action> {
            Vec::new()
        }

        fn next_deadline(&self) -> Option<Ms> {
            None
        }
    }

    #[test]
    fn bluetooth_yields_only_to_live_hid_state_in_its_own_container() {
        let (mut device, _, _) = audio_device(None);
        let observation = |container| bluetooth::Observation {
            container,
            name: "Cached Bluetooth".into(),
            kind: Some(batterysight_core::model::DeviceKind::Headset),
            connected: true,
            level: Some(72),
        };

        let empty = [3; 16];
        device
            .groups
            .push(opened_fixture(3, "unregistered", Some(empty)));
        device.apply_bluetooth_scan(Ok(vec![observation(HEADSET), observation(empty)]), 10);
        let visible = || bluetooth::key_for(&empty);
        assert_eq!(
            device
                .states
                .lock()
                .unwrap()
                .iter()
                .map(|s| s.key.clone())
                .collect::<Vec<_>>(),
            [
                visible(),
                DeviceKey("headset".into()),
                DeviceKey("mouse".into())
            ],
        );
        let index = device
            .groups
            .iter()
            .position(|group| group.id == GroupId(1))
            .unwrap();
        device.remove(index);
        let states = device.states.lock().unwrap();
        assert_eq!(
            states.iter().map(|s| s.key.clone()).collect::<Vec<_>>(),
            [
                bluetooth::key_for(&HEADSET),
                visible(),
                DeviceKey("mouse".into())
            ],
        );
        assert_eq!(states[0].updated_ms, 10);
        drop(states);

        device.apply_bluetooth_scan(Ok(vec![observation(empty)]), now_ms());
        let states = device.states.lock().unwrap();
        let last = &states[0];
        assert_eq!(last.key, bluetooth::key_for(&HEADSET));
        assert_eq!(last.presence, Presence::Offline);
        assert_eq!(last.level, Some(Level::Percent(72)));
        assert_eq!(last.updated_ms, 10);
    }

    #[test]
    fn bluetooth_level_less_reconnect_uses_only_the_hubs_unexpired_sample() {
        let mut device = device();
        let scan = |connected, level| {
            Ok(vec![bluetooth::Observation {
                container: HEADSET,
                name: "Cached Bluetooth".into(),
                kind: Some(batterysight_core::model::DeviceKind::Headset),
                connected,
                level,
            }])
        };
        device.apply_bluetooth_scan(scan(true, None), 1);
        assert!(device.states.lock().unwrap().is_empty());
        device.apply_bluetooth_scan(scan(true, Some(72)), 10);
        device.apply_bluetooth_scan(scan(false, Some(60)), 20);
        device.apply_bluetooth_scan(scan(true, None), 60_019);
        {
            let states = device.states.lock().unwrap();
            assert_eq!(states[0].presence, Presence::Online);
            assert_eq!(states[0].level, Some(Level::Percent(72)));
            assert_eq!((states[0].source, states[0].updated_ms), (Source::Os, 10));
        }
        device.feed(HubInput::Tick, 60_020);
        assert_eq!(device.states.lock().unwrap()[0].presence, Presence::Online);
        device.apply_bluetooth_scan(scan(false, None), 60_021);

        device.apply_bluetooth_scan(scan(true, None), 120_021);
        device.feed(HubInput::Tick, 120_021);
        device.apply_bluetooth_scan(scan(true, None), 120_022);
        assert!(device.states.lock().unwrap().is_empty());
    }

    const HEADSET: ContainerId = [1; 16];
    const MOUSE: ContainerId = [2; 16];

    type Grants = Rc<RefCell<Vec<Trigger>>>;

    fn audio_device(headset_presence: Option<Presence>) -> (Device, Grants, Grants) {
        activity_device(
            headset_presence,
            Capabilities {
                pushes_battery: false,
                query_wakes: false,
                min_query_gap_ms: GAP,
                audio: true,
                awake_signal: false,
                charging: false,
            },
        )
    }

    fn activity_device(
        headset_presence: Option<Presence>,
        headset_caps: Capabilities,
    ) -> (Device, Grants, Grants) {
        let headset_grants: Grants = Rc::default();
        let mouse_grants: Grants = Rc::default();
        let (h, m) = (Rc::clone(&headset_grants), Rc::clone(&mouse_grants));
        let mut device = device();
        device.hub = Hub::new(Catalog::builtin(), Policy::default()).with_engine_factory(Box::new(
            move |group, _| {
                let headset = group.id == GroupId(1);
                let caps = if headset {
                    headset_caps
                } else {
                    Capabilities {
                        pushes_battery: true,
                        query_wakes: false,
                        min_query_gap_ms: 0,
                        audio: false,
                        awake_signal: false,
                        charging: false,
                    }
                };
                Some(Box::new(Registering {
                    key: DeviceKey(if headset { "headset" } else { "mouse" }.into()),
                    caps,
                    presence: if headset { headset_presence } else { None },
                    grants: Rc::clone(if headset { &h } else { &m }),
                }) as Box<dyn Engine>)
            },
        ));
        for (id, container) in [(1, HEADSET), (2, MOUSE)] {
            device
                .groups
                .push(opened_fixture(id, &id.to_string(), Some(container)));
            let group = HidGroup {
                id: GroupId(id),
                collections: Vec::new(),
            };
            device.feed(HubInput::GroupArrived(group), 0);
        }
        assert_eq!(device.deadline(), None, "silence sets no deadline");
        for container in [HEADSET, MOUSE] {
            let active = OsEvent::AudioActive {
                container,
                active: true,
            };
            assert!(!device.on_event(active));
        }
        (device, headset_grants, mouse_grants)
    }

    fn headset_peak(level: f32) -> impl Fn(&ContainerId) -> Option<f32> {
        move |container| {
            assert_eq!(
                *container, HEADSET,
                "metered a container no read can follow"
            );
            Some(level)
        }
    }

    #[test]
    fn audio_activity_reads_audible_devices_that_do_not_push() {
        let (mut device, headset_grants, mouse_grants) = audio_device(None);

        assert_eq!(device.deadline(), Some(GAP));
        device.check_activity(GAP - 1, |_| panic!("checked before the gap"));

        let mut at = GAP;
        for wait in [15_000, 30_000, 60_000, 120_000, 240_000, 300_000, 300_000] {
            device.check_activity(at, headset_peak(0.0));
            at += wait;
            assert_eq!(device.deadline(), Some(at), "after a silent check");
        }
        assert_eq!(*headset_grants.borrow(), [Trigger::Arrival]);

        device.check_activity(at, headset_peak(0.4));
        assert_eq!(
            *headset_grants.borrow(),
            [Trigger::Arrival, Trigger::Activity]
        );
        assert_eq!(*mouse_grants.borrow(), [Trigger::Arrival]);

        assert_eq!(device.deadline(), Some(at + DEFAULT_INTERVAL_MS));

        let next = at + DEFAULT_INTERVAL_MS;
        device.check_activity(next, headset_peak(0.0));
        assert_eq!(device.deadline(), Some(next + 15_000));

        for container in [HEADSET, MOUSE] {
            let idle = OsEvent::AudioActive {
                container,
                active: false,
            };
            assert!(!device.on_event(idle));
        }
        assert_eq!(device.deadline(), None);
    }

    #[test]
    fn going_idle_resets_the_silence_back_off() {
        let (mut device, _, _) = audio_device(None);
        device.check_activity(GAP, headset_peak(0.0));
        device.check_activity(GAP + 15_000, headset_peak(0.0));
        assert_eq!(device.deadline(), Some(GAP + 45_000));
        for active in [false, true] {
            let event = OsEvent::AudioActive {
                container: HEADSET,
                active,
            };
            device.on_event(event);
        }
        device.check_activity(GAP + 50_000, headset_peak(0.0));
        assert_eq!(device.deadline(), Some(GAP + 65_000));
    }

    #[test]
    fn near_silence_backs_off_and_reads_nothing() {
        let (mut device, headset_grants, _) = audio_device(None);

        device.check_activity(GAP, headset_peak(1.6e-6));
        device.check_activity(GAP + 15_000, headset_peak(1.6e-6));
        assert_eq!(device.deadline(), Some(GAP + 45_000), "silent back-off");
        assert_eq!(*headset_grants.borrow(), [Trigger::Arrival]);

        device.check_activity(GAP + 45_000, headset_peak(0.001));
        assert_eq!(
            *headset_grants.borrow(),
            [Trigger::Arrival, Trigger::Activity]
        );
    }

    #[test]
    fn asleep_device_sets_no_activity_deadline() {
        let (mut device, headset_grants, _) = audio_device(Some(Presence::Asleep));
        assert_eq!(device.deadline(), None);
        device.check_activity(10 * GAP, |_| panic!("metered for an asleep device"));
        assert_eq!(*headset_grants.borrow(), [Trigger::Arrival]);
    }

    #[test]
    fn awake_only_device_sets_no_audio_deadline_or_meter_check() {
        let (mut device, headset_grants, _) = activity_device(
            None,
            Capabilities {
                pushes_battery: false,
                query_wakes: true,
                min_query_gap_ms: GAP,
                audio: false,
                awake_signal: true,
                charging: false,
            },
        );

        assert_eq!(device.deadline(), None);
        device.check_activity(10 * GAP, |_| panic!("metered for an awake-only device"));
        assert_eq!(*headset_grants.borrow(), [Trigger::Arrival]);
    }
}
