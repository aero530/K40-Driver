//! The event loop tying transport, engine, worker and control commands together.

use std::{fmt, path::PathBuf, sync::Arc, time::Duration};

use k40_proto::Event;
use tokio::{
    sync::{mpsc, oneshot, watch},
    time::{sleep, sleep_until, Instant},
};

use crate::{
    config::{self, Config, ConfigError, GroupTarget},
    engine::{Engine, Sink},
    transport::{AbortOnDrop, Connector, Transport},
    worker::{self, Status, Want},
};

/// Pause before looking for the device again, in case it keeps failing right after opening.
const RECONNECT_PAUSE: Duration = Duration::from_millis(500);

type Reply<T> = oneshot::Sender<Result<T, CommandError>>;

/// Why a [`Command`] was not carried out.
#[derive(Debug, Clone, PartialEq)]
pub enum CommandError {
    InvalidConfig(ConfigError),
    Failed(String),
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CommandError::InvalidConfig(e) => e.fmt(f),
            CommandError::Failed(e) => f.write_str(e),
        }
    }
}

impl From<ConfigError> for CommandError {
    fn from(e: ConfigError) -> Self {
        CommandError::InvalidConfig(e)
    }
}

impl From<String> for CommandError {
    fn from(e: String) -> Self {
        CommandError::Failed(e)
    }
}

/// Requests from D-Bus, signal handlers and the power manager.
pub enum Command {
    SwitchGroup(GroupTarget, Reply<()>),
    /// Re-read the config file and set the device up from scratch.
    Reload(Reply<()>),
    /// Validate, save and apply a new config file.
    SetConfig(String, Reply<()>),
    GetConfig(Reply<String>),
    Suspend,
    Resume,
    Shutdown,
}

enum FromDevice {
    Connected(Arc<dyn Transport>),
    Event(Event),
    Disconnected,
}

pub struct Daemon<S> {
    engine: Engine<S>,
    config_path: PathBuf,
    want: watch::Sender<Want>,
    grab_input: watch::Sender<bool>,
    status: watch::Sender<Status>,
    raw: mpsc::Sender<Event>,
}

/// The daemon's outgoing side.
pub struct Outputs {
    pub status: watch::Receiver<Status>,
    /// Device events as they arrive, for display purposes; dropped if nobody keeps up.
    pub raw: mpsc::Receiver<Event>,
}

impl<S: Sink> Daemon<S> {
    /// `config_text` is the content of the file at `config_path`. If it is invalid the daemon
    /// starts with the default bindings and reports the problem in [`Status::config_error`].
    pub fn new(config_path: PathBuf, config_text: &str, sink: S) -> (Self, Outputs) {
        let (config, config_error) = match Config::parse(config_text) {
            Ok(c) => (c, String::new()),
            Err(e) => {
                log::error!("{} is invalid, using default bindings:\n{e}", config_path.display());
                let default = Config::parse(config::DEFAULT_CONFIG).expect("default is valid");
                (default, e.to_string())
            }
        };
        let engine = Engine::new(config, sink);
        let want = Want {
            init: 0,
            refresh: 0,
            settings: engine.config().device,
            number: 1,
            group: Arc::new(engine.config().groups[0].clone()),
        };
        let grab_input = watch::Sender::new(engine.config().bluetooth.grab_input);
        let (status, status_rx) = watch::channel(Status { config_error, ..Status::default() });
        let (raw, raw_rx) = mpsc::channel(256);
        let want = watch::Sender::new(want);
        let daemon = Daemon { engine, config_path, want, grab_input, status, raw };
        daemon.publish_groups();
        (daemon, Outputs { status: status_rx, raw: raw_rx })
    }

    /// Whether the K40's own Bluetooth keyboard and mouse should be kept from other programs.
    /// Separate from the connection, because they turn up before it is ready.
    pub fn grab_input(&self) -> watch::Receiver<bool> {
        self.grab_input.subscribe()
    }

    /// Run until [`Command::Shutdown`] or until all command senders are gone.
    pub async fn run(
        mut self,
        connector: Arc<dyn Connector>,
        mut commands: mpsc::Receiver<Command>,
    ) {
        let (device_tx, mut device) = mpsc::channel(256);
        let _pump = AbortOnDrop(tokio::spawn(pump(connector, device_tx)));
        let mut _worker = None;
        loop {
            let deadline = self.engine.deadline();
            tokio::select! {
                Some(message) = device.recv() => match message {
                    FromDevice::Connected(transport) => {
                        let kind = transport.kind();
                        log::info!("K40 connected over {kind}");
                        self.status.send_modify(|s| {
                            s.connected = true;
                            s.transport = kind.into();
                        });
                        _worker = Some(AbortOnDrop(tokio::spawn(worker::run(
                            transport,
                            self.want.subscribe(),
                            self.status.clone(),
                        ))));
                    }
                    FromDevice::Event(event) => self.device_event(event),
                    FromDevice::Disconnected => {
                        _worker = None;
                        self.release_all();
                        self.status.send_modify(|s| {
                            s.connected = false;
                            s.transport.clear();
                            s.firmware.clear();
                            s.battery = None;
                            s.sleep_minutes = None;
                            s.rotation = None;
                        });
                    }
                },
                command = commands.recv() => match command {
                    None | Some(Command::Shutdown) => break,
                    Some(command) => self.command(command),
                },
                () = sleep_until(deadline.map_or_else(Instant::now, Instant::from_std)),
                    if deadline.is_some() => self.engine.poll(Instant::now().into_std()),
            }
        }
        self.release_all();
    }

    fn device_event(&mut self, event: Event) {
        log::trace!("{event:?}");
        if self.engine.handle(event, Instant::now().into_std()) {
            self.group_changed();
        }
        // Only for monitoring, so losing events when the reader is slow is fine.
        let _ = self.raw.try_send(event);
    }

    fn release_all(&mut self) {
        self.engine.release_all();
        let _ = self.raw.try_send(Event::Buttons(0));
    }

    fn command(&mut self, command: Command) {
        // A dropped receiver means the caller lost interest, which is not our problem.
        match command {
            Command::SwitchGroup(target, reply) => {
                let count = self.engine.config().groups.len();
                let _ = reply.send(match target {
                    GroupTarget::Index(i) if i >= count => {
                        Err(format!("no such group, the config has {count}").into())
                    }
                    _ => {
                        if self.engine.switch_group(target) {
                            self.group_changed();
                        }
                        Ok(())
                    }
                });
            }
            Command::Reload(reply) => {
                let result = self.read_config().and_then(|text| Ok(Config::parse(&text)?));
                let _ = reply.send(match result {
                    Ok(config) => {
                        self.apply(config);
                        Ok(())
                    }
                    Err(e) => {
                        log::error!("config not reloaded, keeping the current one:\n{e}");
                        self.status.send_modify(|s| s.config_error = e.to_string());
                        Err(e)
                    }
                });
            }
            Command::SetConfig(text, reply) => {
                let result = Config::parse(&text).map_err(CommandError::from).and_then(|config| {
                    config::write(&self.config_path, &text)
                        .map_err(|e| format!("cannot write {}: {e}", self.config_path.display()))?;
                    self.apply(config);
                    Ok(())
                });
                let _ = reply.send(result);
            }
            Command::GetConfig(reply) => {
                let _ = reply.send(self.read_config());
            }
            Command::Suspend => self.release_all(),
            Command::Resume => {
                log::info!("resumed from suspend, setting the K40 up again");
                self.release_all();
                self.want.send_modify(|w| w.init += 1);
            }
            Command::Shutdown => unreachable!("handled by run"),
        }
    }

    fn read_config(&self) -> Result<String, CommandError> {
        config::read_or_create(&self.config_path)
            .map_err(|e| format!("cannot read {}: {e}", self.config_path.display()).into())
    }

    fn apply(&mut self, config: Config) {
        self.grab_input.send_replace(config.bluetooth.grab_input);
        self.engine.set_config(config);
        self.status.send_modify(|s| {
            s.config_error.clear();
            s.config_changes += 1;
        });
        self.want.send_modify(|w| w.init += 1);
        self.group_changed();
        log::info!("config applied");
    }

    /// Push the active group to the device and to status readers.
    fn group_changed(&mut self) {
        let config = self.engine.config();
        let active = self.engine.active();
        self.want.send_modify(|w| {
            w.refresh += 1;
            w.settings = config.device;
            w.number = active as u8 + 1;
            w.group = Arc::new(config.groups[active].clone());
        });
        self.publish_groups();
    }

    fn publish_groups(&self) {
        self.status.send_modify(|s| {
            s.active_group = self.engine.active() as u32 + 1;
            s.group_names = self.engine.config().groups.iter().map(|g| g.name.clone()).collect();
        });
    }
}

/// Connects, forwards events, and reconnects for as long as the daemon runs.
async fn pump(connector: Arc<dyn Connector>, to: mpsc::Sender<FromDevice>) {
    loop {
        let transport = connector.connect().await;
        if to.send(FromDevice::Connected(transport.clone())).await.is_err() {
            return;
        }
        loop {
            match transport.next_event().await {
                Ok(event) => {
                    if to.send(FromDevice::Event(event)).await.is_err() {
                        return;
                    }
                }
                Err(e) => {
                    log::info!("K40 disconnected: {e}");
                    break;
                }
            }
        }
        if to.send(FromDevice::Disconnected).await.is_err() {
            return;
        }
        drop(transport);
        sleep(RECONNECT_PAUSE).await;
    }
}
