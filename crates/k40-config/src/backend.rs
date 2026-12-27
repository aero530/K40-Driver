//! The QML singleton `Backend`: strings in, strings out. The logic is in [`crate::session`].

use std::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
use serde_json::json;
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};

use crate::{
    client::{self, Event, Request},
    gui,
    session::{self, Session},
    shortcut::{Recorded, Recorder},
};

#[cxx_qt::bridge]
pub mod ffi {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;

        include!("screenshot.h");
        type QQuickWindow;
        /// `window` must be null or point to a live window.
        #[allow(clippy::missing_safety_doc)]
        #[cxx_name = "saveScreenshot"]
        unsafe fn save_window(window: *mut QQuickWindow, path: &QString) -> bool;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        /// JSON, see `Session::view`.
        #[qproperty(QString, view)]
        /// JSON, see `session::choices`.
        #[qproperty(QString, choices)]
        /// JSON, see `gui::Debug`.
        #[qproperty(QString, debug)]
        type Backend = super::BackendRust;

        /// Connect to the daemon. Call once.
        #[qinvokable]
        fn start(self: Pin<&mut Self>);

        /// Carry out a JSON command, see `session::Command`.
        #[qinvokable]
        fn send(self: Pin<&mut Self>, command: &QString);

        #[qinvokable]
        fn record_start(self: Pin<&mut Self>);

        /// Feed the recorder; returns `{"text": "ctrl+z", "done": true}`.
        #[qinvokable]
        fn record_key(self: Pin<&mut Self>, scan_code: u32, pressed: bool) -> QString;

        /// Save a picture of `window`.
        #[qinvokable]
        unsafe fn save_screenshot(&self, window: *mut QQuickWindow, path: &QString) -> bool;

        #[qsignal]
        fn button(self: Pin<&mut Self>, control: QString, pressed: bool);

        #[qsignal]
        fn dial(self: Pin<&mut Self>, dial: QString, direction: QString);

        /// The config was saved and is in use.
        #[qsignal]
        fn applied(self: Pin<&mut Self>);
    }

    impl cxx_qt::Threading for Backend {}
}

pub struct BackendRust {
    view: QString,
    choices: QString,
    debug: QString,
    session: Session,
    recorder: Recorder,
    requests: Option<UnboundedSender<Request>>,
}

impl Default for BackendRust {
    fn default() -> Self {
        let session = Session::default();
        BackendRust {
            view: QString::from(session.view().to_string()),
            choices: QString::from(session::choices().to_string()),
            debug: QString::from(gui::debug_json()),
            session,
            recorder: Recorder::default(),
            requests: None,
        }
    }
}

impl ffi::Backend {
    pub fn start(mut self: Pin<&mut Self>) {
        let (requests, requests_rx) = unbounded_channel();
        self.as_mut().rust_mut().requests = Some(requests);
        let qt = self.qt_thread();
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("cannot start the D-Bus thread");
            runtime.block_on(client::run(requests_rx, |event| {
                // Fails only while the window is being destroyed.
                let _ = qt.queue(move |backend| backend.event(event));
            }));
        });
    }

    fn event(mut self: Pin<&mut Self>, event: Event) {
        match event {
            Event::Button { control, pressed } => {
                return self.button(QString::from(control), pressed)
            }
            Event::Dial { dial, direction } => {
                return self.dial(QString::from(dial), QString::from(direction))
            }
            _ => {}
        }
        self.as_mut().rust_mut().session.event(&event);
        self.as_mut().update();
        if matches!(event, Event::Applied(_)) {
            self.applied();
        }
    }

    pub fn send(mut self: Pin<&mut Self>, command: &QString) {
        let command = command.to_string();
        let result = self.as_mut().rust_mut().session.command(&command);
        match result {
            Ok(Some(request)) => {
                if let Some(requests) = &self.requests {
                    // Fails only without a session bus, which is already on display.
                    let _ = requests.send(request);
                }
            }
            Ok(None) => {}
            Err(e) => eprintln!("k40-config: {command}: {e}"),
        }
        self.update();
    }

    fn update(self: Pin<&mut Self>) {
        let view = QString::from(self.session.view().to_string());
        self.set_view(view);
    }

    /// # Safety
    /// `window` must be null or point to a live window.
    pub unsafe fn save_screenshot(&self, window: *mut ffi::QQuickWindow, path: &QString) -> bool {
        // SAFETY: passed on to the caller; the function checks for null.
        unsafe { ffi::save_window(window, path) }
    }

    pub fn record_start(self: Pin<&mut Self>) {
        self.rust_mut().recorder = Recorder::default();
    }

    pub fn record_key(self: Pin<&mut Self>, scan_code: u32, pressed: bool) -> QString {
        let mut this = self.rust_mut();
        let recorded = if pressed {
            this.recorder.press(scan_code)
        } else {
            this.recorder.release(scan_code)
        };
        let (text, done) = match recorded {
            Recorded::Partial(text) => (text, false),
            Recorded::Done(text) => (text, true),
        };
        QString::from(json!({ "text": text, "done": done }).to_string())
    }
}
