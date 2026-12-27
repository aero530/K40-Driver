fn main() {
    #[cfg(all(feature = "gui", target_os = "linux"))]
    {
        use cxx_qt_build::{CxxQtBuilder, QmlFile, QmlModule};
        let module = QmlModule::new("org.k40.config")
            .qml_file(QmlFile::from("qml/Store.qml").singleton(true))
            .qml_files([
                "qml/ActionEditor.qml",
                "qml/Banner.qml",
                "qml/BindingEditor.qml",
                "qml/ComboField.qml",
                "qml/Debug.qml",
                "qml/DeviceControl.qml",
                "qml/DeviceView.qml",
                "qml/GroupPanel.qml",
                "qml/MacroEditor.qml",
                "qml/Main.qml",
                "qml/ProblemText.qml",
                "qml/RecordButton.qml",
                "qml/SettingsPanel.qml",
                "qml/StatusHeader.qml",
            ]);
        CxxQtBuilder::new_qml_module(module)
            .files(["src/backend.rs"])
            .include_dir("cpp")
            .qt_module("Quick")
            .build();
    }
}
