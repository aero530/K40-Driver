//! Ready-made groups and dial functions, offered by the configuration program.
//!
//! `presets.toml` holds `[[groups]]` in the form of the config file, and `[[dial_functions]]`
//! with a `name`, a `section` and one action for each direction (`cw`, `ccw`).

pub const PRESETS: &str = include_str!("presets.toml");

#[cfg(test)]
mod tests {
    use toml::{Table, Value};

    use super::*;
    use crate::config::Config;

    fn array<'a>(table: &'a Table, key: &str) -> &'a Vec<Value> {
        table[key].as_array().unwrap()
    }

    #[test]
    fn every_group_is_a_valid_config() {
        let presets: Table = toml::from_str(PRESETS).unwrap();
        let groups = array(&presets, "groups");
        assert!(groups.len() >= 3);
        for group in groups {
            let name = group["name"].as_str().unwrap();
            let config = Table::from_iter([("groups".to_owned(), Value::Array(vec![group.clone()]))]);
            let parsed = Config::parse(&toml::to_string(&config).unwrap());
            assert!(parsed.is_ok(), "{name}: {parsed:?}");
            assert_eq!(group["keys"].as_array().unwrap().len(), 8, "{name}");
        }
    }

    #[test]
    fn every_dial_function_is_valid() {
        let presets: Table = toml::from_str(PRESETS).unwrap();
        for function in array(&presets, "dial_functions") {
            let name = function["name"].as_str().unwrap();
            assert!(!function["section"].as_str().unwrap().is_empty(), "{name}");
            let dials = Table::from_iter([
                ("outer_cw".to_owned(), function["cw"].clone()),
                ("outer_ccw".to_owned(), function["ccw"].clone()),
            ]);
            let group = Table::from_iter([
                ("name".to_owned(), Value::String("G".into())),
                ("dials".to_owned(), Value::Table(dials)),
            ]);
            let config =
                Table::from_iter([("groups".to_owned(), Value::Array(vec![Value::Table(group)]))]);
            let parsed = Config::parse(&toml::to_string(&config).unwrap());
            assert!(parsed.is_ok(), "{name}: {parsed:?}");
        }
    }
}
