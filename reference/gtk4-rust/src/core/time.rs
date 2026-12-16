//! Monotonic timestamps used by the state machine.
//!
//! Call timers must not jump when the wall clock changes (NTP, suspend), so
//! every timestamp is milliseconds since process start.

use std::fmt;
use std::time::Duration;

/// Milliseconds since the process started.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(u64);

impl Timestamp {
    pub const ZERO: Timestamp = Timestamp(0);

    pub const fn from_millis(millis: u64) -> Self {
        Timestamp(millis)
    }

    pub const fn millis(self) -> u64 {
        self.0
    }

    pub const fn saturating_add_millis(self, millis: u64) -> Self {
        Timestamp(self.0.saturating_add(millis))
    }

    /// Time elapsed since `earlier` (zero if `earlier` is in the future).
    pub fn saturating_since(self, earlier: Timestamp) -> Duration {
        Duration::from_millis(self.0.saturating_sub(earlier.0))
    }
}

/// Monotonic clock anchored at process start.
#[derive(Clone, Copy, Debug)]
pub struct Clock {
    start: std::time::Instant,
}

impl Clock {
    pub fn new() -> Self {
        Self {
            start: std::time::Instant::now(),
        }
    }

    pub fn now(&self) -> Timestamp {
        Timestamp::from_millis(self.start.elapsed().as_millis() as u64)
    }
}

impl Default for Clock {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}ms", self.0)
    }
}

/// Formats a call duration the way phone dialers do: `MM:SS`, or `H:MM:SS`
/// once the call passes one hour.
pub fn format_duration(duration: Duration) -> String {
    let total = duration.as_secs();
    let hours = total / 3600;
    let minutes = (total % 3600) / 60;
    let seconds = total % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

/// Splits a duration into the digit cells a fixed-width timer renders.
pub fn duration_digits(duration: Duration) -> Vec<u8> {
    format_duration(duration)
        .bytes()
        .map(|b| if b.is_ascii_digit() { b - b'0' } else { b })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamp_arithmetic_is_saturating() {
        let a = Timestamp::from_millis(1_500);
        let b = Timestamp::from_millis(1_000);
        assert_eq!(a.saturating_since(b), Duration::from_millis(500));
        assert_eq!(b.saturating_since(a), Duration::ZERO);
        assert_eq!(Timestamp::ZERO.saturating_add_millis(5).millis(), 5);
        assert_eq!(
            Timestamp::from_millis(u64::MAX - 1)
                .saturating_add_millis(50)
                .millis(),
            u64::MAX
        );
    }

    #[test]
    fn durations_format_like_a_phone_dialer() {
        assert_eq!(format_duration(Duration::from_secs(0)), "00:00");
        assert_eq!(format_duration(Duration::from_secs(9)), "00:09");
        assert_eq!(format_duration(Duration::from_secs(155)), "02:35");
        assert_eq!(format_duration(Duration::from_secs(3_599)), "59:59");
        assert_eq!(format_duration(Duration::from_secs(3_600)), "1:00:00");
        assert_eq!(format_duration(Duration::from_secs(3_661)), "1:01:01");
        // Sub-second remainders never round the displayed seconds up.
        assert_eq!(format_duration(Duration::from_millis(1_999)), "00:01");
    }

    #[test]
    fn timer_digits_mark_separators() {
        assert_eq!(
            duration_digits(Duration::from_secs(155)),
            vec![0, 2, b':', 3, 5]
        );
        assert_eq!(
            duration_digits(Duration::from_secs(3_661)),
            vec![1, b':', 0, 1, b':', 0, 1]
        );
    }
}
