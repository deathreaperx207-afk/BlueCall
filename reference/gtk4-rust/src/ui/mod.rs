//! GTK4 user interface: the floating call controller and the full dialer.

pub mod anim;
pub mod contacts_view;
pub mod dialer;
pub mod icons;
pub mod keypad;
pub mod overlay;
pub mod placement;
pub mod platform;
pub mod recents_view;
pub mod settings_view;
pub mod theme;
pub mod widgets;
pub mod workarea;
use crate::core::time::format_duration;

/// `MM:SS` (or `H:MM:SS`) for a number of seconds.
pub fn format_mm_ss(seconds: u64) -> String {
    format_duration(std::time::Duration::from_secs(seconds))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_are_formatted_for_the_pill() {
        assert_eq!(format_mm_ss(0), "00:00");
        assert_eq!(format_mm_ss(155), "02:35");
        assert_eq!(format_mm_ss(3661), "1:01:01");
    }
}
