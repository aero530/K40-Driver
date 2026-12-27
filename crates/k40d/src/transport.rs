//! Abstraction over how the K40 is attached.
//!
//! Wired USB is implemented in the `usb` module, Bluetooth in `ble` (protocol) and `bluez`
//! (system interface). [`PreferredConnector`] runs both.

use std::{
    io,
    sync::{Arc, Mutex},
};

use async_trait::async_trait;
use k40_proto::Event;
use tokio::{sync::Notify, task::JoinHandle};

/// An open connection to one device.
///
/// Methods take `&self` because events are read concurrently with writes. Implementations
/// serialize their own outgoing traffic; callers do the pacing.
#[async_trait]
pub trait Transport: Send + Sync {
    /// `usb` or `bluetooth`.
    fn kind(&self) -> &'static str;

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

    /// Close connections that were opened but not handed out yet.
    fn reset(&self) {}
}

/// The error for a refused [`Transport::query`].
pub fn unknown_index(index: u8) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("refusing to read unsupported index {index}"),
    )
}

/// Uses whichever of two connectors finds the device first, and moves over to the preferred
/// one when the device turns up there later.
pub struct PreferredConnector {
    preferred: Arc<dyn Connector>,
    other: Arc<dyn Connector>,
    /// A preferred connection that was opened while the other one was in use.
    ready: Arc<Mutex<Option<Arc<dyn Transport>>>>,
}

impl PreferredConnector {
    pub fn new(preferred: Arc<dyn Connector>, other: Arc<dyn Connector>) -> Self {
        PreferredConnector { preferred, other, ready: Arc::default() }
    }
}

#[async_trait]
impl Connector for PreferredConnector {
    async fn connect(&self) -> Arc<dyn Transport> {
        if let Some(transport) = self.ready.lock().unwrap().take() {
            return transport;
        }
        log::info!("looking for a K40 on USB and Bluetooth");
        tokio::select! {
            biased;
            transport = self.preferred.connect() => transport,
            inner = self.other.connect() => {
                let replaced = Arc::new(Notify::new());
                let watch = {
                    let (preferred, ready) = (self.preferred.clone(), self.ready.clone());
                    let replaced = replaced.clone();
                    tokio::spawn(async move {
                        let transport = preferred.connect().await;
                        *ready.lock().unwrap() = Some(transport);
                        replaced.notify_one();
                    })
                };
                Arc::new(Replaceable { inner, replaced, _watch: AbortOnDrop(watch) })
            }
        }
    }

    fn reset(&self) {
        self.ready.lock().unwrap().take();
        self.preferred.reset();
        self.other.reset();
    }
}

/// A connection that ends once a preferred one is available.
struct Replaceable {
    inner: Arc<dyn Transport>,
    replaced: Arc<Notify>,
    _watch: AbortOnDrop,
}

#[async_trait]
impl Transport for Replaceable {
    fn kind(&self) -> &'static str {
        self.inner.kind()
    }
    async fn next_event(&self) -> io::Result<Event> {
        tokio::select! {
            biased;
            () = self.replaced.notified() => {
                Err(io::Error::other("switching to a better connection"))
            }
            event = self.inner.next_event() => event,
        }
    }
    async fn set_group_name(&self, group: u8, name: &str) -> io::Result<()> {
        self.inner.set_group_name(group, name).await
    }
    async fn set_key_label(&self, group: u8, key: u8, label: &str) -> io::Result<()> {
        self.inner.set_key_label(group, key, label).await
    }
    async fn query(&self, index: u8) -> io::Result<Vec<u8>> {
        self.inner.query(index).await
    }
}

/// A task that ends with its owner.
pub(crate) struct AbortOnDrop(pub JoinHandle<()>);

impl AbortOnDrop {
    /// Returns once the task has ended and everything it owned is dropped.
    pub async fn stop(mut self) {
        self.0.abort();
        let _ = (&mut self.0).await;
    }
}

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}
