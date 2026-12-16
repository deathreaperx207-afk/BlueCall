//! Simulated D-Bus services for development and tests.
//!
//! These mocks speak the same wire protocol as the real PipeWire telephony
//! service, BlueZ and obexd. They are compiled only with the `sim` feature (or
//! for tests) and are never part of the packaged release binary.

pub mod bluez;
pub mod obex;
#[cfg(feature = "sim")]
pub mod scenario;
#[cfg(feature = "sim")]
pub mod shots;
pub mod telephony;
