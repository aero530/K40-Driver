//! Validation, and matching the daemon's messages to the fields they are about.
//!
//! The rules are the daemon's: its parser runs here on every edit, and again in the daemon
//! when applying. Both report lines such as `group 1 ("General") key 3 label: ...`.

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
        Err(e) => e.0.iter().map(|line| locate(line, doc)).collect(),
    }
}

/// Problems from the text of a D-Bus error, for the document that was sent.
pub fn from_daemon(message: &str, doc: &Document) -> Vec<Problem> {
    message.lines().filter(|l| !l.trim().is_empty()).map(|l| locate(l, doc)).collect()
}

fn locate(line: &str, doc: &Document) -> Problem {
    // Names may contain anything, even something that looks like a location, so compare with
    // the locations that exist instead of parsing the line.
    let found = locations(doc)
        .into_iter()
        .filter_map(|(at, group, field)| {
            let text = line.strip_prefix(at.as_str())?.strip_prefix(": ")?;
            Some((at.len(), Problem { text: text.into(), group, field }))
        })
        .max_by_key(|(len, _)| *len);
    let Some((_, mut problem)) = found else {
        return Problem { text: line.into(), group: None, field: Field::Unknown };
    };
    if let Field::Action(id) = &problem.field {
        let slot = Slot::from_id(id).expect("made from a slot");
        if let Some(text) =
            doc.action(problem.group.unwrap_or(0), slot).and_then(unfinished)
        {
            problem.text = text.into();
        }
    }
    problem
}

fn locations(doc: &Document) -> Vec<(String, Option<usize>, Field)> {
    let mut all = vec![
        ("device.sleep_minutes".into(), None, Field::Sleep),
        ("device.rotation".into(), None, Field::Rotation),
    ];
    for slot in [Slot::Previous, Slot::Next] {
        all.push((format!("preset_buttons.{}", slot.id()), None, Field::Action(slot.id())));
    }
    for (i, group) in doc.groups.iter().enumerate() {
        let at = format!("group {} (\"{}\")", i + 1, group.name);
        all.push((at.clone(), Some(i), Field::GroupName));
        all.push((format!("{at} name"), Some(i), Field::GroupName));
        for slot in Slot::all().filter(|s| !s.is_global()) {
            let id = slot.id();
            if let Slot::Key(k) = slot {
                let at = format!("{at} key {}", k + 1);
                all.push((format!("{at} label"), Some(i), Field::Label(id.clone())));
                all.push((at, Some(i), Field::Action(id)));
            } else {
                all.push((format!("{at} dials.{id}"), Some(i), Field::Action(id)));
            }
        }
    }
    all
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
    fn misleading_group_names() {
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
    fn daemon_messages() {
        let d = doc("[[groups]]\nname = \"a\"");
        let found = from_daemon("group 1 (\"a\") key 1: no\ncannot write /x: denied", &d);
        assert_eq!(found[0].field, action("key1"));
        assert_eq!(found[1].field, Field::Unknown);
        assert_eq!(found[1].text, "cannot write /x: denied");
    }
}
