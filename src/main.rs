mod config;
mod effects;
mod protocol;
mod stream;
mod tracker;
mod tray;
mod v4l2;

use config::{AppConfig, CameraFacing, ConnectionMode, PixelFormat, Rotation};
use effects::{
    hsv_to_rgb_f32, ColorConfig, ColorWheel, GradePreset, GradingMode, SelectiveColor,
    ShaderEffect, SplineCurve, SELECTIVE_BANDS,
};
use eframe::egui;
use std::sync::{mpsc, Arc, Mutex};
use stream::{start_stream, ConnectionState, StreamHandle, StreamStats};
use tray::{spawn_tray, TrayAction};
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
    selected_color_band: Option<usize>,
    selected_curve_channel: usize,
    dragged_curve_point: Option<usize>,
    tray_rx: mpsc::Receiver<TrayAction>,
    hidden_to_tray: bool,
    force_quit: bool,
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

        let tray_rx = spawn_tray(cc.egui_ctx.clone());

        Self {
            last_sent_config: config.clone(),
            config,
            v4l2_devices,
            stats: Arc::new(Mutex::new(StreamStats::default())),
            preview_image: Arc::new(Mutex::new(None)),
            preview_texture: None,
            stream_handle: None,
            v4l2_apply_msg: None,
            selected_color_band: None,
            selected_curve_channel: 0,
            dragged_curve_point: None,
            tray_rx,
            hidden_to_tray: false,
            force_quit: false,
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
        while let Ok(action) = self.tray_rx.try_recv() {
            match action {
                TrayAction::ToggleWindow => {
                    self.hidden_to_tray = !self.hidden_to_tray;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(!self.hidden_to_tray));
                    if !self.hidden_to_tray {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    }
                }
                TrayAction::ShowWindow => {
                    self.hidden_to_tray = false;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                TrayAction::Quit => {
                    self.force_quit = true;
                    self.hidden_to_tray = false;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }

        if ctx.input(|i| i.viewport().close_requested())
            && !self.force_quit
            && self.config.minimize_to_tray
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.hidden_to_tray = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }

        if let Ok(mut img_guard) = self.preview_image.lock() {
            if let Some(color_img) = img_guard.take() {
                if !self.hidden_to_tray {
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
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut self.config.minimize_to_tray, "Close to tray");
                            ui.checkbox(&mut self.config.auto_track, "Auto-Track Head (Beta)");
                        });
                        if self.config.auto_track {
                            ui.add(
                                egui::Slider::new(&mut self.config.track_zoom, 1.0..=2.5)
                                    .text("Zoom")
                                    .suffix("x"),
                            );
                            ui.add(
                                egui::Slider::new(&mut self.config.track_smooth, 0.02..=0.30)
                                    .text("Track Smooth"),
                            );
                        }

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

                    // --- DaVinci Resolve Style Color Grading & Shaders ---
                    ui.group(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("DaVinci Color Grading").strong());
                            if ui.small_button("Reset All").clicked() {
                                self.config.color = ColorConfig::default();
                            }
                        });

                        egui::ComboBox::from_label("Look Preset")
                            .selected_text("Choose preset...")
                            .show_ui(ui, |ui| {
                                for preset in GradePreset::ALL {
                                    if ui.selectable_label(false, preset.label()).clicked() {
                                        self.config.color.apply_preset(preset);
                                    }
                                }
                            });

                        ui.horizontal(|ui| {
                            ui.label("Mode:");
                            ui.selectable_value(
                                &mut self.config.color.grading_mode,
                                GradingMode::Wheels,
                                "Wheels",
                            );
                            ui.selectable_value(
                                &mut self.config.color.grading_mode,
                                GradingMode::Curves,
                                "Curves",
                            );
                        });

                        ui.add_space(4.0);
                        match self.config.color.grading_mode {
                            GradingMode::Wheels => {
                                ui.columns(2, |cols| {
                                    draw_color_wheel(&mut cols[0], "Lift (Shadows)", &mut self.config.color.lift);
                                    draw_color_wheel(&mut cols[1], "Gamma (Midtones)", &mut self.config.color.gamma);
                                });
                                ui.add_space(4.0);
                                ui.columns(2, |cols| {
                                    draw_color_wheel(&mut cols[0], "Gain (Highlights)", &mut self.config.color.gain);
                                    draw_color_wheel(&mut cols[1], "Offset (Global)", &mut self.config.color.offset);
                                });

                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    ui.label(egui::RichText::new("Selective Color").small().strong());
                                    if ui.small_button("Reset All").clicked() {
                                        self.config.color.selective = [SelectiveColor::default(); 8];
                                    }
                                });
                                ui.horizontal_wrapped(|ui| {
                                    for (idx, &(name, _, rgb)) in SELECTIVE_BANDS.iter().enumerate() {
                                        let is_sel = self.selected_color_band == Some(idx);
                                        let is_edited = !self.config.color.selective[idx].is_neutral();
                                        let (rect, resp) = ui.allocate_exact_size(
                                            egui::vec2(24.0, 24.0),
                                            egui::Sense::click(),
                                        );
                                        if resp.clicked() {
                                            self.selected_color_band = if is_sel { None } else { Some(idx) };
                                        }
                                        let resp = resp.on_hover_text(name);
                                        if ui.is_rect_visible(rect) {
                                            let p = ui.painter();
                                            let c = rect.center();
                                            let fill = egui::Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
                                            p.circle_filled(c, 9.0, fill);
                                            if is_sel {
                                                p.circle_stroke(
                                                    c,
                                                    11.5,
                                                    egui::Stroke::new(2.0_f32, egui::Color32::WHITE),
                                                );
                                            } else if resp.hovered() {
                                                p.circle_stroke(
                                                    c,
                                                    11.0,
                                                    egui::Stroke::new(1.2_f32, egui::Color32::LIGHT_GRAY),
                                                );
                                            }
                                            if is_edited {
                                                p.circle_filled(
                                                    c + egui::vec2(7.0, -7.0),
                                                    3.0,
                                                    egui::Color32::WHITE,
                                                );
                                            }
                                        }
                                    }
                                });

                                if let Some(idx) = self.selected_color_band {
                                    let (name, base_hue, rgb) = SELECTIVE_BANDS[idx];
                                    let band = &mut self.config.color.selective[idx];
                                    ui.group(|ui| {
                                        draw_selective_color_wheel(ui, name, base_hue, rgb, band);
                                    });
                                }
                            }
                            GradingMode::Curves => {
                                let channels = [
                                    ("Y (Luma)", egui::Color32::WHITE),
                                    ("R", egui::Color32::from_rgb(235, 80, 80)),
                                    ("G", egui::Color32::from_rgb(80, 220, 100)),
                                    ("B", egui::Color32::from_rgb(85, 145, 255)),
                                ];
                                ui.horizontal(|ui| {
                                    for (idx, &(lbl, col)) in channels.iter().enumerate() {
                                        let active = self.selected_curve_channel == idx;
                                        let text = egui::RichText::new(lbl).color(col);
                                        if ui.selectable_label(active, text).clicked() {
                                            self.selected_curve_channel = idx;
                                            self.dragged_curve_point = None;
                                        }
                                    }
                                    if ui.small_button("↺").on_hover_text("Reset curve").clicked() {
                                        let curve = match self.selected_curve_channel {
                                            1 => &mut self.config.color.curve_r,
                                            2 => &mut self.config.color.curve_g,
                                            3 => &mut self.config.color.curve_b,
                                            _ => &mut self.config.color.curve_y,
                                        };
                                        *curve = SplineCurve::default();
                                        self.dragged_curve_point = None;
                                    }
                                });
                                let line_col = channels[self.selected_curve_channel].1;
                                let curve = match self.selected_curve_channel {
                                    1 => &mut self.config.color.curve_r,
                                    2 => &mut self.config.color.curve_g,
                                    3 => &mut self.config.color.curve_b,
                                    _ => &mut self.config.color.curve_y,
                                };
                                draw_curves_editor(
                                    ui,
                                    curve,
                                    line_col,
                                    &mut self.dragged_curve_point,
                                );
                            }
                        }

                        ui.add_space(6.0);
                        ui.label(egui::RichText::new("Primaries").small().strong());
                        ui.add(
                            egui::Slider::new(&mut self.config.color.contrast, 0.2..=2.0)
                                .text("Contrast"),
                        );
                        ui.add(
                            egui::Slider::new(&mut self.config.color.pivot, 0.05..=0.95)
                                .text("Pivot"),
                        );
                        ui.add(
                            egui::Slider::new(&mut self.config.color.saturation, 0.0..=2.0)
                                .text("Saturation"),
                        );
                        ui.add(
                            egui::Slider::new(&mut self.config.color.color_boost, -1.0..=1.0)
                                .text("Color Boost"),
                        );
                        ui.add(
                            egui::Slider::new(&mut self.config.color.temperature, -1.0..=1.0)
                                .text("Temp"),
                        );
                        ui.add(
                            egui::Slider::new(&mut self.config.color.tint, -1.0..=1.0)
                                .text("Tint"),
                        );
                        ui.add(
                            egui::Slider::new(&mut self.config.color.shadows, -1.0..=1.0)
                                .text("Shadows"),
                        );
                        ui.add(
                            egui::Slider::new(&mut self.config.color.highlights, -1.0..=1.0)
                                .text("Highlights"),
                        );
                        ui.add(
                            egui::Slider::new(&mut self.config.color.hue, -180.0..=180.0)
                                .text("Hue")
                                .suffix("°"),
                        );
                        ui.add(
                            egui::Slider::new(&mut self.config.color.vignette, 0.0..=1.0)
                                .text("Vignette"),
                        );

                        ui.separator();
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
                                egui::Slider::new(
                                    &mut self.config.color.effect_intensity,
                                    0.0..=1.0,
                                )
                                .text("FX Strength"),
                            );
                        }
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

fn draw_color_wheel(ui: &mut egui::Ui, label: &str, wheel: &mut ColorWheel) {
    ui.vertical_centered(|ui| {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(label).small().strong());
            if ui.small_button("↺").on_hover_text("Reset wheel").clicked() {
                *wheel = ColorWheel::default();
            }
        });

        let size = 98.0;
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::click_and_drag());
        let center = rect.center();
        let radius = size * 0.46;

        if response.double_clicked() {
            wheel.x = 0.0;
            wheel.y = 0.0;
        } else if response.dragged() || response.clicked() {
            if let Some(pos) = response.interact_pointer_pos() {
                let mut dx = (pos.x - center.x) / radius;
                let mut dy = (pos.y - center.y) / radius;
                let len = (dx * dx + dy * dy).sqrt();
                if len > 1.0 {
                    dx /= len;
                    dy /= len;
                }
                wheel.x = dx;
                wheel.y = dy;
            }
        }

        if ui.is_rect_visible(rect) {
            let painter = ui.painter();
            let mut mesh = egui::epaint::Mesh::default();
            let segs = 36usize;
            let rings = 3usize;
            let center_idx = 0u32;
            mesh.colored_vertex(center, egui::Color32::from_gray(45));

            for r_i in 1..=rings {
                let r_frac = r_i as f32 / rings as f32;
                let r_px = radius * r_frac;
                for s_i in 0..segs {
                    let angle = (s_i as f32 / segs as f32) * std::f32::consts::TAU;
                    let hue = angle / std::f32::consts::TAU;
                    let (fr, fg, fb) = hsv_to_rgb_f32(hue, r_frac * 0.9, 0.92);
                    let col = egui::Color32::from_rgb(
                        (fr * 255.0) as u8,
                        (fg * 255.0) as u8,
                        (fb * 255.0) as u8,
                    );
                    let px = center.x + angle.cos() * r_px;
                    let py = center.y - angle.sin() * r_px;
                    mesh.colored_vertex(egui::pos2(px, py), col);
                }
            }

            for s_i in 0..segs {
                let next_s = (s_i + 1) % segs;
                mesh.add_triangle(center_idx, 1 + s_i as u32, 1 + next_s as u32);
                for r_i in 1..rings {
                    let base0 = 1 + (r_i - 1) * segs;
                    let base1 = 1 + r_i * segs;
                    let a = (base0 + s_i) as u32;
                    let b = (base0 + next_s) as u32;
                    let c = (base1 + s_i) as u32;
                    let d = (base1 + next_s) as u32;
                    mesh.add_triangle(a, b, d);
                    mesh.add_triangle(a, d, c);
                }
            }

            painter.add(egui::Shape::mesh(mesh));
            painter.circle_stroke(
                center,
                radius,
                egui::Stroke::new(1.2, egui::Color32::from_gray(90)),
            );

            // Crosshair
            painter.line_segment(
                [center - egui::vec2(5.0, 0.0), center + egui::vec2(5.0, 0.0)],
                egui::Stroke::new(1.0, egui::Color32::from_white_alpha(110)),
            );
            painter.line_segment(
                [center - egui::vec2(0.0, 5.0), center + egui::vec2(0.0, 5.0)],
                egui::Stroke::new(1.0, egui::Color32::from_white_alpha(110)),
            );

            // Handle dot
            let dot = egui::pos2(center.x + wheel.x * radius, center.y + wheel.y * radius);
            painter.circle_filled(dot, 5.0, egui::Color32::WHITE);
            painter.circle_stroke(dot, 5.0, egui::Stroke::new(1.5, egui::Color32::BLACK));
        }

        ui.add(
            egui::Slider::new(&mut wheel.master, -1.0..=1.0)
                .show_value(false)
                .text("Lum"),
        );
    });
}

fn draw_selective_color_wheel(
    ui: &mut egui::Ui,
    name: &str,
    base_hue_deg: f32,
    swatch_rgb: [u8; 3],
    band: &mut SelectiveColor,
) {
    ui.vertical_centered(|ui| {
        ui.horizontal(|ui| {
            let swatch = egui::Color32::from_rgb(swatch_rgb[0], swatch_rgb[1], swatch_rgb[2]);
            ui.colored_label(swatch, egui::RichText::new(format!("● {name}")).strong());
            if ui.small_button("↺").on_hover_text("Reset color").clicked() {
                *band = SelectiveColor::default();
            }
        });

        let size = 116.0;
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::click_and_drag());
        let center = rect.center();
        let radius = size * 0.46;

        let mut wx = (band.hue_shift / 60.0).clamp(-1.0, 1.0);
        let mut wy = (-band.saturation).clamp(-1.0, 1.0);

        if response.double_clicked() {
            band.hue_shift = 0.0;
            band.saturation = 0.0;
            wx = 0.0;
            wy = 0.0;
        } else if response.dragged() || response.clicked() {
            if let Some(pos) = response.interact_pointer_pos() {
                let mut dx = (pos.x - center.x) / radius;
                let mut dy = (pos.y - center.y) / radius;
                let len = (dx * dx + dy * dy).sqrt();
                if len > 1.0 {
                    dx /= len;
                    dy /= len;
                }
                wx = dx;
                wy = dy;
                band.hue_shift = dx * 60.0;
                band.saturation = -dy;
            }
        }

        if ui.is_rect_visible(rect) {
            let painter = ui.painter();
            let mut mesh = egui::epaint::Mesh::default();
            let segs = 36usize;
            let rings = 3usize;
            let (cr, cg, cb) = hsv_to_rgb_f32(base_hue_deg / 360.0, 0.55, 0.85);
            mesh.colored_vertex(
                center,
                egui::Color32::from_rgb((cr * 255.0) as u8, (cg * 255.0) as u8, (cb * 255.0) as u8),
            );

            for r_i in 1..=rings {
                let r_frac = r_i as f32 / rings as f32;
                let r_px = radius * r_frac;
                for s_i in 0..segs {
                    let angle = (s_i as f32 / segs as f32) * std::f32::consts::TAU;
                    let ux = angle.cos() * r_frac;
                    let uy = -angle.sin() * r_frac;
                    let h = ((base_hue_deg + ux * 60.0) / 360.0).rem_euclid(1.0);
                    let sat = (0.55 - uy * 0.45).clamp(0.05, 1.0);
                    let (fr, fg, fb) = hsv_to_rgb_f32(h, sat, 0.90);
                    let col = egui::Color32::from_rgb(
                        (fr * 255.0) as u8,
                        (fg * 255.0) as u8,
                        (fb * 255.0) as u8,
                    );
                    let px = center.x + angle.cos() * r_px;
                    let py = center.y - angle.sin() * r_px;
                    mesh.colored_vertex(egui::pos2(px, py), col);
                }
            }

            for s_i in 0..segs {
                let next_s = (s_i + 1) % segs;
                mesh.add_triangle(0, 1 + s_i as u32, 1 + next_s as u32);
                for r_i in 1..rings {
                    let base0 = 1 + (r_i - 1) * segs;
                    let base1 = 1 + r_i * segs;
                    let a = (base0 + s_i) as u32;
                    let b = (base0 + next_s) as u32;
                    let c = (base1 + s_i) as u32;
                    let d = (base1 + next_s) as u32;
                    mesh.add_triangle(a, b, d);
                    mesh.add_triangle(a, d, c);
                }
            }

            painter.add(egui::Shape::mesh(mesh));
            painter.circle_stroke(
                center,
                radius,
                egui::Stroke::new(1.2_f32, egui::Color32::from_gray(90)),
            );

            // Crosshair
            painter.line_segment(
                [center - egui::vec2(5.0, 0.0), center + egui::vec2(5.0, 0.0)],
                egui::Stroke::new(1.0_f32, egui::Color32::from_white_alpha(120)),
            );
            painter.line_segment(
                [center - egui::vec2(0.0, 5.0), center + egui::vec2(0.0, 5.0)],
                egui::Stroke::new(1.0_f32, egui::Color32::from_white_alpha(120)),
            );

            let dot = egui::pos2(center.x + wx * radius, center.y + wy * radius);
            painter.circle_filled(dot, 5.0, egui::Color32::WHITE);
            painter.circle_stroke(dot, 5.0, egui::Stroke::new(1.5_f32, egui::Color32::BLACK));
        }

        ui.add(egui::Slider::new(&mut band.luminance, -1.0..=1.0).text("Lum"));
        ui.add(
            egui::Slider::new(&mut band.range, 15.0..=90.0)
                .text("Range")
                .suffix("°"),
        );
    });
}

fn draw_curves_editor(
    ui: &mut egui::Ui,
    curve: &mut SplineCurve,
    line_color: egui::Color32,
    dragged_idx: &mut Option<usize>,
) {
    let width = ui.available_width().clamp(200.0, 270.0);
    let height = 180.0;
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click_and_drag());

    let to_screen = |nx: f32, ny: f32| -> egui::Pos2 {
        egui::pos2(
            rect.left() + nx * rect.width(),
            rect.bottom() - ny * rect.height(),
        )
    };
    let to_norm = |pos: egui::Pos2| -> (f32, f32) {
        (
            ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0),
            ((rect.bottom() - pos.y) / rect.height()).clamp(0.0, 1.0),
        )
    };

    // Handle right-click to delete interior point
    if response.secondary_clicked() {
        if let Some(pos) = response.interact_pointer_pos() {
            if let Some((idx, _)) = curve
                .points
                .iter()
                .enumerate()
                .filter(|(i, _)| *i > 0 && *i + 1 < curve.points.len())
                .min_by(|(_, a), (_, b)| {
                    let da = to_screen(a.0, a.1).distance(pos);
                    let db = to_screen(b.0, b.1).distance(pos);
                    da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
                })
            {
                if to_screen(curve.points[idx].0, curve.points[idx].1).distance(pos) < 14.0 {
                    curve.points.remove(idx);
                    *dragged_idx = None;
                }
            }
        }
    }

    if response.drag_started() || response.clicked() {
        if let Some(pos) = response.interact_pointer_pos() {
            let nearest = curve
                .points
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| {
                    let da = to_screen(a.0, a.1).distance(pos);
                    let db = to_screen(b.0, b.1).distance(pos);
                    da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
                });
            if let Some((idx, pt)) = nearest {
                if to_screen(pt.0, pt.1).distance(pos) <= 12.0 {
                    *dragged_idx = Some(idx);
                } else {
                    let (nx, ny) = to_norm(pos);
                    curve.points.push((nx, ny));
                    curve.sort_points();
                    let new_idx = curve
                        .points
                        .iter()
                        .position(|p| (p.0 - nx).abs() < 1e-4 && (p.1 - ny).abs() < 1e-4);
                    *dragged_idx = new_idx;
                }
            }
        }
    }

    if response.dragged() {
        if let (Some(idx), Some(pos)) = (*dragged_idx, response.interact_pointer_pos()) {
            if idx < curve.points.len() {
                let (nx, ny) = to_norm(pos);
                let last = curve.points.len() - 1;
                if idx == 0 {
                    curve.points[0].1 = ny;
                } else if idx == last {
                    curve.points[last].1 = ny;
                } else {
                    let min_x = (curve.points[idx - 1].0 + 0.005).min(0.995);
                    let max_x = (curve.points[idx + 1].0 - 0.005).max(min_x);
                    curve.points[idx] = (nx.clamp(min_x, max_x), ny);
                }
            }
        }
    }

    if response.drag_stopped() {
        *dragged_idx = None;
    }

    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        p.rect_filled(rect, 4.0, egui::Color32::from_rgb(20, 22, 26));
        p.rect_stroke(
            rect,
            4.0,
            egui::Stroke::new(1.0_f32, egui::Color32::from_gray(65)),
        );

        // 4x4 grid
        for i in 1..4 {
            let f = i as f32 / 4.0;
            p.line_segment(
                [to_screen(f, 0.0), to_screen(f, 1.0)],
                egui::Stroke::new(1.0_f32, egui::Color32::from_gray(38)),
            );
            p.line_segment(
                [to_screen(0.0, f), to_screen(1.0, f)],
                egui::Stroke::new(1.0_f32, egui::Color32::from_gray(38)),
            );
        }
        // Diagonal reference
        p.line_segment(
            [to_screen(0.0, 0.0), to_screen(1.0, 1.0)],
            egui::Stroke::new(1.0_f32, egui::Color32::from_gray(58)),
        );

        // Sampled spline polyline
        let steps = 64usize;
        let mut pts = Vec::with_capacity(steps + 1);
        for s in 0..=steps {
            let x = s as f32 / steps as f32;
            let y = curve.evaluate(x);
            pts.push(to_screen(x, y));
        }
        p.add(egui::Shape::line(
            pts,
            egui::Stroke::new(2.0_f32, line_color),
        ));

        // Control points
        for &(px, py) in &curve.points {
            let sp = to_screen(px, py);
            p.circle_filled(sp, 4.5, line_color);
            p.circle_stroke(sp, 4.5, egui::Stroke::new(1.2_f32, egui::Color32::BLACK));
        }
    }
    ui.label(
        egui::RichText::new("Click: add/drag point | Right-click: remove")
            .small()
            .weak(),
    );
}

fn main() -> eframe::Result<()> {
    // winit 0.30 ignores WINIT_UNIX_BACKEND and checks WAYLAND_DISPLAY directly;
    // Wayland's set_visible(false) is a no-op, so prefer X11/XWayland when DISPLAY is set.
    if std::env::var_os("RUSTCAM_FORCE_WAYLAND").is_none() && std::env::var_os("DISPLAY").is_some() {
        std::env::remove_var("WAYLAND_DISPLAY");
        std::env::remove_var("WAYLAND_SOCKET");
    }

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
