//! The whole daemon loop against a fake device and output, on simulated time.

use std::{
    io,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use k40_proto::{string_index as index, Event, BIT_PRESET_NEXT};
use k40d::{
    config::{GroupTarget, DEFAULT_CONFIG},
    daemon::{Command, CommandError, Daemon, Outputs},
    engine::{Output, Sink},
    transport::{Connector, PreferredConnector, Transport},
};
use tokio::{
    sync::{mpsc, oneshot, watch, Mutex as AsyncMutex},
    time::{sleep, Instant},
};

const NEXT: u32 = 1 << BIT_PRESET_NEXT;
const CONFIG: &str = r#"
[device]
sleep_minutes = 60
rotation = 1
[[groups]]
name = "One"
keys = [{ label = "a1", action = { key = "a" } }, { label = "a2" }]
[[groups]]
name = "Two"
keys = [{ label = "b1", action = { key = "b" } }]
[[groups]]
name = "Three"
"#;

#[derive(Debug, Clone, PartialEq)]
enum Sent {
    Query(u8),
    Name(u8, String),
    Label(u8, u8, String),
}

#[derive(Default)]
struct DeviceState {
    sent: Vec<(Millis, Sent)>,
    sleep: u8,
    sleep_stuck: bool,
    rotation: u8,
    write_time: Duration,
    battery: u8,
    query_time: Duration,
    failing_writes: u32,
    /// Steps are carried out but never answered.
    silent_steps: bool,
}

/// Milliseconds since the start of the test.
type Millis = u128;

struct FakeDevice {
    kind: &'static str,
    start: Instant,
    state: Arc<Mutex<DeviceState>>,
    events: AsyncMutex<mpsc::Receiver<Event>>,
}

impl FakeDevice {
    async fn write(&self, sent: Sent) -> io::Result<()> {
        let time = self.state.lock().unwrap().write_time;
        sleep(time).await;
        let mut s = self.state.lock().unwrap();
        s.sent.push((self.start.elapsed().as_millis(), sent));
        if s.failing_writes > 0 {
            s.failing_writes -= 1;
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        Ok(())
    }
}

#[async_trait]
impl Transport for FakeDevice {
    fn kind(&self) -> &'static str {
        self.kind
    }
    async fn next_event(&self) -> io::Result<Event> {
        self.events.lock().await.recv().await.ok_or(io::ErrorKind::NotConnected.into())
    }
    async fn set_group_name(&self, group: u8, name: &str) -> io::Result<()> {
        self.write(Sent::Name(group, name.into())).await
    }
    async fn set_key_label(&self, group: u8, key: u8, label: &str) -> io::Result<()> {
        self.write(Sent::Label(group, key, label.into())).await
    }
    async fn query(&self, i: u8) -> io::Result<Vec<u8>> {
        let time = self.state.lock().unwrap().query_time;
        sleep(time).await;
        let (value, silent) = {
            let mut s = self.state.lock().unwrap();
            s.sent.push((self.start.elapsed().as_millis(), Sent::Query(i)));
            const SLEEP: [u8; 3] = [15, 30, 60];
            let at = SLEEP.iter().position(|v| *v == s.sleep).unwrap();
            let value = match i {
                index::FIRMWARE => return Ok(vec![6, 3, b'F', 0, b'W', 0]),
                index::BATTERY => s.battery,
                index::SLEEP_GET => s.sleep,
                index::SLEEP_STEP_UP | index::SLEEP_STEP_DOWN => {
                    if !s.sleep_stuck {
                        s.sleep = SLEEP[if i == index::SLEEP_STEP_UP { at + 1 } else { at - 1 }];
                    }
                    1
                }
                index::ROTATION_GET => s.rotation,
                index::ROTATION_STEP => {
                    s.rotation = s.rotation % 4 + 1;
                    1
                }
                _ => 1,
            };
            let step =
                matches!(i, index::SLEEP_STEP_UP | index::SLEEP_STEP_DOWN | index::ROTATION_STEP);
            (value, s.silent_steps && step)
        };
        if silent {
            sleep(Duration::from_secs(2)).await;
            return Err(io::ErrorKind::TimedOut.into());
        }
        Ok(vec![6, 3, value, 0, 0, 0])
    }
}

/// Hands out devices as the test plugs them in.
struct FakeConnector(AsyncMutex<mpsc::Receiver<Arc<dyn Transport>>>);

#[async_trait]
impl Connector for FakeConnector {
    async fn connect(&self) -> Arc<dyn Transport> {
        match self.0.lock().await.recv().await {
            Some(t) => t,
            None => std::future::pending().await,
        }
    }
}

#[derive(Clone, Default)]
struct Recorder(Arc<Mutex<Vec<Output>>>);

impl Sink for Recorder {
    fn emit(&mut self, output: Output) -> io::Result<()> {
        self.0.lock().unwrap().push(output);
        Ok(())
    }
}

struct Rig {
    start: Instant,
    state: Arc<Mutex<DeviceState>>,
    plug: mpsc::Sender<Arc<dyn Transport>>,
    /// The connector that is not preferred.
    plug_other: mpsc::Sender<Arc<dyn Transport>>,
    events: Option<mpsc::Sender<Event>>,
    commands: mpsc::Sender<Command>,
    outputs: Outputs,
    grab_input: watch::Receiver<bool>,
    /// Stands in for logind.
    in_front: Option<watch::Sender<bool>>,
    recorder: Recorder,
    path: PathBuf,
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.path.parent().unwrap());
    }
}

impl Rig {
    fn new(test: &str, config: &str) -> Self {
        Self::with_session(test, config, true)
    }

    fn with_session(test: &str, config: &str, in_front: bool) -> Self {
        let dir = std::env::temp_dir().join(format!("k40d-{test}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(&path, config).unwrap();
        let recorder = Recorder::default();
        let (daemon, outputs) = Daemon::new(path.clone(), config, recorder.clone());
        let grab_input = daemon.grab_input();
        let (plug, connector) = mpsc::channel(4);
        let (commands, commands_rx) = mpsc::channel(4);
        let (plug_other, other) = mpsc::channel(4);
        let connector = Arc::new(PreferredConnector::new(
            Arc::new(FakeConnector(AsyncMutex::new(connector))),
            Arc::new(FakeConnector(AsyncMutex::new(other))),
        ));
        let in_front = watch::Sender::new(in_front);
        tokio::spawn(daemon.run(connector, commands_rx, in_front.subscribe()));
        let state = DeviceState { sleep: 60, rotation: 1, battery: 80, ..Default::default() };
        Rig {
            start: Instant::now(),
            state: Arc::new(Mutex::new(state)),
            plug,
            plug_other,
            events: None,
            commands,
            outputs,
            grab_input,
            in_front: Some(in_front),
            recorder,
            path,
        }
    }

    async fn connect(&mut self) {
        let (tx, device) = self.device("usb");
        self.events = Some(tx);
        assert!(self.plug.send(device).await.is_ok());
    }

    fn device(&self, kind: &'static str) -> (mpsc::Sender<Event>, Arc<dyn Transport>) {
        let (tx, rx) = mpsc::channel(16);
        let device = FakeDevice {
            kind,
            start: self.start,
            state: self.state.clone(),
            events: AsyncMutex::new(rx),
        };
        (tx, Arc::new(device))
    }

    async fn set_in_front(&self, in_front: bool) {
        self.in_front.as_ref().unwrap().send_replace(in_front);
        sleep(Duration::from_millis(1)).await;
    }

    async fn buttons(&self, mask: u32) {
        self.events.as_ref().unwrap().send(Event::Buttons(mask)).await.unwrap();
        // Lets the other tasks run; simulated time moves by no more than this.
        sleep(Duration::from_millis(1)).await;
    }

    async fn request<T>(
        &self,
        command: impl FnOnce(oneshot::Sender<Result<T, CommandError>>) -> Command,
    ) -> Result<T, CommandError> {
        let (tx, rx) = oneshot::channel();
        assert!(self.commands.send(command(tx)).await.is_ok());
        rx.await.unwrap()
    }

    fn take_sent(&self) -> Vec<(Millis, Sent)> {
        std::mem::take(&mut self.state.lock().unwrap().sent)
    }

    fn take_output(&self) -> Vec<Output> {
        std::mem::take(&mut self.recorder.0.lock().unwrap())
    }
}

fn kinds(sent: &[(Millis, Sent)]) -> Vec<Sent> {
    sent.iter().map(|(_, s)| s.clone()).collect()
}

fn full_refresh(group: u8, name: &str, labels: &[&str]) -> Vec<Sent> {
    let mut all = vec![Sent::Name(group, name.into())];
    all.extend((1..=8).map(|k| {
        Sent::Label(group, k, labels.get(usize::from(k) - 1).copied().unwrap_or("").into())
    }));
    all
}

fn key(code: u16, down: bool) -> Output {
    Output::Key { code, down }
}

async fn settle() {
    sleep(Duration::from_secs(10)).await;
}

#[tokio::test(start_paused = true)]
async fn start_enters_vendor_mode_then_writes_paced_labels() {
    let mut rig = Rig::new("start", CONFIG);
    rig.connect().await;
    settle().await;
    let sent = rig.take_sent();
    let queries = [
        index::FIRMWARE,
        index::MAGIC,
        index::BATTERY,
        index::SLEEP_GET,
        index::ROTATION_GET,
    ];
    let (setup, screen) = sent.split_at(queries.len());
    assert_eq!(kinds(setup), queries.map(Sent::Query));
    assert_eq!(kinds(screen), full_refresh(1, "One", &["a1", "a2"]));
    let gaps: Vec<_> = screen.windows(2).map(|w| w[1].0 - w[0].0).collect();
    assert!(gaps[0] >= 1000 && gaps[1..].iter().all(|g| *g >= 100), "{gaps:?}");

    let status = rig.outputs.status.borrow().clone();
    assert!(status.connected);
    assert_eq!(status.transport, "usb");
    assert_eq!((status.firmware.as_str(), status.battery), ("FW", Some(80)));
    assert_eq!(status.group_names, ["One", "Two", "Three"]);
}

#[tokio::test(start_paused = true)]
async fn keys_act_during_a_slow_refresh() {
    let mut rig = Rig::new("slow", CONFIG);
    rig.state.lock().unwrap().write_time = Duration::from_secs(5);
    rig.connect().await;
    settle().await;
    rig.take_sent();
    // A label write is in progress and takes seconds.
    rig.buttons(1).await;
    assert_eq!(rig.take_output(), [key(30, true)]);
    rig.buttons(0).await;
    assert_eq!(rig.take_output(), [key(30, false)]);
    assert_eq!(rig.take_sent(), []);
}

#[tokio::test(start_paused = true)]
async fn newer_group_switch_supersedes_refresh() {
    let mut rig = Rig::new("supersede", CONFIG);
    rig.connect().await;
    settle().await;
    rig.take_sent();

    rig.buttons(NEXT).await;
    rig.buttons(0).await;
    sleep(Duration::from_millis(1150)).await; // name and two labels of group 2 are out
    rig.buttons(NEXT).await;
    rig.buttons(0).await;
    settle().await;
    let mut want = full_refresh(2, "Two", &["b1"]);
    want.truncate(3);
    want.extend(full_refresh(3, "Three", &[]));
    let sent = rig.take_sent();
    assert_eq!(kinds(&sent), want);
    assert!(sent.windows(2).all(|w| w[1].0 - w[0].0 >= 100), "{sent:?}");
    assert_eq!(rig.outputs.status.borrow().active_group, 3);

    // Wraps to the first group.
    rig.buttons(NEXT).await;
    settle().await;
    assert_eq!(kinds(&rig.take_sent()), full_refresh(1, "One", &["a1", "a2"]));
}

#[tokio::test(start_paused = true)]
async fn failed_label_write_is_retried_a_few_times() {
    let mut rig = Rig::new("retry", CONFIG);
    rig.state.lock().unwrap().failing_writes = 1;
    rig.connect().await;
    settle().await;
    let mut want = vec![Sent::Name(1, "One".into())];
    want.extend(full_refresh(1, "One", &["a1", "a2"]));
    assert_eq!(kinds(&rig.take_sent()[5..]), want);

    rig.state.lock().unwrap().failing_writes = u32::MAX;
    rig.buttons(NEXT).await;
    sleep(Duration::from_secs(60)).await;
    assert_eq!(kinds(&rig.take_sent()), vec![Sent::Name(2, "Two".into()); 3]);
}

#[tokio::test(start_paused = true)]
async fn unplug_releases_keys_and_replug_sets_up_again() {
    let mut rig = Rig::new("replug", CONFIG);
    rig.connect().await;
    settle().await;
    rig.buttons(1).await;
    rig.take_sent();
    rig.take_output();

    rig.events = None;
    sleep(Duration::from_millis(1)).await;
    assert_eq!(rig.take_output(), [key(30, false)]);
    assert!(!rig.outputs.status.borrow().connected);

    rig.connect().await;
    settle().await;
    let sent = kinds(&rig.take_sent());
    assert!(sent.contains(&Sent::Query(index::MAGIC)));
    assert!(sent.ends_with(&full_refresh(1, "One", &["a1", "a2"])));
    assert!(rig.outputs.status.borrow().connected);
}

#[tokio::test(start_paused = true)]
async fn resume_reenters_vendor_mode() {
    let mut rig = Rig::new("resume", CONFIG);
    rig.connect().await;
    settle().await;
    rig.take_sent();
    assert!(rig.commands.send(Command::Resume).await.is_ok());
    settle().await;
    let sent = kinds(&rig.take_sent());
    assert_eq!(sent[1], Sent::Query(index::MAGIC));
    assert!(sent.ends_with(&full_refresh(1, "One", &["a1", "a2"])));
}

#[tokio::test(start_paused = true)]
async fn settings_are_stepped_to_the_wanted_value() {
    let mut rig = Rig::new("settings", CONFIG);
    {
        let mut s = rig.state.lock().unwrap();
        s.sleep = 15;
        s.rotation = 3;
    }
    rig.connect().await;
    settle().await;
    let s = rig.state.lock().unwrap();
    assert_eq!((s.sleep, s.rotation), (60, 1));
    let count = |i| s.sent.iter().filter(|(_, q)| *q == Sent::Query(i)).count();
    assert_eq!(count(index::SLEEP_STEP_UP), 2);
    assert_eq!(count(index::SLEEP_STEP_DOWN), 0);
    assert_eq!(count(index::ROTATION_STEP), 2);
    let status = rig.outputs.status.borrow();
    assert_eq!((status.sleep_minutes, status.rotation), (Some(60), Some(1)));
}

#[tokio::test(start_paused = true)]
async fn settings_are_stepped_even_if_steps_are_not_answered() {
    let mut rig = Rig::new("silent", CONFIG);
    {
        let mut s = rig.state.lock().unwrap();
        s.sleep = 15;
        s.rotation = 2;
        s.silent_steps = true;
    }
    rig.connect().await;
    settle().await;
    let status = rig.outputs.status.borrow().clone();
    assert_eq!((status.sleep_minutes, status.rotation), (Some(60), Some(1)));
    let sent = rig.take_sent();
    let steps = |i| sent.iter().filter(|(_, q)| *q == Sent::Query(i)).count();
    assert_eq!((steps(index::SLEEP_STEP_UP), steps(index::ROTATION_STEP)), (2, 3));
    // Five steps without an answer must not hold up the labels for long.
    let name = sent.iter().find(|(_, s)| matches!(s, Sent::Name(..))).unwrap();
    assert!(name.0 < 3000, "{name:?}");
}

#[tokio::test(start_paused = true)]
async fn unset_settings_are_read_but_left_alone() {
    let mut rig = Rig::new("unset", "[[groups]]\nname = \"One\"\n");
    {
        let mut s = rig.state.lock().unwrap();
        s.sleep = 15;
        s.rotation = 3;
    }
    let settings = |rig: &Rig| {
        let s = rig.outputs.status.borrow();
        (s.sleep_minutes, s.rotation)
    };
    assert_eq!(settings(&rig), (None, None));
    rig.connect().await;
    settle().await;
    assert_eq!(settings(&rig), (Some(15), Some(3)));
    let sent = kinds(&rig.take_sent());
    for step in [index::SLEEP_STEP_UP, index::SLEEP_STEP_DOWN, index::ROTATION_STEP] {
        assert!(!sent.contains(&Sent::Query(step)));
    }

    rig.request(|r| Command::SetConfig(CONFIG.into(), r)).await.unwrap();
    settle().await;
    assert_eq!(settings(&rig), (Some(60), Some(1)));

    rig.events = None;
    settle().await;
    assert_eq!(settings(&rig), (None, None));
}

#[tokio::test(start_paused = true)]
async fn battery_is_polled_rarely_and_announced_on_change() {
    let mut rig = Rig::new("battery", CONFIG);
    rig.connect().await;
    settle().await;
    rig.take_sent();
    rig.outputs.status.mark_unchanged();
    sleep(Duration::from_secs(30 * 60)).await;
    let sent = rig.take_sent();
    assert_eq!(kinds(&sent), vec![Sent::Query(index::BATTERY); 10]);
    assert!(!rig.outputs.status.has_changed().unwrap());

    {
        let mut s = rig.state.lock().unwrap();
        s.battery = 79;
        s.query_time = Duration::from_secs(30);
    }
    // Up to 180 s for the next poll, which is then slow. Keys work all the same.
    for _ in 0..200 {
        rig.buttons(1).await;
        assert_eq!(rig.take_output(), [key(30, true)]);
        rig.buttons(0).await;
        assert_eq!(rig.take_output(), [key(30, false)]);
        sleep(Duration::from_secs(1)).await;
    }
    settle().await;
    settle().await;
    assert!(rig.outputs.status.has_changed().unwrap());
    assert_eq!(rig.outputs.status.borrow().battery, Some(79));
}

#[tokio::test(start_paused = true)]
async fn held_keys_are_released_on_reload_and_shutdown() {
    let mut rig = Rig::new("held", CONFIG);
    rig.connect().await;
    settle().await;
    rig.buttons(1).await;
    assert_eq!(rig.take_output(), [key(30, true)]);
    rig.request(Command::Reload).await.unwrap();
    assert_eq!(rig.take_output(), [key(30, false)]);
    rig.buttons(0).await;
    assert_eq!(rig.take_output(), []);

    rig.buttons(1).await;
    assert_eq!(rig.take_output(), [key(30, true)]);
    // A config that is refused changes nothing.
    rig.request(|r| Command::SetConfig("nonsense".into(), r)).await.unwrap_err();
    assert_eq!(rig.take_output(), []);
    assert!(rig.commands.send(Command::Shutdown).await.is_ok());
    sleep(Duration::from_millis(1)).await;
    assert_eq!(rig.take_output(), [key(30, false)]);
}

#[tokio::test(start_paused = true)]
async fn bluetooth_input_is_grabbed_without_a_connection() {
    let rig = Rig::new("grab", CONFIG);
    assert!(*rig.grab_input.borrow());
    let off = "[bluetooth]\ngrab_input = false\n[[groups]]\nname = \"x\"".to_string();
    rig.request(|r| Command::SetConfig(off, r)).await.unwrap();
    assert!(!*rig.grab_input.borrow());
}

#[tokio::test(start_paused = true)]
async fn stuck_setting_gives_up_and_still_writes_labels() {
    let mut rig = Rig::new("stuck", CONFIG);
    {
        let mut s = rig.state.lock().unwrap();
        s.sleep = 15;
        s.sleep_stuck = true;
    }
    rig.connect().await;
    settle().await;
    let sent = kinds(&rig.take_sent());
    let steps = sent.iter().filter(|s| **s == Sent::Query(index::SLEEP_STEP_UP)).count();
    assert_eq!(steps, 6);
    assert!(sent.ends_with(&full_refresh(1, "One", &["a1", "a2"])));
}

#[tokio::test(start_paused = true)]
async fn config_commands() {
    let mut rig = Rig::new("config", CONFIG);
    rig.connect().await;
    settle().await;
    rig.take_sent();

    let e = rig.request(|r| Command::SetConfig("[[groups]]".into(), r)).await.unwrap_err();
    assert!(e.to_string().contains("name"), "{e}");
    assert_eq!(rig.request(Command::GetConfig).await.unwrap(), CONFIG);

    rig.request(|r| Command::SwitchGroup(GroupTarget::Index(2), r)).await.unwrap();
    rig.request(|r| Command::SwitchGroup(GroupTarget::Index(3), r)).await.unwrap_err();
    let new = "[[groups]]\nname = \"New\"\n";
    rig.request(|r| Command::SetConfig(new.into(), r)).await.unwrap();
    assert_eq!(std::fs::read_to_string(&rig.path).unwrap(), new);
    settle().await;
    assert!(kinds(&rig.take_sent()).ends_with(&full_refresh(1, "New", &[])));

    std::fs::write(&rig.path, "nonsense").unwrap();
    rig.request(Command::Reload).await.unwrap_err();
    assert!(!rig.outputs.status.borrow().config_error.is_empty());
    assert_eq!(rig.outputs.status.borrow().group_names, ["New"]);

    std::fs::remove_file(&rig.path).unwrap();
    rig.request(Command::Reload).await.unwrap();
    assert_eq!(std::fs::read_to_string(&rig.path).unwrap(), DEFAULT_CONFIG);
    assert_eq!(rig.outputs.status.borrow().config_error, "");
}

#[tokio::test(start_paused = true)]
async fn invalid_config_at_start_falls_back_to_defaults() {
    let rig = Rig::new("invalid", "nonsense");
    let status = rig.outputs.status.borrow().clone();
    assert!(!status.config_error.is_empty());
    assert_eq!(status.group_names, ["General presets", "Photoshop1", "Photoshop2"]);
}

#[tokio::test(start_paused = true)]
async fn usb_takes_over_from_bluetooth_and_back() {
    let mut rig = Rig::new("switch", CONFIG);
    let (bluetooth, device) = rig.device("bluetooth");
    assert!(rig.plug_other.send(device).await.is_ok());
    settle().await;
    assert_eq!(rig.outputs.status.borrow().transport, "bluetooth");
    assert!(kinds(&rig.take_sent()).ends_with(&full_refresh(1, "One", &["a1", "a2"])));
    bluetooth.send(Event::Buttons(1)).await.unwrap();
    sleep(Duration::from_millis(1)).await;
    assert_eq!(rig.take_output(), [key(30, true)]);

    rig.connect().await;
    settle().await;
    assert_eq!(rig.outputs.status.borrow().transport, "usb");
    assert_eq!(rig.take_output(), [key(30, false)]);
    assert!(kinds(&rig.take_sent()).ends_with(&full_refresh(1, "One", &["a1", "a2"])));
    assert!(bluetooth.is_closed());

    // Still paired, but used only once the cable is gone.
    let (_bluetooth, device) = rig.device("bluetooth");
    assert!(rig.plug_other.send(device).await.is_ok());
    settle().await;
    assert_eq!(rig.outputs.status.borrow().transport, "usb");
    rig.events = None;
    settle().await;
    assert_eq!(rig.outputs.status.borrow().transport, "bluetooth");
}

#[tokio::test(start_paused = true)]
async fn everything_is_let_go_of_while_another_session_is_in_front() {
    let config = CONFIG.replace(
        r#"{ label = "a2" }"#,
        r#"{ label = "a2", action = { macro = ["b", 500, "b"] } }"#,
    );
    let mut rig = Rig::new("session", &config);
    rig.connect().await;
    settle().await;
    rig.buttons(1).await;
    rig.buttons(1 | 2).await;
    assert_eq!(rig.take_output(), [key(30, true), key(48, true), key(48, false)]);
    rig.take_sent();

    rig.set_in_front(false).await;
    assert_eq!(rig.take_output(), [key(30, false)]);
    assert!(rig.events.as_ref().unwrap().is_closed(), "the connection is still open");
    assert!(!*rig.grab_input.borrow());
    assert!(!rig.outputs.status.borrow().connected);

    // A device that turns up now is left for the other user, and nothing is typed or written.
    rig.connect().await;
    rig.request(Command::Reload).await.unwrap();
    rig.request(|r| Command::SwitchGroup(GroupTarget::Next, r)).await.unwrap();
    assert!(rig.commands.send(Command::Resume).await.is_ok());
    settle().await;
    assert!(!*rig.grab_input.borrow(), "a reload must not bring the grab back");
    assert!(!rig.outputs.status.borrow().connected);
    assert_eq!((rig.take_output(), rig.take_sent()), (vec![], vec![]));

    rig.set_in_front(true).await;
    assert!(*rig.grab_input.borrow());
    settle().await;
    assert!(rig.outputs.status.borrow().connected);
    assert!(kinds(&rig.take_sent()).ends_with(&full_refresh(2, "Two", &["b1"])));
    rig.buttons(1).await;
    assert_eq!(rig.take_output(), [key(48, true)]);
}

#[tokio::test(start_paused = true)]
async fn started_in_the_background() {
    let mut rig = Rig::with_session("background", CONFIG, false);
    rig.connect().await;
    settle().await;
    assert!(!*rig.grab_input.borrow());
    assert_eq!(rig.take_sent(), []);
    rig.set_in_front(true).await;
    settle().await;
    assert!(rig.outputs.status.borrow().connected);
}

#[tokio::test(start_paused = true)]
async fn works_without_session_tracking() {
    let mut rig = Rig::new("untracked", CONFIG);
    rig.in_front = None;
    rig.connect().await;
    settle().await;
    rig.buttons(1).await;
    assert_eq!(rig.take_output(), [key(30, true)]);
}

#[tokio::test(start_paused = true)]
async fn connection_waiting_to_take_over_is_closed_by_reset() {
    let rig = Rig::new("waiting", CONFIG);
    let (plug, preferred) = mpsc::channel(1);
    let (plug_other, other) = mpsc::channel(1);
    let connector = PreferredConnector::new(
        Arc::new(FakeConnector(AsyncMutex::new(preferred))),
        Arc::new(FakeConnector(AsyncMutex::new(other))),
    );
    let (_bluetooth, device) = rig.device("bluetooth");
    assert!(plug_other.send(device).await.is_ok());
    let in_use = connector.connect().await;
    let (usb, device) = rig.device("usb");
    assert!(plug.send(device).await.is_ok());
    settle().await;
    drop(in_use);
    assert!(!usb.is_closed());
    connector.reset();
    assert!(usb.is_closed());
}
