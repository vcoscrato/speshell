//! The sound server, as PulseAudio speaks: a speaker and a microphone, the headphones' while they are on, and the
//! music player, which has sound open.
use std::{cell::RefCell, ffi::CString, os::unix::net::UnixStream};

use async_io::Async;
use futures_lite::AsyncReadExt;
use pulseaudio::protocol::{self as pa, Command, SubscriptionEventFacility as Facility};

const NORM: u32 = 0x10000;

#[derive(Clone)]
struct Device {
    index: u32,
    name: &'static str,
    label: &'static str,
    volume: pa::ChannelVolume,
    muted: bool,
}

impl Device {
    fn new(index: u32, name: &'static str, label: &'static str, percent: u32) -> Device {
        let mut volume = pa::ChannelVolume::empty();
        volume.push(pa::Volume::from_u32_clamped(NORM * percent / 100));
        Device { index, name, label, volume, muted: false }
    }

    fn props(&self) -> pa::Props {
        let mut props = pa::Props::new();
        if self.name.starts_with("bluez") {
            props.set(pa::Prop::DeviceBus, c"bluetooth");
            props.set(pa::Prop::DeviceFormFactor, c"headphone");
        } else {
            props.set(pa::Prop::DeviceBus, c"pci");
        }
        props
    }

    fn texts(&self) -> (CString, Option<CString>) {
        (CString::new(self.name).unwrap_or_default(), CString::new(self.label).ok())
    }

    fn sink(&self) -> pa::SinkInfo {
        let (name, description) = self.texts();
        let props = self.props();
        pa::SinkInfo { name, description, props, cvolume: self.volume, muted: self.muted, ..pa::SinkInfo::new_dummy(self.index) }
    }

    fn source(&self) -> pa::SourceInfo {
        let (name, description) = self.texts();
        let like = pa::SinkInfo::new_dummy(self.index);
        pa::SourceInfo {
            index: self.index,
            name,
            description,
            props: self.props(),
            cvolume: self.volume,
            muted: self.muted,
            sample_spec: like.sample_spec,
            channel_map: like.channel_map,
            ..Default::default()
        }
    }

    fn stream(&self) -> pa::SinkInputInfo {
        let like = pa::SinkInfo::new_dummy(self.index);
        let mut props = pa::Props::new();
        props.set(pa::Prop::ApplicationName, self.texts().0);
        pa::SinkInputInfo {
            index: self.index,
            props,
            cvolume: self.volume,
            muted: self.muted,
            has_volume: true,
            volume_writable: true,
            sample_spec: like.sample_spec,
            channel_map: like.channel_map,
            ..Default::default()
        }
    }
}

/// The speakers, or the microphones, and the one in use.
struct End {
    devices: Vec<Device>,
    default: &'static str,
}

struct Sound {
    ends: [Option<End>; 2],
    music: Device,
    /// Who hears of changes.
    subscribed: Vec<UnixStream>,
}

thread_local! {
    static SOUND: RefCell<Sound> =
        RefCell::new(Sound { ends: [None, None], music: Device::new(5, "Music", "Music", 80), subscribed: Vec::new() });
}

const HEADPHONES: [(u32, &str, &str, u32); 2] =
    [(3, "bluez_output.38_18_4C_00_10_01.1", "Headphones", 30), (4, "bluez_input.38_18_4C_00_10_01.0", "Headset", 60)];

fn with<T>(output: bool, f: impl FnOnce(&mut End) -> T) -> T {
    SOUND.with_borrow_mut(|s| {
        let end = &mut s.ends[usize::from(!output)];
        f(end.get_or_insert_with(|| {
            let built_in = if output {
                Device::new(1, "alsa_output.pci-0000_00_1f.3.analog-stereo", "Speakers", 48)
            } else {
                Device::new(2, "alsa_input.pci-0000_00_1f.3.analog-stereo", "Microphone", 70)
            };
            End { default: built_in.name, devices: vec![built_in] }
        }))
    })
}

fn tell(what: Facility) {
    let event = Command::SubscribeEvent(pa::SubscriptionEvent { event_facility: what, event_type: pa::SubscriptionEventType::Changed, index: None });
    SOUND.with_borrow_mut(|s| s.subscribed.retain_mut(|to| pa::write_command_message(to, u32::MAX, &event, pa::MAX_VERSION).is_ok()));
}

pub fn headphones(on: bool) {
    for (output, (index, name, label, percent)) in [true, false].into_iter().zip(HEADPHONES) {
        with(output, |end| {
            end.devices.retain(|d| d.name != name);
            if on {
                end.devices.push(Device::new(index, name, label, percent));
            } else if end.default == name {
                end.default = end.devices[0].name;
            }
        });
        tell(if output { Facility::Sink } else { Facility::Source });
    }
    tell(Facility::Server);
}

fn change(output: bool, index: Option<u32>, f: impl FnOnce(&mut Device)) {
    with(output, |end| end.devices.iter_mut().find(|d| Some(d.index) == index).map(f));
    tell(if output { Facility::Sink } else { Facility::Source });
}

fn change_music(f: impl FnOnce(&mut Device)) {
    SOUND.with_borrow_mut(|s| f(&mut s.music));
    tell(Facility::SinkInput);
}

fn pick(output: bool, name: CString) {
    with(output, |end| {
        if let Some(device) = end.devices.iter().find(|d| d.name.as_bytes() == name.as_bytes()) {
            end.default = device.name;
        }
    });
    tell(Facility::Server);
}

fn answer(mut to: &UnixStream, seq: u32, command: Command) -> Result<(), pa::ProtocolError> {
    const V: u16 = pa::MAX_VERSION;
    match command {
        Command::Auth(_) => return pa::write_reply_message(&mut to, seq, &pa::AuthReply { version: V, use_memfd: false, use_shm: false }, V),
        Command::SetClientName(_) => return pa::write_reply_message(&mut to, seq, &pa::SetClientNameReply { client_id: 1 }, V),
        Command::Subscribe(_) => {
            if let Ok(to) = to.try_clone() {
                SOUND.with_borrow_mut(|s| s.subscribed.push(to));
            }
        }
        Command::GetServerInfo => {
            let name = |output| with(output, |end| CString::new(end.default).ok());
            let info = pa::ServerInfo { default_sink_name: name(true), default_source_name: name(false), ..Default::default() };
            return pa::write_reply_message(&mut to, seq, &info, V);
        }
        Command::GetSinkInfoList => {
            let sinks: pa::SinkInfoList = with(true, |end| end.devices.iter().map(Device::sink).collect());
            return pa::write_reply_message(&mut to, seq, &sinks, V);
        }
        Command::GetSourceInfoList => {
            let sources: pa::SourceInfoList = with(false, |end| end.devices.iter().map(Device::source).collect());
            return pa::write_reply_message(&mut to, seq, &sources, V);
        }
        Command::GetSinkInputInfoList => {
            let streams: pa::SinkInputInfoList = vec![SOUND.with_borrow(|s| s.music.stream())];
            return pa::write_reply_message(&mut to, seq, &streams, V);
        }
        Command::SetSinkInputMute(p) => change_music(|d| d.muted = p.mute),
        Command::SetSinkInputVolume(p) => change_music(|d| d.volume = p.volume),
        Command::SetSinkMute(p) => change(true, p.device_index, |d| d.muted = p.mute),
        Command::SetSourceMute(p) => change(false, p.device_index, |d| d.muted = p.mute),
        Command::SetSinkVolume(p) => change(true, p.device_index, |d| d.volume = p.volume),
        Command::SetSourceVolume(p) => change(false, p.device_index, |d| d.volume = p.volume),
        Command::SetDefaultSink(name) => pick(true, name),
        Command::SetDefaultSource(name) => pick(false, name),
        other => {
            eprintln!("The page's sound server has no answer to {:?}", other.tag());
            return pa::write_error(&mut to, seq, &pa::PulseError::NotImplemented);
        }
    }
    pa::write_ack_message(&mut to, seq)
}

fn serve(shell: UnixStream) {
    let _ = slint::spawn_local(async move {
        let Ok(mut shell) = Async::new(shell) else { return };
        let mut head = [0; pa::DESCRIPTOR_SIZE];
        while shell.read_exact(&mut head).await.is_ok() {
            let Ok(about) = pa::read_descriptor(&mut head.as_slice()) else { break };
            let mut message = head.to_vec();
            message.resize(head.len() + about.length as usize, 0);
            if shell.read_exact(&mut message[head.len()..]).await.is_err() {
                break;
            }
            let done = pa::read_command_message(&mut message.as_slice(), pa::MAX_VERSION).and_then(|(seq, command)| answer(shell.get_ref(), seq, command));
            if let Err(e) = done {
                eprintln!("The page's sound server: {e}");
            }
        }
    });
}

pub fn start() {
    std::net::serve("/run/user/1000/pulse/native", serve);
}
