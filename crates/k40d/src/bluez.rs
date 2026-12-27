//! Finds a paired K40 through BlueZ and connects [`BleTransport`] to its vendor service.
//!
//! Nothing here pairs or connects devices. Pairing is up to the desktop's Bluetooth settings,
//! and BlueZ itself accepts the connection when the sleeping device wakes up.
//!
//! Each connection attempt has its own bus connection. Closing it is what unsubscribes from
//! the device, and signals nobody reads can never pile up.

use std::{
    collections::HashMap,
    io,
    sync::{Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use futures_util::{stream::select, Stream, StreamExt};
use k40_proto::{ble, PRODUCT_ID_BLUETOOTH, VENDOR_ID};
use tokio::{
    sync::{mpsc, Notify},
    time::sleep,
};
use zbus::{
    fdo::{ManagedObjects, ObjectManagerProxy},
    message::Type,
    zvariant::{OwnedObjectPath, OwnedValue, Value},
    Connection, MatchRule, Message, MessageStream,
};

use crate::{
    ble::{BleTransport, Gatt, Notification},
    grab,
    transport::{AbortOnDrop, Connector, Transport},
    udev::OPEN_RETRY,
};

const BLUEZ: &str = "org.bluez";
const DEVICE: &str = "org.bluez.Device1";
const CHARACTERISTIC: &str = "org.bluez.GattCharacteristic1";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

type Properties = HashMap<String, OwnedValue>;

#[zbus::proxy(
    interface = "org.bluez.GattCharacteristic1",
    default_service = "org.bluez",
    gen_blocking = false
)]
trait Characteristic {
    fn start_notify(&self) -> zbus::Result<()>;
    fn write_value(&self, value: &[u8], options: HashMap<&str, Value<'_>>) -> zbus::Result<()>;
}

#[zbus::proxy(
    interface = "org.bluez.Battery1",
    default_service = "org.bluez",
    gen_blocking = false
)]
trait Battery {
    #[zbus(property(emits_changed_signal = "false"))]
    fn percentage(&self) -> zbus::Result<u8>;
}

/// Object paths of a connected K40.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    pub device: OwnedObjectPath,
    input: OwnedObjectPath,
    command: OwnedObjectPath,
}

fn text<'a>(properties: &'a Properties, name: &str) -> Option<&'a str> {
    properties.get(name)?.downcast_ref().ok()
}

fn flag(properties: &Properties, name: &str) -> bool {
    properties.get(name).and_then(|v| v.downcast_ref().ok()).unwrap_or(false)
}

fn is_k40(device: &Properties) -> bool {
    let ids = format!("v{VENDOR_ID:04x}p{PRODUCT_ID_BLUETOOTH:04x}");
    let service = device
        .get("UUIDs")
        .and_then(|v| Vec::<String>::try_from(v.try_clone().ok()?).ok())
        .is_some_and(|uuids| uuids.iter().any(|u| u == ble::SERVICE_UUID));
    // The service UUID alone is common among cheap Bluetooth modules.
    service
        && text(device, "Modalias").is_some_and(|m| m.to_ascii_lowercase().contains(&ids))
}

/// Find a K40 that is paired, connected and has its services listed.
fn locate(objects: &ManagedObjects) -> Option<Paths> {
    objects.iter().find_map(|(path, interfaces)| {
        let device = interfaces.get(DEVICE)?;
        let ready = ["Paired", "Connected", "ServicesResolved"];
        if !is_k40(device) || !ready.iter().all(|name| flag(device, name)) {
            return None;
        }
        let prefix = format!("{path}/");
        let characteristic = |uuid| {
            objects.iter().find_map(|(path, interfaces)| {
                let found = path.starts_with(&prefix)
                    && text(interfaces.get(CHARACTERISTIC)?, "UUID")? == uuid;
                found.then(|| path.clone())
            })
        };
        Some(Paths {
            device: path.clone(),
            input: characteristic(ble::INPUT_UUID)?,
            command: characteristic(ble::COMMAND_UUID)?,
        })
    })
}

async fn find(bus: &Connection) -> zbus::Result<Option<Paths>> {
    let manager = ObjectManagerProxy::builder(bus).destination(BLUEZ)?.path("/")?.build().await?;
    Ok(locate(&manager.get_managed_objects().await?))
}

fn other(e: impl Into<zbus::Error>) -> io::Error {
    io::Error::other(e.into())
}

/// Connect to a K40 if one is available right now.
pub async fn connect_now() -> io::Result<Option<(Paths, impl Transport)>> {
    let bus = Connection::system().await.map_err(other)?;
    match find(&bus).await.map_err(other)? {
        Some(paths) => Ok(Some((paths.clone(), open(bus, &paths).await.map_err(other)?))),
        None => Ok(None),
    }
}

async fn open(bus: Connection, paths: &Paths) -> zbus::Result<BleTransport<Bluez>> {
    let device = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(BLUEZ)?
        .interface(PROPERTIES)?
        .member("PropertiesChanged")?
        .path_namespace(paths.device.as_ref())?
        .build();
    let device = MessageStream::for_match_rule(device, &bus, None).await?;
    let signals = select(device, bluez_restarts(&bus).await?);
    // Reading starts before anything else is asked of BlueZ, see the module documentation.
    let (tx, notifications) = mpsc::unbounded_channel();
    let forward = AbortOnDrop(tokio::spawn(forward(signals, paths.clone(), tx)));

    let characteristic = |path: &OwnedObjectPath| {
        CharacteristicProxy::builder(&bus).path(path.clone()).map(|b| b.build())
    };
    let command = characteristic(&paths.command)?.await?;
    command.start_notify().await?;
    characteristic(&paths.input)?.await?.start_notify().await?;
    let battery = BatteryProxy::builder(&bus).path(paths.device.clone())?.build().await?;
    let gatt = Bluez { command, battery, grab: Mutex::new(None), _forward: forward };
    Ok(BleTransport::new(gatt, notifications))
}

/// BlueZ appearing on or leaving the bus.
async fn bluez_restarts(bus: &Connection) -> zbus::Result<MessageStream> {
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender("org.freedesktop.DBus")?
        .interface("org.freedesktop.DBus")?
        .member("NameOwnerChanged")?
        .add_arg(BLUEZ)?
        .build();
    MessageStream::for_match_rule(rule, bus, None).await
}

/// The interface and new values of a `PropertiesChanged` signal.
fn changes(message: &Message) -> Option<(String, Properties)> {
    if message.header().member()?.as_str() != "PropertiesChanged" {
        return None;
    }
    let (interface, changed, _): (String, Properties, Vec<String>) =
        message.body().deserialize().ok()?;
    Some((interface, changed))
}

/// Pass on notified values until the device disconnects.
async fn forward(
    mut signals: impl Stream<Item = zbus::Result<Message>> + Unpin,
    paths: Paths,
    to: mpsc::UnboundedSender<Notification>,
) {
    while let Some(Ok(message)) = signals.next().await {
        let Some((interface, mut changed)) = changes(&message) else {
            log::debug!("BlueZ restarted");
            return;
        };
        let header = message.header();
        let Some(path) = header.path() else { continue };
        if interface == DEVICE && *path == *paths.device {
            let lost = |name| changed.contains_key(name) && !flag(&changed, name);
            if lost("Connected") || lost("ServicesResolved") {
                return;
            }
        } else if interface == CHARACTERISTIC {
            let Some(value) = changed.remove("Value") else { continue };
            let Ok(value) = Vec::<u8>::try_from(value) else { continue };
            let notification = if *path == *paths.input {
                Notification::Input(value)
            } else if *path == *paths.command {
                Notification::Command(value)
            } else {
                continue;
            };
            if to.send(notification).is_err() {
                return;
            }
        }
    }
}

struct Bluez {
    command: CharacteristicProxy<'static>,
    battery: BatteryProxy<'static>,
    grab: Mutex<Option<AbortOnDrop>>,
    _forward: AbortOnDrop,
}

#[async_trait]
impl Gatt for Bluez {
    async fn write_command(&self, data: &[u8]) -> io::Result<()> {
        let options = HashMap::from([("type", Value::from("command"))]);
        self.command.write_value(data, options).await.map_err(other)
    }

    async fn battery(&self) -> Option<u8> {
        self.battery
            .percentage()
            .await
            .inspect_err(|e| log::debug!("no battery level from BlueZ: {e}"))
            .ok()
    }

    fn grab_input(&self, on: bool) {
        *self.grab.lock().unwrap() = on.then(|| AbortOnDrop(tokio::spawn(grab::run())));
    }
}

/// Waits for a paired K40 to connect over Bluetooth.
pub struct BluezConnector;

#[async_trait]
impl Connector for BluezConnector {
    async fn connect(&self) -> Arc<dyn Transport> {
        let mut last_error = String::new();
        loop {
            match wait_and_open().await {
                Ok(transport) => return Arc::new(transport),
                Err(e) => {
                    // Most likely the device went away again while being set up.
                    let e = e.to_string();
                    if e != last_error {
                        log::warn!("cannot use Bluetooth, will keep trying: {e}");
                        last_error = e;
                    }
                    sleep(OPEN_RETRY).await;
                }
            }
        }
    }
}

async fn wait_and_open() -> zbus::Result<BleTransport<Bluez>> {
    let bus = Connection::system().await?;
    let changed = Arc::new(Notify::new());
    // Watch before looking, so that nothing is missed in between.
    let watch = AbortOnDrop(tokio::spawn(watch(device_changes(&bus).await?, changed.clone())));
    let paths = loop {
        match find(&bus).await {
            Ok(Some(paths)) => break paths,
            Ok(None) => {}
            // BlueZ is not running. Its start is one of the watched changes.
            Err(e) => log::debug!("cannot ask BlueZ for devices: {e}"),
        }
        if watch.0.is_finished() {
            return Err(zbus::Error::Failure("lost the system bus".into()));
        }
        changed.notified().await;
        // Connecting comes with a burst of changes.
        sleep(Duration::from_millis(50)).await;
    };
    drop(watch);
    open(bus, &paths).await
}

/// Signals that can mean a K40 became usable.
async fn device_changes(
    bus: &Connection,
) -> zbus::Result<impl Stream<Item = zbus::Result<Message>> + Unpin> {
    let properties = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(BLUEZ)?
        .interface(PROPERTIES)?
        .member("PropertiesChanged")?
        .add_arg(DEVICE)?
        .build();
    let properties = MessageStream::for_match_rule(properties, bus, None).await?;
    Ok(select(properties, bluez_restarts(bus).await?))
}

/// Wake the connector for relevant signals only: during a scan BlueZ announces the signal
/// strength of every device around.
async fn watch(
    mut signals: impl Stream<Item = zbus::Result<Message>> + Unpin,
    changed: Arc<Notify>,
) {
    const RELEVANT: [&str; 5] = ["Paired", "Connected", "ServicesResolved", "UUIDs", "Modalias"];
    while let Some(Ok(message)) = signals.next().await {
        let relevant = changes(&message)
            .is_none_or(|(_, new)| RELEVANT.iter().any(|name| new.contains_key(*name)));
        if relevant {
            changed.notify_one();
        }
    }
    // The bus is gone; let the connector find out.
    changed.notify_one();
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::names::OwnedInterfaceName;

    const DEVICE_PATH: &str = "/org/bluez/hci0/dev_1";

    fn value<'a>(v: impl Into<Value<'a>>) -> OwnedValue {
        v.into().try_to_owned().unwrap()
    }

    fn add(objects: &mut ManagedObjects, path: &str, interface: &str, properties: Vec<(&str, OwnedValue)>) {
        let properties = properties.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        let interface = OwnedInterfaceName::try_from(interface).unwrap();
        objects
            .entry(OwnedObjectPath::try_from(path).unwrap())
            .or_default()
            .insert(interface, properties);
    }

    fn k40() -> ManagedObjects {
        let mut objects = ManagedObjects::default();
        add(
            &mut objects,
            DEVICE_PATH,
            DEVICE,
            vec![
                ("UUIDs", value(vec!["0000180f-0000-1000-8000-00805f9b34fb", ble::SERVICE_UUID])),
                ("Modalias", value("usb:v256Cp8251d0001")),
                ("Paired", value(true)),
                ("Connected", value(true)),
                ("ServicesResolved", value(true)),
            ],
        );
        for (n, uuid) in [("1", ble::INPUT_UUID), ("2", ble::COMMAND_UUID)] {
            let path = format!("{DEVICE_PATH}/service1/char{n}");
            add(&mut objects, &path, CHARACTERISTIC, vec![("UUID", value(uuid))]);
            // The same characteristic on some other device.
            let path = format!("{DEVICE_PATH}2/service1/char{n}");
            add(&mut objects, &path, CHARACTERISTIC, vec![("UUID", value(uuid))]);
        }
        objects
    }

    #[test]
    fn finds_a_connected_k40() {
        let paths = locate(&k40()).unwrap();
        assert_eq!(paths.device.as_str(), DEVICE_PATH);
        assert_eq!(paths.input.as_str(), format!("{DEVICE_PATH}/service1/char1"));
        assert_eq!(paths.command.as_str(), format!("{DEVICE_PATH}/service1/char2"));
    }

    #[test]
    fn ignores_devices_that_are_not_ready_or_not_a_k40() {
        for (name, wrong) in [
            ("Paired", value(false)),
            ("Connected", value(false)),
            ("ServicesResolved", value(false)),
            ("Modalias", value("usb:v256Cp8252d0001")),
            ("UUIDs", value(vec!["0000180f-0000-1000-8000-00805f9b34fb"])),
        ] {
            let mut objects = k40();
            let path = OwnedObjectPath::try_from(DEVICE_PATH).unwrap();
            let device = objects.get_mut(&path).unwrap().get_mut(DEVICE).unwrap();
            device.insert(name.into(), wrong);
            assert_eq!(locate(&objects), None, "{name}");
        }
    }
}
