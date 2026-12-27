#[cfg(target_os = "linux")]
#[tokio::main(flavor = "current_thread")]
async fn main() -> std::process::ExitCode {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    match linux::run().await {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            log::error!("{e}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("k40d only runs on Linux");
    std::process::exit(1);
}

#[cfg(target_os = "linux")]
mod linux {
    use std::{env, path::PathBuf, sync::Arc};

    use futures_util::StreamExt;
    use k40d::{
        bluez::BluezConnector,
        config,
        daemon::{Command, Daemon},
        dbus::{self, LogindProxy},
        grab,
        transport::PreferredConnector,
        uinput::UinputSink,
        usb::UsbConnector,
    };
    use tokio::{
        signal::unix::{signal, SignalKind},
        sync::{mpsc, oneshot},
    };
    use zbus::Connection;

    const USAGE: &str = "\
Usage: k40d [--config FILE]

Driver daemon for the Huion Keydial Remote K40. The config file defaults to
$XDG_CONFIG_HOME/k40/config.toml and is created on first run.
Set RUST_LOG=debug (or trace, for every device event) for more output.";

    pub async fn run() -> Result<(), String> {
        let Some(path) = config_path()? else { return Ok(()) };
        let text = config::read_or_create(&path)
            .map_err(|e| format!("cannot read or create {}: {e}", path.display()))?;
        let sink = UinputSink::new().map_err(|e| {
            format!("cannot create the virtual input device, is 70-k40.rules installed? {e}")
        })?;
        let (daemon, outputs) = Daemon::new(path, &text, sink);
        let (commands, commands_rx) = mpsc::channel(16);

        // Keep the connection until the end; dropping it gives up the bus name.
        let _session = match Connection::session().await {
            Ok(connection) => {
                match dbus::serve(&connection, commands.clone(), outputs).await {
                    Err(zbus::Error::NameTaken) => return Err("k40d is already running".into()),
                    other => other.map_err(|e| format!("cannot publish the D-Bus API: {e}"))?,
                }
                Some(connection)
            }
            Err(e) => {
                log::warn!("no session bus, k40ctl will not work: {e}");
                None
            }
        };
        spawn_signal_handlers(commands.clone()).map_err(|e| e.to_string())?;
        tokio::spawn(async move {
            if let Err(e) = watch_suspend(commands).await {
                log::warn!("cannot watch for suspend, run k40ctl reload after resuming: {e}");
            }
        });

        tokio::spawn(grab::run(daemon.grab_input()));
        let connector =
            PreferredConnector::new(Arc::new(UsbConnector::new()), Arc::new(BluezConnector));
        daemon.run(Arc::new(connector), commands_rx).await;
        Ok(())
    }

    fn config_path() -> Result<Option<PathBuf>, String> {
        let mut args = env::args_os().skip(1);
        let path = match args.next() {
            None => config::default_path().ok_or("neither XDG_CONFIG_HOME nor HOME is set")?,
            Some(a) if a == "--config" => args.next().ok_or("--config needs a file name")?.into(),
            Some(a) if a == "--help" || a == "-h" => {
                println!("{USAGE}");
                return Ok(None);
            }
            Some(a) => return Err(format!("unknown argument {}\n{USAGE}", a.display())),
        };
        match args.next() {
            None => Ok(Some(path)),
            Some(a) => Err(format!("unexpected argument {}\n{USAGE}", a.display())),
        }
    }

    /// SIGTERM and SIGINT shut down, SIGHUP reloads the config.
    fn spawn_signal_handlers(commands: mpsc::Sender<Command>) -> std::io::Result<()> {
        let mut terminate = signal(SignalKind::terminate())?;
        let mut interrupt = signal(SignalKind::interrupt())?;
        let mut hangup = signal(SignalKind::hangup())?;
        tokio::spawn(async move {
            loop {
                let command = tokio::select! {
                    _ = terminate.recv() => Command::Shutdown,
                    _ = interrupt.recv() => Command::Shutdown,
                    // The outcome is logged, so nobody needs the reply.
                    _ = hangup.recv() => Command::Reload(oneshot::channel().0),
                };
                if commands.send(command).await.is_err() {
                    return;
                }
            }
        });
        Ok(())
    }

    async fn watch_suspend(commands: mpsc::Sender<Command>) -> zbus::Result<()> {
        let system = Connection::system().await?;
        let mut sleeps = LogindProxy::new(&system).await?.receive_prepare_for_sleep().await?;
        while let Some(signal) = sleeps.next().await {
            let command = if signal.args()?.start { Command::Suspend } else { Command::Resume };
            if commands.send(command).await.is_err() {
                break;
            }
        }
        Ok(())
    }
}
