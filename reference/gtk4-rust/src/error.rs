//! Error types shared by the service layer.

use thiserror::Error;

/// Anything that can go wrong while talking to a system service.
#[derive(Debug, Error)]
pub enum BlueCallError {
    #[error("D-Bus error: {0}")]
    Dbus(#[from] zbus::Error),
    #[error("D-Bus call failed: {0}")]
    DbusCall(#[from] zbus::fdo::Error),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Invalid argument: {0}")]
    Invalid(String),
    #[error("{0} is not available")]
    Unavailable(String),
    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, BlueCallError>;
