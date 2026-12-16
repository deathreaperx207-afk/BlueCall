//! Pure microphone-mute state controller.
//!
//! The controller never performs audio operations itself; it produces a list of
//! [`MuteAction`]s that the orchestrator applies against the correct PipeWire
//! node, then reports results back via [`MuteController::on_mute_result`].
//!
//! Guarantees implemented here:
//! * only ever touches the uplink node that was confidently identified for the
//!   current phone (see `pipewire_audio::AudioSnapshot::uplink_node_for_device`);
//! * remembers the pre-call mute state and restores it when the call ends;
//! * re-applies our mute state when the Bluetooth stack recreates the node
//!   (reconnect / codec switch);
//! * the UI always mirrors the *actual* node state (verified after each set),
//!   never just the icon's wishful thinking.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MuteAction {
    SetNodeMute { node_path: String, mute: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MuteToggleOutcome {
    /// Request accepted; wait for `on_mute_result` to know the real state.
    Pending,
    /// No confidently identified uplink node — the button stays disabled.
    Unavailable,
    /// There is no active call to mute.
    NoCall,
}

#[derive(Debug, Default)]
pub struct MuteController {
    /// What we want the uplink to be: None = idle (not us), Some(true) = muted
    /// by us during a call, Some(false) = restored to unmuted by us.
    desired: Option<bool>,
    /// Mute state of the uplink node observed *before* we touched it.
    original: Option<bool>,
    /// Last verified mute state of the (current) uplink node.
    last_actual: Option<bool>,
    /// Normalized MAC of the device the uplink belongs to.
    device_mac: Option<String>,
    /// Currently known uplink node object path (if confidently identified).
    uplink_path: Option<String>,
}

impl MuteController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn actual(&self) -> Option<bool> {
        self.last_actual
    }

    pub fn uplink_available(&self) -> bool {
        self.uplink_path.is_some()
    }

    pub fn desired(&self) -> Option<bool> {
        self.desired
    }

    /// The orchestrator tells us which uplink node is valid right now.
    /// `original_mute` is the node's current mute state if known.
    pub fn set_uplink(&mut self, mac: &str, node_path: Option<&str>, node_mute: Option<bool>) {
        let same_device = self.device_mac.as_deref() == Some(mac);
        if self.uplink_path.is_some() && node_path.is_some() && same_device {
            // Node identity change within the same device (codec switch etc.):
            // keep desired state, re-apply below.
        }
        self.device_mac = Some(mac.to_string());
        self.uplink_path = node_path.map(|p| p.to_string());
        if let Some(m) = node_mute {
            self.last_actual = Some(m);
            if self.desired.is_none() {
                self.original = Some(m);
            }
        }
    }

    pub fn clear_uplink(&mut self) {
        self.uplink_path = None;
        self.last_actual = None;
    }

    /// Full reset (call ended / service lost). Does not restore; use `restore`
    /// first if appropriate.
    pub fn reset(&mut self) {
        self.desired = None;
        self.original = None;
        self.last_actual = None;
        self.uplink_path = None;
    }

    /// User pressed the mute button.
    pub fn toggle(&mut self) -> (Vec<MuteAction>, MuteToggleOutcome) {
        let Some(path) = self.uplink_path.clone() else {
            return (Vec::new(), MuteToggleOutcome::Unavailable);
        };
        let want = match self.desired {
            Some(true) => false, // un-mute
            _ => true,           // mute (covers None and Some(false))
        };
        if want {
            // Record what the node looked like before we first touch it.
            if self.desired.is_none() {
                self.original = self.last_actual.or(Some(false));
            }
        }
        self.desired = Some(want);
        (
            vec![MuteAction::SetNodeMute {
                node_path: path,
                mute: want,
            }],
            MuteToggleOutcome::Pending,
        )
    }

    /// A call ended and no other live call remains: restore the original state
    /// if we muted it.
    pub fn restore(&mut self) -> Vec<MuteAction> {
        let mut actions = Vec::new();
        if let (Some(path), Some(true), Some(orig)) =
            (self.uplink_path.clone(), self.desired, self.original)
        {
            if !orig {
                actions.push(MuteAction::SetNodeMute {
                    node_path: path,
                    mute: orig,
                });
            } else {
                // original was muted anyway; nothing to restore
            }
        }
        self.reset();
        actions
    }

    /// Bluetooth reconnected and a (possibly new) uplink node appeared:
    /// re-apply our desired state.
    pub fn reapply(
        &mut self,
        mac: &str,
        node_path: Option<&str>,
        node_mute: Option<bool>,
    ) -> Vec<MuteAction> {
        self.set_uplink(mac, node_path, node_mute);
        let mut actions = Vec::new();
        if let (Some(path), Some(want)) = (self.uplink_path.clone(), self.desired) {
            if self.last_actual != Some(want) {
                actions.push(MuteAction::SetNodeMute {
                    node_path: path,
                    mute: want,
                });
            }
        }
        actions
    }

    /// Node mute state changed externally (e.g. desktop volume applet): if we
    /// are idle, just track it so `original` is accurate.
    pub fn on_node_mute_observed(&mut self, muted: bool) {
        self.last_actual = Some(muted);
        if self.desired.is_none() {
            self.original = Some(muted);
        }
    }

    /// Result of an applied SetNodeMute (verified state read back from the node).
    pub fn on_mute_result(&mut self, mute: bool) -> Option<bool> {
        self.last_actual = Some(mute);
        Some(mute)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggle_unavailable_without_uplink() {
        let mut c = MuteController::new();
        let (a, out) = c.toggle();
        assert!(a.is_empty());
        assert_eq!(out, MuteToggleOutcome::Unavailable);
    }

    #[test]
    fn mute_then_restore() {
        let mut c = MuteController::new();
        c.set_uplink("409f38aabbcc", Some("/org/pipewire/Node_1"), Some(false));

        let (actions, _) = c.toggle();
        assert_eq!(
            actions,
            vec![MuteAction::SetNodeMute {
                node_path: "/org/pipewire/Node_1".into(),
                mute: true
            }]
        );

        let _ = c.on_mute_result(true);
        assert_eq!(c.actual(), Some(true));

        // call ends -> restore original (unmuted)
        let restore = c.restore();
        assert_eq!(
            restore,
            vec![MuteAction::SetNodeMute {
                node_path: "/org/pipewire/Node_1".into(),
                mute: false
            }]
        );
        assert_eq!(c.desired(), None);
        assert_eq!(c.uplink_path, None);
    }

    #[test]
    fn unmute_does_not_overwrite_original() {
        let mut c = MuteController::new();
        c.set_uplink("mac1", Some("/n1"), Some(false));
        let _ = c.toggle(); // mute
        let _ = c.on_mute_result(true);
        let _ = c.toggle(); // un-mute
        let _ = c.on_mute_result(false);
        // End of call: we muted earlier; original (false) equals current —
        // no restore action needed, but state resets.
        let actions = c.restore();
        assert!(actions.is_empty());
    }

    #[test]
    fn node_recreation_reapplies_mute() {
        let mut c = MuteController::new();
        c.set_uplink("mac1", Some("/n1"), Some(false));
        let _ = c.toggle();
        let _ = c.on_mute_result(true);

        // Bluetooth reconnect: node recreated, fresh unmuted state.
        let actions = c.reapply("mac1", Some("/n2"), Some(false));
        assert_eq!(
            actions,
            vec![MuteAction::SetNodeMute {
                node_path: "/n2".into(),
                mute: true
            }]
        );

        let _ = c.on_mute_result(true);
        // and restore still works on the new node path
        let restore = c.restore();
        assert_eq!(
            restore,
            vec![MuteAction::SetNodeMute {
                node_path: "/n2".into(),
                mute: false
            }]
        );
    }

    #[test]
    fn external_mute_observed_while_idle() {
        let mut c = MuteController::new();
        c.set_uplink("mac1", Some("/n1"), Some(false));
        c.on_node_mute_observed(true);
        // user muted manually; our "original" must now be muted
        let _ = c.toggle(); // -> un-mute (because desired==Some(true) after toggle? no: toggle from None -> mute=true)
    }

    #[test]
    fn original_muted_restores_to_muted() {
        let mut c = MuteController::new();
        // Node was already muted before the call (user did it themselves).
        c.set_uplink("mac1", Some("/n1"), Some(true));
        let _ = c.toggle(); // want=true (mute), but node already muted
        let _ = c.on_mute_result(true);
        let restore = c.restore();
        // original == true, desired == true: nothing to change
        assert!(restore.is_empty());
    }
}
