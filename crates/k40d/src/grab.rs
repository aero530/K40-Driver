//! Exclusive use of the K40's own Bluetooth keyboard and mouse.
//!
//! Next to the vendor service the device is a standard HID keyboard and mouse. Holding those
//! exclusively makes sure that keystrokes built into the device never reach applications.

use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

use evdev::{Device, EventType};
use k40_proto::{PRODUCT_ID_BLUETOOTH, VENDOR_ID};
use tokio::{
    task::{Id, JoinSet},
    time::sleep,
};

use crate::udev::{UdevEvents, OPEN_RETRY};

const BUS_BLUETOOTH: u16 = 5;
/// Events reported at info level per device; the rest only at debug level.
const REPORTED_EVENTS: u32 = 20;

/// Grab the nodes of every Bluetooth K40, now and as they appear, until aborted.
pub async fn run() {
    let events = UdevEvents::new("input")
        .inspect_err(|e| log::warn!("cannot listen for udev events, polling instead: {e}"))
        .ok();
    let mut tasks = JoinSet::new();
    let mut active: HashMap<Id, PathBuf> = HashMap::new();
    loop {
        for node in nodes(Path::new("/sys/class/input")) {
            if !active.values().any(|n| *n == node) {
                active.insert(tasks.spawn(keep(node.clone())).id(), node);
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
            () = changed => {}
        }
    }
}

/// Hold a node until it goes away, retrying if that fails.
async fn keep(node: PathBuf) {
    let mut last_error = String::new();
    while let Err(e) = hold(&node).await {
        if !node.exists() {
            return;
        }
        let e = e.to_string();
        if e != last_error {
            log::warn!("cannot grab {}, is 70-k40.rules up to date? {e}", node.display());
            last_error = e;
        }
        sleep(OPEN_RETRY).await;
    }
}

/// Event nodes of Bluetooth K40s.
fn nodes(class: &Path) -> Vec<PathBuf> {
    let matches = |dir: &Path| {
        let id = |name| {
            let text = fs::read_to_string(dir.join("device/id").join(name)).ok()?;
            u16::from_str_radix(text.trim(), 16).ok()
        };
        id("bustype") == Some(BUS_BLUETOOTH)
            && id("vendor") == Some(VENDOR_ID)
            && id("product") == Some(PRODUCT_ID_BLUETOOTH)
    };
    fs::read_dir(class)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("event") && matches(&e.path()))
        .map(|e| Path::new("/dev/input").join(e.file_name()))
        .collect()
}

async fn hold(node: &Path) -> io::Result<()> {
    let mut device = Device::open(node)?;
    // Whoever saw a key go down must also see it come up, or it would repeat forever.
    while device.get_key_state()?.iter().next().is_some() {
        sleep(Duration::from_millis(20)).await;
    }
    device.grab()?;
    let name = device.name().unwrap_or("unnamed device").to_string();
    log::info!("grabbed {} ({name})", node.display());
    let mut events = device.into_event_stream()?;
    let mut count = 0;
    loop {
        let event = match events.next_event().await {
            Err(e) if e.raw_os_error() == Some(libc::ENODEV) => return Ok(()),
            other => other?,
        };
        if event.event_type() == EventType::SYNCHRONIZATION {
            continue;
        }
        count += 1;
        let level = if count <= REPORTED_EVENTS { log::Level::Info } else { log::Level::Debug };
        log::log!(level, "kept a built-in event of {name} from applications: {event:?}");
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
        fs::remove_dir_all(&class).unwrap();
        assert_eq!(found, [Path::new("/dev/input/event7")]);
    }
}
