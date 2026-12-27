//! Output through a virtual keyboard and mouse.

use std::io;

use evdev::{
    uinput::VirtualDevice, AttributeSet, BusType, EventType, InputEvent, InputId, KeyCode, RelativeAxisCode,
};

use crate::{
    config::Axis,
    engine::{Output, Sink},
    keys,
};

/// High-resolution wheel units per detent.
const HI_RES: i32 = 120;

pub struct UinputSink(VirtualDevice);

impl UinputSink {
    /// Keyboard and mouse are one device because the order of events from two devices is not
    /// guaranteed, which would break Ctrl+scroll.
    pub fn new() -> io::Result<Self> {
        let codes = (1..=keys::MAX_KEY).chain(keys::BTN_LEFT..=keys::BTN_TASK);
        let keys: AttributeSet<KeyCode> = codes.map(KeyCode::new).collect();
        // The pointer never moves, but without X and Y udev does not classify this as a mouse
        // and libinput drops the wheel.
        let axes: AttributeSet<RelativeAxisCode> = [
            RelativeAxisCode::REL_X,
            RelativeAxisCode::REL_Y,
            RelativeAxisCode::REL_WHEEL,
            RelativeAxisCode::REL_HWHEEL,
            RelativeAxisCode::REL_WHEEL_HI_RES,
            RelativeAxisCode::REL_HWHEEL_HI_RES,
        ]
        .into_iter()
        .collect();
        let device = VirtualDevice::builder()?
            .name("K40 virtual input")
            .input_id(InputId::new(BusType::BUS_VIRTUAL, 0, 0, 1))
            .with_keys(&keys)?
            .with_relative_axes(&axes)?
            .build()?;
        Ok(UinputSink(device))
    }
}

impl Sink for UinputSink {
    // Each call ends in a SYN, so a press and its release never share a frame.
    fn emit(&mut self, output: Output) -> io::Result<()> {
        let relative =
            |axis: RelativeAxisCode, n| InputEvent::new(EventType::RELATIVE.0, axis.0, n);
        match output {
            Output::Key { code, down } => {
                self.0.emit(&[InputEvent::new(EventType::KEY.0, code, i32::from(down))])
            }
            Output::Scroll { axis, amount } => {
                let (wheel, hi_res) = match axis {
                    Axis::Vertical => {
                        (RelativeAxisCode::REL_WHEEL, RelativeAxisCode::REL_WHEEL_HI_RES)
                    }
                    Axis::Horizontal => {
                        (RelativeAxisCode::REL_HWHEEL, RelativeAxisCode::REL_HWHEEL_HI_RES)
                    }
                };
                self.0.emit(&[relative(wheel, amount), relative(hi_res, amount * HI_RES)])
            }
        }
    }
}
