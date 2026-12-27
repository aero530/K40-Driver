//! Session bus API for the settings GUI and `k40ctl`.
//!
//! Bus name `org.k40.K40d`, object `/org/k40/K40d`, interface `org.k40.K40d1`.
//!
//! Properties (all read-only, with change notifications):
//! - `Connected` (b)
//! - `Transport` (s): "usb", "bluetooth", or empty while disconnected
//! - `Firmware` (s): empty while disconnected
//! - `Battery` (i): percent, -1 if unknown
//! - `ActiveGroup` (u): one-based
//! - `GroupNames` (as)
//! - `ConfigError` (s): why the config file is not in use, empty if it is
//!
//! Methods:
//! - `SetActiveGroup(u)`, `NextGroup()`, `PreviousGroup()`
//! - `Reload()`: re-read the config file and set the device up again
//! - `GetConfig() -> s`, `SetConfig(s)`: the config file as TOML; `SetConfig` rejects invalid
//!   text with every problem in the error message, otherwise saves and applies it
//!
//! Signals, sent for every physical input whatever it is bound to:
//! - `Button(s control, b pressed)`: `key1` to `key8`, `previous`, `next`
//! - `Dial(s dial, s direction)`: `inner` or `outer`; `cw` or `ccw`

use k40_proto::{Direction, Event, BIT_PRESET_NEXT, BIT_PRESET_PREVIOUS, KEY_COUNT};
use tokio::sync::{mpsc, oneshot, watch};
use zbus::{
    fdo::{self, RequestNameFlags},
    object_server::SignalEmitter,
    Connection,
};

use crate::{
    config::GroupTarget,
    daemon::{Command, Outputs},
    worker::Status,
};

pub const BUS_NAME: &str = "org.k40.K40d";
pub const PATH: &str = "/org/k40/K40d";

pub struct Service {
    status: watch::Receiver<Status>,
    commands: mpsc::Sender<Command>,
}

impl Service {
    async fn request<T>(
        &self,
        command: impl FnOnce(oneshot::Sender<Result<T, String>>) -> Command,
    ) -> fdo::Result<T> {
        let gone = || fdo::Error::Failed("the daemon is shutting down".into());
        let (tx, rx) = oneshot::channel();
        self.commands.send(command(tx)).await.map_err(|_| gone())?;
        rx.await.map_err(|_| gone())?.map_err(fdo::Error::Failed)
    }
}

#[zbus::interface(name = "org.k40.K40d1")]
impl Service {
    #[zbus(property)]
    fn connected(&self) -> bool {
        self.status.borrow().connected
    }

    #[zbus(property)]
    fn transport(&self) -> String {
        self.status.borrow().transport.clone()
    }

    #[zbus(property)]
    fn firmware(&self) -> String {
        self.status.borrow().firmware.clone()
    }

    #[zbus(property)]
    fn battery(&self) -> i32 {
        self.status.borrow().battery.map_or(-1, i32::from)
    }

    #[zbus(property)]
    fn active_group(&self) -> u32 {
        self.status.borrow().active_group
    }

    #[zbus(property)]
    fn group_names(&self) -> Vec<String> {
        self.status.borrow().group_names.clone()
    }

    #[zbus(property)]
    fn config_error(&self) -> String {
        self.status.borrow().config_error.clone()
    }

    async fn set_active_group(&self, group: u32) -> fdo::Result<()> {
        let index = (group as usize)
            .checked_sub(1)
            .ok_or_else(|| fdo::Error::InvalidArgs("groups are numbered from 1".into()))?;
        self.request(|r| Command::SwitchGroup(GroupTarget::Index(index), r)).await
    }

    async fn next_group(&self) -> fdo::Result<()> {
        self.request(|r| Command::SwitchGroup(GroupTarget::Next, r)).await
    }

    async fn previous_group(&self) -> fdo::Result<()> {
        self.request(|r| Command::SwitchGroup(GroupTarget::Previous, r)).await
    }

    async fn reload(&self) -> fdo::Result<()> {
        self.request(Command::Reload).await
    }

    async fn get_config(&self) -> fdo::Result<String> {
        self.request(Command::GetConfig).await
    }

    async fn set_config(&self, toml: String) -> fdo::Result<()> {
        self.request(|r| Command::SetConfig(toml, r)).await
    }

    #[zbus(signal)]
    async fn button(emitter: &SignalEmitter<'_>, control: &str, pressed: bool) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn dial(emitter: &SignalEmitter<'_>, dial: &str, direction: &str) -> zbus::Result<()>;
}

/// Client side of the interface.
#[zbus::proxy(
    interface = "org.k40.K40d1",
    default_service = "org.k40.K40d",
    default_path = "/org/k40/K40d",
    gen_blocking = false
)]
pub trait K40d {
    #[zbus(property)]
    fn connected(&self) -> zbus::Result<bool>;
    #[zbus(property)]
    fn transport(&self) -> zbus::Result<String>;
    #[zbus(property)]
    fn firmware(&self) -> zbus::Result<String>;
    #[zbus(property)]
    fn battery(&self) -> zbus::Result<i32>;
    #[zbus(property)]
    fn active_group(&self) -> zbus::Result<u32>;
    #[zbus(property)]
    fn group_names(&self) -> zbus::Result<Vec<String>>;
    #[zbus(property)]
    fn config_error(&self) -> zbus::Result<String>;

    // Named after the method, not a property setter.
    #[zbus(name = "SetActiveGroup")]
    fn switch_to_group(&self, group: u32) -> zbus::Result<()>;
    fn next_group(&self) -> zbus::Result<()>;
    fn previous_group(&self) -> zbus::Result<()>;
    fn reload(&self) -> zbus::Result<()>;
    fn get_config(&self) -> zbus::Result<String>;
    fn set_config(&self, toml: &str) -> zbus::Result<()>;

    #[zbus(signal)]
    fn button(&self, control: String, pressed: bool) -> zbus::Result<()>;
    #[zbus(signal)]
    fn dial(&self, dial: String, direction: String) -> zbus::Result<()>;
}

/// Claim the name on `connection` and publish the interface. Fails with
/// [`zbus::Error::NameTaken`] if another daemon is running.
pub async fn serve(
    connection: &Connection,
    commands: mpsc::Sender<Command>,
    outputs: Outputs,
) -> zbus::Result<()> {
    let service = Service { status: outputs.status.clone(), commands };
    connection.object_server().at(PATH, service).await?;
    // The default flags would let a second daemon take the name away from the first.
    connection.request_name_with_flags(BUS_NAME, RequestNameFlags::DoNotQueue.into()).await?;
    let connection = connection.clone();
    tokio::spawn(async move {
        if let Err(e) = forward(&connection, outputs).await {
            log::error!("D-Bus notifications stopped: {e}");
        }
    });
    Ok(())
}

/// Send signals and property changes until the daemon ends.
async fn forward(connection: &Connection, mut outputs: Outputs) -> zbus::Result<()> {
    let interface = connection.object_server().interface::<_, Service>(PATH).await?;
    let emitter = interface.signal_emitter();
    let mut last = outputs.status.borrow_and_update().clone();
    let mut mask = 0;
    loop {
        tokio::select! {
            event = outputs.raw.recv() => match event {
                None => return Ok(()),
                Some(Event::Buttons(new)) => {
                    for (bit, control) in controls() {
                        if (new ^ mask) >> bit & 1 == 1 {
                            Service::button(emitter, &control, new >> bit & 1 == 1).await?;
                        }
                    }
                    mask = new;
                }
                Some(Event::Dial { dial, direction }) => {
                    let dial = match dial {
                        k40_proto::Dial::Inner => "inner",
                        k40_proto::Dial::OuterRing => "outer",
                    };
                    let direction = match direction {
                        Direction::Clockwise => "cw",
                        Direction::CounterClockwise => "ccw",
                    };
                    Service::dial(emitter, dial, direction).await?;
                }
            },
            changed = outputs.status.changed() => {
                if changed.is_err() {
                    return Ok(());
                }
                let new = outputs.status.borrow_and_update().clone();
                let service = interface.get().await;
                if new.connected != last.connected {
                    service.connected_changed(emitter).await?;
                }
                if new.transport != last.transport {
                    service.transport_changed(emitter).await?;
                }
                if new.firmware != last.firmware {
                    service.firmware_changed(emitter).await?;
                }
                if new.battery != last.battery {
                    service.battery_changed(emitter).await?;
                }
                if new.group_names != last.group_names {
                    service.group_names_changed(emitter).await?;
                }
                if new.active_group != last.active_group {
                    service.active_group_changed(emitter).await?;
                }
                if new.config_error != last.config_error {
                    service.config_error_changed(emitter).await?;
                }
                last = new;
            }
        }
    }
}

fn controls() -> impl Iterator<Item = (u32, String)> {
    (0..KEY_COUNT as u32)
        .map(|bit| (bit, format!("key{}", bit + 1)))
        .chain([(BIT_PRESET_PREVIOUS, "previous".into()), (BIT_PRESET_NEXT, "next".into())])
}

/// The part of logind that announces suspend and resume.
#[zbus::proxy(
    interface = "org.freedesktop.login1.Manager",
    default_service = "org.freedesktop.login1",
    default_path = "/org/freedesktop/login1",
    gen_blocking = false
)]
pub trait Logind {
    /// `start` is true before suspending and false after resuming.
    #[zbus(signal)]
    fn prepare_for_sleep(&self, start: bool) -> zbus::Result<()>;
}
