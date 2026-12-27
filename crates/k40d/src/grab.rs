//! Exclusive use of the K40's own Bluetooth keyboard and mouse.
//!
//! Next to the vendor service the device is a standard HID keyboard and mouse. Holding those
//! exclusively makes sure that keystrokes built into the device never reach applications.
//!
//! The nodes come and go with the connection: they are gone while the K40 sleeps and return
//! with the key press that wakes it up, before the vendor service can be used. So this runs
//! independently of the vendor connection and reacts to the nodes themselves.
//!
//! What remains is the time from udev announcing a node to the grab, normally a few
//! milliseconds. The desktop learns about the node from the same announcement, and a built-in
//! keystroke arriving in between gets through if the desktop is faster at opening the node.
//! Earlier is not possible without being root: until then udev has not yet given the user
//! access. A key that is already down when the node is opened delays the grab until it is
//! released, see [`hold`]. Such events are logged. A key press that is caught here before the
//! vendor service is ready is lost.
//!
//! Closing the gap for good would take a udev rule with `LIBINPUT_IGNORE_DEVICE`, but then
//! the K40 would do nothing over Bluetooth without k40d, whatever `grab_input` says.

use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    time::SystemTime,
};

use evdev::{BusType, Device, EventType, InputEvent, InputId};
use k40_proto::{PRODUCT_ID_BLUETOOTH, VENDOR_ID};
use tokio::{
    sync::watch,
    task::{Id, JoinSet},
    time::{sleep, timeout},
};

use crate::udev::{UdevEvents, OPEN_RETRY};

const SYSFS: &str = "/sys/class/input";
/// Events reported at info level per device; the rest only at debug level.
const REPORTED_EVENTS: u32 = 20;

/// Grab the nodes of every Bluetooth K40, now and as they appear, whenever `enabled` is true.
/// Ends when the sender is gone.
pub async fn run(mut enabled: watch::Receiver<bool>) {
    while enabled.wait_for(|on| *on).await.is_ok() {
        tokio::select! {
            () = hold_all() => {}
            // An error ends the loop above as well.
            () = async { drop(enabled.wait_for(|on| !*on).await) } => {}
        }
    }
}

/// Runs until aborted, which releases the nodes.
async fn hold_all() {
    let events = UdevEvents::new("input")
        .inspect_err(|e| log::warn!("cannot listen for udev events, polling instead: {e}"))
        .ok();
    let udev_event = watch::Sender::new(());
    let mut tasks = JoinSet::new();
    let mut active: HashMap<Id, PathBuf> = HashMap::new();
    loop {
        for node in nodes(Path::new(SYSFS)) {
            if !active.values().any(|n| *n == node) {
                let task = tasks.spawn(keep(node.clone(), udev_event.subscribe()));
                active.insert(task.id(), node);
            }
        }
        let changed = async {
            match &events {
                Some(events) => {
                    if let Err(e) = events.wait().await {
                        log::warn!("reading udev events: {e}");
                        sleep(OPEN_RETRY).await;
                    }
                }
                None => sleep(OPEN_RETRY).await,
            }
        };
        tokio::select! {
            Some(done) = tasks.join_next_with_id() => {
                active.remove(&done.map_or_else(|e| e.id(), |(id, ())| id));
            }
            () = changed => {
                udev_event.send_replace(());
            }
        }
    }
}

/// Hold a node until it goes away, retrying if that fails.
async fn keep(node: PathBuf, mut udev_event: watch::Receiver<()>) {
    let mut last_error = String::new();
    while let Err(e) = hold(&node).await {
        // Gone, or the number now belongs to another device.
        if !announced(Path::new(SYSFS), &node) {
            return;
        }
        // The event of one node makes us look at all of them, including those udev has not
        // set the permissions of yet. Their own event follows shortly.
        if timeout(OPEN_RETRY, udev_event.changed()).await.is_ok() {
            continue;
        }
        let e = e.to_string();
        if e != last_error {
            log::warn!("cannot grab {}, is 70-k40.rules up to date? {e}", node.display());
            last_error = e;
        }
    }
}

fn is_k40(bus: u16, vendor: u16, product: u16) -> bool {
    (bus, vendor, product) == (BusType::BUS_BLUETOOTH.0, VENDOR_ID, PRODUCT_ID_BLUETOOTH)
}

/// Whether sysfs says that a node belongs to a Bluetooth K40.
fn announced(class: &Path, node: &Path) -> bool {
    let id = |name| {
        let file = class.join(node.file_name()?).join("device/id").join(name);
        u16::from_str_radix(fs::read_to_string(file).ok()?.trim(), 16).ok()
    };
    let ids = || Some((id("bustype")?, id("vendor")?, id("product")?));
    ids().is_some_and(|(bus, vendor, product)| is_k40(bus, vendor, product))
}

/// Event nodes of Bluetooth K40s.
fn nodes(class: &Path) -> Vec<PathBuf> {
    fs::read_dir(class)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("event"))
        .map(|e| Path::new("/dev/input").join(e.file_name()))
        .filter(|node| announced(class, node))
        .collect()
}

/// Check the device that was actually opened. Node numbers are reused, so it need not be the
/// one that was found in sysfs.
fn check_identity(id: InputId) -> io::Result<()> {
    if is_k40(id.bus_type().0, id.vendor(), id.product()) {
        return Ok(());
    }
    Err(io::Error::other(format!(
        "it is another device now ({:04x}:{:04x}:{:04x})",
        id.bus_type().0,
        id.vendor(),
        id.product()
    )))
}

/// Grab a node and discard its events. Returns `Ok` once the device is gone.
async fn hold(node: &Path) -> io::Result<()> {
    let device = Device::open(node)?;
    check_identity(device.input_id())?;
    let name = device.name().unwrap_or("unnamed device").to_string();
    let mut events = device.into_event_stream()?;
    let result: io::Result<()> = async {
        // Whoever saw a key go down must also see it come up, or it would repeat forever.
        while events.device().get_key_state()?.iter().next().is_some() {
            missed(&name, events.next_event().await?);
        }
        events.device_mut().grab()?;
        let grabbed = SystemTime::now();
        log::info!("grabbed {} ({name})", node.display());
        let mut count = 0;
        loop {
            let event = events.next_event().await?;
            if event.timestamp() < grabbed {
                missed(&name, event);
            } else if event.event_type() != EventType::SYNCHRONIZATION {
                count += 1;
                let level =
                    if count <= REPORTED_EVENTS { log::Level::Info } else { log::Level::Debug };
                log::log!(level, "kept a built-in event of {name} from applications: {event:?}");
            }
        }
    }
    .await;
    match result {
        Err(e) if e.raw_os_error() == Some(libc::ENODEV) => Ok(()),
        other => other,
    }
}

fn missed(name: &str, event: InputEvent) {
    if event.event_type() != EventType::SYNCHRONIZATION {
        log::info!("a built-in event of {name} came before the grab: {event:?}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_only_bluetooth_k40_nodes() {
        let class = std::env::temp_dir().join(format!("k40-input-{}", std::process::id()));
        for (name, bus, product) in [
            ("event7", "0005", "8251"),
            ("event8", "0003", "8251"),
            ("event9", "0005", "2002"),
            ("mouse2", "0005", "8251"),
        ] {
            let id = class.join(name).join("device/id");
            fs::create_dir_all(&id).unwrap();
            for (file, value) in [("bustype", bus), ("vendor", "256c"), ("product", product)] {
                fs::write(id.join(file), format!("{value}\n")).unwrap();
            }
        }
        let found = nodes(&class);
        let announced = ["event7", "event8", "event10"].map(|n| announced(&class, Path::new(n)));
        fs::remove_dir_all(&class).unwrap();
        assert_eq!(found, [Path::new("/dev/input/event7")]);
        assert_eq!(announced, [true, false, false]);
    }

    #[test]
    fn another_device_under_the_same_node_is_refused() {
        let id = |bus, vendor, product| check_identity(InputId::new(bus, vendor, product, 1));
        assert!(id(BusType::BUS_BLUETOOTH, 0x256c, 0x8251).is_ok());
        for other in [
            id(BusType::BUS_USB, 0x256c, 0x8251),
            id(BusType::BUS_BLUETOOTH, 0x046d, 0x8251),
            id(BusType::BUS_BLUETOOTH, 0x256c, 0x2002),
        ] {
            assert!(other.unwrap_err().to_string().contains("another device"));
        }
    }

    /// With a virtual device that has the IDs of the real one. Run it without k40d running:
    /// `cargo test -p k40d -- --ignored`
    #[tokio::test]
    #[ignore = "needs /dev/uinput and 70-k40.rules"]
    async fn grabs_a_node_as_it_appears() {
        use evdev::{uinput::VirtualDevice, AttributeSet, BusType, InputId, KeyCode};
        use std::time::{Duration, Instant};

        let enabled = watch::Sender::new(true);
        let task = tokio::spawn(run(enabled.subscribe()));
        sleep(Duration::from_millis(100)).await;
        let mut device = VirtualDevice::builder()
            .unwrap()
            .name("K40 grab test")
            .input_id(InputId::new(BusType::BUS_BLUETOOTH, VENDOR_ID, PRODUCT_ID_BLUETOOTH, 1))
            .with_keys(&AttributeSet::from_iter([KeyCode::KEY_F24]))
            .unwrap()
            .build()
            .unwrap();
        let start = Instant::now();
        let node = device.enumerate_dev_nodes_blocking().unwrap().next().unwrap().unwrap();

        // Whether somebody else holds the node exclusively.
        let taken = || match Device::open(&node).and_then(|mut d| d.grab()) {
            Ok(()) => false,
            Err(e) => e.raw_os_error() == Some(libc::EBUSY),
        };
        let wait_for = |wanted: bool| async move {
            while taken() != wanted {
                assert!(start.elapsed() < Duration::from_secs(4), "taken is not {wanted}");
                sleep(Duration::from_millis(2)).await;
            }
        };
        wait_for(true).await;
        println!("grabbed after {:?}", start.elapsed());
        enabled.send_replace(false);
        wait_for(false).await;
        drop(enabled);
        task.await.unwrap();
    }
}
