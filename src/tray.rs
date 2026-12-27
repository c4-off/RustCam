use ksni::menu::StandardItem;
use ksni::{Icon, MenuItem, Tray, TrayService};
use std::sync::mpsc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    ToggleWindow,
    ShowWindow,
    Quit,
}

struct RustCamTray {
    tx: mpsc::Sender<TrayAction>,
    ctx: egui::Context,
    icon_data: Vec<u8>,
}

impl RustCamTray {
    fn send(&self, action: TrayAction) {
        let _ = self.tx.send(action);
        self.ctx.request_repaint();
    }
}

impl Tray for RustCamTray {
    fn id(&self) -> String {
        "rustcam".to_string()
    }

    fn title(&self) -> String {
        "RustCam — Virtual Webcam".to_string()
    }

    fn icon_name(&self) -> String {
        "camera-web".to_string()
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        vec![Icon {
            width: 24,
            height: 24,
            data: self.icon_data.clone(),
        }]
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.send(TrayAction::ToggleWindow);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        vec![
            StandardItem {
                label: "Show / Hide Window".to_string(),
                activate: Box::new(|this: &mut Self| {
                    this.send(TrayAction::ToggleWindow);
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Quit RustCam".to_string(),
                activate: Box::new(|this: &mut Self| {
                    this.send(TrayAction::Quit);
                    std::thread::spawn(|| {
                        std::thread::sleep(std::time::Duration::from_millis(400));
                        std::process::exit(0);
                    });
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

fn build_fallback_icon_argb() -> Vec<u8> {
    let size = 24usize;
    let mut data = vec![0u8; size * size * 4];
    let c = 11.5_f32;
    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 - c;
            let dy = y as f32 - c;
            let d = (dx * dx + dy * dy).sqrt();
            let i = (y * size + x) * 4;
            if d <= 4.0 {
                // Inner lens
                data[i] = 255;
                data[i + 1] = 230;
                data[i + 2] = 245;
                data[i + 3] = 255;
            } else if d <= 10.5 {
                // Outer emerald ring
                data[i] = 255;
                data[i + 1] = 45;
                data[i + 2] = 175;
                data[i + 3] = 110;
            }
        }
    }
    data
}

pub fn spawn_tray(ctx: egui::Context) -> mpsc::Receiver<TrayAction> {
    let (tx, rx) = mpsc::channel();
    let tray = RustCamTray {
        tx,
        ctx,
        icon_data: build_fallback_icon_argb(),
    };
    let service = TrayService::new(tray);
    service.spawn();
    rx
}
