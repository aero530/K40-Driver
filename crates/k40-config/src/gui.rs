//! Application start-up: command line, style, main window.

use std::{env, path::Path, process::ExitCode, sync::OnceLock};

use cxx_qt_lib::{QGuiApplication, QQmlApplicationEngine, QQuickStyle, QString, QUrl};
use cxx_qt_lib_extras::QApplication;
use serde::Serialize;

const USAGE: &str = "\
Usage: k40-config [options]

Configuration of the Huion Keydial Remote K40. Needs the k40d daemon.

For testing:
  --send JSON          carry out a command once the config is loaded; repeatable
  --screenshot FILE    save a picture of the window as PNG, then quit";

/// Desktop file without its extension. Wayland finds the window's icon and name through it.
const DESKTOP_FILE: &str = "org.k40.K40Config";

const KDE_STYLE: &str = "org.kde.desktop";

/// Options carried out by `Debug.qml`.
#[derive(Default, Serialize)]
struct Debug {
    send: Vec<String>,
    screenshot: Option<String>,
}

static DEBUG: OnceLock<Debug> = OnceLock::new();

pub(crate) fn debug_json() -> String {
    let debug = DEBUG.get_or_init(Debug::default);
    serde_json::to_string(debug).expect("strings can be serialised")
}

pub fn main() -> ExitCode {
    let mut debug = Debug::default();
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        let value = match arg.as_str() {
            "--help" | "-h" => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            "--send" | "--screenshot" => args.next(),
            // Leave Qt's own options, such as -platform, to Qt.
            _ => continue,
        };
        let Some(value) = value else {
            eprintln!("{arg} needs a value\n{USAGE}");
            return ExitCode::from(2);
        };
        if arg == "--send" {
            debug.send.push(value);
        } else {
            debug.screenshot = Some(value);
        }
    }
    let _ = DEBUG.set(debug);
    run()
}

fn run() -> ExitCode {
    let mut app = QApplication::new();
    let mut engine = QQmlApplicationEngine::new();
    let (Some(mut app), Some(mut engine)) = (app.as_mut(), engine.as_mut()) else {
        eprintln!("cannot start Qt");
        return ExitCode::FAILURE;
    };
    app.as_mut().set_application_name(&QString::from("k40-config"));
    app.as_mut().set_application_display_name(&QString::from("K40 Configuration"));
    QGuiApplication::set_desktop_file_name(&QString::from(DESKTOP_FILE));
    app.as_mut().set_application_version(&QString::from(env!("CARGO_PKG_VERSION")));

    // Respect a style chosen by the user or the distribution.
    if env::var_os("QT_QUICK_CONTROLS_STYLE").is_none() {
        let paths = engine.import_path_list();
        let kde = (0..paths.len())
            .filter_map(|i| paths.get(i))
            .any(|p| Path::new(&p.to_string()).join("org/kde/desktop/qmldir").exists());
        QQuickStyle::set_style(&QString::from(if kde { KDE_STYLE } else { "Fusion" }));
    }

    engine
        .as_mut()
        .on_object_creation_failed(|_, _| {
            eprintln!("k40-config: cannot load the user interface");
            std::process::exit(1);
        })
        .release();
    engine.load(&QUrl::from("qrc:/qt/qml/org/k40/config/qml/Main.qml"));
    match app.exec() {
        0 => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    }
}
