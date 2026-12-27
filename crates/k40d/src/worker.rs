//! Keeps one connected device in the wanted state: vendor mode, settings, screen contents.
//!
//! All traffic to the device goes through this task, one request at a time. The daemon loop
//! only updates a [`Want`]; the worker notices between requests, so a new group switch
//! replaces a half-finished one and nothing here can hold up key events.

use std::{io, sync::Arc, time::Duration};

use k40_proto::{parse_string, parse_value, string_index as index};
use tokio::{
    sync::watch,
    time::{sleep, sleep_until, Instant},
};

use crate::{
    config::{DeviceSettings, Group},
    transport::Transport,
};

/// Huion's driver leaves the group name on screen this long before writing labels.
const NAME_PAUSE: Duration = Duration::from_secs(1);
/// Minimum time between writes.
const WRITE_GAP: Duration = Duration::from_millis(100);
const BATTERY_INTERVAL: Duration = Duration::from_secs(180);
/// Full cycles are 3 sleep times and 4 rotations; allow a little more, then give up.
const MAX_STEPS: usize = 6;
const REFRESH_ATTEMPTS: u32 = 3;
const MAX_BACKOFF: Duration = Duration::from_secs(30);

/// What the device should look like.
#[derive(Debug, Clone)]
pub struct Want {
    /// Bump to redo everything, starting with vendor mode.
    pub init: u64,
    /// Bump to rewrite the group name and labels.
    pub refresh: u64,
    pub settings: DeviceSettings,
    /// See [`Transport::grab_input`].
    pub grab_input: bool,
    /// One-based group number.
    pub number: u8,
    pub group: Arc<Group>,
}

/// Published state of the daemon and device.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Status {
    pub connected: bool,
    /// [`Transport::kind`] of the connection, empty while disconnected.
    pub transport: String,
    pub firmware: String,
    pub battery: Option<u8>,
    /// One-based.
    pub active_group: u32,
    pub group_names: Vec<String>,
    /// Why the config file was not used, empty if it was.
    pub config_error: String,
}

/// Run until the daemon drops its end of `want` or aborts the task on disconnect.
pub async fn run(
    transport: Arc<dyn Transport>,
    mut want: watch::Receiver<Want>,
    status: watch::Sender<Status>,
) {
    let mut grab = None;
    let mut initialized = None;
    let mut refreshed = None;
    let mut failures = 0;
    let mut backoff = Duration::from_secs(1);
    let mut next_write = Instant::now();
    let mut next_battery = Instant::now() + BATTERY_INTERVAL;
    loop {
        let w = want.borrow_and_update().clone();
        // First, so that nothing pressed during setup gets through.
        if grab.replace(w.grab_input) != Some(w.grab_input) {
            transport.grab_input(w.grab_input);
        }
        if initialized != Some(w.init) {
            if let Err(e) = enter_vendor_mode(&*transport, &status).await {
                log::warn!("cannot switch the K40 to vendor mode, retrying in {backoff:?}: {e}");
                sleep(backoff).await;
                backoff = (backoff * 2).min(MAX_BACKOFF);
                continue;
            }
            backoff = Duration::from_secs(1);
            initialized = Some(w.init);
            refreshed = None;
            failures = 0;
            apply_settings(&*transport, w.settings).await;
        }
        if refreshed != Some(w.refresh) {
            match refresh(&*transport, &w, &mut want, &mut next_write).await {
                Ok(true) => {
                    log::debug!("screen shows group {}", w.number);
                    refreshed = Some(w.refresh);
                    failures = 0;
                }
                Ok(false) => log::debug!("refresh of group {} superseded", w.number),
                Err(e) => {
                    failures += 1;
                    log::warn!("cannot update the K40 screen: {e}");
                    if failures < REFRESH_ATTEMPTS {
                        next_write = Instant::now() + Duration::from_secs(1);
                    } else {
                        refreshed = Some(w.refresh);
                        failures = 0;
                    }
                }
            }
            continue;
        }
        tokio::select! {
            changed = want.changed() => if changed.is_err() { return },
            () = sleep_until(next_battery) => {
                next_battery = Instant::now() + BATTERY_INTERVAL;
                read_battery(&*transport, &status).await;
            }
        }
    }
}

async fn enter_vendor_mode(t: &dyn Transport, status: &watch::Sender<Status>) -> io::Result<()> {
    // Same order as Huion's driver.
    let firmware = t.query(index::FIRMWARE).await?;
    let firmware = parse_string(&firmware).unwrap_or_default();
    t.query(index::MAGIC).await?;
    log::info!("K40 in vendor mode, firmware {firmware}");
    status.send_if_modified(|s| {
        let changed = s.firmware != firmware;
        s.firmware = firmware;
        changed
    });
    read_battery(t, status).await;
    Ok(())
}

async fn read_battery(t: &dyn Transport, status: &watch::Sender<Status>) {
    match value(t, index::BATTERY).await {
        Ok(percent) => {
            status.send_if_modified(|s| s.battery.replace(percent) != Some(percent));
        }
        Err(e) => log::warn!("cannot read the battery level: {e}"),
    }
}

async fn value(t: &dyn Transport, index: u8) -> io::Result<u8> {
    let reply = t.query(index).await?;
    parse_value(&reply).ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidData, format!("bad reply to {index}: {reply:02x?}"))
    })
}

async fn apply_settings(t: &dyn Transport, settings: DeviceSettings) {
    if let Some(minutes) = settings.sleep_minutes {
        let step = |now| if now < minutes { index::SLEEP_STEP_UP } else { index::SLEEP_STEP_DOWN };
        if let Err(e) = step_to(t, index::SLEEP_GET, minutes, step).await {
            log::warn!("cannot set the sleep time to {minutes} minutes: {e}");
        }
    }
    if let Some(rotation) = settings.rotation {
        if let Err(e) = step_to(t, index::ROTATION_GET, rotation, |_| index::ROTATION_STEP).await {
            log::warn!("cannot set the rotation to {rotation}: {e}");
        }
    }
}

async fn step_to(
    t: &dyn Transport,
    get: u8,
    wanted: u8,
    step: impl Fn(u8) -> u8,
) -> io::Result<()> {
    let mut now = value(t, get).await?;
    for _ in 0..MAX_STEPS {
        if now == wanted {
            return Ok(());
        }
        t.query(step(now)).await?;
        sleep(WRITE_GAP).await;
        now = value(t, get).await?;
    }
    if now == wanted {
        return Ok(());
    }
    Err(io::Error::other(format!("still at {now} after {MAX_STEPS} steps")))
}

/// Write the group name and labels. `Ok(false)` means `want` changed and the rest was skipped.
async fn refresh(
    t: &dyn Transport,
    w: &Want,
    want: &mut watch::Receiver<Want>,
    next_write: &mut Instant,
) -> io::Result<bool> {
    // The pause after a name only matters for labels; a newer name may go out sooner.
    if superseded(want, *next_write).await {
        return Ok(false);
    }
    let result = t.set_group_name(w.number, &w.group.name).await;
    *next_write = Instant::now() + WRITE_GAP;
    result?;
    let mut labels_from = Instant::now() + NAME_PAUSE;
    for (key, number) in w.group.keys.iter().zip(1..) {
        if superseded(want, labels_from).await {
            return Ok(false);
        }
        let result = t.set_key_label(w.number, number, &key.label).await;
        *next_write = Instant::now() + WRITE_GAP;
        labels_from = *next_write;
        result?;
    }
    Ok(true)
}

/// Wait until `deadline`, or return true early if there is something newer to do.
async fn superseded(want: &mut watch::Receiver<Want>, deadline: Instant) -> bool {
    tokio::select! {
        biased;
        // An error means the daemon is gone; the main loop deals with that.
        _ = want.changed() => true,
        () = sleep_until(deadline) => false,
    }
}
