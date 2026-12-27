//! The groups and dial functions that come with the program, see `k40d`'s `presets.toml`.

use std::sync::OnceLock;

use serde::Deserialize;
use toml::Value;

use crate::model::{Action, Document, Group};

/// What a dial does in both directions, under one name.
#[derive(Debug, Clone, PartialEq)]
pub struct DialFunction {
    pub name: String,
    /// The program or kind of use it is meant for.
    pub section: String,
    pub cw: Action,
    pub ccw: Action,
}

#[derive(Debug, Default)]
pub struct Presets {
    pub groups: Vec<Group>,
    pub dial_functions: Vec<DialFunction>,
}

#[derive(Deserialize)]
struct Raw {
    #[serde(default)]
    dial_functions: Vec<RawFunction>,
}

#[derive(Deserialize)]
struct RawFunction {
    name: String,
    section: String,
    cw: Value,
    ccw: Value,
}

impl Presets {
    pub fn parse(text: &str) -> Result<Presets, String> {
        let groups = Document::parse(text)?.groups;
        let raw: Raw = toml::from_str(text).map_err(|e| e.to_string())?;
        let dial_functions = raw
            .dial_functions
            .into_iter()
            .map(|f| DialFunction {
                name: f.name,
                section: f.section,
                cw: Action::from_value(f.cw),
                ccw: Action::from_value(f.ccw),
            })
            .collect();
        Ok(Presets { groups, dial_functions })
    }

    /// The function that does exactly this, if there is one.
    pub fn dial_function(&self, cw: &Action, ccw: &Action) -> Option<usize> {
        self.dial_functions.iter().position(|f| f.cw == *cw && f.ccw == *ccw)
    }
}

/// The presets built into the program.
pub fn builtin() -> &'static Presets {
    static PRESETS: OnceLock<Presets> = OnceLock::new();
    PRESETS.get_or_init(|| Presets::parse(k40d::presets::PRESETS).expect("the presets are valid"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::problems;

    #[test]
    fn builtin_presets_are_usable() {
        let p = builtin();
        assert!(p.groups.len() >= 3);
        assert!(p.dial_functions.len() >= 4);
        for group in &p.groups {
            let mut doc = Document::default();
            doc.groups.push(group.clone());
            assert_eq!(problems::validate(&doc), [], "{}", group.name);
        }
        for f in &p.dial_functions {
            let unknown = |a: &Action| matches!(a, Action::Other { .. });
            assert!(!unknown(&f.cw) && !unknown(&f.ccw), "{}", f.name);
            // Each one can be recognised again, so no two do the same.
            let found = p.dial_function(&f.cw, &f.ccw).map(|i| &p.dial_functions[i].name);
            assert_eq!(found, Some(&f.name));
        }
    }

    #[test]
    fn the_default_config_is_made_of_presets() {
        let doc = Document::parse(k40d::config::DEFAULT_CONFIG).unwrap();
        for group in &doc.groups {
            assert!(builtin().groups.contains(group), "{}", group.name);
        }
    }
}
