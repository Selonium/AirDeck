use cxx_qt_build::{CxxQtBuilder, QmlModule};

fn main() {
    CxxQtBuilder::new_qml_module(
        QmlModule::new("org.airdeck.app").qml_files([
            "qml/Main.qml",
            "qml/VpnPage.qml",
            "qml/LocationsPage.qml",
            "qml/AppsPage.qml",
            "qml/AccountPage.qml",
            "qml/SettingsPage.qml",
        ]),
    )
    .qt_module("Gui")
    .qt_module("Widgets")
    .qt_module("Quick")
    .qt_module("QuickControls2")
    .files(["src/bridge.rs", "src/appmain.rs"])
    .include_dir("cpp")
    .cpp_file("cpp/app.cpp")
    .build();

    println!("cargo:rustc-link-lib=xcb");
}
