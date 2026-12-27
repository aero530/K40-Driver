//! Configuration file: TOML text to validated bindings.
//!
//! The format is described in `default-config.toml`, which is also what gets written on
//! first run.

use std::{
    env, fmt, fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use k40_proto::{GROUP_COUNT, KEY_COUNT, MAX_NAME_UNITS};
use serde::Deserialize;
use toml::Value;

use crate::keys;

pub const DEFAULT_CONFIG: &str = include_str!("default-config.toml");

const MAX_SCROLL: i64 = 100;
const MAX_DELAY_MS: i64 = 10_000;

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub device: DeviceSettings,
    pub bluetooth: BluetoothSettings,
    pub preset_previous: Action,
    pub preset_next: Action,
    /// One to six groups.
    pub groups: Vec<Group>,
}

/// Settings stored on the device. `None` leaves the current value alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DeviceSettings {
    pub sleep_minutes: Option<u8>,
    pub rotation: Option<u8>,
}

/// How the host treats a K40 connected over Bluetooth.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BluetoothSettings {
    /// Keep other programs from seeing the K40's own Bluetooth keyboard and mouse.
    pub grab_input: bool,
}

impl Default for BluetoothSettings {
    fn default() -> Self {
        BluetoothSettings { grab_input: true }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub name: String,
    pub keys: [Key; KEY_COUNT],
    pub outer_cw: Action,
    pub outer_ccw: Action,
    pub inner_cw: Action,
    pub inner_ccw: Action,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Key {
    pub label: String,
    pub action: Action,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub enum Action {
    #[default]
    None,
    /// Input codes (keys, media keys, mouse buttons) pressed in order and held until release.
    Hold(Vec<u16>),
    Macro(Vec<MacroStep>),
    Scroll {
        axis: Axis,
        /// Wheel detents; positive is up or right.
        amount: i32,
        /// Keys held while the wheel turns, as in Ctrl+scroll.
        with: Vec<u16>,
    },
    Group(GroupTarget),
}

#[derive(Debug, Clone, PartialEq)]
pub enum MacroStep {
    Tap(Vec<u16>),
    DelayMs(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    Vertical,
    Horizontal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupTarget {
    Next,
    Previous,
    /// Zero-based index into [`Config::groups`].
    Index(usize),
}

/// Everything wrong with a configuration. Displayed with one problem per line.
#[derive(Debug, Clone, PartialEq)]
pub struct ConfigError(pub Vec<Problem>);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// Where the value is in the file: table names, keys and zero-based indexes separated by
    /// dots. One of
    /// - `device.sleep_minutes`, `device.rotation`
    /// - `preset_buttons.previous`, `preset_buttons.next`
    /// - `groups` (too few or too many)
    /// - `groups.<0-5>.name`
    /// - `groups.<0-5>.keys` (too many)
    /// - `groups.<0-5>.keys.<0-7>.label`, `groups.<0-5>.keys.<0-7>.action`
    /// - `groups.<0-5>.dials.<slot>`, slot being `outer_cw`, `outer_ccw`, `inner_cw` or
    ///   `inner_ccw`
    /// - empty if the text is not a config at all, such as TOML syntax errors and unknown
    ///   settings; the message has the line number then
    pub path: String,
    /// The same for people, for example `group 1 ("General") key 3 label`.
    pub place: String,
    pub message: String,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if !self.place.is_empty() {
            write!(f, "{}: ", self.place)?;
        }
        f.write_str(&self.message)
    }
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let lines: Vec<_> = self.0.iter().map(Problem::to_string).collect();
        f.write_str(&lines.join("\n"))
    }
}

impl std::error::Error for ConfigError {}

// The file as written. Actions stay untyped here so that mistakes in them can be reported
// with their location and the accepted forms instead of serde's generic enum errors.

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawConfig {
    #[serde(default)]
    device: RawDevice,
    #[serde(default)]
    bluetooth: RawBluetooth,
    #[serde(default)]
    preset_buttons: RawPresetButtons,
    #[serde(default)]
    groups: Vec<RawGroup>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawDevice {
    sleep_minutes: Option<i64>,
    rotation: Option<i64>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawBluetooth {
    grab_input: Option<bool>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawPresetButtons {
    previous: Option<Value>,
    next: Option<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawGroup {
    name: String,
    #[serde(default)]
    keys: Vec<RawKey>,
    #[serde(default)]
    dials: RawDials,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawKey {
    #[serde(default)]
    label: String,
    action: Option<Value>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawDials {
    outer_cw: Option<Value>,
    outer_ccw: Option<Value>,
    inner_cw: Option<Value>,
    inner_ccw: Option<Value>,
}

impl Config {
    pub fn parse(text: &str) -> Result<Config, ConfigError> {
        let raw: RawConfig = toml::from_str(text).map_err(|e| {
            let message = e.to_string().trim().into();
            ConfigError(vec![Problem { path: String::new(), place: String::new(), message }])
        })?;
        let mut check = Checker { group_count: raw.groups.len(), errors: Vec::new() };

        if raw.groups.is_empty() {
            check.error(&At::new("groups", "config"), "at least one [[groups]] entry is needed");
        }
        if raw.groups.len() > GROUP_COUNT {
            let n = raw.groups.len();
            check.error(
                &At::new("groups", "config"),
                format!("{n} groups, but the K40 has room for {GROUP_COUNT}"),
            );
        }
        let device = DeviceSettings {
            sleep_minutes: check.one_of("device.sleep_minutes", raw.device.sleep_minutes, &[15, 30, 60]),
            rotation: check.one_of("device.rotation", raw.device.rotation, &[1, 2, 3, 4]),
        };
        let defaults = BluetoothSettings::default();
        let bluetooth = BluetoothSettings {
            grab_input: raw.bluetooth.grab_input.unwrap_or(defaults.grab_input),
        };
        let mut preset = |name: &str, value: Option<Value>, default| match value {
            Some(v) => check.action(&At::same(format!("preset_buttons.{name}")), Some(v)),
            None => Action::Group(default),
        };
        let preset_previous = preset("previous", raw.preset_buttons.previous, GroupTarget::Previous);
        let preset_next = preset("next", raw.preset_buttons.next, GroupTarget::Next);
        let groups =
            raw.groups.into_iter().enumerate().map(|(i, g)| check.group(i, g)).collect();

        if check.errors.is_empty() {
            Ok(Config { device, bluetooth, preset_previous, preset_next, groups })
        } else {
            Err(ConfigError(check.errors))
        }
    }
}

/// Where a problem is, see [`Problem`].
struct At {
    path: String,
    place: String,
}

impl At {
    fn new(path: impl Into<String>, place: impl Into<String>) -> At {
        At { path: path.into(), place: place.into() }
    }

    /// For places that are clear enough by their path.
    fn same(path: String) -> At {
        At { place: path.clone(), path }
    }

    fn join(&self, path: &str, place: &str) -> At {
        At::new(format!("{}.{path}", self.path), format!("{} {place}", self.place))
    }
}

struct Checker {
    group_count: usize,
    errors: Vec<Problem>,
}

impl Checker {
    fn error(&mut self, at: &At, message: impl Into<String>) {
        self.errors.push(Problem {
            path: at.path.clone(),
            place: at.place.clone(),
            message: message.into(),
        });
    }

    fn one_of(&mut self, at: &str, value: Option<i64>, allowed: &[u8]) -> Option<u8> {
        let value = value?;
        let found = allowed.iter().copied().find(|a| i64::from(*a) == value);
        if found.is_none() {
            let allowed: Vec<_> = allowed.iter().map(u8::to_string).collect();
            self.error(
                &At::same(at.into()),
                format!("{value} is not one of {}", allowed.join(", ")),
            );
        }
        found
    }

    fn text(&mut self, at: &At, text: &str) {
        let units = text.encode_utf16().count();
        if units > MAX_NAME_UNITS {
            self.error(at, format!("\"{text}\" is {units} characters, the limit is {MAX_NAME_UNITS}"));
        }
        if text.chars().any(char::is_control) {
            self.error(at, "control characters are not allowed");
        }
    }

    fn group(&mut self, index: usize, raw: RawGroup) -> Group {
        let at = At::new(format!("groups.{index}"), format!("group {} (\"{}\")", index + 1, raw.name));
        let name = at.join("name", "name");
        if raw.name.trim().is_empty() {
            self.error(&name, "must not be empty");
        }
        self.text(&name, &raw.name);
        if raw.keys.len() > KEY_COUNT {
            self.error(&at.join("keys", "keys"), format!("{} keys, but the K40 has {KEY_COUNT}", raw.keys.len()));
        }
        let mut keys: [Key; KEY_COUNT] = Default::default();
        for (i, key) in raw.keys.into_iter().take(KEY_COUNT).enumerate() {
            let place = format!("key {}", i + 1);
            self.text(&at.join(&format!("keys.{i}.label"), &format!("{place} label")), &key.label);
            let at = at.join(&format!("keys.{i}.action"), &place);
            keys[i] = Key { label: key.label, action: self.action(&at, key.action) };
        }
        let mut dial = |slot: &str, value| {
            let path = format!("dials.{slot}");
            self.action(&at.join(&path, &path), value)
        };
        Group {
            name: raw.name,
            keys,
            outer_cw: dial("outer_cw", raw.dials.outer_cw),
            outer_ccw: dial("outer_ccw", raw.dials.outer_ccw),
            inner_cw: dial("inner_cw", raw.dials.inner_cw),
            inner_ccw: dial("inner_ccw", raw.dials.inner_ccw),
        }
    }

    fn action(&mut self, at: &At, value: Option<Value>) -> Action {
        let Some(value) = value else { return Action::None };
        parse_action(&value, self.group_count).unwrap_or_else(|e| {
            self.error(at, e);
            Action::None
        })
    }
}

fn parse_action(value: &Value, group_count: usize) -> Result<Action, String> {
    const FORMS: &str = "an action is \"none\" or a table with one of key, macro, mouse, scroll, \
                         media, group, for example { key = \"ctrl+z\" }";
    let table = match value {
        Value::String(s) if s == "none" => return Ok(Action::None),
        Value::Table(t) => t,
        other => return Err(format!("unexpected {other}; {FORMS}")),
    };
    let mut entries = table.iter().filter(|(k, _)| *k != "amount" && *k != "with");
    let (Some((kind, arg)), None) = (entries.next(), entries.next()) else {
        return Err(FORMS.into());
    };
    if kind != "scroll" && table.contains_key("amount") {
        return Err("\"amount\" only applies to scroll".into());
    }
    if kind != "scroll" && table.contains_key("with") {
        return Err("\"with\" only applies to scroll".into());
    }
    let text = || arg.as_str().ok_or_else(|| format!("{kind} needs a string, not {arg}"));
    match kind.as_str() {
        "key" => Ok(Action::Hold(parse_combo(text()?)?)),
        "macro" => parse_macro(arg).map(Action::Macro),
        "mouse" => {
            let name = text()?;
            let code = keys::mouse_code(name).ok_or_else(|| {
                format!(
                    "unknown mouse button \"{name}\", expected left, right, middle, side, \
                     extra, back or forward"
                )
            })?;
            Ok(Action::Hold(vec![code]))
        }
        "media" => {
            let name = text()?;
            let code = keys::media_code(name).ok_or_else(|| {
                format!("unknown media key \"{name}\", expected one of {}", keys::media_names())
            })?;
            Ok(Action::Hold(vec![code]))
        }
        "scroll" => {
            let amount = match table.get("amount") {
                None => 1,
                Some(v) => match v.as_integer() {
                    Some(n @ 1..=MAX_SCROLL) => n as i32,
                    _ => {
                        return Err(format!(
                            "scroll amount must be a whole number from 1 to {MAX_SCROLL}, not {v}"
                        ))
                    }
                },
            };
            let (axis, amount) = match text()? {
                "up" => (Axis::Vertical, amount),
                "down" => (Axis::Vertical, -amount),
                "right" => (Axis::Horizontal, amount),
                "left" => (Axis::Horizontal, -amount),
                other => {
                    return Err(format!(
                        "unknown scroll direction \"{other}\", expected up, down, left or right"
                    ))
                }
            };
            let with = match table.get("with") {
                None => Vec::new(),
                Some(Value::String(combo)) => parse_combo(combo)?,
                Some(v) => return Err(format!("\"with\" needs a string such as \"ctrl\", not {v}")),
            };
            Ok(Action::Scroll { axis, amount, with })
        }
        "group" => match arg {
            Value::String(s) if s == "next" => Ok(Action::Group(GroupTarget::Next)),
            Value::String(s) if s == "previous" || s == "prev" => {
                Ok(Action::Group(GroupTarget::Previous))
            }
            Value::Integer(n) if *n >= 1 && *n <= group_count as i64 => {
                Ok(Action::Group(GroupTarget::Index(*n as usize - 1)))
            }
            Value::Integer(n) => {
                Err(format!("there is no group {n}, the config has {group_count}"))
            }
            other => Err(format!(
                "group must be \"next\", \"previous\" or a group number, not {other}"
            )),
        },
        other => Err(format!("unknown action \"{other}\"; {FORMS}")),
    }
}

fn parse_combo(text: &str) -> Result<Vec<u16>, String> {
    let mut codes = Vec::new();
    for name in text.split('+').map(str::trim) {
        if name.is_empty() {
            return Err(format!(
                "\"{text}\" has an empty key name; the +/= key is called \"equal\""
            ));
        }
        let code = keys::key_code(name)
            .ok_or_else(|| format!("unknown key name \"{name}\" in \"{text}\""))?;
        if codes.contains(&code) {
            return Err(format!("key \"{name}\" appears twice in \"{text}\""));
        }
        codes.push(code);
    }
    Ok(codes)
}

fn parse_macro(value: &Value) -> Result<Vec<MacroStep>, String> {
    let steps = value
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or("macro needs a non-empty list such as [\"ctrl+k\", 50, \"ctrl+s\"]")?;
    let step = |v: &Value| match v {
        Value::String(s) => parse_combo(s).map(MacroStep::Tap),
        Value::Integer(ms @ 0..=MAX_DELAY_MS) => Ok(MacroStep::DelayMs(*ms as u32)),
        other => Err(format!(
            "macro step {other} is neither a key combo nor a delay from 0 to {MAX_DELAY_MS} ms"
        )),
    };
    steps.iter().map(step).collect()
}

/// `$XDG_CONFIG_HOME/k40/config.toml`, falling back to `~/.config`.
pub fn default_path() -> Option<PathBuf> {
    let absolute = |name| env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
    let base = absolute("XDG_CONFIG_HOME").or_else(|| Some(absolute("HOME")?.join(".config")))?;
    Some(base.join("k40").join("config.toml"))
}

/// Read the config file, creating it with [`DEFAULT_CONFIG`] if it does not exist.
pub fn read_or_create(path: &Path) -> io::Result<String> {
    match fs::read_to_string(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            write(path, DEFAULT_CONFIG)?;
            log::info!("created default config {}", path.display());
            Ok(DEFAULT_CONFIG.into())
        }
        other => other,
    }
}

/// Replace the config file in one step, so that neither a crash nor a power failure can leave
/// half a file. An existing file keeps its permissions, a new one is private to the user.
pub fn write(path: &Path, text: &str) -> io::Result<()> {
    // Follow symlinks: dotfile managers link configs into place.
    let path = fs::canonicalize(path).unwrap_or_else(|_| path.into());
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let temp = path.with_extension("toml.tmp");
    let result = write_synced(&temp, text, fs::metadata(&path).ok())
        .and_then(|()| fs::rename(&temp, &path));
    if result.is_err() {
        let _ = fs::remove_file(&temp);
        return result;
    }
    // The new file is in place, so failing to make the rename itself durable is no error.
    #[cfg(unix)]
    if let Some(Err(e)) = path.parent().map(|dir| fs::File::open(dir).and_then(|d| d.sync_all())) {
        log::debug!("cannot sync the config directory: {e}");
    }
    Ok(())
}

/// Create `path`, with the permissions of the file it is going to replace.
fn write_synced(path: &Path, text: &str, replaces: Option<fs::Metadata>) -> io::Result<()> {
    // One left behind by a crash would keep its own permissions.
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    file.write_all(text.as_bytes())?;
    #[cfg(unix)]
    if let Some(replaces) = replaces {
        file.set_permissions(replaces.permissions())?;
    }
    #[cfg(not(unix))]
    let _ = replaces;
    file.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one_key(action: &str) -> Result<Action, String> {
        let text = format!("[[groups]]\nname = \"G\"\nkeys = [{{ label = \"L\", action = {action} }}]");
        Config::parse(&text).map(|c| c.groups[0].keys[0].action.clone()).map_err(|e| e.to_string())
    }

    #[track_caller]
    fn assert_error(text: &str, want: &str) {
        let e = Config::parse(text).unwrap_err().to_string();
        assert!(e.contains(want), "{e:?} does not contain {want:?}");
    }

    #[cfg(unix)]
    #[test]
    fn writing_keeps_permissions_and_links() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let dir = env::temp_dir().join(format!("k40-write-{}", std::process::id()));
        let path = dir.join("k40/config.toml");
        let temp = dir.join("k40/config.toml.tmp");
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o7777;

        write(&path, "one").unwrap();
        assert_eq!((fs::read_to_string(&path).unwrap().as_str(), mode(&path)), ("one", 0o600));

        for wanted in [0o640, 0o600, 0o664] {
            fs::set_permissions(&path, fs::Permissions::from_mode(wanted)).unwrap();
            // Left over from a crash.
            fs::write(&temp, "a longer text than the new one").unwrap();
            write(&path, "two").unwrap();
            assert_eq!(fs::read_to_string(&path).unwrap(), "two");
            assert_eq!(mode(&path), wanted);
            assert!(!temp.exists());
        }

        let link = dir.join("link.toml");
        symlink(&path, &link).unwrap();
        write(&link, "three").unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(fs::read_to_string(&path).unwrap(), "three");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn default_config_is_valid() {
        let c = Config::parse(DEFAULT_CONFIG).unwrap();
        assert_eq!(c.groups.len(), 3);
        assert_eq!(c.device, DeviceSettings::default());
        assert_eq!(c.bluetooth, BluetoothSettings::default());
        assert_eq!(c.groups[2].keys[3].action, Action::Hold(vec![29, 42, 23]));
        assert_eq!(c.groups[2].keys[7].action, Action::None);
    }

    #[test]
    fn actions() {
        assert_eq!(one_key("\"none\""), Ok(Action::None));
        assert_eq!(one_key("{ key = \"Ctrl + Z\" }"), Ok(Action::Hold(vec![29, 44])));
        assert_eq!(one_key("{ mouse = \"middle\" }"), Ok(Action::Hold(vec![0x112])));
        assert_eq!(one_key("{ media = \"mute\" }"), Ok(Action::Hold(vec![113])));
        assert_eq!(
            one_key("{ scroll = \"left\", amount = 3 }"),
            Ok(Action::Scroll { axis: Axis::Horizontal, amount: -3, with: vec![] })
        );
        assert_eq!(
            one_key("{ scroll = \"up\", with = \"ctrl+shift\" }"),
            Ok(Action::Scroll { axis: Axis::Vertical, amount: 1, with: vec![29, 42] })
        );
        assert_eq!(one_key("{ group = 1 }"), Ok(Action::Group(GroupTarget::Index(0))));
        assert_eq!(
            one_key("{ macro = [\"ctrl+k\", 50, \"a\"] }"),
            Ok(Action::Macro(vec![
                MacroStep::Tap(vec![29, 37]),
                MacroStep::DelayMs(50),
                MacroStep::Tap(vec![30]),
            ]))
        );
    }

    #[test]
    fn bad_actions_say_what_and_where() {
        for (action, want) in [
            ("{ key = \"ctrl+foo\" }", "group 1 (\"G\") key 1: unknown key name \"foo\""),
            ("{ key = \"ctrl++\" }", "called \"equal\""),
            ("{ key = \"ctrl+control\" }", "twice"),
            ("{ key = 5 }", "needs a string"),
            ("{ keys = \"a\" }", "unknown action \"keys\""),
            ("{ key = \"a\", mouse = \"left\" }", "one of key, macro"),
            ("{ key = \"a\", amount = 2 }", "only applies to scroll"),
            ("{ key = \"a\", with = \"ctrl\" }", "only applies to scroll"),
            ("{ scroll = \"up\", with = \"nokey\" }", "unknown key name"),
            ("{ scroll = \"up\", amount = 0 }", "from 1 to 100"),
            ("{ scroll = \"in\" }", "unknown scroll direction"),
            ("{ group = 2 }", "there is no group 2, the config has 1"),
            ("{ group = \"first\" }", "group number"),
            ("{ macro = [] }", "non-empty"),
            ("{ macro = [\"a\", -1] }", "macro step -1"),
            ("{ media = \"pley\" }", "play-pause"),
            ("\"ctrl+z\"", "an action is"),
        ] {
            let e = one_key(action).unwrap_err();
            assert!(e.contains(want), "{action}: {e:?} does not contain {want:?}");
        }
    }

    #[test]
    fn structure_is_validated() {
        assert_error("", "at least one [[groups]]");
        assert_error(&"[[groups]]\nname = \"x\"\n".repeat(7), "7 groups");
        assert_error("[[groups]]\nname = \"\"", "must not be empty");
        assert_error("[[groups]]\nname = \"x\"\nkeyz = []", "keyz");
        assert_error(&format!("[[groups]]\nname = \"{}\"", "x".repeat(29)), "limit is 28");
        let nine = format!("[[groups]]\nname = \"x\"\nkeys = [{}]", "{},".repeat(9));
        assert_error(&nine, "9 keys");
        let g = "[[groups]]\nname = \"x\"\n";
        assert_error(&format!("[device]\nsleep_minutes = 20\n{g}"), "20 is not one of 15, 30, 60");
        assert_error(&format!("[device]\nrotation = 0\n{g}"), "device.rotation");
        assert_error("[[groups]\n", "line 1");
    }

    #[test]
    fn all_problems_are_reported_together() {
        let e = Config::parse(
            "[device]\nrotation = 9\n[[groups]]\nname = \"x\"\n[groups.dials]\nouter_cw = { key = \"nope\" }",
        )
        .unwrap_err();
        assert_eq!(e.0.len(), 2);
        assert!(e.0[1].to_string().contains("dials.outer_cw"));
    }

    #[test]
    fn problems_have_paths() {
        #[track_caller]
        fn paths(text: &str) -> Vec<String> {
            Config::parse(text).unwrap_err().0.into_iter().map(|p| p.path).collect()
        }
        let long = "x".repeat(29);
        let text = format!(
            "[device]\nsleep_minutes = 1\nrotation = 9\n[preset_buttons]\nprevious = 1\nnext = 1\n\
             [[groups]]\nname = \"x\"\n[[groups]]\nname = \"\"\n\
             keys = [{{}}, {{ label = \"{long}\", action = 1 }}, {}]\n\
             [groups.dials]\nouter_cw = 1\nouter_ccw = 1\ninner_cw = 1\ninner_ccw = 1",
            "{},".repeat(7)
        );
        assert_eq!(
            paths(&text),
            [
                "device.sleep_minutes",
                "device.rotation",
                "preset_buttons.previous",
                "preset_buttons.next",
                "groups.1.name",
                "groups.1.keys",
                "groups.1.keys.1.label",
                "groups.1.keys.1.action",
                "groups.1.dials.outer_cw",
                "groups.1.dials.outer_ccw",
                "groups.1.dials.inner_cw",
                "groups.1.dials.inner_ccw",
            ]
        );
        assert_eq!(paths(""), ["groups"]);
        assert_eq!(paths("[[groups]"), [""]);
    }

    #[test]
    fn bluetooth_grab_can_be_turned_off() {
        let g = "[[groups]]\nname = \"x\"\n";
        let c = Config::parse(&format!("[bluetooth]\ngrab_input = false\n{g}")).unwrap();
        assert!(!c.bluetooth.grab_input);
        assert_error(&format!("[bluetooth]\ngrab = false\n{g}"), "grab");
    }

    #[test]
    fn omitted_parts_have_defaults() {
        let c = Config::parse("[[groups]]\nname = \"x\"").unwrap();
        assert!(c.bluetooth.grab_input);
        assert_eq!(c.preset_previous, Action::Group(GroupTarget::Previous));
        assert_eq!(c.preset_next, Action::Group(GroupTarget::Next));
        assert_eq!(c.groups[0].keys, <[Key; KEY_COUNT]>::default());
    }
}
