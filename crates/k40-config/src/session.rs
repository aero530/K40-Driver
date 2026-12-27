//! State of the main window: the document being edited, the selection and the daemon.

use k40_proto::{GROUP_COUNT, MAX_NAME_UNITS};
use k40d::config::DEFAULT_CONFIG;
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::{
    client::{Event, Request, Status},
    model::{Action, Document, Slot},
    presets,
    problems::{self, Field, Problem},
    shortcut,
};

#[derive(Debug, Clone, PartialEq, Eq)]
enum Daemon {
    Unknown,
    NoBus,
    Stopped,
    Starting,
    Running,
}

/// What the user did, sent by the GUI as `{"cmd": "set_label", "key": 1, "label": "Undo"}`.
/// Groups are zero-based indexes, keys are numbered from 1.
#[derive(Debug, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case", deny_unknown_fields)]
enum Command {
    SelectGroup { index: usize },
    Select { control: String },
    /// `preset` is an index into the built-in groups; without it the group is empty.
    AddGroup {
        #[serde(default)]
        preset: Option<usize>,
    },
    RemoveGroup { index: usize },
    MoveGroup { from: usize, to: usize },
    RenameGroup { index: usize, name: String },
    SetLabel { key: usize, label: String },
    SetAction { slot: String, action: Action },
    /// Give both directions of a dial ("outer" or "inner") a built-in function.
    SetDialFunction { dial: String, function: usize },
    SetSleep { minutes: Option<i64> },
    SetRotation { rotation: Option<i64> },
    Apply {
        #[serde(default)]
        overwrite: bool,
    },
    Revert,
    /// Replace an unreadable config by the default one, unsaved.
    UseDefaults,
    /// Settle a conflict in favour of the config that is in use.
    TakeTheirs,
    DismissConflict,
    DismissError,
    /// Show the selected group on the device.
    ActivateGroup,
    StartDaemon,
}

pub struct Session {
    daemon: Daemon,
    status: Status,
    /// The config text the edits are based on; `None` until it was loaded.
    base: Option<String>,
    saved: Document,
    doc: Document,
    /// Why the current config cannot be edited.
    load_error: String,
    /// The last failed request.
    error: String,
    group: usize,
    control: String,
    /// Results of checking `doc`: our own, or the daemon's after it refused.
    problems: Vec<Problem>,
    /// What an apply in progress is sending.
    applying: Option<Document>,
    conflict: Option<String>,
}

impl Default for Session {
    fn default() -> Self {
        Session {
            daemon: Daemon::Unknown,
            status: Status::default(),
            base: None,
            saved: Document::default(),
            doc: Document::default(),
            load_error: String::new(),
            error: String::new(),
            group: 0,
            control: "key1".into(),
            problems: Vec::new(),
            applying: None,
            conflict: None,
        }
    }
}

/// Fixed choices for drop-down lists.
pub fn choices() -> Value {
    json!({
        "keys": shortcut::KEY_NAMES,
        "mouse": shortcut::MOUSE_BUTTONS,
        "media": shortcut::media_names(),
        "maxText": MAX_NAME_UNITS,
        "maxGroups": GROUP_COUNT,
        "groupPresets": presets::builtin().groups.iter().map(|g| &g.name).collect::<Vec<_>>(),
        "dialFunctions": presets::builtin().dial_functions.iter().map(|f| json!({
            "name": f.name,
            "section": f.section,
        })).collect::<Vec<_>>(),
    })
}

impl Session {
    pub fn is_dirty(&self) -> bool {
        self.base.is_some() && self.doc != self.saved
    }

    /// Handle a command from the GUI. An error means a bug there, not a user mistake.
    pub fn command(&mut self, json: &str) -> Result<Option<Request>, String> {
        let command: Command = serde_json::from_str(json).map_err(|e| e.to_string())?;
        let count = self.doc.groups.len();
        let check = |index: usize| {
            if index < count { Ok(()) } else { Err(format!("no group {index} of {count}")) }
        };
        let mut request = None;
        match command {
            Command::SelectGroup { index } => {
                check(index)?;
                self.group = index;
                return Ok(None);
            }
            Command::Select { control } => {
                if !Slot::all().any(|s| s.control() == control) {
                    return Err(format!("no control {control}"));
                }
                self.control = control;
                return Ok(None);
            }
            Command::Apply { overwrite } => return Ok(self.apply(overwrite)),
            Command::ActivateGroup => {
                return Ok(self.can_activate().then(|| Request::ActivateGroup(self.group as u32 + 1)))
            }
            Command::StartDaemon => {
                self.error.clear();
                self.daemon = Daemon::Starting;
                return Ok(Some(Request::StartDaemon));
            }
            Command::DismissConflict => {
                self.conflict = None;
                return Ok(None);
            }
            Command::DismissError => {
                self.error.clear();
                return Ok(None);
            }

            Command::AddGroup { preset } => {
                if count >= GROUP_COUNT {
                    return Err("no room for another group".into());
                }
                match preset {
                    Some(index) => {
                        let group = presets::builtin().groups.get(index).ok_or("no such preset")?;
                        self.doc.groups.push(group.clone());
                    }
                    None => self.doc.add_group(),
                }
                self.group = count;
            }
            Command::RemoveGroup { index } => {
                check(index)?;
                if count == 1 {
                    return Err("the last group has to stay".into());
                }
                self.doc.remove_group(index);
                if self.group > index || self.group == count - 1 {
                    self.group -= 1;
                }
            }
            Command::MoveGroup { from, to } => {
                check(from)?;
                check(to)?;
                self.doc.move_group(from, to);
                self.group = match self.group {
                    g if g == from => to,
                    g if from < g && g <= to => g - 1,
                    g if to <= g && g < from => g + 1,
                    g => g,
                };
            }
            Command::RenameGroup { index, name } => {
                check(index)?;
                self.doc.groups[index].name = name;
            }
            Command::SetLabel { key, label } => {
                let group = self.doc.groups.get_mut(self.group).ok_or("no group")?;
                let index = key.checked_sub(1).ok_or("keys are numbered from 1")?;
                group.keys.get_mut(index).ok_or("no such key")?.label = label;
            }
            Command::SetAction { slot, action } => {
                let slot = Slot::from_id(&slot).ok_or_else(|| format!("no slot {slot}"))?;
                *self.doc.action_mut(self.group, slot).ok_or("no group")? = action;
            }
            Command::SetDialFunction { dial, function } => {
                let (cw, ccw) =
                    Document::dial_slots(&dial).ok_or_else(|| format!("no dial {dial}"))?;
                let preset =
                    presets::builtin().dial_functions.get(function).ok_or("no such function")?;
                *self.doc.action_mut(self.group, cw).ok_or("no group")? = preset.cw.clone();
                *self.doc.action_mut(self.group, ccw).ok_or("no group")? = preset.ccw.clone();
            }
            Command::SetSleep { minutes } => self.doc.sleep_minutes = minutes,
            Command::SetRotation { rotation } => self.doc.rotation = rotation,
            Command::Revert => {
                self.doc = self.saved.clone();
                // Anything saved elsewhere in the meantime should show up now.
                request = (self.daemon == Daemon::Running).then_some(Request::FetchConfig);
            }
            Command::UseDefaults => {
                self.doc = Document::parse(DEFAULT_CONFIG).expect("the default is valid");
                self.load_error.clear();
            }
            Command::TakeTheirs => {
                if let Some(text) = self.conflict.take() {
                    self.load(text);
                }
            }
        }
        self.edited();
        Ok(request)
    }

    fn edited(&mut self) {
        self.error.clear();
        self.group = self.group.min(self.doc.groups.len().saturating_sub(1));
        self.problems = if self.doc.groups.is_empty() && self.base.is_none() {
            Vec::new()
        } else {
            problems::validate(&self.doc)
        };
    }

    fn apply(&mut self, overwrite: bool) -> Option<Request> {
        if self.daemon != Daemon::Running || self.applying.is_some() || !self.is_dirty() {
            return None;
        }
        self.error.clear();
        self.conflict = None;
        self.applying = Some(self.doc.clone());
        let expected = if overwrite { None } else { self.base.clone() };
        Some(Request::Apply { toml: self.doc.to_toml(), expected })
    }

    fn load(&mut self, text: String) {
        match Document::parse(&text) {
            Ok(doc) => {
                self.saved = doc.clone();
                self.doc = doc;
                self.load_error.clear();
            }
            Err(e) => {
                self.saved = Document::default();
                self.doc = Document::default();
                self.load_error = e;
            }
        }
        self.base = Some(text);
        self.edited();
    }

    pub fn event(&mut self, event: &Event) {
        match event {
            Event::NoBus(e) => {
                self.daemon = Daemon::NoBus;
                self.error.clone_from(e);
                self.applying = None;
            }
            Event::Stopped => {
                self.daemon = Daemon::Stopped;
                self.status = Status::default();
                self.applying = None;
            }
            Event::Running(status) => {
                self.daemon = Daemon::Running;
                self.error.clear();
                self.status = status.clone();
            }
            Event::Status(status) => self.status = status.clone(),
            Event::Config(Ok(text)) => {
                // Unsaved edits win for now; applying them will notice the difference.
                if !self.is_dirty() && self.applying.is_none() && self.base.as_ref() != Some(text) {
                    self.load(text.clone());
                }
            }
            Event::Config(Err(e)) => {
                if self.base.is_none() {
                    self.load_error.clone_from(e);
                } else {
                    self.error.clone_from(e);
                }
            }
            Event::Applied(text) => {
                self.base = Some(text.clone());
                if let Some(doc) = self.applying.take() {
                    self.saved = doc;
                }
            }
            Event::ApplyFailed { message, problems } => {
                let sent = self.applying.take();
                if problems.is_empty() {
                    self.error = format!("Not applied: {message}");
                    return;
                }
                let problems = problems::from_daemon(problems, sent.as_ref().unwrap_or(&self.doc));
                let (unknown, known): (Vec<_>, Vec<_>) =
                    problems.into_iter().partition(|p| p.field == Field::Unknown);
                self.error = if unknown.is_empty() {
                    "Not applied, some settings are not valid.".into()
                } else {
                    let lines: Vec<_> = unknown.into_iter().map(|p| p.text).collect();
                    format!("Not applied: {}", lines.join("\n"))
                };
                // Edits made in the meantime may have moved things around.
                if sent.as_ref() == Some(&self.doc) && !known.is_empty() {
                    self.problems = known;
                }
            }
            Event::Conflict(text) => {
                self.applying = None;
                self.conflict = Some(text.clone());
            }
            Event::StartFailed(e) => {
                if self.daemon == Daemon::Starting {
                    self.daemon = Daemon::Stopped;
                }
                self.error = format!("Could not start k40d: {e}");
            }
            Event::Failed(e) => self.error.clone_from(e),
            Event::Button { .. } | Event::Dial { .. } => {}
        }
    }

    /// Group numbers mean the same to the daemon only while the lists agree.
    fn can_activate(&self) -> bool {
        self.status.connected
            && self.status.active_group as usize != self.group + 1
            && self.doc.groups.iter().map(|g| &g.name).eq(&self.status.group_names)
    }

    fn problem(&self, group: Option<usize>, field: &Field) -> &str {
        let mut all = self.problems.iter();
        all.find(|p| p.group == group && p.field == *field).map_or("", |p| &p.text)
    }

    /// Everything the GUI shows, as one JSON object.
    pub fn view(&self) -> Value {
        json!({
            "daemon": match self.daemon {
                Daemon::Unknown => "unknown",
                Daemon::NoBus => "no-bus",
                Daemon::Stopped => "stopped",
                Daemon::Starting => "starting",
                Daemon::Running => "running",
            },
            "connected": self.status.connected,
            "transport": self.status.transport,
            "firmware": self.status.firmware,
            "battery": self.status.battery,
            "activeGroup": (self.status.active_group as usize).saturating_sub(1),
            "activeGroupName": (self.status.active_group as usize)
                .checked_sub(1)
                .and_then(|i| self.status.group_names.get(i)),
            "configError": self.status.config_error,

            "loadError": self.load_error,
            "error": self.error,
            "loaded": !self.doc.groups.is_empty(),
            "dirty": self.is_dirty(),
            "applying": self.applying.is_some(),
            "conflict": self.conflict.is_some(),
            "canActivate": self.can_activate(),

            "groups": self.doc.groups.iter().enumerate().map(|(i, g)| json!({
                "name": g.name,
                "problem": self.problems.iter().any(|p| p.group == Some(i)),
            })).collect::<Vec<_>>(),
            "group": self.group,
            "groupProblem": self.problem(Some(self.group), &Field::GroupName),
            "control": self.control,
            "slots": self.slots(),
            "dialFunctions": {
                "outer": self.dial_function("outer"),
                "inner": self.dial_function("inner"),
            },
            "sleep": self.doc.sleep_minutes,
            "deviceSleep": self.status.sleep_minutes,
            "sleepProblem": self.problem(None, &Field::Sleep),
            "rotation": self.doc.rotation,
            "deviceRotation": self.status.rotation,
            "rotationProblem": self.problem(None, &Field::Rotation),
            "problems": self.problems.iter().map(|p| self.problem_view(p)).collect::<Vec<_>>(),
        })
    }

    /// Index of the built-in function a dial of the selected group is set to.
    fn dial_function(&self, dial: &str) -> Option<usize> {
        let (cw, ccw) = Document::dial_slots(dial)?;
        let (cw, ccw) = (self.doc.action(self.group, cw)?, self.doc.action(self.group, ccw)?);
        presets::builtin().dial_function(cw, ccw)
    }

    fn slots(&self) -> Map<String, Value> {
        let Some(group) = self.doc.groups.get(self.group) else { return Map::new() };
        Slot::all()
            .filter_map(|slot| {
                let id = slot.id();
                let action = self.doc.action(self.group, slot)?;
                let at = (!slot.is_global()).then_some(self.group);
                let label = match slot {
                    Slot::Key(i) => group.keys[i].label.as_str(),
                    _ => "",
                };
                let view = json!({
                    "action": action,
                    "summary": action.summary(&self.doc.groups),
                    "label": label,
                    "problem": self.problem(at, &Field::Action(id.clone())),
                    "labelProblem": self.problem(at, &Field::Label(id.clone())),
                });
                Some((id, view))
            })
            .collect()
    }

    fn problem_view(&self, problem: &Problem) -> Value {
        let slot = match &problem.field {
            Field::Action(id) | Field::Label(id) => Slot::from_id(id),
            _ => None,
        };
        let part = match (&problem.field, slot) {
            (_, Some(Slot::Key(i))) => format!("key {}", i + 1),
            (_, Some(Slot::OuterCw | Slot::OuterCcw)) => "outer ring".into(),
            (_, Some(Slot::InnerCw | Slot::InnerCcw)) => "inner dial".into(),
            (_, Some(Slot::Previous)) => "Preset button <".into(),
            (_, Some(Slot::Next)) => "Preset button >".into(),
            (Field::GroupName, _) => "name".into(),
            (Field::Sleep, _) => "Sleep time".into(),
            (Field::Rotation, _) => "Screen rotation".into(),
            _ => String::new(),
        };
        let place = match problem.group {
            Some(i) => format!("Group {}, {part}", i + 1),
            None => part,
        };
        json!({
            "text": if place.is_empty() {
                problem.text.clone()
            } else {
                format!("{place}: {}", problem.text)
            },
            "group": problem.group,
            "control": slot.map(Slot::control),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn running() -> Session {
        let mut s = Session::default();
        let names = vec!["General presets".into(), "Photoshop1".into(), "Photoshop2".into()];
        s.event(&Event::Running(Status {
            connected: true,
            group_names: names,
            ..Status::default()
        }));
        s.event(&Event::Config(Ok(DEFAULT_CONFIG.into())));
        s
    }

    #[track_caller]
    fn send(s: &mut Session, command: Value) -> Option<Request> {
        s.command(&command.to_string()).unwrap()
    }

    fn label(s: &mut Session, text: &str) {
        send(s, json!({"cmd": "set_label", "key": 1, "label": text}));
    }

    #[test]
    fn view_shows_the_config() {
        let s = running();
        let v = s.view();
        assert_eq!(v["daemon"], "running");
        assert_eq!(v["loaded"], true);
        assert_eq!(v["dirty"], false);
        assert_eq!(v["groups"][1]["name"], "Photoshop1");
        assert_eq!(v["slots"]["key3"]["label"], "Copy");
        assert_eq!(v["slots"]["key3"]["summary"], "Ctrl+C");
        assert_eq!(v["slots"]["key3"]["action"], json!({"kind": "key", "combo": "ctrl+c"}));
        assert_eq!(v["slots"]["next"]["action"], json!({"kind": "group", "target": "next"}));
        assert_eq!(v["activeGroupName"], "General presets");
    }

    #[test]
    fn device_settings_are_shown_without_becoming_edits() {
        let mut s = running();
        assert_eq!(s.view()["deviceSleep"], Value::Null);
        s.event(&Event::Status(Status {
            connected: true,
            sleep_minutes: Some(15),
            rotation: Some(3),
            ..Status::default()
        }));
        let v = s.view();
        assert_eq!((&v["sleep"], &v["deviceSleep"]), (&Value::Null, &json!(15)));
        assert_eq!((&v["rotation"], &v["deviceRotation"]), (&Value::Null, &json!(3)));
        assert_eq!(v["dirty"], false);
    }

    #[test]
    fn edit_apply_and_revert() {
        let mut s = running();
        assert_eq!(send(&mut s, json!({"cmd": "apply"})), None);
        let action = json!({"kind": "scroll", "direction": "up", "amount": 4, "with": ""});
        send(&mut s, json!({"cmd": "set_action", "slot": "outer_cw", "action": action}));
        assert!(s.is_dirty());
        let Some(Request::Apply { toml, expected }) = send(&mut s, json!({"cmd": "apply"})) else {
            panic!("no request");
        };
        assert_eq!(expected.as_deref(), Some(DEFAULT_CONFIG));
        assert!(toml.contains("outer_cw = { scroll = \"up\", amount = 4 }"));
        // Only one at a time.
        assert_eq!(send(&mut s, json!({"cmd": "apply"})), None);

        // Typing on while the daemon works keeps the new edit unsaved.
        label(&mut s, "New");
        s.event(&Event::Applied(toml.clone()));
        assert!(s.is_dirty());
        send(&mut s, json!({"cmd": "revert"}));
        assert!(!s.is_dirty());
        assert_eq!(s.view()["slots"]["key1"]["label"], "Undo");
        assert_eq!(s.view()["slots"]["outer_cw"]["action"], action);
        assert_eq!(s.base, Some(toml));
    }

    #[test]
    fn typing_the_old_value_again_is_not_a_change() {
        let mut s = running();
        label(&mut s, "x");
        assert!(s.is_dirty());
        label(&mut s, "Undo");
        assert!(!s.is_dirty());
    }

    #[test]
    fn problems_show_up_while_editing() {
        let mut s = running();
        let action = json!({"kind": "key", "combo": "ctrl+foo"});
        send(&mut s, json!({"cmd": "set_action", "slot": "key3", "action": action}));
        let v = s.view();
        assert!(v["slots"]["key3"]["problem"].as_str().unwrap().contains("foo"));
        assert_eq!(v["slots"]["key4"]["problem"], "");
        assert_eq!(v["groups"][0]["problem"], true);
        assert_eq!(v["groups"][1]["problem"], false);
        assert_eq!(v["problems"][0]["control"], "key3");
        // Only shown in the group it belongs to.
        send(&mut s, json!({"cmd": "select_group", "index": 1}));
        assert_eq!(s.view()["slots"]["key3"]["problem"], "");
    }

    #[test]
    fn daemon_errors_go_to_their_field() {
        let mut s = running();
        label(&mut s, "New");
        send(&mut s, json!({"cmd": "apply"}));
        s.event(&Event::ApplyFailed {
            message: "whatever the wording".into(),
            problems: vec![("groups.0.keys.0.label".into(), "too fancy".into())],
        });
        let v = s.view();
        assert_eq!(v["slots"]["key1"]["labelProblem"], "too fancy");
        assert_eq!(v["applying"], false);
        assert_eq!(v["dirty"], true);
        assert!(v["error"].as_str().unwrap().starts_with("Not applied"));

        send(&mut s, json!({"cmd": "apply"}));
        s.event(&Event::ApplyFailed {
            message: "cannot write config.toml: disk full".into(),
            problems: vec![],
        });
        assert!(s.view()["error"].as_str().unwrap().contains("disk full"));
    }

    #[test]
    fn outside_changes() {
        let theirs = "[[groups]]\nname = \"Theirs\"";
        let mut s = running();
        s.event(&Event::Config(Ok(theirs.into())));
        assert_eq!(s.view()["groups"][0]["name"], "Theirs");

        // Not while there are unsaved edits.
        let mut s = running();
        label(&mut s, "Mine");
        s.event(&Event::Config(Ok(theirs.into())));
        assert_eq!(s.view()["slots"]["key1"]["label"], "Mine");
        send(&mut s, json!({"cmd": "apply"}));
        s.event(&Event::Conflict(theirs.into()));
        assert_eq!(s.view()["conflict"], true);
        let request = send(&mut s, json!({"cmd": "apply", "overwrite": true}));
        assert!(matches!(request, Some(Request::Apply { expected: None, .. })));
        s.event(&Event::Conflict(theirs.into()));
        send(&mut s, json!({"cmd": "take_theirs"}));
        let v = s.view();
        assert_eq!((&v["conflict"], &v["dirty"]), (&json!(false), &json!(false)));
        assert_eq!(v["groups"][0]["name"], "Theirs");
    }

    #[test]
    fn groups() {
        let mut s = running();
        send(&mut s, json!({"cmd": "select_group", "index": 1}));
        assert_eq!(
            send(&mut s, json!({"cmd": "activate_group"})),
            Some(Request::ActivateGroup(2))
        );
        send(&mut s, json!({"cmd": "move_group", "from": 0, "to": 2}));
        assert_eq!(s.view()["group"], 0);
        assert_eq!(s.view()["groups"][2]["name"], "General presets");
        // The numbers no longer match the daemon's.
        assert_eq!(send(&mut s, json!({"cmd": "activate_group"})), None);
        for n in 4..=6 {
            send(&mut s, json!({"cmd": "add_group"}));
            assert_eq!(s.view()["group"], n - 1);
        }
        assert!(s.command("{\"cmd\": \"add_group\"}").is_err());
        assert_eq!(s.view()["problems"], json!([]));
        for left in (1..6).rev() {
            send(&mut s, json!({"cmd": "remove_group", "index": 0}));
            assert_eq!(s.view()["group"], left - 1);
        }
        assert!(s.command("{\"cmd\": \"remove_group\", \"index\": 0}").is_err());
    }

    #[test]
    fn presets() {
        let mut s = running();
        let choices = choices();
        let preset = |name: &str| {
            let names = choices["groupPresets"].as_array().unwrap();
            names.iter().position(|n| n == name).unwrap()
        };
        send(&mut s, json!({"cmd": "add_group", "preset": preset("Media")}));
        let v = s.view();
        assert_eq!((&v["group"], &v["groups"][3]["name"]), (&json!(3), &json!("Media")));
        assert_eq!(v["slots"]["key3"]["label"], "Play/Pause");
        assert_eq!(v["problems"], json!([]));
        assert!(s.command("{\"cmd\": \"add_group\", \"preset\": 99}").is_err());

        let functions = choices["dialFunctions"].as_array().unwrap();
        let function = |name: &str| functions.iter().position(|f| f["name"] == name).unwrap();
        assert_eq!(v["dialFunctions"]["outer"], function("Volume"));
        send(&mut s, json!({"cmd": "set_dial_function", "dial": "inner", "function": function("Zoom canvas")}));
        let v = s.view();
        assert_eq!(v["dialFunctions"]["inner"], function("Zoom canvas"));
        assert_eq!(v["slots"]["inner_cw"]["action"], json!({"kind": "key", "combo": "ctrl+equal"}));
        assert_eq!(v["slots"]["inner_ccw"]["summary"], "Ctrl+Minus");
        // Changing one direction by hand makes it a custom function again.
        send(&mut s, json!({"cmd": "set_action", "slot": "inner_cw", "action": {"kind": "none"}}));
        assert_eq!(s.view()["dialFunctions"]["inner"], Value::Null);
        assert!(s.command("{\"cmd\": \"set_dial_function\", \"dial\": \"key1\", \"function\": 0}").is_err());
    }

    #[test]
    fn unreadable_config() {
        let mut s = running();
        s.event(&Event::Config(Ok("[[groups]".into())));
        let v = s.view();
        assert_eq!(v["loaded"], false);
        assert_ne!(v["loadError"], "");
        assert_eq!(v["dirty"], false);
        send(&mut s, json!({"cmd": "use_defaults"}));
        let v = s.view();
        assert_eq!((&v["loaded"], &v["dirty"], &v["loadError"]), (&json!(true), &json!(true), &json!("")));
    }

    #[test]
    fn daemon_lifecycle() {
        let mut s = Session::default();
        assert_eq!(s.view()["loaded"], false);
        s.event(&Event::Stopped);
        assert_eq!(s.view()["daemon"], "stopped");
        assert_eq!(send(&mut s, json!({"cmd": "start_daemon"})), Some(Request::StartDaemon));
        assert_eq!(s.view()["daemon"], "starting");
        s.event(&Event::StartFailed("Unit k40d.service not found.".into()));
        assert_eq!(s.view()["daemon"], "stopped");

        // Edits survive a daemon restart, and so does the check for outside changes.
        let mut s = running();
        label(&mut s, "Mine");
        s.event(&Event::Stopped);
        assert_eq!(send(&mut s, json!({"cmd": "apply"})), None);
        assert_eq!(s.view()["connected"], false);
        s.event(&Event::Running(Status::default()));
        s.event(&Event::Config(Ok(DEFAULT_CONFIG.into())));
        assert_eq!(s.view()["slots"]["key1"]["label"], "Mine");
    }

    #[test]
    fn nonsense_commands_are_errors() {
        let mut s = running();
        for bad in [
            "",
            "{}",
            "{\"cmd\": \"select\", \"control\": \"key9\"}",
            "{\"cmd\": \"select_group\", \"index\": 3}",
            "{\"cmd\": \"set_label\", \"key\": 0, \"label\": \"\"}",
            "{\"cmd\": \"set_label\", \"key\": 9, \"label\": \"\"}",
        ] {
            assert!(s.command(bad).is_err(), "{bad}");
        }
        assert!(!s.is_dirty());
    }
}
