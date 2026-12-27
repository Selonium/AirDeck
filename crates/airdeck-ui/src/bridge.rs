//! Qt/QML bridge: a single `Backend` QObject exposed to QML.
//!
//! The controller thread pushes display-ready JSON snapshots into separate properties
//! (so frequent status updates never reset list scroll positions), and QML sends user
//! actions back through `send(json)`.

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qproperty(QString, status_json)]
        #[qproperty(QString, locations_json)]
        #[qproperty(QString, apps_json)]
        #[qproperty(QString, account_json)]
        #[qproperty(QString, settings_json)]
        #[qproperty(QString, popup_json)]
        type Backend = super::BackendRust;

        #[qinvokable]
        fn send(self: Pin<&mut Backend>, cmd: &QString);

        #[qinvokable]
        fn is_translucent_theme(self: Pin<&mut Backend>) -> bool;

        #[qinvokable]
        fn place_at_tray(self: Pin<&mut Backend>, ax: i32, ay: i32, card_w: i32, card_h: i32);
    }

    impl cxx_qt::Threading for Backend {}
    impl cxx_qt::Initialize for Backend {}
}

use crate::controller::{self, Event};
use core::pin::Pin;
use cxx_qt::Threading;
use cxx_qt_lib::QString;
use std::sync::OnceLock;
use tokio::sync::mpsc::UnboundedSender;

static CONTROLLER_TX: OnceLock<UnboundedSender<Event>> = OnceLock::new();

#[derive(Default)]
pub struct BackendRust {
    status_json: QString,
    locations_json: QString,
    apps_json: QString,
    account_json: QString,
    settings_json: QString,
    popup_json: QString,
}

impl qobject::Backend {
    fn send(self: Pin<&mut Self>, cmd: &QString) {
        let text = cmd.to_string();
        if let (Some(tx), Ok(value)) = (
            CONTROLLER_TX.get(),
            serde_json::from_str::<serde_json::Value>(&text),
        ) {
            let _ = tx.send(Event::Ui(value));
        }
    }

    fn is_translucent_theme(self: Pin<&mut Self>) -> bool {
        crate::appmain::ffi::airdeck_is_translucent_theme()
    }

    fn place_at_tray(self: Pin<&mut Self>, ax: i32, ay: i32, card_w: i32, card_h: i32) {
        crate::appmain::ffi::airdeck_place_at_tray(ax, ay, card_w, card_h);
    }
}

impl cxx_qt::Initialize for qobject::Backend {
    fn initialize(self: Pin<&mut Self>) {
        if CONTROLLER_TX.get().is_some() {
            return;
        }
        let qt_thread = self.qt_thread();
        let tx = controller::start(qt_thread);
        let _ = CONTROLLER_TX.set(tx);
    }
}

/// Which property a snapshot belongs to.
#[derive(Debug, Clone, Copy)]
pub enum Channel {
    Status,
    Locations,
    Apps,
    Account,
    Settings,
    Popup,
}

pub fn push(qt_thread: &cxx_qt::CxxQtThread<qobject::Backend>, channel: Channel, json: String) {
    let _ = qt_thread.queue(move |obj: Pin<&mut qobject::Backend>| {
        let value = QString::from(json.as_str());
        match channel {
            Channel::Status => obj.set_status_json(value),
            Channel::Locations => obj.set_locations_json(value),
            Channel::Apps => obj.set_apps_json(value),
            Channel::Account => obj.set_account_json(value),
            Channel::Settings => obj.set_settings_json(value),
            Channel::Popup => obj.set_popup_json(value),
        }
    });
}
