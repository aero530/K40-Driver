//! Abstraction over how the K40 is attached.
//!
//! Wired USB is implemented in the `usb` module. A Bluetooth transport would implement the
//! same traits over BlueZ GATT: notifications on `FFE1` become [`Transport::next_event`],
//! the 64-byte label packets go to `FFE2` unchanged, and [`Transport::query`] writes
//! `CD <index> 00...` to `FFE2` and waits for the notification carrying that index.

use std::{io, sync::Arc};

use async_trait::async_trait;
use k40_proto::Event;

/// An open connection to one device.
///
/// Methods take `&self` because events are read concurrently with writes. Implementations
/// serialize their own outgoing traffic; callers do the pacing.
#[async_trait]
pub trait Transport: Send + Sync {
    /// Wait for the next input event. An error means the connection is gone.
    async fn next_event(&self) -> io::Result<Event>;

    /// Name `group` (1-6), which also makes it the group on the screen.
    async fn set_group_name(&self, group: u8, name: &str) -> io::Result<()>;

    /// Label `key` (1-8) of `group` (1-6).
    async fn set_key_label(&self, group: u8, key: u8, label: &str) -> io::Result<()>;

    /// Read one of [`k40_proto::string_index`] and return the reply as a string descriptor
    /// (length, type 3, payload). Implementations must refuse indexes for which
    /// [`k40_proto::string_index::is_known`] is false.
    async fn query(&self, index: u8) -> io::Result<Vec<u8>>;
}

/// Finds devices and opens [`Transport`]s.
#[async_trait]
pub trait Connector: Send + Sync {
    /// Wait until a device is present and usable, then open it. Called again after the
    /// previous connection failed.
    async fn connect(&self) -> Arc<dyn Transport>;
}

/// The error for a refused [`Transport::query`].
pub fn unknown_index(index: u8) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("refusing to read unsupported index {index}"),
    )
}
