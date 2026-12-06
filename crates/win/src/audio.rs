use std::collections::BTreeSet;
use std::marker::PhantomData;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use windows::Win32::Devices::Properties::DEVPKEY_Device_ContainerId;
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::{
    AudioSessionDisconnectReason, AudioSessionState, AudioSessionStateActive,
    AudioSessionStateExpired, DEVICE_STATE, DEVICE_STATE_ACTIVE, EDataFlow, ERole,
    IAudioSessionControl, IAudioSessionEvents, IAudioSessionEvents_Impl, IAudioSessionManager2,
    IAudioSessionNotification, IAudioSessionNotification_Impl, IMMDevice, IMMDeviceEnumerator,
    IMMNotificationClient, IMMNotificationClient_Impl, MMDeviceEnumerator, eRender,
};
use windows::Win32::System::Com::StructuredStorage::PropVariantClear;
use windows::Win32::System::Com::{
    CLSCTX_ALL, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
    CoUninitialize, STGM_READ,
};
use windows::Win32::System::Variant::VT_CLSID;
use windows::core::{BOOL, GUID, PCWSTR, Ref, Result, implement};

use crate::hid_enum::{ContainerId, container_id};
use crate::reactor::{OsEvent, Poster};

pub(crate) struct Mta(PhantomData<*const ()>);

impl Mta {
    pub(crate) fn enter() -> Result<Mta> {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok()?;
        Ok(Mta(PhantomData))
    }
}

impl Drop for Mta {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

pub struct AudioGuard(Sender<Message>);

impl Drop for AudioGuard {
    fn drop(&mut self) {
        let _ = self.0.send(Message::Stop);
    }
}

pub fn start(poster: Poster) -> Result<AudioGuard> {
    let (sender, messages) = mpsc::channel();
    let own = sender.clone();
    thread::Builder::new()
        .name("batterysight-audio".into())
        .spawn(move || {
            let _mta = match Mta::enter() {
                Ok(mta) => mta,
                Err(_) => return unavailable(&poster, "com"),
            };

            let messages = messages;
            match Activity::new(own, poster.clone()) {
                Ok(mut activity) => activity.run(&messages),
                Err(stage) => unavailable(&poster, stage),
            }
        })?;
    Ok(AudioGuard(sender))
}

fn unavailable(poster: &Poster, stage: &'static str) {
    poster.post(OsEvent::AudioUnavailable { stage });
}

pub fn peak(container: &ContainerId) -> Option<f32> {
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER) }.ok()?;
    render_endpoints(&enumerator)
        .ok()?
        .into_iter()
        .filter(|device| endpoint_container(device).as_ref() == Some(container))
        .filter_map(|device| {
            let meter: IAudioMeterInformation =
                unsafe { device.Activate(CLSCTX_ALL, None) }.ok()?;

            unsafe { meter.GetPeakValue() }.ok()
        })
        .reduce(f32::max)
}

fn render_endpoints(enumerator: &IMMDeviceEnumerator) -> Result<Vec<IMMDevice>> {
    let devices = unsafe { enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) }?;

    let count = unsafe { devices.GetCount() }?;
    Ok((0..count)
        .filter_map(|index| unsafe { devices.Item(index) }.ok())
        .collect())
}

fn endpoint_container(device: &IMMDevice) -> Option<ContainerId> {
    let key = PROPERTYKEY {
        fmtid: DEVPKEY_Device_ContainerId.fmtid,
        pid: DEVPKEY_Device_ContainerId.pid,
    };

    let store = unsafe { device.OpenPropertyStore(STGM_READ) }.ok()?;

    let mut value = unsafe { store.GetValue(&key) }.ok()?;

    let container = unsafe {
        let inner = &value.Anonymous.Anonymous;
        let guid = inner.Anonymous.puuid;
        (inner.vt == VT_CLSID && !guid.is_null())
            .then(|| container_id(&*guid))
            .flatten()
    };

    let _ = unsafe { PropVariantClear(&mut value) };
    container
}

enum Message {
    Created {
        generation: u64,
        container: ContainerId,
        session: Session,
    },

    State {
        id: u64,
        state: SessionState,
    },

    Endpoints,
    Stop,
}

struct Session(IAudioSessionControl);

unsafe impl Send for Session {}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SessionState {
    Active,
    Inactive,

    Gone,
}

impl From<AudioSessionState> for SessionState {
    fn from(state: AudioSessionState) -> Self {
        if state == AudioSessionStateActive {
            SessionState::Active
        } else if state == AudioSessionStateExpired {
            SessionState::Gone
        } else {
            SessionState::Inactive
        }
    }
}

#[implement(IMMNotificationClient)]
struct EndpointWatch(Sender<Message>);

impl IMMNotificationClient_Impl for EndpointWatch_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        let _ = self.0.send(Message::Endpoints);
        Ok(())
    }

    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        let _ = self.0.send(Message::Endpoints);
        Ok(())
    }

    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        let _ = self.0.send(Message::Endpoints);
        Ok(())
    }

    fn OnDefaultDeviceChanged(&self, _: EDataFlow, _: ERole, _: &PCWSTR) -> Result<()> {
        Ok(())
    }

    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

#[implement(IAudioSessionNotification)]
struct NewSessions {
    generation: u64,
    container: ContainerId,
    sender: Sender<Message>,
}

impl IAudioSessionNotification_Impl for NewSessions_Impl {
    fn OnSessionCreated(&self, session: Ref<IAudioSessionControl>) -> Result<()> {
        if let Some(session) = session.cloned() {
            let _ = self.sender.send(Message::Created {
                generation: self.generation,
                container: self.container,
                session: Session(session),
            });
        }
        Ok(())
    }
}

#[implement(IAudioSessionEvents)]
struct SessionWatch {
    id: u64,
    sender: Sender<Message>,
}

impl SessionWatch_Impl {
    fn send(&self, state: SessionState) {
        let _ = self.sender.send(Message::State { id: self.id, state });
    }
}

impl IAudioSessionEvents_Impl for SessionWatch_Impl {
    fn OnDisplayNameChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> {
        Ok(())
    }

    fn OnIconPathChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> {
        Ok(())
    }

    fn OnSimpleVolumeChanged(&self, _: f32, _: BOOL, _: *const GUID) -> Result<()> {
        Ok(())
    }

    fn OnChannelVolumeChanged(&self, _: u32, _: *const f32, _: u32, _: *const GUID) -> Result<()> {
        Ok(())
    }

    fn OnGroupingParamChanged(&self, _: *const GUID, _: *const GUID) -> Result<()> {
        Ok(())
    }

    fn OnStateChanged(&self, state: AudioSessionState) -> Result<()> {
        self.send(state.into());
        Ok(())
    }

    fn OnSessionDisconnected(&self, _: AudioSessionDisconnectReason) -> Result<()> {
        self.send(SessionState::Gone);
        Ok(())
    }
}

struct Tracked {
    id: u64,
    container: ContainerId,
    control: IAudioSessionControl,
    events: IAudioSessionEvents,
    active: bool,
}

struct Endpoint {
    manager: IAudioSessionManager2,
    notification: IAudioSessionNotification,
}

struct Activity {
    sender: Sender<Message>,
    poster: Poster,
    enumerator: IMMDeviceEnumerator,
    endpoint_watch: IMMNotificationClient,

    generation: u64,
    endpoints: Vec<Endpoint>,
    sessions: Vec<Tracked>,
    next_id: u64,
    posted: BTreeSet<ContainerId>,
}

impl Activity {
    fn new(sender: Sender<Message>, poster: Poster) -> std::result::Result<Activity, &'static str> {
        let enumerator: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER) }
                .map_err(|_| "enumerator")?;
        let endpoint_watch: IMMNotificationClient = EndpointWatch(sender.clone()).into();

        unsafe { enumerator.RegisterEndpointNotificationCallback(&endpoint_watch) }
            .map_err(|_| "notifications")?;
        let mut activity = Activity {
            sender,
            poster,
            enumerator,
            endpoint_watch,
            generation: 0,
            endpoints: Vec::new(),
            sessions: Vec::new(),
            next_id: 0,
            posted: BTreeSet::new(),
        };
        activity.rescan();
        Ok(activity)
    }

    fn run(&mut self, messages: &Receiver<Message>) {
        while let Ok(message) = messages.recv() {
            match message {
                Message::Created {
                    generation,
                    container,
                    session,
                } => {
                    if generation == self.generation {
                        self.track(container, session.0);
                        self.publish();
                    }
                }
                Message::State { id, state } => self.on_state(id, state),
                Message::Endpoints => self.rescan(),
                Message::Stop => return,
            }
        }
    }

    fn rescan(&mut self) {
        self.release();
        self.generation += 1;
        let Ok(devices) = render_endpoints(&self.enumerator) else {
            unavailable(&self.poster, "endpoints");
            self.publish();
            return;
        };
        for device in devices {
            if let Some(container) = endpoint_container(&device)
                && self.watch(&device, container).is_err()
            {
                unavailable(&self.poster, "sessions");
            }
        }
        self.publish();
    }

    fn watch(&mut self, device: &IMMDevice, container: ContainerId) -> Result<()> {
        let manager: IAudioSessionManager2 = unsafe { device.Activate(CLSCTX_ALL, None) }?;
        let notification: IAudioSessionNotification = NewSessions {
            generation: self.generation,
            container,
            sender: self.sender.clone(),
        }
        .into();

        unsafe { manager.RegisterSessionNotification(&notification) }?;

        let sessions = unsafe { manager.GetSessionEnumerator() };
        self.endpoints.push(Endpoint {
            manager,
            notification,
        });
        let sessions = sessions?;

        for index in 0..unsafe { sessions.GetCount() }? {
            if let Ok(control) = unsafe { sessions.GetSession(index) } {
                self.track(container, control);
            }
        }
        Ok(())
    }

    fn track(&mut self, container: ContainerId, control: IAudioSessionControl) {
        let id = self.next_id;
        self.next_id += 1;
        let events: IAudioSessionEvents = SessionWatch {
            id,
            sender: self.sender.clone(),
        }
        .into();

        if unsafe { control.RegisterAudioSessionNotification(&events) }.is_err() {
            return;
        }

        let state = unsafe { control.GetState() }.map_or(SessionState::Inactive, Into::into);
        if state == SessionState::Gone {
            forget(&control, &events);
            return;
        }
        self.sessions.push(Tracked {
            id,
            container,
            control,
            events,
            active: state == SessionState::Active,
        });
    }

    fn on_state(&mut self, id: u64, state: SessionState) {
        let Some(index) = self.sessions.iter().position(|session| session.id == id) else {
            return;
        };
        match state {
            SessionState::Gone => {
                let gone = self.sessions.swap_remove(index);
                forget(&gone.control, &gone.events);
            }
            state => self.sessions[index].active = state == SessionState::Active,
        }
        self.publish();
    }

    fn publish(&mut self) {
        let active: BTreeSet<ContainerId> = self
            .sessions
            .iter()
            .filter(|session| session.active)
            .map(|session| session.container)
            .collect();
        for &container in active.difference(&self.posted) {
            self.poster.post(OsEvent::AudioActive {
                container,
                active: true,
            });
        }
        for &container in self.posted.difference(&active) {
            self.poster.post(OsEvent::AudioActive {
                container,
                active: false,
            });
        }
        self.posted = active;
    }

    fn release(&mut self) {
        for session in self.sessions.drain(..) {
            forget(&session.control, &session.events);
        }
        for endpoint in self.endpoints.drain(..) {
            let _ = unsafe {
                endpoint
                    .manager
                    .UnregisterSessionNotification(&endpoint.notification)
            };
        }
    }
}

impl Drop for Activity {
    fn drop(&mut self) {
        self.release();

        let _ = unsafe {
            self.enumerator
                .UnregisterEndpointNotificationCallback(&self.endpoint_watch)
        };
    }
}

fn forget(control: &IAudioSessionControl, events: &IAudioSessionEvents) {
    let _ = unsafe { control.UnregisterAudioSessionNotification(events) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Devices::Properties::DEVPKEY_Device_FriendlyName;
    use windows::Win32::System::Variant::VT_LPWSTR;

    use crate::hid_enum::container_hex;

    fn endpoint_name(device: &IMMDevice) -> String {
        let key = PROPERTYKEY {
            fmtid: DEVPKEY_Device_FriendlyName.fmtid,
            pid: DEVPKEY_Device_FriendlyName.pid,
        };

        unsafe {
            let Ok(store) = device.OpenPropertyStore(STGM_READ) else {
                return String::new();
            };
            let Ok(mut value) = store.GetValue(&key) else {
                return String::new();
            };
            let inner = &value.Anonymous.Anonymous;
            let name = if inner.vt == VT_LPWSTR {
                inner.Anonymous.pwszVal.to_string().unwrap_or_default()
            } else {
                String::new()
            };
            let _ = PropVariantClear(&mut value);
            name
        }
    }

    #[test]
    #[ignore = "reads the audio endpoints of this machine"]
    fn print_render_endpoints() {
        let _mta = Mta::enter().unwrap();

        let enumerator: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER) }.unwrap();
        for device in render_endpoints(&enumerator).unwrap() {
            let container = endpoint_container(&device);
            println!(
                "container {}  peak {:?}  {}",
                container.as_ref().map_or("-".into(), container_hex),
                container.as_ref().and_then(peak),
                endpoint_name(&device),
            );
        }
    }

    #[test]
    #[ignore = "watches the audio sessions of this machine"]
    fn print_audio_activity() {
        use std::time::{Duration, Instant};

        use crate::reactor::Reactor;

        let mut reactor = Reactor::new().unwrap();
        let guard = start(reactor.poster()).unwrap();
        let end = Instant::now() + Duration::from_secs(20);
        while Instant::now() < end {
            let left = end.saturating_duration_since(Instant::now()).as_millis() as u64;
            for event in reactor.wait(Some(left), 0) {
                match event {
                    OsEvent::AudioActive { container, active } => {
                        println!("{} {}", container_hex(&container), active);
                    }
                    OsEvent::AudioUnavailable { stage } => println!("unavailable {stage}"),
                    _ => {}
                }
            }
        }
        drop(guard);
    }
}
