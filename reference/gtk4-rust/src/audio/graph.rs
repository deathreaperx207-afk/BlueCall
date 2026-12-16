//! A pure model of the PipeWire graph.
//!
//! Everything here is plain data so the rules that decide "which node is the
//! phone's outgoing audio path?" can be unit-tested without a running
//! PipeWire daemon. The PipeWire thread feeds it from registry events.

use std::collections::{HashMap, HashSet, VecDeque};

/// Lifecycle state of a PipeWire node.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NodeState {
    #[default]
    Unknown,
    Creating,
    Suspended,
    Idle,
    Running,
    Error,
}

/// A node as seen in the registry.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NodeInfo {
    pub id: u32,
    pub name: Option<String>,
    pub description: Option<String>,
    pub media_class: Option<String>,
    pub properties: HashMap<String, String>,
    pub state: NodeState,
    /// Real mute state reported by the node's `Props`.
    pub mute: Option<bool>,
    /// Real volume reported by the node's `Props`.
    pub volume: Option<f32>,
    pub input_ports: u32,
    pub output_ports: u32,
}

impl NodeInfo {
    pub fn prop(&self, key: &str) -> Option<&str> {
        self.properties.get(key).map(String::as_str)
    }

    /// True for any node that belongs to a Bluetooth audio device.
    pub fn is_bluetooth(&self) -> bool {
        let name = self.name.as_deref().unwrap_or("");
        self.properties.contains_key("api.bluez5.address")
            || name.starts_with("bluez_output.")
            || name.starts_with("bluez_input.")
            || self.prop("bluez5.loopback") == Some("true")
    }

    fn is_class(&self, prefix: &str) -> bool {
        self.media_class
            .as_deref()
            .is_some_and(|c| c.starts_with(prefix))
    }

    fn priority(&self) -> i32 {
        self.prop("priority.session")
            .and_then(|p| p.parse::<i32>().ok())
            .unwrap_or(0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PortDirection {
    Input,
    Output,
}

impl PortDirection {
    /// Parses the `port.direction` property of a port global. PipeWire writes
    /// `"in"` / `"out"`; the numeric SPA values are accepted as well.
    pub fn from_property(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "out" | "output" | "1" => PortDirection::Output,
            _ => PortDirection::Input,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortInfo {
    pub id: u32,
    pub node: u32,
    pub direction: PortDirection,
    pub name: Option<String>,
    pub channel: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LinkInfo {
    pub id: u32,
    pub output_node: u32,
    pub input_node: u32,
    pub output_port: u32,
    pub input_port: u32,
}

/// The part a node plays in a phone's HFP audio path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HfpRole {
    /// Consumes our microphone audio and sends it to the phone (SCO sink).
    Uplink,
    /// Produces the caller's voice (SCO source).
    Downlink,
    /// The regular `Audio/Source` node WirePlumber exposes for the phone's
    /// incoming audio.
    LoopbackSource,
}

/// The HFP nodes of one phone.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HfpNodes {
    pub uplink: Option<u32>,
    pub downlink: Option<u32>,
    pub loopback_source: Option<u32>,
}

/// The subset of the PipeWire graph BlueCall cares about.
#[derive(Clone, Debug, Default)]
pub struct Graph {
    nodes: HashMap<u32, NodeInfo>,
    ports: HashMap<u32, PortInfo>,
    links: HashMap<u32, LinkInfo>,
    pub default_sink: Option<String>,
    pub default_source: Option<String>,
}

/// How far a path may hop through filters before it counts as "routed".
const MAX_HOPS: usize = 8;

impl Graph {
    pub fn upsert_node(&mut self, node: NodeInfo) {
        self.nodes.insert(node.id, node);
    }

    /// Updates the parts of a node that arrive separately from its properties.
    pub fn update_node_state(
        &mut self,
        id: u32,
        state: NodeState,
        input_ports: u32,
        output_ports: u32,
        properties: Option<HashMap<String, String>>,
    ) {
        if let Some(node) = self.nodes.get_mut(&id) {
            node.state = state;
            node.input_ports = input_ports;
            node.output_ports = output_ports;
            // PipeWire sends an empty dictionary when the properties did
            // not change; that must never wipe what is known about a node.
            if let Some(properties) = properties.filter(|p| !p.is_empty()) {
                node.properties = properties;
            }
        }
    }

    pub fn set_node_audio(&mut self, id: u32, volume: Option<f32>, mute: Option<bool>) {
        if let Some(node) = self.nodes.get_mut(&id) {
            if volume.is_some() {
                node.volume = volume;
            }
            if mute.is_some() {
                node.mute = mute;
            }
        }
    }

    /// Removes a node together with its ports and links.
    pub fn remove_node(&mut self, id: u32) {
        self.nodes.remove(&id);
        self.ports.retain(|_, p| p.node != id);
        self.links
            .retain(|_, l| l.output_node != id && l.input_node != id);
    }

    pub fn upsert_port(&mut self, port: PortInfo) {
        self.ports.insert(port.id, port);
    }

    pub fn remove_port(&mut self, id: u32) {
        self.ports.remove(&id);
        self.links
            .retain(|_, l| l.output_port != id && l.input_port != id);
    }

    pub fn upsert_link(&mut self, link: LinkInfo) {
        self.links.insert(link.id, link);
    }

    pub fn remove_link(&mut self, id: u32) {
        self.links.remove(&id);
    }

    pub fn node(&self, id: u32) -> Option<&NodeInfo> {
        self.nodes.get(&id)
    }

    pub fn node_by_name(&self, name: &str) -> Option<&NodeInfo> {
        self.nodes
            .values()
            .find(|n| n.name.as_deref() == Some(name))
    }

    pub fn nodes(&self) -> impl Iterator<Item = &NodeInfo> {
        self.nodes.values()
    }

    pub fn links(&self) -> impl Iterator<Item = &LinkInfo> {
        self.links.values()
    }

    pub fn ports(&self) -> impl Iterator<Item = &PortInfo> {
        self.ports.values()
    }

    pub fn links_into(&self, node: u32) -> Vec<&LinkInfo> {
        self.links
            .values()
            .filter(|l| l.input_node == node)
            .collect()
    }

    pub fn links_out_of(&self, node: u32) -> Vec<&LinkInfo> {
        self.links
            .values()
            .filter(|l| l.output_node == node)
            .collect()
    }

    /// True when `a` and `b` are already directly linked.
    pub fn has_link(&self, output_node: u32, input_node: u32) -> bool {
        self.links
            .values()
            .any(|l| l.output_node == output_node && l.input_node == input_node)
    }

    /// True when these exact ports are already linked.
    pub fn has_link_ports(
        &self,
        output_node: u32,
        output_port: u32,
        input_node: u32,
        input_port: u32,
    ) -> bool {
        self.links.values().any(|l| {
            l.output_node == output_node
                && l.output_port == output_port
                && l.input_node == input_node
                && l.input_port == input_port
        })
    }

    /// A node's ports in the given direction, ordered by id.
    pub fn ports_of(&self, node: u32, direction: PortDirection) -> Vec<&PortInfo> {
        let mut ports: Vec<&PortInfo> = self
            .ports
            .values()
            .filter(|p| p.node == node && p.direction == direction)
            .collect();
        ports.sort_by_key(|p| p.id);
        ports
    }

    /// The port to take audio from: a mono port when the node has one,
    /// otherwise the first.
    pub fn source_port(&self, node: u32) -> Option<&PortInfo> {
        let ports = self.ports_of(node, PortDirection::Output);
        ports
            .iter()
            .find(|p| p.channel.as_deref() == Some("MONO"))
            .or_else(|| ports.first())
            .copied()
    }

    /// Classifies a node as part of the HFP path of the phone with `address`.
    ///
    /// Identification relies on the properties WirePlumber and PipeWire set on
    /// Bluetooth nodes (`api.bluez5.address`, `api.bluez5.profile`,
    /// `factory.name`, `bluez5.loopback`) and on the node-name convention;
    /// no particular node id or exact name is assumed.
    pub fn hfp_role(node: &NodeInfo, address: &str) -> Option<HfpRole> {
        let underscored = address.replace(':', "_");
        let name = node.name.as_deref().unwrap_or("");
        let prop_address = node
            .prop("api.bluez5.address")
            .is_some_and(|a| a.eq_ignore_ascii_case(address));
        // Node names carry the address either verbatim (loopback sources) or
        // with colons replaced by underscores (SCO nodes).
        let name_address = name.contains(address) || name.contains(&underscored);
        if !prop_address && !name_address {
            return None;
        }
        if node.prop("bluez5.loopback") == Some("true") {
            return Some(HfpRole::LoopbackSource);
        }
        let factory = node.prop("factory.name").unwrap_or("");
        let profile = node.prop("api.bluez5.profile").unwrap_or("");
        let headset = profile.starts_with("headset") || factory.starts_with("api.bluez5.sco");
        if !headset {
            return None;
        }
        if factory == "api.bluez5.sco.sink" || name.starts_with("bluez_output.") {
            Some(HfpRole::Uplink)
        } else if factory == "api.bluez5.sco.source" || name.starts_with("bluez_input.") {
            Some(HfpRole::Downlink)
        } else {
            None
        }
    }

    /// The HFP nodes of the phone with `address`.
    pub fn hfp_nodes(&self, address: &str) -> HfpNodes {
        let mut out = HfpNodes::default();
        let mut roles: Vec<(u32, HfpRole)> = self
            .nodes
            .values()
            .filter_map(|n| Self::hfp_role(n, address).map(|r| (n.id, r)))
            .collect();
        // Deterministic choice when several nodes share a role.
        roles.sort_by_key(|(id, _)| *id);
        for (id, role) in roles {
            let slot = match role {
                HfpRole::Uplink => &mut out.uplink,
                HfpRole::Downlink => &mut out.downlink,
                HfpRole::LoopbackSource => &mut out.loopback_source,
            };
            if slot.is_none() {
                *slot = Some(id);
            }
        }
        out
    }

    /// True when something feeds the uplink node (the microphone path).
    pub fn uplink_linked(&self, uplink: u32) -> bool {
        !self.links_into(uplink).is_empty()
    }

    /// True when audio from `source` reaches a playback device other than the
    /// phone's own uplink, following links through intermediate nodes.
    pub fn reaches_sink(&self, source: u32, uplink: Option<u32>) -> bool {
        let mut seen: HashSet<u32> = HashSet::new();
        let mut queue: VecDeque<(u32, usize)> = VecDeque::new();
        queue.push_back((source, 0));
        seen.insert(source);
        while let Some((node, hops)) = queue.pop_front() {
            if hops >= MAX_HOPS {
                continue;
            }
            for link in self.links_out_of(node) {
                let next = link.input_node;
                if Some(next) == uplink {
                    continue;
                }
                if let Some(info) = self.nodes.get(&next) {
                    if info.is_class("Audio/Sink") && !info.is_bluetooth() {
                        return true;
                    }
                }
                if seen.insert(next) {
                    queue.push_back((next, hops + 1));
                }
            }
        }
        false
    }

    /// The playback device call audio should go to: the default sink when it
    /// is an ordinary device, otherwise the best non-Bluetooth sink.
    pub fn routing_sink(&self) -> Option<u32> {
        self.preferred(self.default_sink.as_deref(), "Audio/Sink")
    }

    /// The capture device whose audio should go to the phone.
    pub fn routing_source(&self) -> Option<u32> {
        self.preferred(self.default_source.as_deref(), "Audio/Source")
    }

    fn preferred(&self, default_name: Option<&str>, class: &str) -> Option<u32> {
        let usable =
            |n: &&NodeInfo| n.is_class(class) && !n.is_bluetooth() && n.state != NodeState::Error;
        if let Some(node) = default_name.and_then(|name| self.node_by_name(name)) {
            if usable(&node) {
                return Some(node.id);
            }
        }
        self.nodes
            .values()
            .filter(|n| usable(n))
            .max_by_key(|n| (n.priority(), std::cmp::Reverse(n.id)))
            .map(|n| n.id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ADDR: &str = "AA:BB:CC:DD:EE:FF";

    fn node(id: u32, name: &str, class: &str, props: &[(&str, &str)]) -> NodeInfo {
        NodeInfo {
            id,
            name: Some(name.to_string()),
            media_class: Some(class.to_string()),
            properties: props
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            state: NodeState::Running,
            ..NodeInfo::default()
        }
    }

    fn sco_sink(id: u32) -> NodeInfo {
        node(
            id,
            "bluez_output.AA_BB_CC_DD_EE_FF.1",
            "Audio/Sink",
            &[
                ("api.bluez5.address", ADDR),
                ("api.bluez5.profile", "headset-head-unit"),
                ("factory.name", "api.bluez5.sco.sink"),
            ],
        )
    }

    fn sco_source(id: u32) -> NodeInfo {
        node(
            id,
            "bluez_input.AA_BB_CC_DD_EE_FF.0",
            "Audio/Source",
            &[
                ("api.bluez5.address", ADDR),
                ("api.bluez5.profile", "headset-head-unit"),
                ("factory.name", "api.bluez5.sco.source"),
                ("api.bluez5.internal", "true"),
            ],
        )
    }

    fn loopback_source(id: u32) -> NodeInfo {
        node(
            id,
            "bluez_input.AA:BB:CC:DD:EE:FF",
            "Audio/Source",
            &[("bluez5.loopback", "true")],
        )
    }

    fn speakers(id: u32) -> NodeInfo {
        node(
            id,
            "alsa_output.pci-0000_00_1f.3.analog-stereo",
            "Audio/Sink",
            &[("priority.session", "1000")],
        )
    }

    fn microphone(id: u32) -> NodeInfo {
        node(
            id,
            "alsa_input.pci-0000_00_1f.3.analog-stereo",
            "Audio/Source",
            &[("priority.session", "2000")],
        )
    }

    fn link(id: u32, out: u32, input: u32) -> LinkInfo {
        LinkInfo {
            id,
            output_node: out,
            input_node: input,
            output_port: out * 10,
            input_port: input * 10,
        }
    }

    #[test]
    fn hfp_nodes_are_identified_by_properties_not_by_id() {
        let mut g = Graph::default();
        g.upsert_node(sco_sink(41));
        g.upsert_node(sco_source(42));
        g.upsert_node(loopback_source(43));
        g.upsert_node(speakers(1));
        g.upsert_node(microphone(2));
        // A Bluetooth node of another phone must not be picked up.
        g.upsert_node(node(
            99,
            "bluez_output.11_22_33_44_55_66.1",
            "Audio/Sink",
            &[
                ("api.bluez5.address", "11:22:33:44:55:66"),
                ("factory.name", "api.bluez5.sco.sink"),
            ],
        ));

        let hfp = g.hfp_nodes(ADDR);
        assert_eq!(hfp.uplink, Some(41));
        assert_eq!(hfp.downlink, Some(42));
        assert_eq!(hfp.loopback_source, Some(43));
        assert!(g.hfp_nodes("11:22:33:44:55:66").uplink == Some(99));
        assert_eq!(g.hfp_nodes("00:00:00:00:00:00"), HfpNodes::default());
    }

    #[test]
    fn a2dp_and_unrelated_nodes_are_not_hfp() {
        let a2dp = node(
            7,
            "bluez_output.AA_BB_CC_DD_EE_FF.2",
            "Audio/Sink",
            &[
                ("api.bluez5.address", ADDR),
                ("api.bluez5.profile", "a2dp-sink"),
                ("factory.name", "api.bluez5.a2dp.sink"),
            ],
        );
        assert_eq!(Graph::hfp_role(&a2dp, ADDR), None);
        let stream = node(8, "my-app", "Stream/Output/Audio", &[]);
        assert_eq!(Graph::hfp_role(&stream, ADDR), None);
        // Name-based fallback when the address property is missing.
        let by_name = node(
            9,
            "bluez_output.AA_BB_CC_DD_EE_FF.3",
            "Audio/Sink",
            &[("api.bluez5.profile", "headset-head-unit")],
        );
        assert_eq!(Graph::hfp_role(&by_name, ADDR), Some(HfpRole::Uplink));
    }

    #[test]
    fn uplink_and_downlink_paths_are_detected() {
        let mut g = Graph::default();
        g.upsert_node(sco_sink(41));
        g.upsert_node(sco_source(42));
        g.upsert_node(loopback_source(43));
        g.upsert_node(speakers(1));
        g.upsert_node(microphone(2));

        assert!(!g.uplink_linked(41));
        assert!(!g.reaches_sink(43, Some(41)));

        // The laptop microphone feeds the phone.
        g.upsert_link(link(100, 2, 41));
        assert!(g.uplink_linked(41));
        assert!(g.has_link(2, 41));

        // The phone's audio reaches the speakers through the loopback source.
        g.upsert_link(link(101, 42, 43));
        g.upsert_link(link(102, 43, 1));
        assert!(g.reaches_sink(43, Some(41)));
        assert!(g.reaches_sink(42, Some(41)), "follows links through nodes");

        // A path that only ends in the phone's own uplink does not count.
        g.upsert_link(link(103, 43, 41));
        let mut h = g.clone();
        h.remove_link(102);
        assert!(!h.reaches_sink(43, Some(41)));
    }

    #[test]
    fn routing_targets_prefer_the_default_device() {
        let mut g = Graph::default();
        g.upsert_node(speakers(1));
        g.upsert_node(node(
            3,
            "alsa_output.hdmi",
            "Audio/Sink",
            &[("priority.session", "900")],
        ));
        g.upsert_node(microphone(2));
        g.upsert_node(sco_sink(41));
        g.upsert_node(sco_source(42));
        g.default_sink = Some("alsa_output.hdmi".into());
        g.default_source = Some("alsa_input.pci-0000_00_1f.3.analog-stereo".into());

        assert_eq!(g.routing_sink(), Some(3));
        assert_eq!(g.routing_source(), Some(2));

        // If the default device is the phone itself, an ordinary device wins.
        g.default_sink = Some("bluez_output.AA_BB_CC_DD_EE_FF.1".into());
        assert_eq!(g.routing_sink(), Some(1));
        g.default_sink = Some("does-not-exist".into());
        assert_eq!(g.routing_sink(), Some(1));
    }

    #[test]
    fn removing_a_node_removes_its_ports_and_links() {
        let mut g = Graph::default();
        g.upsert_node(sco_sink(41));
        g.upsert_node(microphone(2));
        g.upsert_port(PortInfo {
            id: 20,
            node: 2,
            direction: PortDirection::Output,
            name: None,
            channel: Some("MONO".into()),
        });
        g.upsert_link(link(100, 2, 41));
        assert_eq!(g.links_into(41).len(), 1);

        g.remove_node(2);
        assert!(g.links_into(41).is_empty());
        assert_eq!(g.ports().count(), 0);

        g.upsert_link(link(101, 42, 41));
        g.remove_port(410);
        assert!(g.links().count() == 0, "links to a removed port disappear");
    }

    #[test]
    fn port_directions_are_parsed_from_the_property() {
        assert_eq!(PortDirection::from_property("out"), PortDirection::Output);
        assert_eq!(PortDirection::from_property("OUT"), PortDirection::Output);
        assert_eq!(PortDirection::from_property("1"), PortDirection::Output);
        assert_eq!(PortDirection::from_property("in"), PortDirection::Input);
        assert_eq!(PortDirection::from_property("0"), PortDirection::Input);
        assert_eq!(PortDirection::from_property(""), PortDirection::Input);
    }

    #[test]
    fn ports_are_listed_per_node_and_direction() {
        let mut g = Graph::default();
        g.upsert_node(speakers(1));
        g.upsert_node(microphone(2));
        for (id, node, direction, channel) in [
            (30, 1, PortDirection::Input, "FR"),
            (20, 1, PortDirection::Input, "FL"),
            (10, 2, PortDirection::Output, "MONO"),
            (11, 2, PortDirection::Input, "MONO"),
        ] {
            g.upsert_port(PortInfo {
                id,
                node,
                direction,
                name: None,
                channel: Some(channel.into()),
            });
        }
        let inputs: Vec<u32> = g
            .ports_of(1, PortDirection::Input)
            .iter()
            .map(|p| p.id)
            .collect();
        assert_eq!(inputs, [20, 30], "ordered by id");
        assert!(g.ports_of(1, PortDirection::Output).is_empty());
        assert_eq!(g.source_port(2).map(|p| p.id), Some(10));
        assert!(g.source_port(1).is_none());

        g.upsert_link(LinkInfo {
            id: 100,
            output_node: 2,
            input_node: 1,
            output_port: 10,
            input_port: 20,
        });
        assert!(g.has_link_ports(2, 10, 1, 20));
        assert!(!g.has_link_ports(2, 10, 1, 30));
        assert!(g.has_link(2, 1));
    }

    #[test]
    fn mute_and_volume_come_from_the_node() {
        let mut g = Graph::default();
        g.upsert_node(sco_sink(41));
        assert_eq!(g.node(41).unwrap().mute, None);
        g.set_node_audio(41, Some(0.8), Some(true));
        assert_eq!(g.node(41).unwrap().volume, Some(0.8));
        assert_eq!(g.node(41).unwrap().mute, Some(true));
        g.set_node_audio(41, None, Some(false));
        assert_eq!(g.node(41).unwrap().volume, Some(0.8));
        assert_eq!(g.node(41).unwrap().mute, Some(false));
        g.update_node_state(41, NodeState::Suspended, 1, 0, None);
        assert_eq!(g.node(41).unwrap().state, NodeState::Suspended);
    }

    #[test]
    fn state_updates_without_properties_keep_the_hfp_role() {
        let mut graph = Graph::default();
        graph.upsert_node(sco_sink(10));
        graph.upsert_node(sco_source(11));
        assert_eq!(graph.hfp_nodes(ADDR).uplink, Some(10));

        // A state change (or a mute) arrives with no dictionary, or an empty one.
        graph.update_node_state(10, NodeState::Suspended, 1, 0, None);
        graph.update_node_state(10, NodeState::Running, 1, 0, Some(HashMap::new()));
        graph.update_node_state(11, NodeState::Idle, 0, 1, Some(HashMap::new()));
        let nodes = graph.hfp_nodes(ADDR);
        assert_eq!(nodes.uplink, Some(10));
        assert_eq!(nodes.downlink, Some(11));
        assert_eq!(graph.node(10).unwrap().state, NodeState::Running);

        // Real property updates still apply.
        let mut changed = graph.node(10).unwrap().properties.clone();
        changed.insert("node.description".into(), "Pixel".into());
        graph.update_node_state(10, NodeState::Running, 1, 0, Some(changed));
        assert_eq!(
            graph.node(10).unwrap().prop("node.description"),
            Some("Pixel")
        );
    }
}
