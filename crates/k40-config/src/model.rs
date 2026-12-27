//! The configuration as the user edits it.
//!
//! Unlike [`k40d::config::Config`] this keeps names as written and can hold unfinished or
//! invalid bindings. The daemon's own parser decides what is valid, see [`crate::problems`].

use std::fmt::Write;

use k40_proto::KEY_COUNT;
use serde::{Deserialize, Serialize};
use toml::{Table, Value};

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Document {
    /// Comment block at the top of the file. Other comments are not kept.
    header: String,
    pub sleep_minutes: Option<i64>,
    pub rotation: Option<i64>,
    pub previous: Action,
    pub next: Action,
    pub groups: Vec<Group>,
    /// Settings a newer daemon may know about, passed through untouched.
    extra: Table,
    device_extra: Table,
}

#[derive(Debug, Clone, PartialEq, Default)]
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

/// Also the form exchanged with the GUI, as `{"kind": "key", "combo": "ctrl+z"}`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Action {
    #[default]
    None,
    Key { combo: String },
    Macro { steps: Vec<Step> },
    Mouse { button: String },
    Scroll {
        direction: String,
        amount: i64,
        /// Keys held meanwhile, as a combination; empty for none.
        #[serde(default)]
        with: String,
    },
    Media { name: String },
    Group { target: Target },
    /// Something this program does not understand, kept so that saving does not destroy it.
    Other { value: Value },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Step {
    DelayMs(i64),
    Tap(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Target {
    /// One-based. [`REMOVED_GROUP`] if the group it pointed to is gone.
    Number(i64),
    /// "next" or "previous".
    Relative(String),
}

pub const REMOVED_GROUP: i64 = 0;

/// Everything an action can be assigned to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    /// Zero-based.
    Key(usize),
    OuterCw,
    OuterCcw,
    InnerCw,
    InnerCcw,
    Previous,
    Next,
}

impl Slot {
    pub fn all() -> impl Iterator<Item = Slot> {
        use Slot::*;
        (0..KEY_COUNT).map(Key).chain([OuterCw, OuterCcw, InnerCw, InnerCcw, Previous, Next])
    }

    pub fn id(self) -> String {
        match self {
            Slot::Key(i) => return format!("key{}", i + 1),
            Slot::OuterCw => "outer_cw",
            Slot::OuterCcw => "outer_ccw",
            Slot::InnerCw => "inner_cw",
            Slot::InnerCcw => "inner_ccw",
            Slot::Previous => "previous",
            Slot::Next => "next",
        }
        .into()
    }

    pub fn from_id(id: &str) -> Option<Slot> {
        Slot::all().find(|s| s.id() == id)
    }

    /// The physical control, named as in the daemon's signals.
    pub fn control(self) -> String {
        match self {
            Slot::OuterCw | Slot::OuterCcw => "outer".into(),
            Slot::InnerCw | Slot::InnerCcw => "inner".into(),
            other => other.id(),
        }
    }

    /// The preset buttons do the same in every group.
    pub fn is_global(self) -> bool {
        matches!(self, Slot::Previous | Slot::Next)
    }
}

#[derive(Deserialize)]
struct RawDocument {
    #[serde(default)]
    device: RawDevice,
    #[serde(default)]
    preset_buttons: RawPresetButtons,
    #[serde(default)]
    groups: Vec<RawGroup>,
    #[serde(flatten)]
    extra: Table,
}

#[derive(Deserialize, Default)]
struct RawDevice {
    sleep_minutes: Option<i64>,
    rotation: Option<i64>,
    #[serde(flatten)]
    extra: Table,
}

#[derive(Deserialize, Default)]
struct RawPresetButtons {
    previous: Option<Value>,
    next: Option<Value>,
}

#[derive(Deserialize)]
struct RawGroup {
    #[serde(default)]
    name: String,
    #[serde(default)]
    keys: Vec<RawKey>,
    #[serde(default)]
    dials: RawDials,
}

#[derive(Deserialize)]
struct RawKey {
    #[serde(default)]
    label: String,
    action: Option<Value>,
}

#[derive(Deserialize, Default)]
struct RawDials {
    outer_cw: Option<Value>,
    outer_ccw: Option<Value>,
    inner_cw: Option<Value>,
    inner_ccw: Option<Value>,
}

impl Document {
    /// Fails only if the text is not TOML or not shaped like a config at all.
    pub fn parse(text: &str) -> Result<Document, String> {
        let raw: RawDocument = toml::from_str(text).map_err(|e| e.to_string().trim().to_owned())?;
        let preset = |value: Option<Value>, default: &str| match value {
            Some(v) => Action::from_value(v),
            None => Action::Group { target: Target::Relative(default.into()) },
        };
        Ok(Document {
            header: header(text),
            sleep_minutes: raw.device.sleep_minutes,
            rotation: raw.device.rotation,
            previous: preset(raw.preset_buttons.previous, "previous"),
            next: preset(raw.preset_buttons.next, "next"),
            groups: raw.groups.into_iter().map(Group::from_raw).collect(),
            extra: raw.extra,
            device_extra: raw.device.extra,
        })
    }

    pub fn to_toml(&self) -> String {
        self.write().expect("writing to a string cannot fail")
    }

    fn write(&self) -> Result<String, std::fmt::Error> {
        let mut out = String::new();
        if !self.header.is_empty() {
            writeln!(out, "{}\n", self.header)?;
        }
        // Plain values have to come before the first table.
        let (tables, values): (Table, Table) =
            self.extra.clone().into_iter().partition(|(_, v)| v.is_table() || v.is_array());
        for (key, value) in &values {
            writeln!(out, "{} = {value}", bare_or_quoted(key))?;
        }
        writeln!(out, "[device]")?;
        if let Some(n) = self.sleep_minutes {
            writeln!(out, "sleep_minutes = {n}")?;
        }
        if let Some(n) = self.rotation {
            writeln!(out, "rotation = {n}")?;
        }
        for (key, value) in &self.device_extra {
            writeln!(out, "{} = {value}", bare_or_quoted(key))?;
        }
        writeln!(out, "\n[preset_buttons]")?;
        writeln!(out, "previous = {}", self.previous.to_toml())?;
        writeln!(out, "next = {}", self.next.to_toml())?;
        for (key, value) in tables {
            let table = Table::from_iter([(key, value)]);
            write!(out, "\n{}", toml::to_string(&table).unwrap_or_default())?;
        }
        for group in &self.groups {
            writeln!(out, "\n[[groups]]\nname = {}\nkeys = [", quote(&group.name))?;
            for key in &group.keys {
                let (label, action) = (quote(&key.label), key.action.to_toml());
                writeln!(out, "    {{ label = {label}, action = {action} }},")?;
            }
            writeln!(out, "]\n[groups.dials]")?;
            for slot in [Slot::OuterCw, Slot::OuterCcw, Slot::InnerCw, Slot::InnerCcw] {
                writeln!(out, "{} = {}", slot.id(), group.action(slot).to_toml())?;
            }
        }
        Ok(out)
    }

    pub fn action(&self, group: usize, slot: Slot) -> Option<&Action> {
        match slot {
            Slot::Previous => Some(&self.previous),
            Slot::Next => Some(&self.next),
            _ => self.groups.get(group).map(|g| g.action(slot)),
        }
    }

    pub fn action_mut(&mut self, group: usize, slot: Slot) -> Option<&mut Action> {
        match slot {
            Slot::Previous => Some(&mut self.previous),
            Slot::Next => Some(&mut self.next),
            _ => self.groups.get_mut(group).map(|g| g.action_mut(slot)),
        }
    }

    pub fn add_group(&mut self) {
        let name = (self.groups.len() + 1..)
            .map(|n| format!("Group {n}"))
            .find(|n| self.groups.iter().all(|g| g.name != *n))
            .expect("one of infinitely many names is free");
        self.groups.push(Group { name, ..Group::default() });
    }

    /// The two slots of a dial ("outer" or "inner"), clockwise first.
    pub fn dial_slots(dial: &str) -> Option<(Slot, Slot)> {
        match dial {
            "outer" => Some((Slot::OuterCw, Slot::OuterCcw)),
            "inner" => Some((Slot::InnerCw, Slot::InnerCcw)),
            _ => None,
        }
    }

    pub fn remove_group(&mut self, index: usize) {
        self.groups.remove(index);
        let removed = index as i64 + 1;
        self.renumber_targets(|n| match n {
            n if n == removed => REMOVED_GROUP,
            n if n > removed => n - 1,
            n => n,
        });
    }

    pub fn move_group(&mut self, from: usize, to: usize) {
        let group = self.groups.remove(from);
        self.groups.insert(to, group);
        let mut order: Vec<usize> = (0..self.groups.len()).collect();
        let moved = order.remove(from);
        order.insert(to, moved);
        // order[new] = old
        self.renumber_targets(|n| match order.iter().position(|&old| old as i64 + 1 == n) {
            Some(new) => new as i64 + 1,
            None => n,
        });
    }

    /// Keep "switch to group n" bindings pointing at the same group.
    fn renumber_targets(&mut self, new_number: impl Fn(i64) -> i64) {
        for group in &mut self.groups {
            for slot in Slot::all().filter(|s| !s.is_global()) {
                group.action_mut(slot).renumber(&new_number);
            }
        }
        self.previous.renumber(&new_number);
        self.next.renumber(&new_number);
    }
}

impl Group {
    fn from_raw(raw: RawGroup) -> Group {
        let action = |v: Option<Value>| v.map_or(Action::None, Action::from_value);
        let mut keys: [Key; KEY_COUNT] = Default::default();
        for (key, raw) in keys.iter_mut().zip(raw.keys) {
            *key = Key { label: raw.label, action: action(raw.action) };
        }
        Group {
            name: raw.name,
            keys,
            outer_cw: action(raw.dials.outer_cw),
            outer_ccw: action(raw.dials.outer_ccw),
            inner_cw: action(raw.dials.inner_cw),
            inner_ccw: action(raw.dials.inner_ccw),
        }
    }

    /// `slot` must not be a preset button; those belong to the document.
    fn action(&self, slot: Slot) -> &Action {
        match slot {
            Slot::Key(i) => &self.keys[i].action,
            Slot::OuterCw => &self.outer_cw,
            Slot::OuterCcw => &self.outer_ccw,
            Slot::InnerCw => &self.inner_cw,
            Slot::InnerCcw => &self.inner_ccw,
            Slot::Previous | Slot::Next => unreachable!("not part of a group"),
        }
    }

    fn action_mut(&mut self, slot: Slot) -> &mut Action {
        match slot {
            Slot::Key(i) => &mut self.keys[i].action,
            Slot::OuterCw => &mut self.outer_cw,
            Slot::OuterCcw => &mut self.outer_ccw,
            Slot::InnerCw => &mut self.inner_cw,
            Slot::InnerCcw => &mut self.inner_ccw,
            Slot::Previous | Slot::Next => unreachable!("not part of a group"),
        }
    }
}

impl Action {
    pub(crate) fn from_value(value: Value) -> Action {
        Action::understand(&value).unwrap_or(Action::Other { value })
    }

    fn understand(value: &Value) -> Option<Action> {
        if value.as_str() == Some("none") {
            return Some(Action::None);
        }
        let table = value.as_table()?;
        let text = |key: &str| table.get(key)?.as_str().map(str::to_owned);
        if table.contains_key("scroll") {
            if table.keys().any(|k| !["scroll", "amount", "with"].contains(&k.as_str())) {
                return None;
            }
            let amount = table.get("amount").map_or(Some(1), Value::as_integer)?;
            let with = table.get("with").map_or(Some(""), Value::as_str)?.to_owned();
            return Some(Action::Scroll { direction: text("scroll")?, amount, with });
        }
        if table.len() != 1 {
            return None;
        }
        Some(match table.keys().next()?.as_str() {
            "key" => Action::Key { combo: text("key")? },
            "macro" => {
                let step = |v: &Value| match v {
                    Value::Integer(n) => Some(Step::DelayMs(*n)),
                    Value::String(s) => Some(Step::Tap(s.clone())),
                    _ => None,
                };
                let steps = table["macro"].as_array()?.iter().map(step).collect::<Option<_>>()?;
                Action::Macro { steps }
            }
            // The daemon ignores case here, the drop-down lists do not.
            "mouse" => Action::Mouse { button: text("mouse")?.to_ascii_lowercase() },
            "media" => Action::Media { name: text("media")?.to_ascii_lowercase() },
            "group" => Action::Group {
                target: match &table["group"] {
                    Value::Integer(n) => Target::Number(*n),
                    Value::String(s) if s == "next" => Target::Relative("next".into()),
                    Value::String(s) if s == "previous" || s == "prev" => {
                        Target::Relative("previous".into())
                    }
                    _ => return None,
                },
            },
            _ => return None,
        })
    }

    /// As an inline value, in the style of the default config.
    pub fn to_toml(&self) -> String {
        match self {
            Action::None => "\"none\"".into(),
            Action::Key { combo } => format!("{{ key = {} }}", quote(combo)),
            Action::Macro { steps } => {
                let steps: Vec<String> = steps
                    .iter()
                    .map(|s| match s {
                        Step::DelayMs(ms) => ms.to_string(),
                        Step::Tap(combo) => quote(combo),
                    })
                    .collect();
                format!("{{ macro = [{}] }}", steps.join(", "))
            }
            Action::Mouse { button } => format!("{{ mouse = {} }}", quote(button)),
            Action::Scroll { direction, amount, with } => {
                let mut text = format!("{{ scroll = {}", quote(direction));
                if *amount != 1 {
                    text += &format!(", amount = {amount}");
                }
                if !with.is_empty() {
                    text += &format!(", with = {}", quote(with));
                }
                text + " }"
            }
            Action::Media { name } => format!("{{ media = {} }}", quote(name)),
            Action::Group { target: Target::Number(n) } => format!("{{ group = {n} }}"),
            Action::Group { target: Target::Relative(s) } => format!("{{ group = {} }}", quote(s)),
            Action::Other { value } => value.to_string(),
        }
    }

    fn renumber(&mut self, new_number: impl Fn(i64) -> i64) {
        if let Action::Group { target: Target::Number(n) } = self {
            *n = new_number(*n);
        }
    }

    /// Short description for the drawing and tooltips.
    pub fn summary(&self, groups: &[Group]) -> String {
        match self {
            Action::None => "Nothing".into(),
            Action::Key { combo } if combo.trim().is_empty() => "No shortcut set".into(),
            Action::Key { combo } => pretty_combo(combo),
            Action::Macro { steps } => {
                let taps = steps.iter().filter_map(|s| match s {
                    Step::Tap(combo) => Some(pretty_combo(combo)),
                    Step::DelayMs(_) => None,
                });
                format!("Macro: {}", taps.collect::<Vec<_>>().join(", "))
            }
            Action::Mouse { button } => format!("{} mouse button", capitalize(button)),
            Action::Scroll { direction, amount, with } => {
                let held = match with.trim() {
                    "" => String::new(),
                    with => pretty_combo(with) + "+",
                };
                let times = if *amount == 1 { String::new() } else { format!(" ×{amount}") };
                format!("{held}Scroll {direction}{times}")
            }
            Action::Media { name } => capitalize(&name.replace('-', " ")),
            Action::Group { target: Target::Relative(s) } => format!("{} group", capitalize(s)),
            Action::Group { target: Target::Number(n) } => {
                let group = usize::try_from(n - 1).ok().and_then(|i| groups.get(i));
                match group {
                    Some(g) => format!("Group {n} ({})", g.name),
                    None => "Missing group".into(),
                }
            }
            Action::Other { value } => format!("Unknown: {value}"),
        }
    }
}

fn pretty_combo(combo: &str) -> String {
    combo.split('+').map(|k| capitalize(k.trim())).collect::<Vec<_>>().join("+")
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn quote(text: &str) -> String {
    Value::String(text.into()).to_string()
}

fn bare_or_quoted(key: &str) -> String {
    let bare = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    if !key.is_empty() && key.chars().all(bare) {
        key.into()
    } else {
        quote(key)
    }
}

fn header(text: &str) -> String {
    let lines: Vec<&str> = text
        .lines()
        .take_while(|l| l.trim().is_empty() || l.trim_start().starts_with('#'))
        .collect();
    lines.join("\n").trim().into()
}

#[cfg(test)]
mod tests {
    use k40d::config::{Config, DEFAULT_CONFIG};

    use super::*;

    fn group_with(action: &str) -> Document {
        let text = format!("[[groups]]\nname = \"G\"\nkeys = [{{ action = {action} }}]");
        Document::parse(&text).unwrap()
    }

    #[test]
    fn default_config_round_trips() {
        let doc = Document::parse(DEFAULT_CONFIG).unwrap();
        let text = doc.to_toml();
        assert_eq!(Document::parse(&text).unwrap(), doc);
        // What the daemon makes of it is unchanged too.
        assert_eq!(Config::parse(&text).unwrap(), Config::parse(DEFAULT_CONFIG).unwrap());
        assert!(text.starts_with("# Huion K40 bindings"));
        assert!(text.contains("{ label = \"Undo\", action = { key = \"ctrl+z\" } }"), "{text}");
        assert_eq!(Document::parse(&text).unwrap().to_toml(), text);
    }

    #[test]
    fn every_action_form_round_trips() {
        for action in [
            "\"none\"",
            "{ key = \"ctrl+\\\\\" }",
            "{ macro = [\"ctrl+k\", 50, \"ctrl+s\"] }",
            "{ mouse = \"left\" }",
            "{ scroll = \"up\" }",
            "{ scroll = \"up\", amount = 3 }",
            "{ scroll = \"down\", with = \"ctrl\" }",
            "{ scroll = \"left\", amount = 2, with = \"ctrl+shift\" }",
            "{ media = \"play-pause\" }",
            "{ group = \"previous\" }",
            "{ group = 1 }",
        ] {
            let doc = group_with(action);
            assert!(!matches!(doc.groups[0].keys[0].action, Action::Other { .. }), "{action}");
            let text = doc.to_toml();
            let line = format!("action = {action}");
            // The writer may choose another way to quote.
            assert!(text.contains(&line) || action.contains('\\'), "{action}: {text}");
            assert_eq!(Document::parse(&text).unwrap(), doc);
            assert!(Config::parse(&text).is_ok(), "{text}");
            let json = serde_json::to_string(&doc.groups[0].keys[0].action).unwrap();
            let back: Action = serde_json::from_str(&json).unwrap();
            assert_eq!(back, doc.groups[0].keys[0].action);
        }
    }

    #[test]
    fn awkward_text_survives() {
        let mut doc = group_with("\"none\"");
        for text in ["\"quoted\" \\ back", "ünï — 日本", "it's", "a # b", ""] {
            doc.groups[0].name = text.into();
            doc.groups[0].keys[7].label = text.into();
            assert_eq!(Document::parse(&doc.to_toml()).unwrap(), doc, "{text}");
        }
    }

    #[test]
    fn unknown_things_are_kept() {
        let text = "future = 1\n[device]\nglow = true\n[radio]\nmode = \"x\"\n\
                    [[groups]]\nname = \"G\"\nkeys = [{ action = { warp = 9 } }]";
        let doc = Document::parse(text).unwrap();
        assert!(matches!(doc.groups[0].keys[0].action, Action::Other { .. }));
        let out = doc.to_toml();
        for part in ["future = 1\n[device]", "glow = true", "[radio]\nmode = \"x\"", "warp = 9"] {
            assert!(out.contains(part), "{part}: {out}");
        }
        assert_eq!(Document::parse(&out).unwrap(), doc);
    }

    #[test]
    fn broken_files_are_errors() {
        assert!(Document::parse("[[groups]\n").is_err());
        assert!(Document::parse("groups = 3").is_err());
    }

    #[test]
    fn group_targets_follow_their_group() {
        let target = |doc: &Document| match &doc.next {
            Action::Group { target: Target::Number(n) } => *n,
            other => panic!("{other:?}"),
        };
        let text = "[preset_buttons]\nnext = { group = 2 }\n[[groups]]\nname = \"a\"\n\
                    [[groups]]\nname = \"b\"\n[[groups]]\nname = \"c\"";
        let mut doc = Document::parse(text).unwrap();
        doc.move_group(1, 0);
        assert_eq!((doc.groups[0].name.as_str(), target(&doc)), ("b", 1));
        doc.move_group(0, 2);
        assert_eq!((doc.groups[2].name.as_str(), target(&doc)), ("b", 3));
        doc.remove_group(0);
        assert_eq!((doc.groups[1].name.as_str(), target(&doc)), ("b", 2));
        doc.remove_group(1);
        assert_eq!(target(&doc), REMOVED_GROUP);
    }

    #[test]
    fn new_groups_get_free_names() {
        let mut doc = Document::parse("[[groups]]\nname = \"Group 2\"").unwrap();
        doc.add_group();
        assert_eq!(doc.groups[1].name, "Group 3");
    }

    #[test]
    fn slot_ids() {
        assert_eq!(Slot::all().count(), 14);
        for slot in Slot::all() {
            assert_eq!(Slot::from_id(&slot.id()), Some(slot));
        }
        assert_eq!(Slot::Key(2).control(), "key3");
        assert_eq!(Slot::InnerCcw.control(), "inner");
        assert_eq!(Slot::from_id("key9"), None);
    }
}
