//! The icon by the clock (StatusNotifierItem): the watts, in their band's
//! colour. Click: show or hide. Its menu also has the mini mode and the exit.

use super::Msg;
use crate::app::Now;
use crate::window::{status, surface};
use ksni::blocking::{Handle, TrayMethods};
use ksni::menu::StandardItem;
use ksni::{Icon, MenuItem, ToolTip, Tray};
use smithay_client_toolkit::reexports::calloop::channel::Sender;

pub struct Watts {
    to: Sender<Msg>,
    pub now: Option<Now>,
    pub shown: bool,
    pub mini: bool,
}

/// `None` without a session bus. The bar may start after us: ksni waits.
pub fn start(to: Sender<Msg>, mini: bool) -> Option<Handle<Watts>> {
    let tray = Watts {
        to,
        now: None,
        shown: false,
        mini,
    };
    tray.assume_sni_available(true).spawn().ok()
}

impl Watts {
    fn item(&self, label: &str, msg: Msg) -> MenuItem<Self> {
        StandardItem {
            label: label.into(),
            activate: Box::new(move |t: &mut Self| {
                let _ = t.to.send(msg);
            }),
            ..Default::default()
        }
        .into()
    }
}

impl Tray for Watts {
    fn id(&self) -> String {
        "aegis".into()
    }

    fn title(&self) -> String {
        status(self.now).2
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        let (text, color, _) = status(self.now);
        [24, 48]
            .map(|size| Icon {
                width: size as i32,
                height: size as i32,
                data: surface::tray_icon(&text, color, size)
                    .into_iter()
                    .flat_map(u32::to_be_bytes)
                    .collect(),
            })
            .into()
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            title: status(self.now).2,
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        let _ = self.to.send(Msg::Flip);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let first = if self.shown { "Ocultar" } else { "Mostrar" };
        let mode = if self.mini {
            "Ventana completa"
        } else {
            "Modo mini"
        };
        vec![
            self.item(first, Msg::Flip),
            self.item(mode, Msg::Mode),
            MenuItem::Separator,
            self.item("Salir", Msg::Quit),
        ]
    }
}
