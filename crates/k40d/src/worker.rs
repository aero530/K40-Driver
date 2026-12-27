//! Keeps one connected device in the wanted state: vendor mode, settings, screen contents.
//!
//! All traffic to the device goes through this task, one request at a time. The daemon loop
//! only updates a [`Want`]; the worker notices between requests, so a new group switch
//! replaces a half-finished one and nothing here can hold up key events.

use std::{io, sync::Arc, time::Duration};

use k40_proto::{parse_string, parse_value, string_index as index};
use tokio::{
    sync::watch,
    time::{sleep, sleep_until, timeout, Instant},
};

use crate::{
    config::{DeviceSettings, Group},
    transport::Transport,
};

/// Huion's driver leaves the group name on screen this long before writing labels.
const NAME_PAUSE: Duration = Duration::from_secs(1);
/// Minimum time between writes.
const WRITE_GAP: Duration = Duration::from_millis(100);
/// The same as Huion's driver.
const BATTERY_INTERVAL: Duration = Duration::from_secs(180);
/// Full cycles are 3 sleep times and 4 rotations; allow a little more, then give up.
const MAX_STEPS: usize = 6;
/// Longest wait for the answer to a step. Nothing depends on getting one.
const STEP_WAIT: Duration = Duration::from_millis(300);
const REFRESH_ATTEMPTS: u32 = 3;
const MAX_BACKOFF: Duration = Duration::from_secs(30);
/// Short, so a device that has just reconnected reaches vendor mode quickly: until then its
/// keys only produce built-in events, which are withheld from applications.
const FIRST_BACKOFF: Duration = Duration::from_millis(200);

/// What the device should look like.
#[derive(Debug, Clone)]
pub struct Want {
    /// Bump to redo everything, starting with vendor mode.
    pub init: u64,
    /// Bump to rewrite the group name and labels.
    pub refresh: u64,
    pub settings: DeviceSettings,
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
    /// What the device is set to, whether or not the config says anything about it.
    pub sleep_minutes: Option<u8>,
    /// 1 to 4.
    pub rotation: Option<u8>,
    /// One-based.
    pub active_group: u32,
    pub group_names: Vec<String>,
    /// Why the config file was not used, empty if it was.
    pub config_error: String,
    /// Goes up whenever a config is put to use after the start.
    pub config_changes: u64,
}

/// Run until the daemon drops its end of `want` or aborts the task on disconnect.
pub async fn run(
    transport: Arc<dyn Transport>,
    mut want: watch::Receiver<Want>,
    status: watch::Sender<Status>,
) {
    let mut initialized = None;
    let mut refreshed = None;
    let mut failures = 0;
    let mut backoff = FIRST_BACKOFF;
    let mut next_write = Instant::now();
    let mut next_battery = Instant::now() + BATTERY_INTERVAL;
    loop {
        let w = want.borrow_and_update().clone();
        if initialized != Some(w.init) {
            if let Err(e) = enter_vendor_mode(&*transport, &status).await {
                log::warn!("cannot switch the K40 to vendor mode, retrying in {backoff:?}: {e}");
                sleep(backoff).await;
                backoff = (backoff * 2).min(MAX_BACKOFF);
                continue;
            }
            backoff = FIRST_BACKOFF;
            initialized = Some(w.init);
            refreshed = None;
            failures = 0;
            apply_settings(&*transport, w.settings, &status).await;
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

/// Bring the device's settings in line with the config, and publish what they are.
async fn apply_settings(
    t: &dyn Transport,
    settings: DeviceSettings,
    status: &watch::Sender<Status>,
) {
    let sleep_step = |now| match settings.sleep_minutes {
        Some(wanted) if now < wanted => index::SLEEP_STEP_UP,
        _ => index::SLEEP_STEP_DOWN,
    };
    let (minutes, result) =
        step_to(t, index::SLEEP_GET, settings.sleep_minutes, sleep_step).await;
    if let Err(e) = result {
        log::warn!("cannot read or set the sleep time: {e}");
    }
    let (rotation, result) =
        step_to(t, index::ROTATION_GET, settings.rotation, |_| index::ROTATION_STEP).await;
    if let Err(e) = result {
        log::warn!("cannot read or set the screen rotation: {e}");
    }
    status.send_if_modified(|s| {
        let changed = (s.sleep_minutes, s.rotation) != (minutes, rotation);
        (s.sleep_minutes, s.rotation) = (minutes, rotation);
        changed
    });
}

/// Step a setting until it has the wanted value, if there is one. Also returns the value the
/// device reported last.
async fn step_to(
    t: &dyn Transport,
    get: u8,
    wanted: Option<u8>,
    step: impl Fn(u8) -> u8,
) -> (Option<u8>, io::Result<()>) {
    let mut now = None;
    let mut steps = 0;
    let result = loop {
        let value = match value(t, get).await {
            Ok(value) => value,
            Err(e) => break Err(e),
        };
        now = Some(value);
        let Some(wanted) = wanted.filter(|w| *w != value) else { break Ok(()) };
        if steps == MAX_STEPS {
            break Err(io::Error::other(format!(
                "still at {value} instead of {wanted} after {MAX_STEPS} steps"
            )));
        }
        steps += 1;
        now = None;
        // Whether it worked shows when the value is read again, so a step that is carried out
        // but never answered is fine.
        match timeout(STEP_WAIT, t.query(step(value))).await {
            Ok(Ok(_)) => {}
            Ok(Err(e)) => log::debug!("step from {value}: {e}"),
            Err(_) => log::debug!("step from {value} not answered"),
        }
        sleep(WRITE_GAP).await;
    };
    (now, result)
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
