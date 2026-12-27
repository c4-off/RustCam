use crate::config::{AppConfig, ConnectionMode, PixelFormat, Rotation};
use crate::effects::apply_effects_rgb;
use crate::protocol::{read_packet, write_packet, MsgType, SetConfigPayload, TelemetryPayload};
use crate::v4l2::{NegotiatedFormat, V4l2Output};
use egui::ColorImage;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, ImageFormat};
use std::io;
use std::net::TcpStream;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone)]
pub enum ConnectionState {
    Disconnected,
    Connecting(String),
    Connected,
    Error(String),
}

#[derive(Debug, Clone)]
pub struct StreamStats {
    pub state: ConnectionState,
    pub negotiated_v4l2: Option<NegotiatedFormat>,
    pub telemetry: Option<TelemetryPayload>,
    pub actual_fps: f32,
    pub kbps: f32,
    pub latency_ms: u64,
    pub frames_received: u64,
    pub frame_width: u32,
    pub frame_height: u32,
}

impl Default for StreamStats {
    fn default() -> Self {
        Self {
            state: ConnectionState::Disconnected,
            negotiated_v4l2: None,
            telemetry: None,
            actual_fps: 0.0,
            kbps: 0.0,
            latency_ms: 0,
            frames_received: 0,
            frame_width: 0,
            frame_height: 0,
        }
    }
}

pub enum StreamCommand {
    UpdateConfig(AppConfig),
    TriggerAutofocus,
    Disconnect,
}

pub struct StreamHandle {
    cmd_tx: mpsc::Sender<StreamCommand>,
    stop_flag: Arc<AtomicBool>,
}

impl StreamHandle {
    pub fn send_config(&self, cfg: AppConfig) {
        let _ = self.cmd_tx.send(StreamCommand::UpdateConfig(cfg));
    }

    pub fn trigger_autofocus(&self) {
        let _ = self.cmd_tx.send(StreamCommand::TriggerAutofocus);
    }

    pub fn stop(&self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        let _ = self.cmd_tx.send(StreamCommand::Disconnect);
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn setup_adb_forward(port: u16) -> Result<(), String> {
    let spec = format!("tcp:{port}");
    let output = Command::new("adb")
        .args(["forward", &spec, &spec])
        .output()
        .map_err(|e| format!("Failed to run adb: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            "adb forward failed (is phone connected with USB debugging?)".to_string()
        } else {
            format!("adb forward failed: {stderr}")
        });
    }
    Ok(())
}

pub fn start_stream(
    initial_config: AppConfig,
    stats: Arc<Mutex<StreamStats>>,
    preview_image: Arc<Mutex<Option<ColorImage>>>,
    repaint_ctx: egui::Context,
) -> StreamHandle {
    let (cmd_tx, cmd_rx) = mpsc::channel::<StreamCommand>();
    let stop_flag = Arc::new(AtomicBool::new(false));
    let stop_clone = Arc::clone(&stop_flag);

    thread::spawn(move || {
        run_stream_worker(
            initial_config,
            cmd_rx,
            stop_clone,
            stats,
            preview_image,
            repaint_ctx,
        );
    });

    StreamHandle { cmd_tx, stop_flag }
}

fn set_state(stats: &Arc<Mutex<StreamStats>>, state: ConnectionState, ctx: &egui::Context) {
    if let Ok(mut s) = stats.lock() {
        s.state = state;
    }
    ctx.request_repaint();
}

fn send_config_packet(writer: &mut TcpStream, cfg: &AppConfig, autofocus: bool) -> io::Result<()> {
    let payload = SetConfigPayload {
        width: cfg.width,
        height: cfg.height,
        fps: cfg.fps,
        quality: cfg.quality,
        camera: cfg.camera.as_str().to_string(),
        torch: cfg.torch,
        autofocus,
    };
    let json = serde_json::to_vec(&payload).unwrap_or_default();
    write_packet(writer, MsgType::SetConfig, now_ms(), &json)
}

fn run_stream_worker(
    initial_config: AppConfig,
    cmd_rx: mpsc::Receiver<StreamCommand>,
    stop_flag: Arc<AtomicBool>,
    stats: Arc<Mutex<StreamStats>>,
    preview_image: Arc<Mutex<Option<ColorImage>>>,
    ctx: egui::Context,
) {
    let mut current_cfg = initial_config.clone();

    let target_addr = match current_cfg.connection_mode {
        ConnectionMode::Usb => {
            set_state(
                &stats,
                ConnectionState::Connecting("Setting up ADB USB forward...".into()),
                &ctx,
            );
            if let Err(err) = setup_adb_forward(current_cfg.port) {
                set_state(&stats, ConnectionState::Error(err), &ctx);
                return;
            }
            format!("127.0.0.1:{}", current_cfg.port)
        }
        ConnectionMode::Wifi => {
            let addr = format!("{}:{}", current_cfg.host.trim(), current_cfg.port);
            set_state(
                &stats,
                ConnectionState::Connecting(format!("Connecting to {addr}...")),
                &ctx,
            );
            addr
        }
    };

    let mut v4l2 = match V4l2Output::open(
        &current_cfg.v4l2_device,
        current_cfg.width,
        current_cfg.height,
        current_cfg.v4l2_format,
    ) {
        Ok(v) => {
            if let Ok(mut s) = stats.lock() {
                s.negotiated_v4l2 = Some(v.negotiated.clone());
            }
            v
        }
        Err(e) => {
            set_state(
                &stats,
                ConnectionState::Error(format!(
                    "V4L2 open {} failed: {e}",
                    current_cfg.v4l2_device
                )),
                &ctx,
            );
            return;
        }
    };

    let stream = match TcpStream::connect_timeout(
        &match target_addr.parse() {
            Ok(a) => a,
            Err(_) => {
                // Fallback to standard connect for hostnames
                match TcpStream::connect(&target_addr) {
                    Ok(s) => {
                        let _ = s.set_nodelay(true);
                        let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
                        return handle_connected(
                            s,
                            &mut current_cfg,
                            &mut v4l2,
                            cmd_rx,
                            stop_flag,
                            stats,
                            preview_image,
                            ctx,
                        );
                    }
                    Err(e) => {
                        set_state(
                            &stats,
                            ConnectionState::Error(format!("Connect {target_addr} failed: {e}")),
                            &ctx,
                        );
                        return;
                    }
                }
            }
        },
        Duration::from_secs(5),
    ) {
        Ok(s) => s,
        Err(e) => {
            set_state(
                &stats,
                ConnectionState::Error(format!("Connect {target_addr} failed: {e}")),
                &ctx,
            );
            return;
        }
    };

    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));

    handle_connected(
        stream,
        &mut current_cfg,
        &mut v4l2,
        cmd_rx,
        stop_flag,
        stats,
        preview_image,
        ctx,
    );
}

#[allow(clippy::too_many_arguments)]
fn handle_connected(
    mut reader: TcpStream,
    current_cfg: &mut AppConfig,
    v4l2: &mut V4l2Output,
    cmd_rx: mpsc::Receiver<StreamCommand>,
    stop_flag: Arc<AtomicBool>,
    stats: Arc<Mutex<StreamStats>>,
    preview_image: Arc<Mutex<Option<ColorImage>>>,
    ctx: egui::Context,
) {
    let Ok(mut writer) = reader.try_clone() else {
        set_state(
            &stats,
            ConnectionState::Error("Failed to clone TCP socket".into()),
            &ctx,
        );
        return;
    };

    if let Err(e) = send_config_packet(&mut writer, current_cfg, false) {
        set_state(
            &stats,
            ConnectionState::Error(format!("Failed to send initial config: {e}")),
            &ctx,
        );
        return;
    }

    set_state(&stats, ConnectionState::Connected, &ctx);

    let cfg_shared = Arc::new(Mutex::new(current_cfg.clone()));
    let cfg_for_writer = Arc::clone(&cfg_shared);
    let stop_for_writer = Arc::clone(&stop_flag);

    // Control + Ping thread
    let writer_handle = thread::spawn(move || {
        let mut last_ping = Instant::now();
        while !stop_for_writer.load(Ordering::Relaxed) {
            match cmd_rx.recv_timeout(Duration::from_millis(100)) {
                Ok(StreamCommand::UpdateConfig(new_cfg)) => {
                    if let Ok(mut guard) = cfg_for_writer.lock() {
                        *guard = new_cfg.clone();
                    }
                    if send_config_packet(&mut writer, &new_cfg, false).is_err() {
                        break;
                    }
                }
                Ok(StreamCommand::TriggerAutofocus) => {
                    let cfg_snap = cfg_for_writer.lock().map(|g| g.clone()).ok();
                    if let Some(c) = cfg_snap {
                        if send_config_packet(&mut writer, &c, true).is_err() {
                            break;
                        }
                    }
                }
                Ok(StreamCommand::Disconnect) => {
                    stop_for_writer.store(true, Ordering::Relaxed);
                    break;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }

            if last_ping.elapsed() >= Duration::from_secs(2) {
                if write_packet(&mut writer, MsgType::Ping, now_ms(), &[]).is_err() {
                    break;
                }
                last_ping = Instant::now();
            }
        }
        let _ = writer.shutdown(std::net::Shutdown::Both);
    });

    // Latest-frame mailbox: TCP reader thread drains socket immediately and overwrites old frames
    // so decoding/V4L2 never builds up a multi-second TCP buffer backlog.
    let latest_frame: Arc<Mutex<Option<Vec<u8>>>> = Arc::new(Mutex::new(None));
    let frame_signal = Arc::new((Mutex::new(false), std::sync::Condvar::new()));

    let latest_for_reader = Arc::clone(&latest_frame);
    let signal_for_reader = Arc::clone(&frame_signal);
    let stop_for_reader = Arc::clone(&stop_flag);
    let stats_for_reader = Arc::clone(&stats);
    let ctx_for_reader = ctx.clone();

    let reader_handle = thread::spawn(move || {
        let mut win_start = Instant::now();
        let mut win_frames = 0u32;
        let mut win_bytes = 0usize;

        while !stop_for_reader.load(Ordering::Relaxed) {
            match read_packet(&mut reader) {
                Ok(pkt) => match pkt.msg_type {
                    MsgType::VideoFrame => {
                        win_frames += 1;
                        win_bytes += pkt.payload.len();

                        if let Ok(mut slot) = latest_for_reader.lock() {
                            *slot = Some(pkt.payload);
                        }
                        let (lock, cvar) = &*signal_for_reader;
                        if let Ok(mut ready) = lock.lock() {
                            *ready = true;
                            cvar.notify_one();
                        }

                        let elapsed = win_start.elapsed().as_secs_f32();
                        if let Ok(mut s) = stats_for_reader.lock() {
                            s.frames_received += 1;
                            if elapsed >= 1.0 {
                                s.actual_fps = win_frames as f32 / elapsed;
                                s.kbps = (win_bytes as f32 * 8.0 / 1000.0) / elapsed;
                                win_frames = 0;
                                win_bytes = 0;
                                win_start = Instant::now();
                            }
                        }
                        ctx_for_reader.request_repaint();
                    }
                    MsgType::Telemetry => {
                        if let Ok(t) = serde_json::from_slice::<TelemetryPayload>(&pkt.payload) {
                            if let Ok(mut s) = stats_for_reader.lock() {
                                s.telemetry = Some(t);
                            }
                            ctx_for_reader.request_repaint();
                        }
                    }
                    MsgType::Pong => {
                        let rtt = now_ms().saturating_sub(pkt.timestamp);
                        if let Ok(mut s) = stats_for_reader.lock() {
                            s.latency_ms = rtt;
                        }
                        ctx_for_reader.request_repaint();
                    }
                    _ => {}
                },
                Err(ref e)
                    if e.kind() == io::ErrorKind::WouldBlock
                        || e.kind() == io::ErrorKind::TimedOut =>
                {
                    continue;
                }
                Err(e) => {
                    if !stop_for_reader.load(Ordering::Relaxed) {
                        set_state(
                            &stats_for_reader,
                            ConnectionState::Error(format!("Connection lost: {e}")),
                            &ctx_for_reader,
                        );
                    }
                    break;
                }
            }
        }
        stop_for_reader.store(true, Ordering::Relaxed);
        let (lock, cvar) = &*signal_for_reader;
        if let Ok(mut ready) = lock.lock() {
            *ready = true;
            cvar.notify_all();
        }
    });

    let mut frame_counter: u64 = 0;

    while !stop_flag.load(Ordering::Relaxed) {
        let jpeg_opt = {
            let (lock, cvar) = &*frame_signal;
            let mut ready = match lock.lock() {
                Ok(g) => g,
                Err(_) => break,
            };
            while !*ready && !stop_flag.load(Ordering::Relaxed) {
                ready = match cvar.wait_timeout(ready, Duration::from_millis(200)) {
                    Ok((g, _)) => g,
                    Err(poisoned) => poisoned.into_inner().0,
                };
            }
            *ready = false;
            latest_frame.lock().ok().and_then(|mut slot| slot.take())
        };

        let Some(jpeg_bytes) = jpeg_opt else {
            continue;
        };
        frame_counter = frame_counter.wrapping_add(1);

        let cfg_snap = cfg_shared
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|_| current_cfg.clone());

        // Reopen V4L2 if device or format changed
        if cfg_snap.v4l2_format != current_cfg.v4l2_format
            || cfg_snap.v4l2_device != current_cfg.v4l2_device
            || cfg_snap.width != current_cfg.width
            || cfg_snap.height != current_cfg.height
        {
            *current_cfg = cfg_snap.clone();
            if let Ok(new_v4l2) = V4l2Output::open(
                &cfg_snap.v4l2_device,
                cfg_snap.width,
                cfg_snap.height,
                cfg_snap.v4l2_format,
            ) {
                *v4l2 = new_v4l2;
                if let Ok(mut s) = stats.lock() {
                    s.negotiated_v4l2 = Some(v4l2.negotiated.clone());
                }
            }
        }

        let no_transform =
            cfg_snap.rotation == Rotation::Deg0 && !cfg_snap.flip_h && !cfg_snap.flip_v;
        let no_effects = cfg_snap.color.is_identity();

        // Fast path: raw MJPEG passthrough when preview is off & no transform & no effects
        if v4l2.negotiated.format == PixelFormat::Mjpeg
            && !cfg_snap.show_preview
            && no_transform
            && no_effects
        {
            let _ = v4l2.write_raw(&jpeg_bytes);
        } else if let Ok(mut dyn_img) =
            image::load_from_memory_with_format(&jpeg_bytes, ImageFormat::Jpeg)
        {
            dyn_img = apply_transforms(
                dyn_img,
                cfg_snap.rotation,
                cfg_snap.flip_h,
                cfg_snap.flip_v,
            );

            let src_w = dyn_img.width();
            let src_h = dyn_img.height();

            if !no_effects {
                let mut rgb_img = dyn_img.to_rgb8();
                apply_effects_rgb(
                    rgb_img.as_mut(),
                    src_w,
                    src_h,
                    &cfg_snap.color,
                    frame_counter,
                );
                dyn_img = DynamicImage::ImageRgb8(rgb_img);
            }

            if cfg_snap.show_preview {
                let need_preview = preview_image
                    .try_lock()
                    .map(|p| p.is_none())
                    .unwrap_or(false);
                if need_preview {
                    let rgba = dyn_img.to_rgba8();
                    let color_img = ColorImage::from_rgba_unmultiplied(
                        [src_w as usize, src_h as usize],
                        rgba.as_raw(),
                    );
                    if let Ok(mut p) = preview_image.lock() {
                        *p = Some(color_img);
                    }
                }
            }

            let target_w = v4l2.negotiated.width;
            let target_h = v4l2.negotiated.height;

            if v4l2.negotiated.format == PixelFormat::Mjpeg {
                if no_transform && no_effects && src_w == target_w && src_h == target_h {
                    let _ = v4l2.write_raw(&jpeg_bytes);
                } else {
                    let resized = if src_w != target_w || src_h != target_h {
                        dyn_img.resize_to_fill(target_w, target_h, FilterType::Triangle)
                    } else {
                        dyn_img
                    };
                    let mut jpeg_buf = Vec::new();
                    let mut enc =
                        JpegEncoder::new_with_quality(&mut jpeg_buf, cfg_snap.quality);
                    if enc.encode_image(&resized).is_ok() {
                        let _ = v4l2.write_raw(&jpeg_buf);
                    }
                }
            } else {
                let rgb_img = if src_w != target_w || src_h != target_h {
                    dyn_img
                        .resize_to_fill(target_w, target_h, FilterType::Triangle)
                        .to_rgb8()
                } else {
                    dyn_img.to_rgb8()
                };
                let _ = v4l2.write_rgb(rgb_img.as_raw());
            }

            if let Ok(mut s) = stats.lock() {
                s.frame_width = src_w;
                s.frame_height = src_h;
            }
        }
    }

    stop_flag.store(true, Ordering::Relaxed);
    let _ = writer_handle.join();
    let _ = reader_handle.join();
    if let Ok(mut s) = stats.lock() {
        if matches!(s.state, ConnectionState::Connected | ConnectionState::Connecting(_)) {
            s.state = ConnectionState::Disconnected;
        }
    }
    ctx.request_repaint();
}

fn apply_transforms(
    mut img: DynamicImage,
    rotation: Rotation,
    flip_h: bool,
    flip_v: bool,
) -> DynamicImage {
    img = match rotation {
        Rotation::Deg0 => img,
        Rotation::Deg90 => img.rotate90(),
        Rotation::Deg180 => img.rotate180(),
        Rotation::Deg270 => img.rotate270(),
    };
    if flip_h {
        img = img.fliph();
    }
    if flip_v {
        img = img.flipv();
    }
    img
}
