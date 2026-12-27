//! Bluetooth transport over the vendor GATT service, independent of the Bluetooth stack.

use std::{
    io,
    sync::{Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use k40_proto::{ble, set_group_name, set_key_label, string_index, Event};
use tokio::{
    sync::{mpsc, oneshot, Mutex as AsyncMutex},
    time::timeout,
};

use crate::transport::{unknown_index, AbortOnDrop, Transport};

/// The device normally answers within 100 ms. Some indexes that work on USB (202 for one)
/// are never answered.
const REPLY_TIMEOUT: Duration = Duration::from_secs(2);

/// What the transport needs from the Bluetooth stack.
#[async_trait]
pub trait Gatt: Send + Sync {
    /// Write to the command characteristic without waiting for a response.
    async fn write_command(&self, data: &[u8]) -> io::Result<()>;

    /// Battery percentage from the standard battery service, `None` if there is none.
    async fn battery(&self) -> Option<u8>;

    /// See [`Transport::grab_input`].
    fn grab_input(&self, on: bool);
}

/// A value notified by the device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notification {
    /// From the input characteristic.
    Input(Vec<u8>),
    /// From the command characteristic.
    Command(Vec<u8>),
}

/// The query waiting for its reply, if any.
type Pending = Arc<Mutex<Option<(u8, oneshot::Sender<Vec<u8>>)>>>;

pub struct BleTransport<G> {
    gatt: G,
    events: AsyncMutex<mpsc::UnboundedReceiver<Event>>,
    pending: Pending,
    /// Held during each request: one packet on the way and one reply awaited at a time.
    requests: AsyncMutex<()>,
    _router: AbortOnDrop,
}

impl<G: Gatt> BleTransport<G> {
    /// The end of `notifications` means that the device disconnected. Must be called within a
    /// tokio runtime.
    pub fn new(gatt: G, notifications: mpsc::UnboundedReceiver<Notification>) -> Self {
        let (events_tx, events) = mpsc::unbounded_channel();
        let pending = Pending::default();
        let router = tokio::spawn(route(notifications, events_tx, pending.clone()));
        BleTransport {
            gatt,
            events: AsyncMutex::new(events),
            pending,
            requests: AsyncMutex::new(()),
            _router: AbortOnDrop(router),
        }
    }

    async fn write(&self, packet: &[u8]) -> io::Result<()> {
        let _turn = self.requests.lock().await;
        self.gatt.write_command(packet).await
    }
}

/// Sort notifications into events and query replies until the device disconnects.
async fn route(
    mut notifications: mpsc::UnboundedReceiver<Notification>,
    events: mpsc::UnboundedSender<Event>,
    pending: Pending,
) {
    while let Some(notification) = notifications.recv().await {
        log::trace!("{notification:02x?}");
        match notification {
            Notification::Input(frame) => match ble::parse_notification(&frame) {
                // Nobody listens during a probe.
                Ok(event) => drop(events.send(event)),
                Err(e) => log::debug!("ignoring input {frame:02x?}: {e:?}"),
            },
            Notification::Command(frame) => {
                let Some((index, reply)) = ble::parse_reply(&frame) else {
                    log::debug!("ignoring malformed reply {frame:02x?}");
                    continue;
                };
                // Anything unexpected is late, or the answer to another program.
                if let Some((_, waiting)) =
                    pending.lock().unwrap().take_if(|(wanted, _)| *wanted == index)
                {
                    let _ = waiting.send(reply);
                }
            }
        }
    }
    // Fails the outstanding query right away.
    pending.lock().unwrap().take();
}

#[async_trait]
impl<G: Gatt> Transport for BleTransport<G> {
    fn kind(&self) -> &'static str {
        "bluetooth"
    }

    async fn next_event(&self) -> io::Result<Event> {
        self.events.lock().await.recv().await.ok_or_else(disconnected)
    }

    async fn set_group_name(&self, group: u8, name: &str) -> io::Result<()> {
        self.write(&set_group_name(group, name)).await
    }

    async fn set_key_label(&self, group: u8, key: u8, label: &str) -> io::Result<()> {
        self.write(&set_key_label(group, key, label)).await
    }

    async fn query(&self, index: u8) -> io::Result<Vec<u8>> {
        if !string_index::is_known(index) {
            return Err(unknown_index(index));
        }
        if index == string_index::BATTERY {
            // The vendor reply has a second, unexplained byte. This one also costs no radio
            // traffic, so polling it does not keep the device awake.
            if let Some(percent) = self.gatt.battery().await {
                return Ok(ble::value_descriptor(percent));
            }
        }
        let _turn = self.requests.lock().await;
        let (tx, rx) = oneshot::channel();
        // Before writing, because the reply can overtake the end of the write call.
        *self.pending.lock().unwrap() = Some((index, tx));
        self.gatt.write_command(&ble::query(index)).await?;
        match timeout(REPLY_TIMEOUT, rx).await {
            Ok(Ok(reply)) => Ok(reply),
            Ok(Err(_)) => Err(disconnected()),
            Err(_) => {
                self.pending.lock().unwrap().take();
                Err(io::Error::new(io::ErrorKind::TimedOut, format!("no reply to query {index}")))
            }
        }
    }

    fn grab_input(&self, on: bool) {
        self.gatt.grab_input(on);
    }
}

fn disconnected() -> io::Error {
    io::Error::new(io::ErrorKind::NotConnected, "Bluetooth connection closed")
}

#[cfg(test)]
mod tests {
    use super::*;
    use k40_proto::{parse_string, parse_value};
    use tokio::time::{sleep, Instant};

    #[derive(Default)]
    struct Fake {
        written: Mutex<Vec<Vec<u8>>>,
        battery: Option<u8>,
        /// Sent back for each written packet, in order.
        replies: Mutex<Vec<Vec<Notification>>>,
        device: Mutex<Option<mpsc::UnboundedSender<Notification>>>,
    }

    #[async_trait]
    impl Gatt for Arc<Fake> {
        async fn write_command(&self, data: &[u8]) -> io::Result<()> {
            self.written.lock().unwrap().push(data.into());
            let mut replies = self.replies.lock().unwrap();
            if !replies.is_empty() {
                for reply in replies.remove(0) {
                    self.device.lock().unwrap().as_ref().unwrap().send(reply).unwrap();
                }
            }
            Ok(())
        }
        async fn battery(&self) -> Option<u8> {
            self.battery
        }
        fn grab_input(&self, _on: bool) {}
    }

    fn connect(battery: Option<u8>, replies: Vec<Vec<Notification>>) -> (Arc<Fake>, BleTransport<Arc<Fake>>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let fake = Arc::new(Fake {
            battery,
            replies: Mutex::new(replies),
            device: Mutex::new(Some(tx)),
            ..Fake::default()
        });
        (fake.clone(), BleTransport::new(fake, rx))
    }

    fn command(index: u8, value: u8) -> Notification {
        Notification::Command(vec![6, index, value, 0, 0, 0])
    }

    const KEY1_DOWN: [u8; 14] = [0x55, 0x54, 0xe0, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0xe3];

    #[tokio::test(start_paused = true)]
    async fn reply_is_matched_by_index() {
        let (fake, t) = connect(
            None,
            vec![vec![
                Notification::Input(KEY1_DOWN.into()),
                command(222, 3),
                Notification::Command(vec![9]),
                command(220, 30),
            ]],
        );
        assert_eq!(parse_value(&t.query(220).await.unwrap()), Some(30));
        assert_eq!(*fake.written.lock().unwrap(), [[0xcd, 220, 0, 0, 0, 0, 0, 0]]);
        assert_eq!(t.next_event().await.unwrap(), Event::Buttons(1));
    }

    #[tokio::test(start_paused = true)]
    async fn firmware_looks_like_the_usb_reply() {
        let reply = Notification::Command(b"\x04\xc9FW".to_vec());
        let (_, t) = connect(None, vec![vec![reply]]);
        assert_eq!(parse_string(&t.query(201).await.unwrap()).as_deref(), Some("FW"));
    }

    #[tokio::test(start_paused = true)]
    async fn unanswered_query_times_out_and_the_next_one_works() {
        // The second query first sees the late reply to the first one.
        let (_, t) = connect(None, vec![vec![], vec![command(220, 15), command(222, 2)]]);
        let start = Instant::now();
        assert_eq!(t.query(220).await.unwrap_err().kind(), io::ErrorKind::TimedOut);
        assert_eq!(start.elapsed(), REPLY_TIMEOUT);
        assert_eq!(parse_value(&t.query(222).await.unwrap()), Some(2));
    }

    #[tokio::test(start_paused = true)]
    async fn requests_wait_for_the_outstanding_query() {
        let (fake, t) = connect(None, vec![]);
        let (sleep_time, label, rotation, ()) = tokio::join!(
            t.query(220),
            t.set_key_label(1, 1, "x"),
            t.query(222),
            async {
                let device = fake.device.lock().unwrap().clone().unwrap();
                sleep(Duration::from_millis(50)).await;
                assert_eq!(fake.written.lock().unwrap().len(), 1);
                device.send(command(220, 60)).unwrap();
                sleep(Duration::from_millis(50)).await;
                assert_eq!(fake.written.lock().unwrap().len(), 3);
                device.send(command(222, 4)).unwrap();
            }
        );
        assert_eq!(parse_value(&sleep_time.unwrap()), Some(60));
        label.unwrap();
        assert_eq!(parse_value(&rotation.unwrap()), Some(4));
        assert_eq!(fake.written.lock().unwrap()[1], set_key_label(1, 1, "x"));
    }

    #[tokio::test(start_paused = true)]
    async fn disconnect_fails_the_query_and_the_event_stream() {
        let (fake, t) = connect(None, vec![]);
        let start = Instant::now();
        let (reply, ()) = tokio::join!(t.query(220), async {
            sleep(Duration::from_millis(50)).await;
            fake.device.lock().unwrap().take();
        });
        assert_eq!(reply.unwrap_err().kind(), io::ErrorKind::NotConnected);
        assert!(start.elapsed() < REPLY_TIMEOUT);
        assert_eq!(t.next_event().await.unwrap_err().kind(), io::ErrorKind::NotConnected);
    }

    #[tokio::test(start_paused = true)]
    async fn battery_prefers_the_standard_service() {
        let (fake, t) = connect(Some(77), vec![]);
        assert_eq!(parse_value(&t.query(209).await.unwrap()), Some(77));
        assert!(fake.written.lock().unwrap().is_empty());

        let recorded = Notification::Command(vec![6, 209, 0x63, 0x64, 0, 0]);
        let (_, t) = connect(None, vec![vec![recorded]]);
        assert_eq!(parse_value(&t.query(209).await.unwrap()), Some(99));
    }

    #[tokio::test]
    async fn unsafe_indexes_are_refused() {
        let (fake, t) = connect(None, vec![]);
        assert_eq!(t.query(217).await.unwrap_err().kind(), io::ErrorKind::InvalidInput);
        assert!(fake.written.lock().unwrap().is_empty());
    }
}
