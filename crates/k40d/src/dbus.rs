//! Session bus API for the settings GUI and `k40ctl`.
//!
//! Bus name `org.k40.K40d`, object `/org/k40/K40d`, interface `org.k40.K40d1`.
//!
//! Properties (all read-only, with change notifications):
//! - `Connected` (b)
//! - `Transport` (s): "usb", "bluetooth", or empty while disconnected
//! - `Firmware` (s): empty while disconnected
//! - `Battery` (i): percent, -1 if unknown
//! - `SleepMinutes` (i): the sleep time the device is set to, -1 if unknown
//! - `Rotation` (i): the screen rotation the device is set to, 1 to 4, -1 if unknown
//! - `ActiveGroup` (u): one-based
//! - `GroupNames` (as)
//! - `ConfigError` (s): why the config file is not in use, empty if it is
//!
//! Methods:
//! - `SetActiveGroup(u)`, `NextGroup()`, `PreviousGroup()`
//! - `Reload()`: re-read the config file and set the device up again
//! - `GetConfig() -> s`, `SetConfig(s)`: the config file as TOML; `SetConfig` rejects invalid
//!   text, otherwise saves and applies it
//!
//! `Reload` and `SetConfig` fail with the error `org.k40.K40d1.Error.InvalidConfig` if the
//! config is not valid. Its body has the signature `sa(ss)`: a message for people with one
//! line per problem, followed by the problems as pairs of location and message. A location is
//! the path of the value in the config file with zero-based indexes, for example
//! `groups.0.keys.2.label` or `groups.1.dials.outer_cw`; [`crate::config::Problem::path`]
//! lists all of them. It is empty for problems with the file as a whole. Any other failure is
//! `org.k40.K40d1.Error.Failed` with just a message.
//!
//! Signals:
//! - `ConfigChanged()`: a config was put to use, by `Reload`, `SetConfig` or SIGHUP. Sent even
//!   if it is the same as before. Not sent if it was refused; `ConfigError` changes then.
//!
//! Signals sent for every physical input whatever it is bound to:
//! - `Button(s control, b pressed)`: `key1` to `key8`, `previous`, `next`
//! - `Dial(s dial, s direction)`: `inner` or `outer`; `cw` or `ccw`. Sent once per detent.

use k40_proto::{Direction, Event, BIT_PRESET_NEXT, BIT_PRESET_PREVIOUS, KEY_COUNT};
use tokio::sync::{mpsc, oneshot, watch};
use zbus::{
    fdo::{self, RequestNameFlags},
    object_server::SignalEmitter,
    zvariant::OwnedObjectPath,
    Connection,
};

use crate::{
    config::GroupTarget,
    daemon::{Command, CommandError, Outputs},
    engine::MAX_DIAL_STEPS,
    worker::Status,
};

pub const BUS_NAME: &str = "org.k40.K40d";
pub const PATH: &str = "/org/k40/K40d";

const INVALID_CONFIG: &str = "org.k40.K40d1.Error.InvalidConfig";

/// Errors of the methods that take a config, see the module documentation.
#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.k40.K40d1.Error")]
pub enum Error {
    Failed(String),
    /// The message, and location and message of each problem.
    InvalidConfig(String, Vec<(String, String)>),
}

impl From<CommandError> for Error {
    fn from(e: CommandError) -> Self {
        let message = e.to_string();
        match e {
            CommandError::Failed(_) => Error::Failed(message),
            CommandError::InvalidConfig(e) => Error::InvalidConfig(
                message,
                e.0.into_iter().map(|p| (p.path, p.message)).collect(),
            ),
        }
    }
}

/// Location and message of each problem, if `error` is a refused config.
pub fn config_problems(error: &zbus::Error) -> Option<Vec<(String, String)>> {
    let zbus::Error::MethodError(name, _, reply) = error else { return None };
    if name.as_str() != INVALID_CONFIG {
        return None;
    }
    let (_, problems): (String, _) = reply.body().deserialize().ok()?;
    Some(problems)
}

pub struct Service {
    status: watch::Receiver<Status>,
    commands: mpsc::Sender<Command>,
}

impl Service {
    async fn request<T>(
        &self,
        command: impl FnOnce(oneshot::Sender<Result<T, CommandError>>) -> Command,
    ) -> Result<T, CommandError> {
        let gone = || CommandError::Failed("the daemon is shutting down".into());
        let (tx, rx) = oneshot::channel();
        self.commands.send(command(tx)).await.map_err(|_| gone())?;
        rx.await.map_err(|_| gone())?
    }

    async fn switch_group(&self, target: GroupTarget) -> fdo::Result<()> {
        self.request(|r| Command::SwitchGroup(target, r)).await.map_err(failed)
    }
}

fn failed(e: CommandError) -> fdo::Error {
    fdo::Error::Failed(e.to_string())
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
    fn sleep_minutes(&self) -> i32 {
        self.status.borrow().sleep_minutes.map_or(-1, i32::from)
    }

    #[zbus(property)]
    fn rotation(&self) -> i32 {
        self.status.borrow().rotation.map_or(-1, i32::from)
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
        self.switch_group(GroupTarget::Index(index)).await
    }

    async fn next_group(&self) -> fdo::Result<()> {
        self.switch_group(GroupTarget::Next).await
    }

    async fn previous_group(&self) -> fdo::Result<()> {
        self.switch_group(GroupTarget::Previous).await
    }

    async fn reload(&self) -> Result<(), Error> {
        Ok(self.request(Command::Reload).await?)
    }

    async fn get_config(&self) -> fdo::Result<String> {
        self.request(Command::GetConfig).await.map_err(failed)
    }

    async fn set_config(&self, toml: String) -> Result<(), Error> {
        Ok(self.request(|r| Command::SetConfig(toml, r)).await?)
    }

    #[zbus(signal)]
    async fn config_changed(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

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
    fn sleep_minutes(&self) -> zbus::Result<i32>;
    #[zbus(property)]
    fn rotation(&self) -> zbus::Result<i32>;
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
    fn config_changed(&self) -> zbus::Result<()>;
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
                Some(Event::Dial { dial, direction, steps }) => {
                    let dial = match dial {
                        k40_proto::Dial::Inner => "inner",
                        k40_proto::Dial::OuterRing => "outer",
                    };
                    let direction = match direction {
                        Direction::Clockwise => "cw",
                        Direction::CounterClockwise => "ccw",
                    };
                    for _ in 0..steps.clamp(1, MAX_DIAL_STEPS) {
                        Service::dial(emitter, dial, direction).await?;
                    }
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
                if new.sleep_minutes != last.sleep_minutes {
                    service.sleep_minutes_changed(emitter).await?;
                }
                if new.rotation != last.rotation {
                    service.rotation_changed(emitter).await?;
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
                // Last, so that listeners find everything else up to date.
                if new.config_changes != last.config_changes {
                    Service::config_changed(emitter).await?;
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

/// The part of logind that announces suspend and resume, and knows the seats.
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

    fn get_seat(&self, name: &str) -> zbus::Result<OwnedObjectPath>;
}

/// A screen, keyboard and mouse that sessions take turns in using.
#[zbus::proxy(
    interface = "org.freedesktop.login1.Seat",
    default_service = "org.freedesktop.login1",
    gen_blocking = false
)]
pub trait Seat {
    /// ID and object of the session in front; empty and `/` if there is none.
    #[zbus(property(emits_changed_signal = "false"))]
    fn active_session(&self) -> zbus::Result<(String, OwnedObjectPath)>;
}

#[zbus::proxy(
    interface = "org.freedesktop.login1.Session",
    default_service = "org.freedesktop.login1",
    gen_blocking = false
)]
pub trait Session {
    /// User ID and object of the owner.
    #[zbus(property(emits_changed_signal = "false"))]
    fn user(&self) -> zbus::Result<(u32, OwnedObjectPath)>;
}

#[cfg(all(test, unix))]
mod tests {
    use std::{io, sync::Arc, time::Duration};

    use async_trait::async_trait;
    use futures_util::StreamExt;
    use tokio::{net::UnixStream, time::timeout};
    use zbus::connection::Builder;

    use super::*;
    use crate::{
        daemon::Daemon,
        engine::{Output, Sink},
        transport::{Connector, Transport},
    };

    struct Nowhere;

    impl Sink for Nowhere {
        fn emit(&mut self, _: Output) -> io::Result<()> {
            Ok(())
        }
    }

    #[async_trait]
    impl Connector for Nowhere {
        async fn connect(&self) -> Arc<dyn Transport> {
            std::future::pending().await
        }
    }

    const CONFIG: &str = "[[groups]]\nname = \"One\"\n";

    #[tokio::test]
    async fn config_errors_and_changes_over_the_bus() {
        let dir = std::env::temp_dir().join(format!("k40d-dbus-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(&path, CONFIG).unwrap();
        let (daemon, outputs) = Daemon::new(path.clone(), CONFIG, Nowhere);
        let (commands, commands_rx) = mpsc::channel(4);
        let active = watch::Sender::new(true);
        tokio::spawn(daemon.run(Arc::new(Nowhere), commands_rx, active.subscribe()));

        // Both ends talk to each other directly, without a bus.
        let (ours, theirs) = UnixStream::pair().unwrap();
        let service = Service { status: outputs.status.clone(), commands };
        let server = Builder::unix_stream(theirs)
            .server(zbus::Guid::generate())
            .unwrap()
            .p2p()
            .serve_at(PATH, service)
            .unwrap()
            .build();
        let (server, client) =
            tokio::join!(server, Builder::unix_stream(ours).p2p().build());
        let (server, client) = (server.unwrap(), client.unwrap());
        tokio::spawn(async move { forward(&server, outputs).await });
        let proxy = K40dProxy::new(&client).await.unwrap();
        let mut changes = proxy.receive_config_changed().await.unwrap();

        assert_eq!(proxy.sleep_minutes().await.unwrap(), -1);
        assert_eq!(proxy.rotation().await.unwrap(), -1);

        let bad = format!("{CONFIG}keys = [{{}}, {{ action = {{ key = \"nope\" }} }}]");
        let e = proxy.set_config(&bad).await.unwrap_err();
        let zbus::Error::MethodError(name, Some(message), _) = &e else { panic!("{e:?}") };
        assert_eq!(name.as_str(), INVALID_CONFIG);
        assert!(message.starts_with("group 1 (\"One\") key 2: unknown key"), "{message}");
        let problems = config_problems(&e).unwrap();
        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].0, "groups.0.keys.1.action");
        assert!(problems[0].1.starts_with("unknown key"), "{problems:?}");

        std::fs::write(&path, "nonsense").unwrap();
        let e = proxy.reload().await.unwrap_err();
        assert_eq!(config_problems(&e).unwrap()[0].0, "");
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        let e = proxy.reload().await.unwrap_err();
        assert_eq!(config_problems(&e), None);
        assert!(e.to_string().contains("cannot read"), "{e}");
        std::fs::remove_dir(&path).unwrap();
        // Nothing so far has changed the config.
        let wait = Duration::from_millis(100);
        assert!(timeout(wait, changes.next()).await.is_err());

        for _ in 0..2 {
            proxy.set_config(CONFIG).await.unwrap();
            assert!(timeout(Duration::from_secs(5), changes.next()).await.unwrap().is_some());
        }
        proxy.reload().await.unwrap();
        assert!(timeout(Duration::from_secs(5), changes.next()).await.unwrap().is_some());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
