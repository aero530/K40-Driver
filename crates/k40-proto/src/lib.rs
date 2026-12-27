//! Wire protocol of the Huion Keydial Remote K40. Pure encoding and decoding, no I/O.
//!
//! See `docs/protocol.md` for the byte layouts and how each was established.

pub const VENDOR_ID: u16 = 0x256c;
pub const PRODUCT_ID_USB: u16 = 0x2002;
/// Product ID in the Bluetooth PnP information.
pub const PRODUCT_ID_BLUETOOTH: u16 = 0x8251;

/// Interface carrying the vendor reports.
pub const VENDOR_INTERFACE: u8 = 0;
/// Input report ID on the vendor interface.
pub const REPORT_ID_INPUT: u8 = 0x08;
/// Feature report ID on the vendor interface.
pub const REPORT_ID_FEATURE: u8 = 0x18;
/// Feature report length including the report ID.
pub const FEATURE_LEN: usize = 64;

pub mod ble;

/// String descriptor indexes read with langid 0x0409.
pub mod string_index {
    /// Reading this switches the device to vendor mode and returns capability bytes.
    pub const MAGIC: u8 = 200;
    pub const FIRMWARE: u8 = 201;
    pub const VENDOR: u8 = 202;
    pub const BATTERY: u8 = 209;
    pub const SLEEP_STEP_UP: u8 = 218;
    pub const SLEEP_STEP_DOWN: u8 = 219;
    /// Sleep time in minutes (15, 30 or 60).
    pub const SLEEP_GET: u8 = 220;
    /// Advances screen rotation to the next of 1-4.
    pub const ROTATION_STEP: u8 = 221;
    pub const ROTATION_GET: u8 = 222;

    /// Whether an index is known to be safe to read. The device answers unimplemented indexes
    /// (217 for one) with whatever its memory holds, so transports must refuse anything else.
    pub fn is_known(index: u8) -> bool {
        matches!(
            index,
            MAGIC
                | FIRMWARE
                | VENDOR
                | BATTERY
                | SLEEP_STEP_UP
                | SLEEP_STEP_DOWN
                | SLEEP_GET
                | ROTATION_STEP
                | ROTATION_GET
        )
    }
}
pub const LANGID_EN_US: u16 = 0x0409;

/// Longest label or group name, in UTF-16 code units.
pub const MAX_NAME_UNITS: usize = 0x38 / 2;

/// Number of keys with a label on the screen; key `n` (1-8) is button bit `n - 1`.
pub const KEY_COUNT: usize = 8;
/// Number of groups the device can store.
pub const GROUP_COUNT: usize = 6;
/// Button bit of the `<` preset button.
pub const BIT_PRESET_PREVIOUS: u32 = 12;
/// Button bit of the `>` preset button.
pub const BIT_PRESET_NEXT: u32 = 13;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dial {
    /// Wire value 1.
    Inner,
    /// Wire value 2.
    OuterRing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Clockwise,
    CounterClockwise,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// Full button state; zero means all released. Bits 0-7 are keys 1-8 (odd keys in the
    /// left column, even in the right), bit 12 is preset-previous, bit 13 preset-next.
    Buttons(u32),
    /// Rotation by `steps` detents, at least 1. USB sends one report per detent; a Bluetooth
    /// report can stand for several.
    Dial { dial: Dial, direction: Direction, steps: u16 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParseError {
    TooShort,
    WrongReportId(u8),
    UnknownType(u8),
    BadField { offset: usize, value: u8 },
    /// Not a Bluetooth input notification: wrong length or header.
    BadFrame,
    BadChecksum { expected: u8, found: u8 },
}

/// Parse an input report from the vendor interface, report ID included.
pub fn parse_input(report: &[u8]) -> Result<Event, ParseError> {
    if report.len() < 7 {
        return Err(ParseError::TooShort);
    }
    if report[0] != REPORT_ID_INPUT {
        return Err(ParseError::WrongReportId(report[0]));
    }
    match report[1] {
        0xe0 => Ok(Event::Buttons(u32::from_le_bytes([
            report[4], report[5], report[6], 0,
        ]))),
        0xf1 => {
            let dial = match report[3] {
                1 => Dial::Inner,
                2 => Dial::OuterRing,
                v => return Err(ParseError::BadField { offset: 3, value: v }),
            };
            let direction = match report[5] {
                1 => Direction::Clockwise,
                2 => Direction::CounterClockwise,
                v => return Err(ParseError::BadField { offset: 5, value: v }),
            };
            // Signed, with the same meaning as the direction. Only filled in over Bluetooth.
            let delta = match report.get(6..8) {
                Some(&[low, high]) => i16::from_le_bytes([low, high]),
                _ => 0,
            };
            Ok(Event::Dial { dial, direction, steps: delta.unsigned_abs().max(1) })
        }
        t => Err(ParseError::UnknownType(t)),
    }
}

fn put_name(buf: &mut [u8; FEATURE_LEN], len_at: usize, name: &str) {
    let mut n = 0;
    for unit in name.encode_utf16().take(MAX_NAME_UNITS) {
        buf[len_at + 1 + n..len_at + 3 + n].copy_from_slice(&unit.to_le_bytes());
        n += 2;
    }
    buf[len_at] = n as u8;
}

/// Feature report naming a key group on the screen. Names are cut to [`MAX_NAME_UNITS`].
pub fn set_group_name(group: u8, name: &str) -> [u8; FEATURE_LEN] {
    let mut buf = [0u8; FEATURE_LEN];
    buf[..5].copy_from_slice(&[REPORT_ID_FEATURE, 0x01, 0x05, 0x03, group]);
    put_name(&mut buf, 5, name);
    buf
}

/// Feature report labelling one key (1-8) of a group on the screen.
pub fn set_key_label(group: u8, key: u8, label: &str) -> [u8; FEATURE_LEN] {
    let mut buf = [0u8; FEATURE_LEN];
    buf[..7].copy_from_slice(&[REPORT_ID_FEATURE, 0x02, 0x05, 0x03, group, 0x00, key]);
    put_name(&mut buf, 7, label);
    buf
}

/// First value byte of a settings reply (battery percent, sleep minutes, rotation).
pub fn parse_value(descriptor: &[u8]) -> Option<u8> {
    match descriptor {
        [len, 0x03, pct, ..] if *len >= 3 => Some(*pct),
        _ => None,
    }
}

/// Text of a string descriptor such as the firmware name.
pub fn parse_string(descriptor: &[u8]) -> Option<String> {
    let len = usize::from(*descriptor.first()?);
    if len < 2 || descriptor.get(1) != Some(&0x03) {
        return None;
    }
    let units: Vec<u16> = descriptor
        .get(2..len)?
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .collect();
    String::from_utf16(&units).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn hex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    // All vectors below are from captures/decoded/01-plug-init.txt.

    #[test]
    fn buttons() {
        assert_eq!(parse_input(&hex("08e001010100000000000000")), Ok(Event::Buttons(0x0001)));
        assert_eq!(parse_input(&hex("08e001010010000000000000")), Ok(Event::Buttons(0x1000)));
        assert_eq!(parse_input(&hex("08e001010000000000000000")), Ok(Event::Buttons(0)));
    }

    #[test]
    fn dials() {
        assert_eq!(
            parse_input(&hex("08f101020001000000000000")),
            Ok(Event::Dial { dial: Dial::OuterRing, direction: Direction::Clockwise, steps: 1 })
        );
        assert_eq!(
            parse_input(&hex("08f101010002000000000000")),
            Ok(Event::Dial {
                dial: Dial::Inner,
                direction: Direction::CounterClockwise,
                steps: 1
            })
        );
        // Shorter than any report seen, but it has all that is needed.
        assert_eq!(
            parse_input(&hex("08f10101000100")),
            Ok(Event::Dial { dial: Dial::Inner, direction: Direction::Clockwise, steps: 1 })
        );
    }

    #[test]
    fn rejects_other_reports() {
        assert_eq!(parse_input(&hex("03000000000000")), Err(ParseError::WrongReportId(3)));
        assert_eq!(parse_input(&[8, 0xe0]), Err(ParseError::TooShort));
    }

    #[test]
    fn group_name() {
        let want = hex("18010503011e470065006e006500720061006c002000700072006500730065007400730000000000000000000000000000000000000000000000000000000000");
        assert_eq!(set_group_name(1, "General presets").to_vec(), want);
    }

    #[test]
    fn key_label() {
        let want = hex("180205030100010c4300740072006c002b005a000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000");
        assert_eq!(set_key_label(1, 1, "Ctrl+Z").to_vec(), want);
        let want = hex("18020503060008164e006f002000460075006e006300740069006f006e0000000000000000000000000000000000000000000000000000000000000000000000");
        assert_eq!(set_key_label(6, 8, "No Function").to_vec(), want);
    }

    #[test]
    fn long_names_are_cut() {
        let r = set_key_label(1, 1, &"x".repeat(100));
        assert_eq!(r[7], 0x38);
        assert_eq!(r.len(), FEATURE_LEN);
    }

    #[test]
    fn strings() {
        assert_eq!(parse_string(&hex("0a0348005500490030000000")), Some("HUI0".into()));
        assert_eq!(parse_string(&hex("0a034800")), None);
        assert_eq!(parse_string(&[]), None);
    }

    #[test]
    fn unsafe_indexes_are_not_known() {
        assert!((215..=217).all(|i| !string_index::is_known(i)));
        assert!(string_index::is_known(string_index::MAGIC));
    }

    #[test]
    fn battery() {
        assert_eq!(parse_value(&hex("060364000000")), Some(100));
    }
}
