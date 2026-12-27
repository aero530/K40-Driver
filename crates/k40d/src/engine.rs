//! Turns device events into output events. Synchronous and free of I/O and clocks: the caller
//! passes the time in and asks when to call [`Engine::poll`] next.

use std::{
    collections::{HashMap, VecDeque},
    io,
    time::{Duration, Instant},
};

use k40_proto::{Dial, Direction, Event, BIT_PRESET_NEXT, BIT_PRESET_PREVIOUS, KEY_COUNT};

use crate::config::{Action, Axis, Config, GroupTarget, MacroStep};

/// Pause after each macro step, so applications see distinct key presses.
const MACRO_GAP: Duration = Duration::from_millis(10);
/// Macro steps that may wait at once. Spinning a dial bound to a slow macro would otherwise
/// queue up output for minutes.
const MACRO_QUEUE_LIMIT: usize = 256;
/// Most times a dial action is repeated for one event, whatever step count the device claims.
pub const MAX_DIAL_STEPS: u16 = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Output {
    /// A key or mouse button, by Linux input code.
    Key { code: u16, down: bool },
    /// Wheel detents; positive is up or right.
    Scroll { axis: Axis, amount: i32 },
}

/// Where output events go: uinput, or a recorder in tests.
pub trait Sink: Send {
    fn emit(&mut self, output: Output) -> io::Result<()>;
}

pub struct Engine<S> {
    sink: S,
    config: Config,
    active: usize,
    mask: u32,
    /// What each pressed button holds down. Kept per button so that a release undoes the
    /// matching press even if the group or config changed in between.
    held: HashMap<u32, Vec<u16>>,
    /// How many holders each output code has: two keys may both hold Ctrl.
    down: HashMap<u16, u32>,
    macro_steps: VecDeque<MacroStep>,
    macro_due: Option<Instant>,
}

impl<S: Sink> Engine<S> {
    pub fn new(config: Config, sink: S) -> Self {
        Engine {
            sink,
            config,
            active: 0,
            mask: 0,
            held: HashMap::new(),
            down: HashMap::new(),
            macro_steps: VecDeque::new(),
            macro_due: None,
        }
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Zero-based index of the active group.
    pub fn active(&self) -> usize {
        self.active
    }

    /// Swap the config. Everything held is let go of and waiting macro steps are dropped. The buttons still count as pressed, so
    /// they do nothing under the new config until pressed again.
    pub fn set_config(&mut self, config: Config) {
        self.stop_output();
        self.active = self.active.min(config.groups.len() - 1);
        self.config = config;
    }

    /// Returns whether the active group changed.
    pub fn switch_group(&mut self, target: GroupTarget) -> bool {
        let count = self.config.groups.len();
        let new = match target {
            GroupTarget::Next => (self.active + 1) % count,
            GroupTarget::Previous => (self.active + count - 1) % count,
            GroupTarget::Index(i) if i < count => i,
            GroupTarget::Index(_) => self.active,
        };
        std::mem::replace(&mut self.active, new) != new
    }

    /// Process one device event. Returns whether the active group changed.
    pub fn handle(&mut self, event: Event, now: Instant) -> bool {
        match event {
            Event::Buttons(mask) => {
                let before = std::mem::replace(&mut self.mask, mask);
                for bit in bits(before & !mask) {
                    self.release_button(bit);
                }
                let mut changed = false;
                for bit in bits(mask & !before) {
                    changed |= self.press_button(bit, now);
                }
                changed
            }
            Event::Dial { dial, direction, steps } => {
                let group = &self.config.groups[self.active];
                let action = match (dial, direction) {
                    (Dial::OuterRing, Direction::Clockwise) => &group.outer_cw,
                    (Dial::OuterRing, Direction::CounterClockwise) => &group.outer_ccw,
                    (Dial::Inner, Direction::Clockwise) => &group.inner_cw,
                    (Dial::Inner, Direction::CounterClockwise) => &group.inner_ccw,
                };
                // Taken once: if it switches the group, the remaining steps still belong to it.
                let action = action.clone();
                let before = self.active;
                for _ in 0..steps.clamp(1, MAX_DIAL_STEPS) {
                    match &action {
                        Action::Hold(codes) => self.tap(codes),
                        other => {
                            self.trigger(other.clone(), now);
                        }
                    }
                }
                self.active != before
            }
        }
    }

    fn press_button(&mut self, bit: u32, now: Instant) -> bool {
        let action = match bit {
            BIT_PRESET_PREVIOUS => &self.config.preset_previous,
            BIT_PRESET_NEXT => &self.config.preset_next,
            _ if (bit as usize) < KEY_COUNT => {
                &self.config.groups[self.active].keys[bit as usize].action
            }
            _ => {
                log::debug!("ignoring unknown button bit {bit}");
                return false;
            }
        };
        match action.clone() {
            Action::Hold(codes) => {
                self.press(&codes);
                self.held.insert(bit, codes);
                false
            }
            other => self.trigger(other, now),
        }
    }

    fn release_button(&mut self, bit: u32) {
        if let Some(codes) = self.held.remove(&bit) {
            self.release(&codes);
        }
    }

    /// Run an action that happens once, regardless of how long a key is held.
    fn trigger(&mut self, action: Action, now: Instant) -> bool {
        match action {
            Action::None | Action::Hold(_) => false,
            Action::Scroll { axis, amount, with } => {
                self.press(&with);
                self.emit(Output::Scroll { axis, amount });
                self.release(&with);
                false
            }
            Action::Macro(steps) => {
                if self.macro_steps.len() + steps.len() > MACRO_QUEUE_LIMIT
                    && !self.macro_steps.is_empty()
                {
                    log::warn!("too many macros waiting, dropping one");
                    return false;
                }
                self.macro_steps.extend(steps);
                self.macro_due.get_or_insert(now);
                self.poll(now);
                false
            }
            Action::Group(target) => self.switch_group(target),
        }
    }

    /// When [`poll`](Self::poll) needs to run next, if a macro is in progress.
    pub fn deadline(&self) -> Option<Instant> {
        self.macro_due
    }

    /// Run macro steps that are due.
    pub fn poll(&mut self, now: Instant) {
        while self.macro_due.is_some_and(|due| due <= now) {
            self.macro_due = match self.macro_steps.pop_front() {
                None => None,
                Some(MacroStep::Tap(codes)) => {
                    self.tap(&codes);
                    Some(now + MACRO_GAP)
                }
                Some(MacroStep::DelayMs(ms)) => Some(now + Duration::from_millis(ms.into())),
            };
        }
    }

    /// Let go of everything and forget waiting macro steps, for when key-up events can no
    /// longer be expected.
    pub fn release_all(&mut self) {
        self.mask = 0;
        self.stop_output();
    }

    fn stop_output(&mut self) {
        self.macro_steps.clear();
        self.macro_due = None;
        for bit in 0..u32::BITS {
            self.release_button(bit);
        }
    }

    fn tap(&mut self, codes: &[u16]) {
        self.press(codes);
        self.release(codes);
    }

    fn press(&mut self, codes: &[u16]) {
        for &code in codes {
            let count = self.down.entry(code).or_default();
            *count += 1;
            if *count == 1 {
                self.emit(Output::Key { code, down: true });
            }
        }
    }

    fn release(&mut self, codes: &[u16]) {
        for &code in codes.iter().rev() {
            let Some(count) = self.down.get_mut(&code) else { continue };
            *count -= 1;
            if *count == 0 {
                self.down.remove(&code);
                self.emit(Output::Key { code, down: false });
            }
        }
    }

    fn emit(&mut self, output: Output) {
        if let Err(e) = self.sink.emit(output) {
            log::error!("cannot send {output:?}: {e}");
        }
    }
}

fn bits(mask: u32) -> impl Iterator<Item = u32> {
    (0..u32::BITS).filter(move |b| mask >> b & 1 == 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Recorder(Vec<Output>);

    impl Sink for Recorder {
        fn emit(&mut self, output: Output) -> io::Result<()> {
            self.0.push(output);
            Ok(())
        }
    }

    const CTRL: u16 = 29;
    const SHIFT: u16 = 42;
    const Z: u16 = 44;
    const C: u16 = 46;

    fn engine() -> Engine<Recorder> {
        let config = Config::parse(
            r#"
            [[groups]]
            name = "One"
            keys = [
                { action = { key = "ctrl+shift+z" } },
                { action = { key = "ctrl+c" } },
                { action = { macro = ["ctrl+c", 50, "z"] } },
                { action = { group = 3 } },
                { action = { scroll = "right", amount = 2 } },
                { action = { mouse = "left" } },
                { action = { scroll = "up", with = "ctrl+shift" } },
            ]
            [groups.dials]
            outer_cw = { scroll = "down" }
            outer_ccw = { scroll = "up" }
            inner_cw = { key = "ctrl+c" }
            inner_ccw = { group = "previous" }
            [[groups]]
            name = "Two"
            keys = [{ action = { key = "c" } }]
            [[groups]]
            name = "Three"
            "#,
        )
        .unwrap();
        Engine::new(config, Recorder::default())
    }

    fn down(code: u16) -> Output {
        Output::Key { code, down: true }
    }

    fn up(code: u16) -> Output {
        Output::Key { code, down: false }
    }

    fn key(n: u32) -> u32 {
        1 << (n - 1)
    }

    impl Engine<Recorder> {
        fn buttons(&mut self, mask: u32) -> bool {
            self.handle(Event::Buttons(mask), Instant::now())
        }
        fn turn(&mut self, dial: Dial, direction: Direction) -> bool {
            self.turn_by(dial, direction, 1)
        }
        fn turn_by(&mut self, dial: Dial, direction: Direction, steps: u16) -> bool {
            self.handle(Event::Dial { dial, direction, steps }, Instant::now())
        }
        fn take(&mut self) -> Vec<Output> {
            std::mem::take(&mut self.sink.0)
        }
    }

    #[test]
    fn combo_is_held_until_key_up() {
        let mut e = engine();
        e.buttons(key(1));
        assert_eq!(e.take(), [down(CTRL), down(SHIFT), down(Z)]);
        e.buttons(key(1));
        assert_eq!(e.take(), []);
        e.buttons(0);
        assert_eq!(e.take(), [up(Z), up(SHIFT), up(CTRL)]);
    }

    #[test]
    fn shared_modifier_stays_down_until_last_release() {
        let mut e = engine();
        e.buttons(key(1));
        e.take();
        e.buttons(key(1) | key(2));
        assert_eq!(e.take(), [down(C)]);
        e.buttons(key(2));
        assert_eq!(e.take(), [up(Z), up(SHIFT)]);
        e.buttons(0);
        assert_eq!(e.take(), [up(C), up(CTRL)]);
    }

    #[test]
    fn release_matches_press_after_group_switch() {
        let mut e = engine();
        e.buttons(key(1));
        e.take();
        assert!(e.buttons(key(1) | 1 << BIT_PRESET_NEXT));
        assert_eq!(e.active(), 1);
        e.buttons(0);
        assert_eq!(e.take(), [up(Z), up(SHIFT), up(CTRL)]);
    }

    #[test]
    fn new_config_lets_go_of_held_keys() {
        let mut e = engine();
        e.switch_group(GroupTarget::Index(1));
        e.switch_group(GroupTarget::Index(0));
        e.buttons(key(1));
        e.take();
        let new = "[[groups]]\nname = \"x\"\nkeys = [{ action = { key = \"c\" } }, { action = { key = \"z\" } }]";
        e.set_config(Config::parse(new).unwrap());
        assert_eq!(e.active(), 0);
        assert_eq!(e.take(), [up(Z), up(SHIFT), up(CTRL)]);
        // Key 1 is still down, which must not count as a new press.
        e.buttons(key(1) | key(2));
        assert_eq!(e.take(), [down(Z)]);
        e.buttons(0);
        assert_eq!(e.take(), [up(Z)]);
        e.buttons(key(1));
        assert_eq!(e.take(), [down(C)]);
    }

    #[test]
    fn preset_buttons_wrap() {
        let mut e = engine();
        let mut press = |bit: u32| {
            assert!(e.buttons(1 << bit));
            assert!(!e.buttons(0));
            e.active()
        };
        assert_eq!(press(BIT_PRESET_PREVIOUS), 2);
        assert_eq!(press(BIT_PRESET_NEXT), 0);
        assert_eq!(press(BIT_PRESET_NEXT), 1);
        assert_eq!(e.take(), []);
    }

    #[test]
    fn keys_follow_the_active_group() {
        let mut e = engine();
        e.switch_group(GroupTarget::Index(1));
        e.buttons(key(1));
        assert_eq!(e.take(), [down(C)]);
    }

    #[test]
    fn group_actions_on_key_and_dial() {
        let mut e = engine();
        assert!(e.buttons(key(4)));
        assert_eq!(e.active(), 2);
        e.switch_group(GroupTarget::Index(0));
        assert!(e.turn(Dial::Inner, Direction::CounterClockwise));
        assert_eq!(e.active(), 2);
        assert!(!e.switch_group(GroupTarget::Index(2)), "already active");
        assert!(!e.switch_group(GroupTarget::Index(9)), "out of range");
    }

    #[test]
    fn dials() {
        let mut e = engine();
        e.turn(Dial::OuterRing, Direction::Clockwise);
        e.turn(Dial::OuterRing, Direction::CounterClockwise);
        let scroll = |amount| Output::Scroll { axis: Axis::Vertical, amount };
        assert_eq!(e.take(), [scroll(-1), scroll(1)]);
        e.turn(Dial::Inner, Direction::Clockwise);
        assert_eq!(e.take(), [down(CTRL), down(C), up(C), up(CTRL)]);
    }

    #[test]
    fn dial_action_is_repeated_for_each_step() {
        let mut e = engine();
        let scroll = Output::Scroll { axis: Axis::Vertical, amount: -1 };
        e.turn_by(Dial::OuterRing, Direction::Clockwise, 3);
        assert_eq!(e.take(), [scroll; 3]);
        e.turn_by(Dial::OuterRing, Direction::Clockwise, u16::MAX);
        assert_eq!(e.take(), [scroll; MAX_DIAL_STEPS as usize]);
        e.turn_by(Dial::Inner, Direction::Clockwise, 2);
        assert_eq!(e.take(), [down(CTRL), down(C), up(C), up(CTRL)].repeat(2));

        // Two groups back from the first of three.
        assert!(e.turn_by(Dial::Inner, Direction::CounterClockwise, 1));
        assert_eq!(e.active(), 2);
        e.switch_group(GroupTarget::Index(0));
        assert!(e.turn_by(Dial::Inner, Direction::CounterClockwise, 2));
        assert_eq!(e.active(), 1);
        e.switch_group(GroupTarget::Index(0));
        assert!(!e.turn_by(Dial::Inner, Direction::CounterClockwise, 3), "once around");
    }

    #[test]
    fn scroll_and_mouse_keys() {
        let mut e = engine();
        e.buttons(key(5) | key(6));
        e.buttons(0);
        assert_eq!(
            e.take(),
            [Output::Scroll { axis: Axis::Horizontal, amount: 2 }, down(0x110), up(0x110)]
        );
    }

    #[test]
    fn scroll_with_keys_held() {
        let mut e = engine();
        let scroll = Output::Scroll { axis: Axis::Vertical, amount: 1 };
        e.buttons(key(7));
        e.buttons(0);
        assert_eq!(e.take(), [down(29), down(42), scroll, up(42), up(29)]);
        // A key that already holds Ctrl keeps it.
        e.buttons(key(2));
        e.buttons(key(2) | key(7));
        assert_eq!(e.take(), [down(29), down(46), down(42), scroll, up(42)]);
    }

    #[test]
    fn macro_waits_without_blocking() {
        let mut e = engine();
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        e.handle(Event::Buttons(key(3)), t0);
        assert_eq!(e.take(), [down(CTRL), down(C), up(C), up(CTRL)]);
        assert_eq!(e.deadline(), Some(t0 + ms(10)));
        e.poll(t0 + ms(10));
        assert_eq!(e.deadline(), Some(t0 + ms(60)));
        // Another key works while the macro waits.
        e.handle(Event::Buttons(key(3) | key(6)), t0 + ms(20));
        assert_eq!(e.take(), [down(0x110)]);
        e.poll(t0 + ms(59));
        assert_eq!(e.take(), []);
        e.poll(t0 + ms(60));
        assert_eq!(e.take(), [down(Z), up(Z)]);
        e.poll(t0 + ms(70));
        assert_eq!(e.deadline(), None);
    }

    #[test]
    fn waiting_macro_steps_are_dropped() {
        let later = Duration::from_secs(60);
        for stop in [
            Engine::release_all,
            |e: &mut Engine<Recorder>| e.set_config(engine().config),
        ] {
            let mut e = engine();
            let t0 = Instant::now();
            e.handle(Event::Buttons(key(3)), t0);
            e.take();
            stop(&mut e);
            assert_eq!(e.deadline(), None);
            e.poll(t0 + later);
            assert_eq!(e.take(), []);
            // The next macro runs from its start.
            e.handle(Event::Buttons(0), t0 + later);
            e.handle(Event::Buttons(key(3)), t0 + later);
            assert_eq!(e.take(), [down(CTRL), down(C), up(C), up(CTRL)]);
            e.poll(t0 + later + Duration::from_millis(10));
            e.poll(t0 + later + Duration::from_millis(60));
            assert_eq!(e.take(), [down(Z), up(Z)]);
        }
    }

    #[test]
    fn macro_queue_is_bounded() {
        let mut e = engine();
        let t0 = Instant::now();
        for _ in 0..1000 {
            e.handle(Event::Buttons(key(3)), t0);
            e.handle(Event::Buttons(0), t0);
        }
        assert!(e.macro_steps.len() <= MACRO_QUEUE_LIMIT);
    }

    #[test]
    fn release_all_lets_go_and_accepts_new_presses() {
        let mut e = engine();
        e.buttons(key(2));
        e.take();
        e.release_all();
        assert_eq!(e.take(), [up(C), up(CTRL)]);
        e.buttons(key(2));
        assert_eq!(e.take(), [down(CTRL), down(C)]);
    }

    #[test]
    fn unknown_bits_are_ignored() {
        let mut e = engine();
        assert!(!e.buttons(1 << 9 | 1 << 20));
        assert_eq!(e.take(), []);
    }
}
