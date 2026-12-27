use ksni::menu::StandardItem;
use ksni::{Handle, Icon, MenuItem, Tray, TrayService};
use tokio::sync::mpsc::UnboundedSender;

#[derive(Debug, Clone)]
pub enum TrayCommand {
    Show,
    Toggle(Option<(i32, i32)>),
    QuickConnect,
    ConnectCountry(String),
    Disconnect,
    Quit,
}

pub struct AirDeckTray {
    pub connected: bool,
    pub window_open: bool,
    pub status_line: String,
    pub tx: UnboundedSender<TrayCommand>,
}

/// Fallback shield pixmap for tray hosts without the freedesktop status icons.
fn shield_icon(r: u8, g: u8, b: u8) -> Vec<Icon> {
    let size: i32 = 32;
    let mut data = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let nx = (x as f32 - 15.5).abs();
            let ny = y as f32;
            let inside = (3.0..=29.0).contains(&ny) && nx <= (13.0 - (ny - 12.0).max(0.0) * 0.68);
            if inside {
                data.extend_from_slice(&[255, r, g, b]);
            } else {
                data.extend_from_slice(&[0, 0, 0, 0]);
            }
        }
    }
    vec![Icon { width: size, height: size, data }]
}

impl Tray for AirDeckTray {
    fn id(&self) -> String {
        "airdeck-vpn".into()
    }

    fn title(&self) -> String {
        "AirDeck".into()
    }

    // Themed status icons so the tray matches the user's icon theme.
    fn icon_name(&self) -> String {
        if self.connected { "security-high" } else { "security-low" }.into()
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        if self.connected {
            shield_icon(39, 174, 96)
        } else {
            shield_icon(218, 68, 83)
        }
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: "AirDeck".into(),
            description: self.status_line.clone(),
            ..Default::default()
        }
    }

    fn activate(&mut self, x: i32, y: i32) {
        let pos = if x > 0 || y > 0 { Some((x, y)) } else { None };
        let _ = self.tx.send(TrayCommand::Toggle(pos));
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let mut items: Vec<MenuItem<Self>> = vec![
            StandardItem {
                label: self.status_line.clone(),
                enabled: false,
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
        ];

        if self.connected {
            items.push(
                StandardItem {
                    label: "Disconnect".into(),
                    icon_name: "network-disconnect".into(),
                    activate: Box::new(|t: &mut Self| {
                        let _ = t.tx.send(TrayCommand::Disconnect);
                    }),
                    ..Default::default()
                }
                .into(),
            );
        } else {
            items.push(
                StandardItem {
                    label: "Quick Connect".into(),
                    icon_name: "network-connect".into(),
                    activate: Box::new(|t: &mut Self| {
                        let _ = t.tx.send(TrayCommand::QuickConnect);
                    }),
                    ..Default::default()
                }
                .into(),
            );
        }

        let countries = [
            ("Netherlands", "NL"),
            ("Switzerland", "CH"),
            ("Germany", "DE"),
            ("United Kingdom", "GB"),
            ("Sweden", "SE"),
            ("United States", "US"),
        ];
        let sub: Vec<MenuItem<Self>> = countries
            .into_iter()
            .map(|(name, code)| {
                let c = code.to_string();
                StandardItem {
                    label: name.into(),
                    activate: Box::new(move |t: &mut Self| {
                        let _ = t.tx.send(TrayCommand::ConnectCountry(c.clone()));
                    }),
                    ..Default::default()
                }
                .into()
            })
            .collect();
        items.push(
            ksni::menu::SubMenu {
                label: "Connect to country".into(),
                icon_name: "globe".into(),
                submenu: sub,
                ..Default::default()
            }
            .into(),
        );

        items.push(MenuItem::Separator);
        items.push(
            StandardItem {
                label: if self.window_open { "Hide AirDeck" } else { "Open AirDeck" }.into(),
                activate: Box::new(|t: &mut Self| {
                    let _ = t.tx.send(if t.window_open { TrayCommand::Toggle(None) } else { TrayCommand::Show });
                }),
                ..Default::default()
            }
            .into(),
        );
        items.push(
            StandardItem {
                label: "Quit".into(),
                icon_name: "application-exit".into(),
                activate: Box::new(|t: &mut Self| {
                    let _ = t.tx.send(TrayCommand::Quit);
                }),
                ..Default::default()
            }
            .into(),
        );
        items
    }
}

pub fn spawn_tray(tx: UnboundedSender<TrayCommand>) -> Handle<AirDeckTray> {
    let service = TrayService::new(AirDeckTray {
        connected: false,
        window_open: false,
        status_line: "Unprotected".into(),
        tx,
    });
    let handle = service.handle();
    service.spawn();
    handle
}
