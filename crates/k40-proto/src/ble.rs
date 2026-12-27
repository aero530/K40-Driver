//! Framing of the vendor GATT service used over Bluetooth.

use crate::{parse_input, string_index, Event, ParseError, REPORT_ID_INPUT};

/// The vendor service.
pub const SERVICE_UUID: &str = "0000ffe0-0000-1000-8000-00805f9b34fb";
/// Notifies input events, see [`parse_notification`].
pub const INPUT_UUID: &str = "0000ffe1-0000-1000-8000-00805f9b34fb";
/// Takes queries and the 64-byte label packets, and notifies query replies.
pub const COMMAND_UUID: &str = "0000ffe2-0000-1000-8000-00805f9b34fb";

const INPUT_HEADER: [u8; 2] = [0x55, 0x54];
/// A USB input report without its report ID.
const INPUT_PAYLOAD: usize = 11;

/// Parse an input notification: header, payload, low byte of the payload's sum.
pub fn parse_notification(frame: &[u8]) -> Result<Event, ParseError> {
    let Some([payload @ .., found]) = frame.strip_prefix(&INPUT_HEADER) else {
        return Err(ParseError::BadFrame);
    };
    if payload.len() != INPUT_PAYLOAD {
        return Err(ParseError::BadFrame);
    }
    let expected = payload.iter().fold(0u8, |sum, b| sum.wrapping_add(*b));
    if *found != expected {
        return Err(ParseError::BadChecksum { expected, found: *found });
    }
    let mut report = [REPORT_ID_INPUT; 1 + INPUT_PAYLOAD];
    report[1..].copy_from_slice(payload);
    parse_input(&report)
}

/// The packet asking for one of [`string_index`].
pub fn query(index: u8) -> [u8; 8] {
    [0xcd, index, 0, 0, 0, 0, 0, 0]
}

/// Parse a reply to [`query`] into the index it answers and the string descriptor that the
/// same query returns on USB.
pub fn parse_reply(frame: &[u8]) -> Option<(u8, Vec<u8>)> {
    let [len, index, ..] = *frame else { return None };
    let payload = frame.get(2..usize::from(len))?;
    let payload = if index == string_index::FIRMWARE {
        // ASCII here, UTF-16 in a descriptor.
        payload.iter().take_while(|b| **b != 0).flat_map(|b| [*b, 0]).collect()
    } else {
        payload.to_vec()
    };
    Some((index, descriptor(&payload)?))
}

/// The descriptor of a settings reply with this value, as understood by
/// [`crate::parse_value`].
pub fn value_descriptor(value: u8) -> Vec<u8> {
    vec![6, 3, value, 0, 0, 0]
}

fn descriptor(payload: &[u8]) -> Option<Vec<u8>> {
    let mut all = vec![u8::try_from(payload.len() + 2).ok()?, 0x03];
    all.extend_from_slice(payload);
    Some(all)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{parse_string, parse_value, tests::hex, Dial, Direction};

    #[test]
    fn input() {
        assert_eq!(parse_notification(&hex("5554e001010100000000000000e3")), Ok(Event::Buttons(1)));
        assert_eq!(
            parse_notification(&hex("5554e001010010000000000000f2")),
            Ok(Event::Buttons(0x1000))
        );
        assert_eq!(
            parse_notification(&hex("5554f101010001010000000000f5")),
            Ok(Event::Dial { dial: Dial::Inner, direction: Direction::Clockwise, steps: 1 })
        );
        // The delta is negative and the sum overflows a byte.
        assert_eq!(
            parse_notification(&hex("5554f101020002ffff00000000f4")),
            Ok(Event::Dial {
                dial: Dial::OuterRing,
                direction: Direction::CounterClockwise,
                steps: 1
            })
        );
    }

    // Constructed: no report with more than one step has been recorded.
    #[test]
    fn dial_steps() {
        for (frame, direction, steps) in [
            ("5554f101010001030000000000f7", Direction::Clockwise, 3),
            ("5554f101010002fdff00000000f1", Direction::CounterClockwise, 3),
            ("5554f10101000200800000000075", Direction::CounterClockwise, 0x8000),
        ] {
            assert_eq!(
                parse_notification(&hex(frame)),
                Ok(Event::Dial { dial: Dial::Inner, direction, steps })
            );
        }
    }

    #[test]
    fn damaged_input_is_rejected() {
        assert_eq!(
            parse_notification(&hex("5554e001010100000000000000")),
            Err(ParseError::BadFrame)
        );
        assert_eq!(parse_notification(&hex("5454e001010100000000000000e3")), Err(ParseError::BadFrame));
        assert_eq!(parse_notification(&[0x55]), Err(ParseError::BadFrame));
        assert_eq!(parse_notification(&[]), Err(ParseError::BadFrame));
        assert_eq!(
            parse_notification(&hex("5554e001010300000000000000e3")),
            Err(ParseError::BadChecksum { expected: 0xe5, found: 0xe3 })
        );
    }

    #[test]
    fn queries() {
        assert_eq!(query(string_index::SLEEP_GET).to_vec(), hex("cddc000000000000"));
    }

    // Replies recorded from the device.
    #[test]
    fn replies() {
        let (index, d) = parse_reply(&hex("06dc0f000000")).unwrap();
        assert_eq!((index, parse_value(&d)), (string_index::SLEEP_GET, Some(15)));
        assert_eq!(d, hex("06030f000000"));
        let (index, d) = parse_reply(&hex("06de01000000")).unwrap();
        assert_eq!((index, parse_value(&d)), (string_index::ROTATION_GET, Some(1)));
        let (index, d) = parse_reply(&hex("14c801000001000000000000000e008040003210")).unwrap();
        assert_eq!(index, string_index::MAGIC);
        assert_eq!(d, hex("140301000001000000000000000e008040003210"));
        let (index, d) = parse_reply(&hex("13c94855494f4e5f543232315f323530383031")).unwrap();
        assert_eq!(index, string_index::FIRMWARE);
        assert_eq!(parse_string(&d).as_deref(), Some("HUION_T221_250801"));
    }

    #[test]
    fn damaged_replies_are_rejected() {
        for frame in ["", "06", "06dc0f", "00dc0f000000", "01dc"] {
            assert_eq!(parse_reply(&hex(frame)), None, "{frame}");
        }
        // Anything after the stated length is not part of the reply.
        assert_eq!(parse_reply(&hex("03dc0fffff")), Some((0xdc, vec![3, 3, 0x0f])));
    }

    #[test]
    fn values() {
        assert_eq!(parse_value(&value_descriptor(42)), Some(42));
    }
}
