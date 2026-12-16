//! PipeWire audio graph integration.
//!
//! A dedicated thread owns a PipeWire connection and keeps a model of the
//! graph (`graph::Graph`). It answers three questions for the rest of the
//! application: which node carries our microphone to the phone (so it can be
//! muted), whether call audio is actually routed, and it can make PipeWire
//! close the phone's call audio link so the phone takes a call's audio back.
//! Nothing here guesses node names: HFP nodes are identified from the
//! properties PipeWire and WirePlumber put on them.

pub mod graph;
pub mod pod;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use pipewire::context::ContextRc;
use pipewire::core::CoreRc;
use pipewire::device::{Device, DeviceChangeMask, DeviceListener};
use pipewire::link::Link;
use pipewire::main_loop::MainLoopRc;
use pipewire::metadata::{Metadata, MetadataListener};
use pipewire::node::{Node, NodeChangeMask, NodeListener};
use pipewire::properties::PropertiesBox;
use pipewire::registry::{GlobalObject, RegistryRc};
use pipewire::spa::node::command::{NodeCommand, NodeCommandId};
use pipewire::spa::param::ParamType;
use pipewire::spa::support::system::IoFlags;
use pipewire::spa::utils::dict::DictRef;
use pipewire::types::ObjectType;
use tracing::{debug, warn};

use crate::bus::{emit, EventSender};
use crate::core::backoff::Backoff;
use crate::core::event::{AudioCommand, Event};
use crate::core::model::{AudioStatus, HfpAudioStatus};
use graph::{Graph, LinkInfo, NodeInfo, NodeState, PortDirection, PortInfo};

enum Msg {
    Command(AudioCommand),
    Shutdown,
}

/// Handle used by the application to talk to the audio thread.
pub struct AudioHandle {
    tx: Sender<Msg>,
    wake: UnixStream,
    thread: Option<JoinHandle<()>>,
}

impl AudioHandle {
    /// Queues a command. Commands are never blocked by rendering or by other
    /// work on the audio thread.
    pub fn send(&self, command: AudioCommand) {
        if self.tx.send(Msg::Command(command)).is_ok() {
            let _ = (&self.wake).write(&[1]);
        }
    }

    fn shutdown(&mut self) {
        if self.thread.is_none() {
            return;
        }
        let _ = self.tx.send(Msg::Shutdown);
        let _ = (&self.wake).write(&[1]);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for AudioHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Starts the audio thread.
pub fn spawn(events: EventSender) -> AudioHandle {
    let (tx, rx) = std::sync::mpsc::channel();
    let (wake_rx, wake_tx) = UnixStream::pair().expect("socket pair");
    let _ = wake_rx.set_nonblocking(true);
    let _ = wake_tx.set_nonblocking(true);
    let thread = std::thread::Builder::new()
        .name("bluecall-audio".to_string())
        .spawn(move || run(events, Arc::new(Mutex::new(rx)), wake_rx))
        .expect("spawn audio thread");
    AudioHandle {
        tx,
        wake: wake_tx,
        thread: Some(thread),
    }
}

/// What the application asked for that must survive a PipeWire restart:
/// which phone to watch and which phones have a call with audio.
#[derive(Clone, Default)]
struct Intent {
    watched: Option<String>,
    calls: HashMap<String, CallAudio>,
}

impl Intent {
    /// Records a command received while PipeWire is away. One-shot requests
    /// (mute, suspend, resume) cannot be carried out then and are dropped;
    /// the interface already shows audio as unavailable.
    fn remember(&mut self, command: AudioCommand) {
        match command {
            AudioCommand::WatchPhone { address } => self.watched = address,
            AudioCommand::SetCallActive {
                address,
                active,
                manage_routing,
            } => {
                if active {
                    self.calls.insert(address, CallAudio { manage_routing });
                } else {
                    self.calls.remove(&address);
                }
            }
            _ => {}
        }
    }
}

fn run(events: EventSender, rx: Arc<Mutex<Receiver<Msg>>>, wake: UnixStream) {
    pipewire::init();
    let mut backoff = Backoff::new(Duration::from_millis(500), Duration::from_secs(30));
    let mut intent = Intent::default();
    // An outage is reported once, not on every retry.
    let mut reported = false;
    loop {
        let session = run_session(
            events.clone(),
            rx.clone(),
            wake.try_clone().ok(),
            &mut intent,
        );
        let shutdown = match session {
            Ok(shutdown) => {
                backoff.reset();
                reported = false;
                shutdown
            }
            Err(err) if reported => {
                debug!(%err, "PipeWire is still not available");
                false
            }
            Err(err) => {
                reported = true;
                warn!(%err, "PipeWire is not available; retrying quietly");
                false
            }
        };
        emit(&events, Event::AudioStatusChanged(AudioStatus::default()));
        if shutdown || wait_for_retry(&rx, backoff.next_delay(), &mut intent) {
            break;
        }
    }
}

/// Waits before reconnecting to PipeWire. Returns true when the thread should
/// exit instead.
fn wait_for_retry(rx: &Arc<Mutex<Receiver<Msg>>>, delay: Duration, intent: &mut Intent) -> bool {
    let deadline = std::time::Instant::now() + delay;
    let Ok(rx) = rx.lock() else {
        return true;
    };
    loop {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        match rx.recv_timeout(remaining) {
            Ok(Msg::Shutdown) => return true,
            Ok(Msg::Command(command)) => intent.remember(command),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => return false,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return true,
        }
    }
}

// ---------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------

/// Events collected by PipeWire callbacks for the audio thread.
///
/// Callbacks only push; the first push after the queue was drained writes one
/// byte to a socket the loop watches, so the thread sleeps while nothing
/// happens and no callback ever runs while the state is borrowed.
#[derive(Clone)]
struct Inbox {
    queue: Rc<RefCell<VecDeque<GraphEvent>>>,
    signalled: Rc<Cell<bool>>,
    notify: Rc<UnixStream>,
}

impl Inbox {
    fn new(notify: UnixStream) -> Self {
        Self {
            queue: Rc::new(RefCell::new(VecDeque::new())),
            signalled: Rc::new(Cell::new(false)),
            notify: Rc::new(notify),
        }
    }

    fn push(&self, event: GraphEvent) {
        self.queue.borrow_mut().push_back(event);
        if !self.signalled.replace(true) {
            let _ = (&*self.notify).write(&[1]);
        }
    }

    fn pop(&self) -> Option<GraphEvent> {
        self.queue.borrow_mut().pop_front()
    }

    /// Called by the loop once it woke up for the pending byte.
    fn acknowledge(&self) {
        self.signalled.set(false);
    }
}

enum GraphEvent {
    GlobalAdded(GlobalObject<PropertiesBox>),
    GlobalRemoved(u32),
    NodeInfo {
        id: u32,
        state: NodeState,
        input_ports: u32,
        output_ports: u32,
        properties: Option<HashMap<String, String>>,
    },
    NodeProps {
        id: u32,
        bytes: Vec<u8>,
    },
    CardInfo {
        id: u32,
        address: Option<String>,
    },
    CardProfile {
        id: u32,
        /// True for the active `Profile`, false for an `EnumProfile` entry.
        active: bool,
        bytes: Vec<u8>,
    },
    Metadata {
        key: String,
        value: Option<String>,
    },
    ServerInfo {
        name: String,
        version: String,
    },
    Command(Msg),
}

fn dict_map(dict: &DictRef) -> HashMap<String, String> {
    dict.iter()
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect()
}

fn map_state(state: pipewire::node::NodeState<'_>) -> NodeState {
    match state {
        pipewire::node::NodeState::Error(_) => NodeState::Error,
        pipewire::node::NodeState::Creating => NodeState::Creating,
        pipewire::node::NodeState::Suspended => NodeState::Suspended,
        pipewire::node::NodeState::Idle => NodeState::Idle,
        pipewire::node::NodeState::Running => NodeState::Running,
    }
}

/// Extracts the device name from a `default.audio.*` metadata value such as
/// `{"name":"alsa_output.pci-0000_00_1f.3.analog-stereo"}`.
fn metadata_device_name(value: &str) -> Option<String> {
    serde_json::from_str::<serde_json::Value>(value)
        .ok()?
        .get("name")?
        .as_str()
        .map(str::to_string)
}

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

struct NodeProxy {
    node: Node,
    _listener: NodeListener,
    /// `Props` are only requested once the proxy is bound (see `NodeInfo`).
    subscribed: bool,
}

/// A Bluetooth card (PipeWire device) and what is known about its profiles.
struct CardProxy {
    device: Device,
    _listener: DeviceListener,
    /// Profiles are only requested once the proxy is bound (see `CardInfo`).
    subscribed: bool,
    /// `api.bluez5.address` of the card.
    address: Option<String>,
    /// Indexes of the profiles the card offers, by name (`EnumProfile`).
    profiles: HashMap<String, u32>,
    /// Index of the active profile (`Profile`).
    active: Option<u32>,
}

/// The two profile changes that make PipeWire close a phone's call audio
/// link: to `off`, and back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ProfileCycle {
    off: u32,
    restore: u32,
}

/// Name of the profile PipeWire gives a card whose remote side is a phone.
const PHONE_PROFILE: &str = "audio-gateway";

/// Picks the profiles for [`ProfileCycle`]: the card's `off` profile and the
/// one that was active, or the phone profile when the card reports none (or
/// is already `off`).
fn profile_cycle(profiles: &HashMap<String, u32>, active: Option<u32>) -> Option<ProfileCycle> {
    let off = *profiles.get("off")?;
    let restore = active
        .filter(|index| *index != off)
        .or_else(|| profiles.get(PHONE_PROFILE).copied())?;
    Some(ProfileCycle { off, restore })
}

struct MetadataProxy {
    _metadata: Metadata,
    _listener: MetadataListener,
}

#[derive(Clone, Copy)]
struct CallAudio {
    manage_routing: bool,
}

struct State {
    events: EventSender,
    graph: Graph,
    nodes: HashMap<u32, NodeProxy>,
    /// Bluetooth cards, by PipeWire id.
    cards: HashMap<u32, CardProxy>,
    _metadata: Option<MetadataProxy>,
    server_name: String,
    server_version: String,
    /// Phone whose HFP nodes the UI asks about.
    watched: Option<String>,
    /// Phones with a call that has audio.
    calls: HashMap<String, CallAudio>,
    /// Links BlueCall created itself, per phone.
    managed_links: HashMap<String, Vec<Link>>,
    /// Phones whose uplink BlueCall muted.
    muted_by_us: HashSet<String>,
    last_status: Option<AudioStatus>,
    shutdown: bool,
    /// Shared with the PipeWire callbacks; they only ever push events.
    queue: Inbox,
}

impl State {
    fn new(events: EventSender, queue: Inbox, intent: Intent) -> Self {
        Self {
            events,
            queue,
            graph: Graph::default(),
            nodes: HashMap::new(),
            cards: HashMap::new(),
            _metadata: None,
            server_name: String::new(),
            server_version: String::new(),
            watched: intent.watched,
            calls: intent.calls,
            managed_links: HashMap::new(),
            muted_by_us: HashSet::new(),
            last_status: None,
            shutdown: false,
        }
    }

    fn status(&self) -> AudioStatus {
        let hfp = self.watched.as_deref().map(|address| {
            let nodes = self.graph.hfp_nodes(address);
            let source = nodes.loopback_source.or(nodes.downlink);
            HfpAudioStatus {
                address: address.to_string(),
                uplink_node: nodes.uplink,
                downlink_node: nodes.downlink,
                uplink_linked: nodes
                    .uplink
                    .is_some_and(|uplink| self.graph.uplink_linked(uplink)),
                downlink_linked: source
                    .is_some_and(|source| self.graph.reaches_sink(source, nodes.uplink)),
                uplink_muted: nodes
                    .uplink
                    .and_then(|uplink| self.graph.node(uplink))
                    .and_then(|node| node.mute)
                    .unwrap_or(false),
                managed_links: self
                    .managed_links
                    .get(address)
                    .map(|l| l.len())
                    .unwrap_or(0),
            }
        });
        AudioStatus {
            connected: true,
            server_name: self.server_name.clone(),
            server_version: self.server_version.clone(),
            default_sink: self.graph.default_sink.clone(),
            default_source: self.graph.default_source.clone(),
            hfp,
        }
    }

    fn emit_status(&mut self) {
        let status = self.status();
        if self.last_status.as_ref() != Some(&status) {
            self.last_status = Some(status.clone());
            if let Some(hfp) = &status.hfp {
                debug!(
                    uplink = ?hfp.uplink_node,
                    downlink = ?hfp.downlink_node,
                    uplink_linked = hfp.uplink_linked,
                    downlink_linked = hfp.downlink_linked,
                    muted = hfp.uplink_muted,
                    "call audio path"
                );
            }
            emit(&self.events, Event::AudioStatusChanged(status));
        }
    }

    fn fail(&self, operation: &str, error: impl Into<String>) {
        emit(
            &self.events,
            Event::AudioCommandFailed {
                operation: operation.to_string(),
                error: error.into(),
            },
        );
    }

    fn handle(&mut self, event: GraphEvent, registry: &RegistryRc, core: &CoreRc) {
        match event {
            GraphEvent::GlobalAdded(global) => self.add_global(global, registry),
            GraphEvent::GlobalRemoved(id) => self.remove_global(id),
            GraphEvent::NodeInfo {
                id,
                state,
                input_ports,
                output_ports,
                properties,
            } => {
                self.graph
                    .update_node_state(id, state, input_ports, output_ports, properties);
                // The first `info` event means the proxy is bound; PipeWire
                // drops method calls made before that, so `Props` (volume and
                // mute) are requested only now.
                if let Some(proxy) = self.nodes.get_mut(&id) {
                    if !proxy.subscribed {
                        proxy.subscribed = true;
                        proxy.node.subscribe_params(&[ParamType::Props]);
                        proxy.node.enum_params(0, Some(ParamType::Props), 0, 1);
                    }
                }
                self.maintain(core);
            }
            GraphEvent::NodeProps { id, bytes } => {
                if let Some(audio) = pod::parse_props(&bytes) {
                    self.graph.set_node_audio(id, audio.volume, audio.mute);
                }
            }
            GraphEvent::CardInfo { id, address } => {
                if let Some(card) = self.cards.get_mut(&id) {
                    if address.is_some() {
                        card.address = address;
                    }
                    // As for nodes: params can only be requested once the
                    // proxy is bound, which the first `info` event signals.
                    if !card.subscribed {
                        card.subscribed = true;
                        card.device
                            .subscribe_params(&[ParamType::EnumProfile, ParamType::Profile]);
                    }
                }
            }
            GraphEvent::CardProfile { id, active, bytes } => {
                if let (Some(card), Some(profile)) =
                    (self.cards.get_mut(&id), pod::parse_profile(&bytes))
                {
                    if active {
                        card.active = Some(profile.index);
                    } else if let Some(name) = profile.name {
                        card.profiles.insert(name, profile.index);
                    }
                }
            }
            GraphEvent::Metadata { key, value } => match key.as_str() {
                "default.audio.sink" => {
                    self.graph.default_sink = value.as_deref().and_then(metadata_device_name)
                }
                "default.audio.source" => {
                    self.graph.default_source = value.as_deref().and_then(metadata_device_name)
                }
                _ => {}
            },
            GraphEvent::ServerInfo { name, version } => {
                self.server_name = name;
                self.server_version = version;
            }
            GraphEvent::Command(Msg::Command(command)) => {
                self.command(command);
                self.maintain(core);
            }
            GraphEvent::Command(Msg::Shutdown) => self.shutdown = true,
        }
    }

    fn add_global(&mut self, global: GlobalObject<PropertiesBox>, registry: &RegistryRc) {
        let id = global.id;
        let props = global.props.as_ref().map(|p| dict_map(p.as_ref()));
        match global.type_ {
            ObjectType::Node => {
                let props = props.unwrap_or_default();
                self.graph.upsert_node(NodeInfo {
                    id,
                    name: props.get("node.name").cloned(),
                    description: props.get("node.description").cloned(),
                    media_class: props.get("media.class").cloned(),
                    properties: props,
                    ..NodeInfo::default()
                });
                match registry.bind::<Node, _>(&global) {
                    Ok(node) => {
                        let info_queue = self.queue.clone();
                        let param_queue = self.queue.clone();
                        let listener = node
                            .add_listener_local()
                            .info(move |info| {
                                info_queue.push(GraphEvent::NodeInfo {
                                    id: info.id(),
                                    state: map_state(info.state()),
                                    input_ports: info.n_input_ports(),
                                    output_ports: info.n_output_ports(),
                                    // Updates only carry the parts that
                                    // changed; an unchanged dictionary
                                    // arrives empty and must not replace
                                    // the known properties.
                                    properties: info
                                        .change_mask()
                                        .contains(NodeChangeMask::PROPS)
                                        .then(|| info.props().map(dict_map))
                                        .flatten()
                                        .filter(|props| !props.is_empty()),
                                });
                            })
                            .param(move |_seq, param_type, _index, _next, param| {
                                if param_type == ParamType::Props {
                                    if let Some(param) = param {
                                        param_queue.push(GraphEvent::NodeProps {
                                            id,
                                            bytes: param.as_bytes().to_vec(),
                                        });
                                    }
                                }
                            })
                            .register();
                        self.nodes.insert(
                            id,
                            NodeProxy {
                                node,
                                _listener: listener,
                                subscribed: false,
                            },
                        );
                    }
                    Err(err) => warn!(%err, id, "cannot bind PipeWire node"),
                }
            }
            ObjectType::Device => {
                // Only Bluetooth cards are of interest: their profile is what
                // holds a phone's call audio link open.
                if props
                    .as_ref()
                    .and_then(|p| p.get("device.api"))
                    .map(String::as_str)
                    != Some("bluez5")
                {
                    return;
                }
                match registry.bind::<Device, _>(&global) {
                    Ok(device) => {
                        let info_queue = self.queue.clone();
                        let param_queue = self.queue.clone();
                        let listener = device
                            .add_listener_local()
                            .info(move |info| {
                                info_queue.push(GraphEvent::CardInfo {
                                    id,
                                    address: info
                                        .change_mask()
                                        .contains(DeviceChangeMask::PROPS)
                                        .then(|| info.props())
                                        .flatten()
                                        .and_then(|props| props.get("api.bluez5.address"))
                                        .map(str::to_string),
                                });
                            })
                            .param(move |_seq, param_type, _index, _next, param| {
                                let active = param_type == ParamType::Profile;
                                if !active && param_type != ParamType::EnumProfile {
                                    return;
                                }
                                if let Some(param) = param {
                                    param_queue.push(GraphEvent::CardProfile {
                                        id,
                                        active,
                                        bytes: param.as_bytes().to_vec(),
                                    });
                                }
                            })
                            .register();
                        self.cards.insert(
                            id,
                            CardProxy {
                                device,
                                _listener: listener,
                                subscribed: false,
                                address: None,
                                profiles: HashMap::new(),
                                active: None,
                            },
                        );
                    }
                    Err(err) => warn!(%err, id, "cannot bind PipeWire device"),
                }
            }
            ObjectType::Port => {
                let Some(props) = props else { return };
                let Some(node) = props.get("node.id").and_then(|v| v.parse().ok()) else {
                    return;
                };
                let direction = props
                    .get("port.direction")
                    .map(|value| PortDirection::from_property(value))
                    .unwrap_or(PortDirection::Input);
                self.graph.upsert_port(PortInfo {
                    id,
                    node,
                    direction,
                    name: props.get("port.name").cloned(),
                    channel: props.get("audio.channel").cloned(),
                });
            }
            ObjectType::Link => {
                let Some(props) = props else { return };
                let get = |key: &str| props.get(key).and_then(|v| v.parse::<u32>().ok());
                if let (Some(output_node), Some(input_node), Some(output_port), Some(input_port)) = (
                    get("link.output.node"),
                    get("link.input.node"),
                    get("link.output.port"),
                    get("link.input.port"),
                ) {
                    self.graph.upsert_link(LinkInfo {
                        id,
                        output_node,
                        input_node,
                        output_port,
                        input_port,
                    });
                }
            }
            ObjectType::Metadata => {
                if props
                    .as_ref()
                    .and_then(|p| p.get("metadata.name"))
                    .map(String::as_str)
                    != Some("default")
                {
                    return;
                }
                match registry.bind::<Metadata, _>(&global) {
                    Ok(metadata) => {
                        let queue = self.queue.clone();
                        let listener = metadata
                            .add_listener_local()
                            .property(move |_subject, key, _type, value| {
                                if let Some(key) = key {
                                    queue.push(GraphEvent::Metadata {
                                        key: key.to_string(),
                                        value: value.map(str::to_string),
                                    });
                                }
                                0
                            })
                            .register();
                        self._metadata = Some(MetadataProxy {
                            _metadata: metadata,
                            _listener: listener,
                        });
                    }
                    Err(err) => warn!(%err, "cannot bind PipeWire default metadata"),
                }
            }
            _ => {}
        }
    }

    fn remove_global(&mut self, id: u32) {
        self.nodes.remove(&id);
        self.cards.remove(&id);
        self.graph.remove_node(id);
        self.graph.remove_port(id);
        self.graph.remove_link(id);
    }

    fn command(&mut self, command: AudioCommand) {
        match command {
            AudioCommand::Refresh => {}
            AudioCommand::WatchPhone { address } => {
                self.watched = address;
            }
            AudioCommand::SetCallActive {
                address,
                active,
                manage_routing,
            } => {
                if active {
                    self.calls.insert(address, CallAudio { manage_routing });
                } else {
                    self.calls.remove(&address);
                    self.remove_managed_links(&address);
                    if self.muted_by_us.remove(&address) {
                        self.set_mute(&address, false);
                    }
                }
            }
            AudioCommand::SetMute { muted } => {
                let target = self
                    .watched
                    .clone()
                    .or_else(|| self.calls.keys().next().cloned());
                match target {
                    Some(address) => {
                        if self.set_mute(&address, muted) {
                            if muted {
                                self.muted_by_us.insert(address);
                            } else {
                                self.muted_by_us.remove(&address);
                            }
                        }
                    }
                    None => self.fail("mute", "No call audio path for the selected phone."),
                }
            }
            AudioCommand::SuspendHfp { address } => self.release_call_audio(&address),
            AudioCommand::ResumeHfp { address } => {
                self.node_command(&address, NodeCommandId::START)
            }
        }
    }

    /// Mutes or unmutes the phone's uplink node. The real state is reported
    /// back by PipeWire through the node's `Props`.
    fn set_mute(&mut self, address: &str, muted: bool) -> bool {
        let nodes = self.graph.hfp_nodes(address);
        let Some(uplink) = nodes.uplink else {
            self.fail(
                "mute",
                "The phone's outgoing audio path was not found in the PipeWire graph.",
            );
            return false;
        };
        let Some(proxy) = self.nodes.get(&uplink) else {
            self.fail(
                "mute",
                "The phone's outgoing audio path is no longer available.",
            );
            return false;
        };
        let volume = self
            .graph
            .node(uplink)
            .and_then(|node| node.volume)
            .unwrap_or(1.0);
        let props = pod::build_props(volume, muted);
        match props.as_pod() {
            Some(param) => {
                proxy.node.set_param(ParamType::Props, 0, param);
                true
            }
            None => {
                self.fail("mute", "Could not build the mute request.");
                false
            }
        }
    }

    /// The Bluetooth card of the phone with `address`: the one that reports
    /// this address, or else the one the phone's HFP nodes belong to.
    fn card_for(&self, address: &str) -> Option<&CardProxy> {
        self.cards
            .values()
            .find(|card| {
                card.address
                    .as_deref()
                    .is_some_and(|a| a.eq_ignore_ascii_case(address))
            })
            .or_else(|| {
                let nodes = self.graph.hfp_nodes(address);
                [nodes.uplink, nodes.downlink]
                    .into_iter()
                    .flatten()
                    .filter_map(|id| self.graph.node(id)?.prop("device.id")?.parse::<u32>().ok())
                    .find_map(|id| self.cards.get(&id))
            })
    }

    /// Makes PipeWire close the phone's call audio link (SCO), so the phone
    /// takes the audio back while the call and the connection stay up.
    ///
    /// The link belongs to the card, not to its nodes: PipeWire keeps it open
    /// for as long as the profile that owns the phone's HFP nodes is active,
    /// so suspending those nodes leaves it up, and the telephony service has
    /// no method to close it. It is released when the card leaves that
    /// profile. The card is therefore switched to `off` and straight back;
    /// with the link gone the profile comes back without nodes, ready for the
    /// next time the link is opened. Neither change is saved as the card's
    /// preferred profile.
    ///
    /// The result is not reported from here: the transfer counts as done only
    /// once the telephony service shows the link as closed, and is reported
    /// as failed when that does not happen in time.
    fn release_call_audio(&mut self, address: &str) {
        let Some(card) = self.card_for(address) else {
            warn!("cannot release the call audio: the phone has no Bluetooth card in PipeWire");
            return;
        };
        let Some(cycle) = profile_cycle(&card.profiles, card.active) else {
            warn!("cannot release the call audio: the phone's Bluetooth card lacks the profiles for it");
            return;
        };
        let off = pod::build_profile(cycle.off);
        let restore = pod::build_profile(cycle.restore);
        let (Some(off), Some(restore)) = (off.as_pod(), restore.as_pod()) else {
            warn!("cannot release the call audio: the profile request could not be built");
            return;
        };
        debug!(
            off = cycle.off,
            restore = cycle.restore,
            "releasing the call audio link"
        );
        // Both requests are sent together so the card can never be left
        // switched off; PipeWire applies them in order.
        card.device.set_param(ParamType::Profile, 0, off);
        card.device.set_param(ParamType::Profile, 0, restore);
    }

    fn node_command(&mut self, address: &str, command: NodeCommandId) {
        let nodes = self.graph.hfp_nodes(address);
        for id in [nodes.uplink, nodes.downlink].into_iter().flatten() {
            if let Some(proxy) = self.nodes.get(&id) {
                proxy.node.send_command(&NodeCommand::new(command));
            }
        }
    }

    /// Creates the links a call needs when nothing else has done it.
    fn maintain(&mut self, core: &CoreRc) {
        let addresses: Vec<(String, bool)> = self
            .calls
            .iter()
            .map(|(address, call)| (address.clone(), call.manage_routing))
            .collect();
        for (address, manage_routing) in addresses {
            if !manage_routing {
                continue;
            }
            let nodes = self.graph.hfp_nodes(&address);
            let Some(uplink) = nodes.uplink else {
                continue;
            };
            if !self.graph.uplink_linked(uplink) {
                if let Some(source) = self.graph.routing_source() {
                    self.link_nodes(source, uplink, &address, core);
                }
            }
            if let Some(from) = nodes.loopback_source.or(nodes.downlink) {
                if !self.graph.reaches_sink(from, Some(uplink)) {
                    if let Some(sink) = self.graph.routing_sink() {
                        self.link_nodes(from, sink, &address, core);
                    }
                }
            }
        }
    }

    /// Links one output port of `output` to every input port of `input`.
    ///
    /// Call audio is mono, so a single (mono, or first) output port is used
    /// and fanned out to all input channels of the target. The ports are named
    /// explicitly because PipeWire's link factory would otherwise pick a
    /// single port pair and leave the other channels silent.
    fn link_nodes(&mut self, output: u32, input: u32, address: &str, core: &CoreRc) {
        let Some(output_port) = self.graph.source_port(output).map(|p| p.id) else {
            return;
        };
        let input_ports: Vec<u32> = self
            .graph
            .ports_of(input, PortDirection::Input)
            .iter()
            .map(|p| p.id)
            .collect();
        for input_port in input_ports {
            if self
                .graph
                .has_link_ports(output, output_port, input, input_port)
            {
                continue;
            }
            let mut props = PropertiesBox::new();
            props.insert("link.output.node", output.to_string());
            props.insert("link.output.port", output_port.to_string());
            props.insert("link.input.node", input.to_string());
            props.insert("link.input.port", input_port.to_string());
            match core.create_object::<Link>("link-factory", &props) {
                Ok(link) => {
                    debug!(
                        output,
                        output_port, input, input_port, address, "created a call audio link"
                    );
                    self.managed_links
                        .entry(address.to_string())
                        .or_default()
                        .push(link);
                }
                Err(err) => warn!(%err, output, input, "cannot create a call audio link"),
            }
        }
    }

    /// Removes the links BlueCall created for a call. They are not
    /// lingering objects, so dropping the proxies removes them from the graph.
    fn remove_managed_links(&mut self, address: &str) {
        self.managed_links.remove(address);
    }
}

// ---------------------------------------------------------------------------
// Session
// ---------------------------------------------------------------------------

/// Runs one PipeWire connection until the daemon goes away or a shutdown is
/// requested. Returns whether the thread should exit.
fn run_session(
    events: EventSender,
    rx: Arc<Mutex<Receiver<Msg>>>,
    wake: Option<UnixStream>,
    intent: &mut Intent,
) -> Result<bool, pipewire::Error> {
    let main_loop = MainLoopRc::new(None)?;
    let context = ContextRc::new(&main_loop, None)?;
    let core = context.connect_rc(None)?;
    let registry = core.get_registry_rc()?;

    let (notify_rx, notify_tx) = UnixStream::pair().map_err(|_| pipewire::Error::CreationFailed)?;
    let _ = notify_rx.set_nonblocking(true);
    let _ = notify_tx.set_nonblocking(true);
    let queue = Inbox::new(notify_tx);
    let state = Rc::new(RefCell::new(State::new(
        events,
        queue.clone(),
        intent.clone(),
    )));

    let registry_listener = registry
        .add_listener_local()
        .global({
            let queue = queue.clone();
            move |global| {
                queue.push(GraphEvent::GlobalAdded(global.to_owned()));
            }
        })
        .global_remove({
            let queue = queue.clone();
            move |id| queue.push(GraphEvent::GlobalRemoved(id))
        })
        .register();

    let core_listener = core
        .add_listener_local()
        .info({
            let queue = queue.clone();
            move |info| {
                queue.push(GraphEvent::ServerInfo {
                    name: info.name().to_string(),
                    version: info.version().to_string(),
                });
            }
        })
        .error({
            let main_loop = main_loop.clone();
            move |id, _seq, res, message| {
                // Only a broken connection ends the session. Errors about a
                // single object (for example a link that was already removed
                // by the session manager) are harmless.
                if id == pipewire::core::PW_ID_CORE && res == -libc_epipe() {
                    warn!(message, "lost the PipeWire connection");
                    main_loop.quit();
                } else {
                    debug!(id, res, message, "PipeWire reported an error");
                }
            }
        })
        .register();

    // Commands arrive through a socket so the loop wakes up immediately.
    let _io = wake.map(|wake| {
        let queue = queue.clone();
        let rx = rx.clone();
        main_loop.loop_().add_io(wake, IoFlags::IN, move |stream| {
            let mut buffer = [0u8; 64];
            while let Ok(read) = stream.read(&mut buffer) {
                if read == 0 {
                    break;
                }
            }
            if let Ok(rx) = rx.lock() {
                while let Ok(msg) = rx.try_recv() {
                    queue.push(GraphEvent::Command(msg));
                }
            }
        })
    });

    // Registry, node and command events are applied here, outside of any
    // PipeWire callback, whenever the inbox signals that something arrived.
    let _events = main_loop.loop_().add_io(notify_rx, IoFlags::IN, {
        let queue = queue.clone();
        let registry = registry.clone();
        let core = core.clone();
        let main_loop = main_loop.clone();
        let state = state.clone();
        move |stream| {
            let mut buffer = [0u8; 64];
            while let Ok(read) = stream.read(&mut buffer) {
                if read == 0 {
                    break;
                }
            }
            queue.acknowledge();
            while let Some(event) = queue.pop() {
                state.borrow_mut().handle(event, &registry, &core);
            }
            state.borrow_mut().emit_status();
            if state.borrow().shutdown {
                main_loop.quit();
            }
        }
    });

    main_loop.run();
    debug!("PipeWire session ended");
    drop(_events);
    drop(_io);
    drop(core_listener);
    drop(registry_listener);
    let state = state.borrow();
    intent.watched = state.watched.clone();
    intent.calls = state.calls.clone();
    Ok(state.shutdown)
}

/// `EPIPE`, the result PipeWire reports when the daemon connection breaks.
const fn libc_epipe() -> i32 {
    32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profiles(list: &[(&str, u32)]) -> HashMap<String, u32> {
        list.iter()
            .map(|(name, index)| (name.to_string(), *index))
            .collect()
    }

    #[test]
    fn call_audio_is_released_through_off_and_back_to_the_active_profile() {
        let phone = profiles(&[("off", 0), ("audio-gateway", 65536)]);
        assert_eq!(
            profile_cycle(&phone, Some(65536)),
            Some(ProfileCycle {
                off: 0,
                restore: 65536
            })
        );
        // Indexes come from the card, not from assumptions about them.
        let other = profiles(&[("off", 7), ("audio-gateway", 3), ("a2dp-sink", 4)]);
        assert_eq!(
            profile_cycle(&other, Some(4)),
            Some(ProfileCycle { off: 7, restore: 4 })
        );
    }

    #[test]
    fn the_phone_profile_is_restored_when_no_other_profile_is_active() {
        let phone = profiles(&[("off", 0), ("audio-gateway", 65536)]);
        let expected = Some(ProfileCycle {
            off: 0,
            restore: 65536,
        });
        // Active profile not reported yet.
        assert_eq!(profile_cycle(&phone, None), expected);
        // The card must not be left off.
        assert_eq!(profile_cycle(&phone, Some(0)), expected);
    }

    #[test]
    fn nothing_is_switched_without_a_way_back() {
        // No profile list yet.
        assert_eq!(profile_cycle(&HashMap::new(), Some(65536)), None);
        // No `off` profile to release the link with.
        assert_eq!(
            profile_cycle(&profiles(&[("audio-gateway", 65536)]), Some(65536)),
            None
        );
        // Off already and no phone profile to return to.
        assert_eq!(
            profile_cycle(&profiles(&[("off", 0), ("a2dp-sink", 4)]), Some(0)),
            None
        );
        assert_eq!(
            profile_cycle(&profiles(&[("off", 0), ("a2dp-sink", 4)]), None),
            None
        );
    }
}
