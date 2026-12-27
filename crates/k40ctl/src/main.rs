use std::{env, error::Error, process::ExitCode};

use futures_util::StreamExt;
use k40d::dbus::K40dProxy;
use zbus::Connection;

const USAGE: &str = "\
Usage: k40ctl <command>

  status                 show the daemon and device state
  group <n|next|prev>    switch the active group
  reload                 re-read the config file and set the device up again
  monitor                print key, dial, config and state changes until interrupted
  probe                  read device information directly, without the daemon";

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args[..] {
        ["status"] => status().await,
        ["group", target] => group(target).await,
        ["reload"] => reload().await,
        ["monitor"] => monitor().await,
        ["probe"] => probe().await,
        ["help" | "--help" | "-h"] => {
            println!("{USAGE}");
            Ok(())
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("k40ctl: {}", describe(&*e));
            ExitCode::FAILURE
        }
    }
}

/// D-Bus errors print as "name: message"; the message alone is what the user needs.
fn describe(e: &(dyn Error + 'static)) -> String {
    match e.downcast_ref::<zbus::Error>() {
        Some(zbus::Error::MethodError(name, message, _)) => match (name.as_str(), message) {
            ("org.freedesktop.DBus.Error.ServiceUnknown", _) => "k40d is not running".into(),
            (_, Some(message)) => message.clone(),
            (name, None) => name.into(),
        },
        _ => e.to_string(),
    }
}

async fn daemon() -> Result<K40dProxy<'static>> {
    let connection = Connection::session().await?;
    if !zbus::fdo::DBusProxy::new(&connection)
        .await?
        .name_has_owner(k40d::dbus::BUS_NAME.try_into()?)
        .await?
    {
        return Err("k40d is not running".into());
    }
    Ok(K40dProxy::new(&connection).await?)
}

async fn status() -> Result<()> {
    let d = daemon().await?;
    if d.connected().await? {
        println!("device:   connected ({})", d.transport().await?);
        println!("firmware: {}", d.firmware().await?);
        match d.battery().await? {
            -1 => println!("battery:  unknown"),
            percent => println!("battery:  {percent}%"),
        }
        match d.sleep_minutes().await? {
            -1 => println!("sleep:    unknown"),
            minutes => println!("sleep:    {minutes} min"),
        }
        match d.rotation().await? {
            -1 => println!("rotation: unknown"),
            rotation => println!("rotation: {rotation}"),
        }
    } else {
        println!("device:   not connected");
    }
    let active = d.active_group().await?;
    println!("groups:");
    for (name, number) in d.group_names().await?.iter().zip(1..) {
        println!("  {} {number} {name}", if number == active { '*' } else { ' ' });
    }
    let error = d.config_error().await?;
    if !error.is_empty() {
        println!("config file not in use:\n{error}");
    }
    Ok(())
}

async fn group(target: &str) -> Result<()> {
    let d = daemon().await?;
    match target {
        "next" => d.next_group().await?,
        "prev" | "previous" => d.previous_group().await?,
        n => {
            let n = n.parse().map_err(|_| format!("\"{n}\" is not a group number, next or prev"))?;
            d.switch_to_group(n).await?;
        }
    }
    Ok(())
}

async fn reload() -> Result<()> {
    Ok(daemon().await?.reload().await?)
}

async fn monitor() -> Result<()> {
    let d = daemon().await?;
    let mut buttons = d.receive_button().await?;
    let mut dials = d.receive_dial().await?;
    let mut groups = d.receive_active_group_changed().await;
    let mut connected = d.receive_connected_changed().await;
    let mut configs = d.receive_config_changed().await?;
    let mut owner = d.inner().receive_owner_changed().await?;
    loop {
        tokio::select! {
            Some(signal) = buttons.next() => {
                let args = signal.args()?;
                println!("{} {}", args.control, if args.pressed { "down" } else { "up" });
            }
            Some(signal) = dials.next() => {
                let args = signal.args()?;
                println!("{} dial {}", args.dial, args.direction);
            }
            Some(_) = configs.next() => println!("config changed"),
            // Both streams start with the current value.
            Some(change) = groups.next() => println!("group {}", change.get().await?),
            Some(change) = connected.next() => {
                println!("device {}", if change.get().await? { "connected" } else { "disconnected" });
            }
            Some(None) = owner.next() => return Err("k40d stopped".into()),
            else => return Ok(()),
        }
    }
}

#[cfg(target_os = "linux")]
async fn probe() -> Result<()> {
    use k40d::{
        bluez,
        usb::{find, UsbTransport},
    };

    if let Some(paths) = find() {
        println!("device:   {} {} (USB)", paths.usb.display(), paths.hidraw.display());
        return query_all(&UsbTransport::open(&paths)?).await;
    }
    let found = bluez::connect_now().await.map_err(|e| format!("cannot use Bluetooth: {e}"))?;
    let (paths, device) = found.ok_or(
        "no K40 found on USB or Bluetooth; over Bluetooth it has to be paired and awake",
    )?;
    println!("device:   {} (Bluetooth)", paths.device.as_str());
    query_all(&device).await
}

#[cfg(target_os = "linux")]
async fn query_all(device: &dyn k40d::transport::Transport) -> Result<()> {
    use k40_proto::{parse_string, parse_value, string_index as index};

    let firmware = device.query(index::FIRMWARE).await?;
    println!("firmware: {}", parse_string(&firmware).unwrap_or_else(|| format!("{firmware:02x?}")));
    // Reading index 200 is left out on purpose: it would switch the device to vendor mode,
    // where its keys do nothing without the daemon.
    for (name, index, unit) in [
        ("battery: ", index::BATTERY, "%"),
        ("sleep:   ", index::SLEEP_GET, " min"),
        ("rotation:", index::ROTATION_GET, ""),
    ] {
        let reply = device.query(index).await?;
        match parse_value(&reply) {
            Some(v) => println!("{name} {v}{unit}"),
            None => println!("{name} unexpected reply {reply:02x?}"),
        }
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
async fn probe() -> Result<()> {
    Err("probe only works on Linux".into())
}
