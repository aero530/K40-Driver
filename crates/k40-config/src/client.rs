//! D-Bus client: follows the daemon and carries out requests, on its own thread.

use std::{collections::HashMap, error::Error};

use futures_util::StreamExt;
use k40d::dbus::{config_problems, BUS_NAME, PATH};
use tokio::sync::mpsc::UnboundedReceiver;
use zbus::{
    fdo::{DBusProxy, PropertiesProxy},
    names::InterfaceName,
    zvariant::Value,
    Connection, Proxy,
};

const INTERFACE: &str = "org.k40.K40d1";

#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    /// Save and apply `toml`. If `expected` is given and the current config differs from it,
    /// report [`Event::Conflict`] instead of overwriting.
    Apply { toml: String, expected: Option<String> },
    FetchConfig,
    /// One-based.
    ActivateGroup(u32),
    StartDaemon,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    NoBus(String),
    Stopped,
    Running(Status),
    Status(Status),
    Config(Result<String, String>),
    Applied(String),
    ApplyFailed {
        message: String,
        /// Location and message, see [`k40d::config::Problem::path`]. Empty if the config was
        /// not the reason.
        problems: Vec<(String, String)>,
    },
    /// Not applied: the config is now this text.
    Conflict(String),
    StartFailed(String),
    /// Some other request failed.
    Failed(String),
    Button { control: String, pressed: bool },
    Dial { dial: String, direction: String },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Status {
    pub connected: bool,
    /// "usb", "bluetooth", or empty if unknown.
    pub transport: String,
    pub firmware: String,
    pub battery: Option<i32>,
    /// What the device is set to.
    pub sleep_minutes: Option<i32>,
    pub rotation: Option<i32>,
    /// One-based.
    pub active_group: u32,
    pub group_names: Vec<String>,
    pub config_error: String,
}

impl Default for Status {
    fn default() -> Self {
        Status {
            connected: false,
            transport: String::new(),
            firmware: String::new(),
            battery: None,
            sleep_minutes: None,
            rotation: None,
            active_group: 1,
            group_names: Vec::new(),
            config_error: String::new(),
        }
    }
}

impl Status {
    /// Take over the properties in `values`. Missing ones keep their value, so this works with
    /// partial updates and with daemons that lack a property.
    pub fn update<'a>(&mut self, values: impl IntoIterator<Item = (&'a str, &'a Value<'a>)>) {
        for (name, value) in values {
            match (name, value) {
                ("Connected", Value::Bool(v)) => self.connected = *v,
                ("Transport", Value::Str(v)) => self.transport = v.to_string(),
                ("Firmware", Value::Str(v)) => self.firmware = v.to_string(),
                ("Battery", Value::I32(v)) => self.battery = (0..=100).contains(v).then_some(*v),
                ("SleepMinutes", Value::I32(v)) => self.sleep_minutes = (*v > 0).then_some(*v),
                ("Rotation", Value::I32(v)) => self.rotation = (*v > 0).then_some(*v),
                ("ActiveGroup", Value::U32(v)) => self.active_group = *v,
                ("ConfigError", Value::Str(v)) => self.config_error = v.to_string(),
                ("GroupNames", Value::Array(v)) => {
                    self.group_names =
                        v.iter().filter_map(|v| v.downcast_ref::<String>().ok()).collect();
                }
                _ => {}
            }
        }
    }
}

/// Run until the sender of `requests` is gone.
pub async fn run(requests: UnboundedReceiver<Request>, emit: impl Fn(Event)) {
    if let Err(e) = follow(requests, &emit).await {
        emit(Event::NoBus(describe(&e)));
    }
}

async fn follow(
    mut requests: UnboundedReceiver<Request>,
    emit: &impl Fn(Event),
) -> zbus::Result<()> {
    let connection = Connection::session().await?;
    let daemon = Proxy::new(&connection, BUS_NAME, PATH, INTERFACE).await?;
    let properties = PropertiesProxy::new(&connection, BUS_NAME, PATH).await?;
    let interface = InterfaceName::from_static_str(INTERFACE)?;

    // Subscribe before looking at the current state, so that no change falls in between.
    let mut owner = daemon.receive_owner_changed().await?;
    let mut changes = properties.receive_properties_changed().await?;
    let mut buttons = daemon.receive_signal("Button").await?;
    let mut dials = daemon.receive_signal("Dial").await?;
    let mut configs = daemon.receive_signal("ConfigChanged").await?;

    let mut status = Status::default();
    let mut running = DBusProxy::new(&connection)
        .await?
        .name_has_owner(BUS_NAME.try_into()?)
        .await?;
    let mut look = true;
    loop {
        if std::mem::take(&mut look) {
            if running {
                match properties.get_all(interface.clone()).await {
                    Ok(values) => {
                        status = Status::default();
                        status.update(borrowed(&values));
                        emit(Event::Running(status.clone()));
                        emit(Event::Config(get_config(&daemon).await));
                    }
                    // Gone again already; the owner change is on its way.
                    Err(e) => emit(Event::Failed(e.to_string())),
                }
            } else {
                emit(Event::Stopped);
            }
        }
        tokio::select! {
            Some(new) = owner.next() => {
                running = new.is_some();
                look = true;
            }
            Some(signal) = changes.next() => {
                let args = signal.args()?;
                if args.interface_name == interface {
                    status.update(args.changed_properties.iter().map(|(k, v)| (*k, v)));
                    emit(Event::Status(status.clone()));
                    // The file was edited but refused. It is still what there is to edit.
                    if args.changed_properties.contains_key("ConfigError") {
                        emit(Event::Config(get_config(&daemon).await));
                    }
                }
            }
            Some(_) = configs.next() => emit(Event::Config(get_config(&daemon).await)),
            Some(signal) = buttons.next() => {
                if let Ok((control, pressed)) = signal.body().deserialize() {
                    emit(Event::Button { control, pressed });
                }
            }
            Some(signal) = dials.next() => {
                if let Ok((dial, direction)) = signal.body().deserialize() {
                    emit(Event::Dial { dial, direction });
                }
            }
            request = requests.recv() => match request {
                None => return Ok(()),
                Some(request) => {
                    if let Some(event) = perform(&daemon, request).await {
                        emit(event);
                    }
                }
            },
        }
    }
}

async fn perform(daemon: &Proxy<'_>, request: Request) -> Option<Event> {
    match request {
        Request::Apply { toml, expected } => {
            if let Some(expected) = expected {
                match get_config(daemon).await {
                    Ok(current) if current != expected => return Some(Event::Conflict(current)),
                    Ok(_) => {}
                    Err(message) => {
                        return Some(Event::ApplyFailed { message, problems: Vec::new() })
                    }
                }
            }
            // The daemon saves the file and starts using it; no separate reload is needed.
            Some(match daemon.call::<_, _, ()>("SetConfig", &(&toml,)).await {
                Ok(()) => Event::Applied(toml),
                Err(e) => Event::ApplyFailed {
                    message: describe(&e),
                    problems: config_problems(&e).unwrap_or_default(),
                },
            })
        }
        Request::FetchConfig => Some(Event::Config(get_config(daemon).await)),
        Request::ActivateGroup(n) => {
            let result = daemon.call::<_, _, ()>("SetActiveGroup", &(n,)).await;
            result.err().map(|e| Event::Failed(describe(&e)))
        }
        Request::StartDaemon => {
            let output = tokio::process::Command::new("systemctl")
                .args(["--user", "start", "k40d"])
                .output()
                .await;
            // On success the daemon's bus name appears, which is what counts.
            match output {
                Ok(o) if o.status.success() => None,
                Ok(o) => {
                    let text = String::from_utf8_lossy(&o.stderr).trim().to_owned();
                    Some(Event::StartFailed(text))
                }
                Err(e) => Some(Event::StartFailed(format!("cannot run systemctl: {e}"))),
            }
        }
    }
}

async fn get_config(daemon: &Proxy<'_>) -> Result<String, String> {
    daemon.call("GetConfig", &()).await.map_err(|e| describe(&e))
}

fn borrowed(
    values: &HashMap<String, zbus::zvariant::OwnedValue>,
) -> impl Iterator<Item = (&str, &Value<'_>)> {
    values.iter().map(|(k, v)| (k.as_str(), &**v))
}

/// The message alone, without the D-Bus error name in front.
fn describe(e: &zbus::Error) -> String {
    match e {
        zbus::Error::MethodError(name, message, _) => match (name.as_str(), message) {
            ("org.freedesktop.DBus.Error.ServiceUnknown", _) => "k40d is not running".into(),
            (_, Some(message)) => message.clone(),
            (name, None) => name.into(),
        },
        other => other.source().map_or_else(|| other.to_string(), ToString::to_string),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_updates() {
        let mut s = Status::default();
        let names = Value::from(vec!["General", "Media"]);
        let (yes, battery, firmware) = (Value::from(true), Value::from(80), Value::from("F"));
        s.update([
            ("Connected", &yes),
            ("Battery", &battery),
            ("Firmware", &firmware),
            ("GroupNames", &names),
            ("SomethingNew", &yes),
        ]);
        // No Transport, as with an older daemon.
        assert_eq!((s.connected, s.battery, s.transport.as_str()), (true, Some(80), ""));
        assert_eq!(s.group_names, ["General", "Media"]);

        let (minutes, rotation) = (Value::from(30), Value::from(2));
        s.update([("SleepMinutes", &minutes), ("Rotation", &rotation)]);
        assert_eq!((s.sleep_minutes, s.rotation), (Some(30), Some(2)));

        let (unknown, usb) = (Value::from(-1), Value::from("usb"));
        s.update([("SleepMinutes", &unknown), ("Rotation", &unknown)]);
        assert_eq!((s.sleep_minutes, s.rotation), (None, None));
        s.update([("Battery", &unknown), ("Transport", &usb), ("ActiveGroup", &usb)]);
        assert_eq!((s.battery, s.transport.as_str(), s.active_group), (None, "usb", 1));
        assert_eq!(s.firmware, "F");
    }
}
