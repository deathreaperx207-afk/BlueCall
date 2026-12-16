//! Checks against a *live* PipeWire daemon.
//!
//! * the `Props` pod BlueCall builds for mute must be accepted by a real node,
//!   and the `Props` PipeWire sends back must parse;
//! * suspend / start commands must be delivered and change the node's state;
//! * links created the way BlueCall routes call audio (one per port pair, with
//!   explicit ports) must appear in the registry and disappear when destroyed;
//! * releasing call audio must switch the phone's Bluetooth card to `off` and
//!   back, in that order and without saving either profile. This one runs
//!   BlueCall's audio thread against a stand-in card
//!   (`tests/support/fake-bt-card.c`) that `scripts/test-pipewire-live.sh`
//!   builds and starts; it is skipped without it.
//!
//! The tests need `pipewire` running and at least one ordinary `Audio/Sink`
//! and `Audio/Source` node with ports, for example:
//!
//! ```sh
//! pw-loopback -n src -o '{media.class=Audio/Source node.name=bc-test-source}' &
//! pw-loopback -n sink -i '{media.class=Audio/Sink node.name=bc-test-sink}' &
//! cargo test --test pipewire_live -- --ignored --nocapture
//! ```

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use bluecall::audio::pod;
use bluecall::core::event::{AudioCommand, Event};
use pipewire::context::ContextRc;
use pipewire::core::CoreRc;
use pipewire::link::Link;
use pipewire::main_loop::MainLoopRc;
use pipewire::node::{Node, NodeListener, NodeState};
use pipewire::properties::PropertiesBox;
use pipewire::registry::{GlobalObject, RegistryRc};
use pipewire::spa::node::command::{NodeCommand, NodeCommandId};
use pipewire::spa::param::ParamType;
use pipewire::types::ObjectType;

const TIMEOUT: Duration = Duration::from_secs(10);

type Globals = Rc<RefCell<HashMap<u32, (ObjectType, HashMap<String, String>)>>>;

fn dict_map(dict: &pipewire::spa::utils::dict::DictRef) -> HashMap<String, String> {
    dict.iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn is_device(props: &HashMap<String, String>, class: &str) -> bool {
    props
        .get("media.class")
        .is_some_and(|c| c.starts_with(class))
        && !props.contains_key("api.bluez5.address")
        && !props
            .get("node.name")
            .is_some_and(|n| n.starts_with("bluez_"))
}

fn state_name(state: NodeState<'_>) -> String {
    match state {
        NodeState::Error(e) => format!("error: {e}"),
        NodeState::Creating => "creating".into(),
        NodeState::Suspended => "suspended".into(),
        NodeState::Idle => "idle".into(),
        NodeState::Running => "running".into(),
    }
}

fn find_device(globals: &Globals, class: &str) -> Option<u32> {
    globals
        .borrow()
        .iter()
        .find(|(_, (type_, props))| *type_ == ObjectType::Node && is_device(props, class))
        .map(|(id, _)| *id)
}

/// A node's ports in one direction (`port.direction`: "in" or "out").
fn find_ports(globals: &Globals, node: u32, direction: &str) -> Vec<u32> {
    let mut ports: Vec<u32> = globals
        .borrow()
        .iter()
        .filter(|(_, (type_, props))| {
            *type_ == ObjectType::Port
                && props.get("node.id") == Some(&node.to_string())
                && props.get("port.direction").map(String::as_str) == Some(direction)
        })
        .map(|(id, _)| *id)
        .collect();
    ports.sort_unstable();
    ports
}

/// The link between exactly these two ports, if it exists.
fn find_link(globals: &Globals, output_port: u32, input_port: u32) -> Option<u32> {
    globals
        .borrow()
        .iter()
        .find(|(_, (type_, props))| {
            *type_ == ObjectType::Link
                && props.get("link.output.port") == Some(&output_port.to_string())
                && props.get("link.input.port") == Some(&input_port.to_string())
        })
        .map(|(id, _)| *id)
}

struct Session {
    main_loop: MainLoopRc,
    core: CoreRc,
    registry: RegistryRc,
    globals: Globals,
    _registry_listener: pipewire::registry::Listener,
}

impl Session {
    fn connect() -> Self {
        pipewire::init();
        let main_loop = MainLoopRc::new(None).expect("main loop");
        let context = ContextRc::new(&main_loop, None).expect("context");
        let core = context.connect_rc(None).expect("connect to PipeWire");
        let registry = core.get_registry_rc().expect("registry");
        let globals: Globals = Rc::new(RefCell::new(HashMap::new()));
        let listener = registry
            .add_listener_local()
            .global({
                let globals = globals.clone();
                move |global: &GlobalObject<&pipewire::spa::utils::dict::DictRef>| {
                    if matches!(
                        global.type_,
                        ObjectType::Node | ObjectType::Link | ObjectType::Port
                    ) {
                        globals.borrow_mut().insert(
                            global.id,
                            (
                                global.type_.clone(),
                                global.props.map(dict_map).unwrap_or_default(),
                            ),
                        );
                    }
                }
            })
            .global_remove({
                let globals = globals.clone();
                move |id| {
                    globals.borrow_mut().remove(&id);
                }
            })
            .register();
        Self {
            main_loop,
            core,
            registry,
            globals,
            _registry_listener: listener,
        }
    }

    /// Calls `step` every 20 ms until it returns `true` or time runs out.
    fn drive(&self, step: impl FnMut() -> bool + 'static) -> bool {
        let finished = Rc::new(Cell::new(false));
        let started = Instant::now();
        let step = Rc::new(RefCell::new(step));
        let timer = self.main_loop.loop_().add_timer({
            let finished = finished.clone();
            let main_loop = self.main_loop.clone();
            move |_| {
                if (step.borrow_mut())() {
                    finished.set(true);
                    main_loop.quit();
                } else if started.elapsed() > TIMEOUT {
                    main_loop.quit();
                }
            }
        });
        let _ = timer.update_timer(
            Some(Duration::from_millis(20)),
            Some(Duration::from_millis(20)),
        );
        self.main_loop.run();
        drop(timer);
        finished.get()
    }
}

/// The audio parameters and the state last reported for the node under test.
type Observed = (Option<pod::NodeAudio>, Option<String>);
/// A bound node proxy with the listener that keeps it reporting.
type BoundNode = (Rc<Node>, NodeListener);

#[test]
#[ignore = "requires a running PipeWire daemon with an Audio/Sink or Audio/Source node"]
fn mute_and_suspend_round_trip_on_a_real_node() {
    let session = Session::connect();
    let observed: Rc<RefCell<Option<Observed>>> = Rc::new(RefCell::new(None));
    let bound: Rc<RefCell<Option<BoundNode>>> = Rc::new(RefCell::new(None));
    let stage = Rc::new(Cell::new(0u8));
    let volume = Rc::new(Cell::new(1.0f32));
    let resumed_at = Rc::new(Cell::new(Instant::now()));

    let globals = session.globals.clone();
    let registry = session.registry.clone();
    let ok = session.drive({
        let observed = observed.clone();
        let bound = bound.clone();
        let stage = stage.clone();
        let volume = volume.clone();
        let resumed_at = resumed_at.clone();
        move || {
            if stage.get() == 0 {
                // Bind the first ordinary device node once it exists.
                let Some(id) = find_device(&globals, "Audio/Sink")
                    .or_else(|| find_device(&globals, "Audio/Source"))
                else {
                    return false;
                };
                let global = GlobalObject {
                    id,
                    permissions: pipewire::permissions::PermissionFlags::all(),
                    type_: ObjectType::Node,
                    version: 3,
                    props: None::<&pipewire::spa::utils::dict::DictRef>,
                };
                let Ok(node) = registry.bind::<Node, _>(&global) else {
                    return false;
                };
                let node = Rc::new(node);
                let subscribed = Rc::new(Cell::new(false));
                let listener = node
                    .add_listener_local()
                    .info({
                        let observed = observed.clone();
                        let node = node.clone();
                        let subscribed = subscribed.clone();
                        move |info| {
                            let mut seen = observed.borrow_mut();
                            let entry = seen.get_or_insert((None, None));
                            entry.1 = Some(state_name(info.state()));
                            drop(seen);
                            // PipeWire drops method calls made before the
                            // proxy is bound; `info` means it is.
                            if !subscribed.replace(true) {
                                node.subscribe_params(&[ParamType::Props]);
                                node.enum_params(0, Some(ParamType::Props), 0, 1);
                            }
                        }
                    })
                    .param({
                        let observed = observed.clone();
                        move |_seq, param_type, _index, _next, param| {
                            if param_type != ParamType::Props {
                                return;
                            }
                            if let Some(param) = param {
                                let parsed = pod::parse_props(param.as_bytes());
                                assert!(parsed.is_some(), "BlueCall cannot parse this Props pod");
                                let mut seen = observed.borrow_mut();
                                let entry = seen.get_or_insert((None, None));
                                entry.0 = parsed;
                            }
                        }
                    })
                    .register();
                let node_for_state = node.clone();
                *bound.borrow_mut() = Some((node_for_state, listener));
                stage.set(1);
                return false;
            }

            let seen = observed.borrow().clone();
            let Some((audio, state)) = seen else {
                return false;
            };
            let held = bound.borrow();
            let (node, _) = held.as_ref().expect("bound node");
            match stage.get() {
                1 => {
                    if let Some(audio) = audio {
                        volume.set(audio.volume.unwrap_or(1.0));
                        eprintln!("initial props: {audio:?}");
                        let pod = pod::build_props(volume.get(), true);
                        node.set_param(ParamType::Props, 0, pod.as_pod().expect("pod"));
                        stage.set(2);
                    }
                }
                2 => {
                    if audio.and_then(|a| a.mute) == Some(true) {
                        eprintln!("muted: {audio:?}");
                        let pod = pod::build_props(volume.get(), false);
                        node.set_param(ParamType::Props, 0, pod.as_pod().expect("pod"));
                        stage.set(3);
                    }
                }
                3 => {
                    if audio.and_then(|a| a.mute) == Some(false) {
                        eprintln!("unmuted: {audio:?}");
                        node.send_command(&NodeCommand::new(NodeCommandId::SUSPEND));
                        stage.set(4);
                    }
                }
                4 => {
                    if state.as_deref() == Some("suspended") {
                        eprintln!("suspended");
                        node.send_command(&NodeCommand::new(NodeCommandId::START));
                        resumed_at.set(Instant::now());
                        stage.set(5);
                    }
                }
                _ => {
                    if matches!(state.as_deref(), Some("idle") | Some("running")) {
                        eprintln!("resumed: {state:?}");
                        stage.set(6);
                        return true;
                    }
                    if resumed_at.get().elapsed() > Duration::from_secs(2) {
                        eprintln!(
                            "START was delivered but this node type stays suspended ({state:?})"
                        );
                        stage.set(6);
                        return true;
                    }
                }
            }
            false
        }
    });

    if stage.get() == 0 {
        eprintln!("SKIPPED: no Audio/Sink or Audio/Source node in this PipeWire instance");
        return;
    }
    assert!(ok, "sequence stopped at stage {}", stage.get());
    assert_eq!(stage.get(), 6);
}

#[test]
#[ignore = "requires a running PipeWire daemon with an Audio/Sink and an Audio/Source node"]
fn call_audio_link_can_be_created_and_removed() {
    let session = Session::connect();
    let links: Rc<RefCell<Vec<Link>>> = Rc::new(RefCell::new(Vec::new()));
    let pairs: Rc<RefCell<Vec<(u32, u32)>>> = Rc::new(RefCell::new(Vec::new()));
    let stage = Rc::new(Cell::new(0u8));

    let ok = session.drive({
        let links = links.clone();
        let pairs = pairs.clone();
        let stage = stage.clone();
        let core = session.core.clone();
        let globals = session.globals.clone();
        move || match stage.get() {
            0 => {
                let (Some(source), Some(sink)) = (
                    find_device(&globals, "Audio/Source"),
                    find_device(&globals, "Audio/Sink"),
                ) else {
                    return false;
                };
                let outputs = find_ports(&globals, source, "out");
                let inputs = find_ports(&globals, sink, "in");
                let Some(output_port) = outputs.first() else {
                    return false;
                };
                if inputs.is_empty() {
                    return false;
                }
                // One link per input channel, exactly as BlueCall routes call
                // audio (mono source fanned out to the sink's channels).
                let mut created = Vec::new();
                for input in &inputs {
                    let mut props = PropertiesBox::new();
                    props.insert("link.output.node", source.to_string());
                    props.insert("link.output.port", output_port.to_string());
                    props.insert("link.input.node", sink.to_string());
                    props.insert("link.input.port", input.to_string());
                    match core.create_object::<Link>("link-factory", &props) {
                        Ok(link) => created.push(link),
                        Err(err) => {
                            eprintln!("FAILED to create link: {err}");
                            stage.set(9);
                            return true;
                        }
                    }
                }
                eprintln!(
                    "requested {} link(s): node {source} port {output_port} -> node {sink} ports {inputs:?}",
                    inputs.len()
                );
                *links.borrow_mut() = created;
                *pairs.borrow_mut() = inputs.iter().map(|i| (*output_port, *i)).collect();
                stage.set(1);
                false
            }
            1 => {
                let all_visible = pairs
                    .borrow()
                    .iter()
                    .all(|(output, input)| find_link(&globals, *output, *input).is_some());
                if all_visible {
                    eprintln!("all links are visible in the registry");
                    for link in links.borrow_mut().drain(..) {
                        let _ = core.destroy_object(link);
                    }
                    stage.set(2);
                }
                false
            }
            _ => {
                let any_left = pairs
                    .borrow()
                    .iter()
                    .any(|(output, input)| find_link(&globals, *output, *input).is_some());
                if !any_left {
                    eprintln!("links were removed");
                    stage.set(3);
                    return true;
                }
                false
            }
        }
    });

    if stage.get() == 0 {
        eprintln!("SKIPPED: this PipeWire instance has no source and sink node pair with ports");
        return;
    }
    assert!(ok, "link sequence stopped at stage {}", stage.get());
    assert_eq!(stage.get(), 3);
}

/// The `Profile` requests the stand-in card has received so far.
fn card_requests(log: &std::path::Path) -> Vec<String> {
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .filter(|line| line.starts_with("set-profile"))
        .map(str::to_string)
        .collect()
}

#[test]
#[ignore = "requires a running PipeWire daemon and the stand-in Bluetooth card of scripts/test-pipewire-live.sh"]
fn releasing_call_audio_cycles_the_profile_of_the_phones_card() {
    let (Some(log), Ok(address)) = (
        std::env::var_os("BLUECALL_TEST_CARD_LOG").map(std::path::PathBuf::from),
        std::env::var("BLUECALL_TEST_CARD_ADDRESS"),
    ) else {
        eprintln!("SKIPPED: no stand-in Bluetooth card (run scripts/test-pipewire-live.sh)");
        return;
    };

    let (events, received) = async_channel::unbounded();
    let audio = bluecall::audio::spawn(events);
    let deadline = Instant::now() + TIMEOUT;
    loop {
        match received.try_recv() {
            Ok(Event::AudioStatusChanged(status)) if status.connected => break,
            Ok(_) => continue,
            Err(_) => {}
        }
        assert!(
            Instant::now() < deadline,
            "the audio thread did not connect to PipeWire"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    // The audio thread reads a card's profiles as soon as the card appears;
    // by the time a call's audio is moved it has known them for long.
    std::thread::sleep(Duration::from_secs(2));
    // The session manager may have chosen a profile for the new card.
    let before = card_requests(&log).len();

    audio.send(AudioCommand::SuspendHfp { address });

    let deadline = Instant::now() + TIMEOUT;
    while card_requests(&log).len() < before + 2 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    // Leave time for anything else to react to the momentary `off`: nothing
    // may undo or repeat the change.
    std::thread::sleep(Duration::from_secs(2));
    let requests = card_requests(&log);
    eprintln!("card requests: {requests:?}");
    assert_eq!(
        requests[before.min(requests.len())..],
        [
            "set-profile index=0 save=0".to_string(),
            "set-profile index=65536 save=0".to_string(),
        ],
        "the card must go to `off` and straight back to `audio-gateway`, unsaved"
    );
    while let Ok(event) = received.try_recv() {
        assert!(
            !matches!(event, Event::AudioCommandFailed { .. }),
            "unexpected failure: {event:?}"
        );
    }
    drop(audio);
}
