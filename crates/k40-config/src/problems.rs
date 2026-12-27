//! Validation, and finding the fields that problems are about.
//!
//! The rules are the daemon's: its parser runs here on every edit, and again in the daemon
//! when applying. Both say where a problem is with a [`k40d::config::Problem::path`].

use k40d::config::Config;
use serde::Serialize;

use crate::model::{Action, Document, Slot, Step, Target, REMOVED_GROUP};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Problem {
    pub text: String,
    /// Zero-based; `None` for the preset buttons, device settings and general problems.
    pub group: Option<usize>,
    pub field: Field,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case", tag = "type", content = "slot")]
pub enum Field {
    /// The action of a [`Slot`], by ID.
    Action(String),
    /// The label of a key, by slot ID.
    Label(String),
    GroupName,
    Sleep,
    Rotation,
    Unknown,
}

pub fn validate(doc: &Document) -> Vec<Problem> {
    match Config::parse(&doc.to_toml()) {
        Ok(_) => Vec::new(),
        Err(e) => e.0.iter().map(|p| locate(&p.path, &p.message, doc)).collect(),
    }
}

/// Problems the daemon has with the document that was sent, as pairs of path and message.
pub fn from_daemon(problems: &[(String, String)], doc: &Document) -> Vec<Problem> {
    problems.iter().map(|(path, message)| locate(path, message, doc)).collect()
}

fn locate(path: &str, message: &str, doc: &Document) -> Problem {
    let Some((group, field)) = field(path, doc) else {
        let text = if path.is_empty() { message.into() } else { format!("{path}: {message}") };
        return Problem { text, group: None, field: Field::Unknown };
    };
    let unfinished = match &field {
        Field::Action(id) => Slot::from_id(id)
            .and_then(|slot| doc.action(group.unwrap_or(0), slot))
            .and_then(unfinished),
        _ => None,
    };
    Problem { text: unfinished.unwrap_or(message).into(), group, field }
}

/// The field at a [`k40d::config::Problem::path`], `None` if there is none for it.
fn field(path: &str, doc: &Document) -> Option<(Option<usize>, Field)> {
    let parts: Vec<&str> = path.split('.').collect();
    let (group, rest) = match parts[..] {
        ["device", "sleep_minutes"] => return Some((None, Field::Sleep)),
        ["device", "rotation"] => return Some((None, Field::Rotation)),
        ["preset_buttons", id] => {
            let slot = Slot::from_id(id).filter(|s| s.is_global())?;
            return Some((None, Field::Action(slot.id())));
        }
        ["groups", group, ref rest @ ..] => (group.parse().ok()?, rest),
        _ => return None,
    };
    if group >= doc.groups.len() {
        return None;
    }
    let key = |index: &str| {
        let index = index.parse().ok()?;
        Slot::all().find(|s| *s == Slot::Key(index)).map(Slot::id)
    };
    let field = match *rest {
        ["name"] => Field::GroupName,
        ["keys", index, "label"] => Field::Label(key(index)?),
        ["keys", index, "action"] => Field::Action(key(index)?),
        ["dials", id] => {
            let dial = |s: &Slot| !s.is_global() && !matches!(s, Slot::Key(_));
            Field::Action(Slot::from_id(id).filter(dial)?.id())
        }
        _ => return None,
    };
    Some((Some(group), field))
}

/// The daemon explains such actions in terms of the file format, which is no help here.
fn unfinished(action: &Action) -> Option<&'static str> {
    match action {
        Action::Key { combo } if combo.trim().is_empty() => {
            Some("Record a shortcut or type one, for example ctrl+z")
        }
        Action::Macro { steps } if steps.is_empty() => Some("Add at least one step"),
        Action::Macro { steps }
            if steps.iter().any(|s| matches!(s, Step::Tap(c) if c.trim().is_empty())) =>
        {
            Some("A step has no shortcut yet")
        }
        Action::Group { target: Target::Number(REMOVED_GROUP) } => {
            Some("The group this switched to was removed, choose another")
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(text: &str) -> Document {
        Document::parse(text).unwrap()
    }

    fn action(id: &str) -> Field {
        Field::Action(id.into())
    }

    #[test]
    fn valid_document_has_no_problems() {
        assert_eq!(validate(&doc(k40d::config::DEFAULT_CONFIG)), []);
    }

    #[test]
    fn problems_point_at_their_field() {
        let long = "x".repeat(29);
        let d = doc(&format!(
            "[device]\nsleep_minutes = 20\nrotation = 7\n\
             [preset_buttons]\nnext = {{ media = \"pley\" }}\n\
             [[groups]]\nname = \" \"\n\
             [[groups]]\nname = \"b\"\n\
             keys = [{{}}, {{ label = \"{long}\", action = {{ key = \"ctrl+foo\" }} }}]\n\
             [groups.dials]\ninner_ccw = {{ group = 5 }}"
        ));
        let found: Vec<_> = validate(&d).into_iter().map(|p| (p.group, p.field)).collect();
        assert_eq!(
            found,
            [
                (None, Field::Sleep),
                (None, Field::Rotation),
                (None, action("next")),
                (Some(0), Field::GroupName),
                (Some(1), Field::Label("key2".into())),
                (Some(1), action("key2")),
                (Some(1), action("inner_ccw")),
            ]
        );
    }

    #[test]
    fn group_name_does_not_matter() {
        let mut d = doc("[[groups]]\nname = 'x\") key 1: hi'");
        d.groups[0].keys[4].action = Action::Key { combo: "bogus".into() };
        let problems = validate(&d);
        assert_eq!(problems.len(), 1);
        assert_eq!((problems[0].group, &problems[0].field), (Some(0), &action("key5")));
        assert!(problems[0].text.starts_with("unknown key name \"bogus\""), "{problems:?}");
    }

    #[test]
    fn unfinished_actions_are_explained() {
        let mut d = doc("[[groups]]\nname = \"a\"");
        for (action, want) in [
            (Action::Key { combo: String::new() }, "Record a shortcut"),
            (Action::Macro { steps: vec![] }, "at least one step"),
            (Action::Macro { steps: vec![Step::Tap(String::new())] }, "no shortcut yet"),
            (Action::Group { target: Target::Number(REMOVED_GROUP) }, "was removed"),
        ] {
            d.groups[0].outer_cw = action;
            let problems = validate(&d);
            assert_eq!(problems.len(), 1);
            assert!(problems[0].text.contains(want), "{problems:?}");
        }
    }

    #[test]
    fn daemon_problems() {
        let d = doc("[[groups]]\nname = \"a\"");
        let at = |path: &str| {
            let found = from_daemon(&[(path.into(), "no".into())], &d);
            let [p] = &found[..] else { panic!("{found:?}") };
            (p.text.clone(), p.group, p.field.clone())
        };
        assert_eq!(at("groups.0.keys.0.action"), ("no".into(), Some(0), action("key1")));
        assert_eq!(at("groups.0.dials.outer_cw"), ("no".into(), Some(0), action("outer_cw")));
        assert_eq!(at("preset_buttons.next"), ("no".into(), None, action("next")));
        assert_eq!(at(""), ("no".into(), None, Field::Unknown));
        // Whatever else there may be is at least shown.
        for path in [
            "groups",
            "groups.0",
            "groups.0.keys",
            "groups.1.name",
            "groups.0.keys.8.label",
            "groups.0.dials.next",
            "groups.0.dials.key1",
            "preset_buttons.key1",
            "device.brightness",
        ] {
            assert_eq!(at(path), (format!("{path}: no"), None, Field::Unknown));
        }
    }
}
