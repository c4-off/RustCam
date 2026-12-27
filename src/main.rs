mod config;
mod effects;
mod protocol;
mod stream;
mod v4l2;

use config::{AppConfig, CameraFacing, ConnectionMode, PixelFormat, Rotation};
use effects::{ColorConfig, ShaderEffect};
use eframe::egui;
use std::sync::{Arc, Mutex};
use stream::{start_stream, ConnectionState, StreamHandle, StreamStats};
use v4l2::{list_v4l2_devices, V4l2DeviceInfo};

const RESOLUTION_PRESETS: &[(&str, u32, u32)] = &[
    ("320x240 (QVGA)", 320, 240),
    ("640x480 (VGA)", 640, 480),
    ("800x600 (SVGA)", 800, 600),
    ("1280x720 (HD 720p)", 1280, 720),
    ("1920x1080 (Full HD)", 1920, 1080),
];

const FPS_PRESETS: &[u32] = &[15, 24, 30, 60];

struct RustCamApp {
    config: AppConfig,
    last_sent_config: AppConfig,
    v4l2_devices: Vec<V4l2DeviceInfo>,
    stats: Arc<Mutex<StreamStats>>,
    preview_image: Arc<Mutex<Option<egui::ColorImage>>>,
    preview_texture: Option<egui::TextureHandle>,
    stream_handle: Option<StreamHandle>,
    v4l2_apply_msg: Option<String>,
}

fn is_virtual_device(dev: &V4l2DeviceInfo) -> bool {
    let d = dev.driver.to_lowercase();
    let c = dev.card.to_lowercase();
    d.contains("loopback")
        || d.contains("droidcam")
        || c.contains("rustcam")
        || c.contains("droidcam")
        || c.contains("dummy")
}

impl RustCamApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut visuals = egui::Visuals::dark();
        visuals.window_rounding = egui::Rounding::same(8.0);
        cc.egui_ctx.set_visuals(visuals);

        let mut config = AppConfig::load();
        let v4l2_devices = list_v4l2_devices();
        let has_saved_virtual = v4l2_devices
            .iter()
            .any(|d| d.path == config.v4l2_device && is_virtual_device(d));
        if !has_saved_virtual {
            if let Some(vdev) = v4l2_devices.iter().find(|d| is_virtual_device(d)) {
                config.v4l2_device = vdev.path.clone();
            } else if !v4l2_devices.is_empty()
                && !v4l2_devices.iter().any(|d| d.path == config.v4l2_device)
            {
                config.v4l2_device = v4l2_devices[0].path.clone();
            }
        }

        Self {
            last_sent_config: config.clone(),
            config,
            v4l2_devices,
            stats: Arc::new(Mutex::new(StreamStats::default())),
            preview_image: Arc::new(Mutex::new(None)),
            preview_texture: None,
            stream_handle: None,
            v4l2_apply_msg: None,
        }
    }

    fn create_or_reload_virtual_cam(&mut self, ctx: &egui::Context) {
        let was_running = self.is_running();
        if was_running {
            if let Some(h) = self.stream_handle.take() {
                h.stop();
            }
            if let Ok(mut s) = self.stats.lock() {
                s.state = ConnectionState::Disconnected;
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }

        let w = self.config.width;
        let h = self.config.height;
        let cmd = format!(
            "if modinfo v4l2loopback >/dev/null 2>&1; then \
                modprobe -r v4l2loopback 2>/dev/null || true; \
                modprobe v4l2loopback exclusive_caps=1 card_label=RustCam; \
             elif modinfo v4l2loopback_dc >/dev/null 2>&1; then \
                modprobe -r v4l2loopback_dc 2>/dev/null || true; \
                modprobe v4l2loopback_dc width={w} height={h} && printf 'options v4l2loopback_dc width={w} height={h}\\n' > /etc/modprobe.d/droidcam.conf; \
             else \
                echo 'v4l2loopback kernel module is NOT installed (install v4l2loopback-dkms + linux-headers)' >&2; \
                exit 1; \
             fi; \
             udevadm settle 2>/dev/null || sleep 0.5; \
             for d in /sys/devices/virtual/video4linux/video*; do \
                [ -e \"/dev/$(basename \"$d\")\" ] && chmod 666 \"/dev/$(basename \"$d\")\"; \
             done; true"
        );
        match std::process::Command::new("pkexec")
            .args(["sh", "-c", &cmd])
            .output()
        {
            Ok(out) if out.status.success() => {
                self.v4l2_devices = list_v4l2_devices();
                if let Some(vdev) = self.v4l2_devices.iter().find(|d| is_virtual_device(d)) {
                    self.config.v4l2_device = vdev.path.clone();
                    self.v4l2_apply_msg = Some(format!("Virtual cam ready: {} ({})", vdev.path, vdev.card));
                } else {
                    self.v4l2_apply_msg = Some("Module loaded, click Refresh".to_string());
                }
                if was_running {
                    self.toggle_connection(ctx);
                }
            }
            Ok(out) => {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                self.v4l2_apply_msg = Some(if err.is_empty() {
                    "Failed (close apps using /dev/video* or check Secure Boot)".to_string()
                } else {
                    err
                });
            }
            Err(e) => {
                self.v4l2_apply_msg = Some(format!("pkexec error: {e}"));
            }
        }
    }

    fn is_running(&self) -> bool {
        if let Ok(s) = self.stats.lock() {
            matches!(
                s.state,
                ConnectionState::Connected | ConnectionState::Connecting(_)
            )
        } else {
            false
        }
    }

    fn toggle_connection(&mut self, ctx: &egui::Context) {
        if self.is_running() {
            if let Some(h) = self.stream_handle.take() {
                h.stop();
            }
            if let Ok(mut s) = self.stats.lock() {
                s.state = ConnectionState::Disconnected;
            }
        } else {
            if let Some(h) = self.stream_handle.take() {
                h.stop();
            }
            self.config.save();
            self.last_sent_config = self.config.clone();
            if let Ok(mut s) = self.stats.lock() {
                *s = StreamStats::default();
            }
            let handle = start_stream(
                self.config.clone(),
                Arc::clone(&self.stats),
                Arc::clone(&self.preview_image),
                ctx.clone(),
            );
            self.stream_handle = Some(handle);
        }
    }

    fn sync_config_if_changed(&mut self) {
        if self.config != self.last_sent_config {
            self.config.save();
            self.last_sent_config = self.config.clone();
            if let Some(h) = &self.stream_handle {
                h.send_config(self.config.clone());
            }
        }
    }
}

impl Drop for RustCamApp {
    fn drop(&mut self) {
        self.config.save();
        if let Some(h) = self.stream_handle.take() {
            h.stop();
        }
    }
}

impl eframe::App for RustCamApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if let Ok(mut img_guard) = self.preview_image.lock() {
            if let Some(color_img) = img_guard.take() {
                match &mut self.preview_texture {
                    Some(tex) => tex.set(color_img, egui::TextureOptions::LINEAR),
                    None => {
                        self.preview_texture = Some(ctx.load_texture(
                            "cam_preview",
                            color_img,
                            egui::TextureOptions::LINEAR,
                        ));
                    }
                }
            }
        }

        let stats_snap = self.stats.lock().map(|s| s.clone()).unwrap_or_default();
        let is_connected_or_connecting = matches!(
            stats_snap.state,
            ConnectionState::Connected | ConnectionState::Connecting(_)
        );

        egui::SidePanel::left("controls_panel")
            .resizable(true)
            .default_width(330.0)
            .min_width(290.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.heading("RustCam (Linux)");
                    ui.add_space(6.0);

                    // --- Connection Section ---
                    ui.group(|ui| {
                        ui.label(egui::RichText::new("Connection").strong());
                        ui.horizontal(|ui| {
                            ui.selectable_value(
                                &mut self.config.connection_mode,
                                ConnectionMode::Wifi,
                                "Wi-Fi (TCP)",
                            );
                            ui.selectable_value(
                                &mut self.config.connection_mode,
                                ConnectionMode::Usb,
                                "USB (ADB)",
                            );
                        });

                        ui.add_enabled_ui(!is_connected_or_connecting, |ui| {
                            if self.config.connection_mode == ConnectionMode::Wifi {
                                ui.horizontal(|ui| {
                                    ui.label("Phone IP:");
                                    ui.text_edit_singleline(&mut self.config.host);
                                });
                            } else {
                                ui.label(
                                    egui::RichText::new("Uses: adb forward tcp:<port> tcp:<port>")
                                        .small()
                                        .weak(),
                                );
                            }
                            ui.horizontal(|ui| {
                                ui.label("Port:");
                                ui.add(
                                    egui::DragValue::new(&mut self.config.port)
                                        .range(1024..=65535),
                                );
                            });
                        });

                        ui.add_space(4.0);
                        let btn_text = if is_connected_or_connecting {
                            "Disconnect"
                        } else {
                            "Connect & Start Webcam"
                        };
                        let btn_color = if is_connected_or_connecting {
                            egui::Color32::from_rgb(180, 55, 55)
                        } else {
                            egui::Color32::from_rgb(45, 135, 85)
                        };
                        if ui
                            .add_sized(
                                [ui.available_width(), 32.0],
                                egui::Button::new(
                                    egui::RichText::new(btn_text)
                                        .color(egui::Color32::WHITE)
                                        .strong(),
                                )
                                .fill(btn_color),
                            )
                            .clicked()
                        {
                            self.toggle_connection(ctx);
                        }
                    });

                    ui.add_space(6.0);

                    // --- Stream Quality & Camera ---
                    ui.group(|ui| {
                        ui.label(egui::RichText::new("Camera & Stream").strong());

                        // Resolution preset
                        let current_res_label = RESOLUTION_PRESETS
                            .iter()
                            .find(|&&(_, w, h)| w == self.config.width && h == self.config.height)
                            .map(|&(name, _, _)| name.to_string())
                            .unwrap_or_else(|| {
                                format!("{}x{} (Custom)", self.config.width, self.config.height)
                            });

                        egui::ComboBox::from_label("Resolution")
                            .selected_text(current_res_label)
                            .show_ui(ui, |ui| {
                                for &(label, w, h) in RESOLUTION_PRESETS {
                                    if ui
                                        .selectable_label(
                                            self.config.width == w && self.config.height == h,
                                            label,
                                        )
                                        .clicked()
                                    {
                                        self.config.width = w;
                                        self.config.height = h;
                                    }
                                }
                            });

                        // FPS
                        egui::ComboBox::from_label("Target FPS")
                            .selected_text(format!("{} FPS", self.config.fps))
                            .show_ui(ui, |ui| {
                                for &fps in FPS_PRESETS {
                                    ui.selectable_value(
                                        &mut self.config.fps,
                                        fps,
                                        format!("{fps} FPS"),
                                    );
                                }
                            });

                        // JPEG Quality
                        ui.add(
                            egui::Slider::new(&mut self.config.quality, 10..=100)
                                .text("JPEG Quality")
                                .suffix("%"),
                        );

                        // Camera facing
                        ui.horizontal(|ui| {
                            ui.label("Camera:");
                            ui.selectable_value(
                                &mut self.config.camera,
                                CameraFacing::Back,
                                "Back",
                            );
                            ui.selectable_value(
                                &mut self.config.camera,
                                CameraFacing::Front,
                                "Front",
                            );
                        });

                        ui.horizontal(|ui| {
                            ui.checkbox(&mut self.config.torch, "Torch / Flash");
                            if ui
                                .add_enabled(
                                    matches!(stats_snap.state, ConnectionState::Connected),
                                    egui::Button::new("Autofocus"),
                                )
                                .clicked()
                            {
                                if let Some(h) = &self.stream_handle {
                                    h.trigger_autofocus();
                                }
                            }
                        });
                    });

                    ui.add_space(6.0);

                    // --- V4L2 Virtual Webcam Output ---
                    ui.group(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("Virtual Webcam (V4L2)").strong());
                            if ui.small_button("Refresh").clicked() {
                                self.v4l2_devices = list_v4l2_devices();
                            }
                        });

                        let dev_label = self
                            .v4l2_devices
                            .iter()
                            .find(|d| d.path == self.config.v4l2_device)
                            .map(|d| format!("{} ({})", d.path, d.card))
                            .unwrap_or_else(|| self.config.v4l2_device.clone());

                        egui::ComboBox::from_label("Device")
                            .selected_text(dev_label)
                            .show_ui(ui, |ui| {
                                for dev in &self.v4l2_devices {
                                    let text = format!(
                                        "{} — {} [{}]",
                                        dev.path,
                                        dev.card,
                                        dev.formats.join(",")
                                    );
                                    ui.selectable_value(
                                        &mut self.config.v4l2_device,
                                        dev.path.clone(),
                                        text,
                                    );
                                }
                            });

                        egui::ComboBox::from_label("Webcam Format")
                            .selected_text(self.config.v4l2_format.label())
                            .show_ui(ui, |ui| {
                                for fmt in PixelFormat::ALL {
                                    ui.selectable_value(
                                        &mut self.config.v4l2_format,
                                        fmt,
                                        fmt.label(),
                                    );
                                }
                            });

                        egui::ComboBox::from_label("Rotate")
                            .selected_text(self.config.rotation.label())
                            .show_ui(ui, |ui| {
                                for rot in Rotation::ALL {
                                    ui.selectable_value(
                                        &mut self.config.rotation,
                                        rot,
                                        rot.label(),
                                    );
                                }
                            });

                        ui.horizontal(|ui| {
                            ui.checkbox(&mut self.config.flip_h, "Mirror H");
                            ui.checkbox(&mut self.config.flip_v, "Flip V");
                            ui.checkbox(&mut self.config.show_preview, "Preview");
                        });

                        if let Some(neg) = &stats_snap.negotiated_v4l2 {
                            ui.label(
                                egui::RichText::new(format!(
                                    "Active V4L2: {}x{} ({})",
                                    neg.width, neg.height, neg.raw_fourcc
                                ))
                                .small()
                                .color(egui::Color32::LIGHT_BLUE),
                            );
                            if neg.width != self.config.width || neg.height != self.config.height {
                                ui.label(
                                    egui::RichText::new(
                                        "Driver locked resolution; auto-scaling output.",
                                    )
                                    .small()
                                    .color(egui::Color32::YELLOW),
                                );
                            }
                        }

                        let has_virtual = self.v4l2_devices.iter().any(is_virtual_device);
                        let btn_label = if has_virtual {
                            format!(
                                "Reload Virtual Cam ({}x{}, root)",
                                self.config.width, self.config.height
                            )
                        } else {
                            "Create Virtual Cam (root)".to_string()
                        };
                        if ui.button(btn_label).clicked() {
                            self.create_or_reload_virtual_cam(ctx);
                        }
                        if !has_virtual {
                            ui.label(
                                egui::RichText::new("No virtual cam found! Click above or run: sudo modprobe v4l2loopback exclusive_caps=1")
                                    .small()
                                    .color(egui::Color32::YELLOW),
                            );
                        }
                        if let Some(msg) = &self.v4l2_apply_msg {
                            ui.label(egui::RichText::new(msg).small().weak());
                        }
                    });

                    ui.add_space(6.0);

                    // --- Effects & Color Correction (ЦК) ---
                    ui.group(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("Effects & Color (ЦК)").strong());
                            if ui.small_button("Reset").clicked() {
                                self.config.color = ColorConfig::default();
                            }
                        });

                        egui::ComboBox::from_label("Shader / FX")
                            .selected_text(self.config.color.effect.label())
                            .show_ui(ui, |ui| {
                                for fx in ShaderEffect::ALL {
                                    ui.selectable_value(
                                        &mut self.config.color.effect,
                                        fx,
                                        fx.label(),
                                    );
                                }
                            });

                        if self.config.color.effect != ShaderEffect::None {
                            ui.add(
                                egui::Slider::new(&mut self.config.color.effect_intensity, 0.0..=1.0)
                                    .text("FX Strength"),
                            );
                        }

                        ui.add(
                            egui::Slider::new(&mut self.config.color.exposure, -2.0..=2.0)
                                .text("Exposure"),
                        );
                        ui.add(
                            egui::Slider::new(&mut self.config.color.brightness, -0.6..=0.6)
                                .text("Brightness"),
                        );
                        ui.add(
                            egui::Slider::new(&mut self.config.color.contrast, 0.2..=2.5)
                                .text("Contrast"),
                        );
                        ui.add(
                            egui::Slider::new(&mut self.config.color.saturation, 0.0..=2.5)
                                .text("Saturation"),
                        );
                        ui.add(
                            egui::Slider::new(&mut self.config.color.gamma, 0.3..=2.5)
                                .text("Gamma"),
                        );
                        ui.add(
                            egui::Slider::new(&mut self.config.color.temperature, -1.0..=1.0)
                                .text("Temp (Warm/Cool)"),
                        );
                        ui.add(
                            egui::Slider::new(&mut self.config.color.tint, -1.0..=1.0)
                                .text("Tint (G/M)"),
                        );
                        ui.add(
                            egui::Slider::new(&mut self.config.color.vignette, 0.0..=1.0)
                                .text("Vignette"),
                        );
                    });
                });
            });

        egui::CentralPanel::default().show(ctx, |ui| {
            // Status bar
            ui.horizontal(|ui| {
                let (status_text, status_color) = match &stats_snap.state {
                    ConnectionState::Disconnected => {
                        ("Disconnected".to_string(), egui::Color32::GRAY)
                    }
                    ConnectionState::Connecting(msg) => (msg.clone(), egui::Color32::YELLOW),
                    ConnectionState::Connected => {
                        ("Connected".to_string(), egui::Color32::LIGHT_GREEN)
                    }
                    ConnectionState::Error(err) => {
                        (format!("Error: {err}"), egui::Color32::LIGHT_RED)
                    }
                };
                ui.colored_label(status_color, egui::RichText::new(status_text).strong());

                if matches!(stats_snap.state, ConnectionState::Connected) {
                    ui.separator();
                    ui.label(format!(
                        "{:.1} FPS | {:.0} kbps | {} ms | {}x{}",
                        stats_snap.actual_fps,
                        stats_snap.kbps,
                        stats_snap.latency_ms,
                        stats_snap.frame_width,
                        stats_snap.frame_height
                    ));
                    if let Some(t) = &stats_snap.telemetry {
                        if !t.device.is_empty() {
                            ui.separator();
                            ui.label(format!("Phone: {}", t.device));
                        }
                        if let Some(bat) = t.battery {
                            if bat >= 0 {
                                ui.separator();
                                let bat_color = if t.charging {
                                    egui::Color32::LIGHT_GREEN
                                } else if bat <= 20 {
                                    egui::Color32::LIGHT_RED
                                } else if bat <= 40 {
                                    egui::Color32::YELLOW
                                } else {
                                    egui::Color32::LIGHT_GRAY
                                };
                                let chg = if t.charging { " (charging)" } else { "" };
                                ui.colored_label(bat_color, format!("Battery: {bat}%{chg}"));
                            }
                        }
                    }
                }
            });
            ui.separator();

            // Preview area
            if !self.config.show_preview {
                ui.centered_and_justified(|ui| {
                    ui.label("Preview disabled (low-CPU mode)");
                });
            } else if let Some(tex) = &self.preview_texture {
                let avail = ui.available_size();
                let tex_size = tex.size_vec2();
                let scale = (avail.x / tex_size.x).min(avail.y / tex_size.y).min(1.5);
                let draw_size = tex_size * scale;
                ui.centered_and_justified(|ui| {
                    ui.image((tex.id(), draw_size));
                });
            } else {
                ui.centered_and_justified(|ui| {
                    ui.label("Waiting for video frames from Android...");
                });
            }
        });

        self.sync_config_if_changed();
    }
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1020.0, 660.0])
            .with_min_inner_size([720.0, 480.0]),
        ..Default::default()
    };
    eframe::run_native(
        "RustCam — Linux Virtual Webcam",
        options,
        Box::new(|cc| Ok(Box::new(RustCamApp::new(cc)))),
    )
}
