use crate::effects::ColorConfig;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConnectionMode {
    Wifi,
    Usb,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PixelFormat {
    Yu12,
    Yuyv,
    Rgb24,
    Mjpeg,
}

impl PixelFormat {
    pub fn label(self) -> &'static str {
        match self {
            PixelFormat::Yu12 => "YU12 (YUV420p)",
            PixelFormat::Yuyv => "YUYV (YUY2)",
            PixelFormat::Rgb24 => "RGB24",
            PixelFormat::Mjpeg => "MJPEG",
        }
    }

    pub fn fourcc(self) -> [u8; 4] {
        match self {
            PixelFormat::Yu12 => *b"YU12",
            PixelFormat::Yuyv => *b"YUYV",
            PixelFormat::Rgb24 => *b"RGB3",
            PixelFormat::Mjpeg => *b"MJPG",
        }
    }

    pub fn from_fourcc(fourcc: u32) -> Option<Self> {
        let bytes = fourcc.to_le_bytes();
        match &bytes {
            b"YU12" => Some(PixelFormat::Yu12),
            b"YUYV" => Some(PixelFormat::Yuyv),
            b"RGB3" => Some(PixelFormat::Rgb24),
            b"MJPG" => Some(PixelFormat::Mjpeg),
            _ => None,
        }
    }

    pub const ALL: [PixelFormat; 4] = [
        PixelFormat::Yu12,
        PixelFormat::Yuyv,
        PixelFormat::Rgb24,
        PixelFormat::Mjpeg,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CameraFacing {
    Back,
    Front,
}

impl CameraFacing {
    pub fn as_str(self) -> &'static str {
        match self {
            CameraFacing::Back => "back",
            CameraFacing::Front => "front",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Rotation {
    Deg0,
    Deg90,
    Deg180,
    Deg270,
}

impl Rotation {
    pub fn label(self) -> &'static str {
        match self {
            Rotation::Deg0 => "0°",
            Rotation::Deg90 => "90°",
            Rotation::Deg180 => "180°",
            Rotation::Deg270 => "270°",
        }
    }

    pub const ALL: [Rotation; 4] = [
        Rotation::Deg0,
        Rotation::Deg90,
        Rotation::Deg180,
        Rotation::Deg270,
    ];
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppConfig {
    pub connection_mode: ConnectionMode,
    pub host: String,
    pub port: u16,
    pub v4l2_device: String,
    pub v4l2_format: PixelFormat,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub quality: u8,
    pub camera: CameraFacing,
    pub rotation: Rotation,
    pub flip_h: bool,
    pub flip_v: bool,
    pub torch: bool,
    pub show_preview: bool,
    #[serde(default = "default_true")]
    pub minimize_to_tray: bool,
    #[serde(default)]
    pub auto_track: bool,
    #[serde(default = "default_track_zoom")]
    pub track_zoom: f32,
    #[serde(default = "default_track_smooth")]
    pub track_smooth: f32,
    #[serde(default)]
    pub color: ColorConfig,
}

fn default_true() -> bool {
    true
}

fn default_track_zoom() -> f32 {
    1.6
}

fn default_track_smooth() -> f32 {
    0.08
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            connection_mode: ConnectionMode::Wifi,
            host: "192.168.1.100".to_string(),
            port: 4747,
            v4l2_device: "/dev/video0".to_string(),
            v4l2_format: PixelFormat::Yu12,
            width: 1280,
            height: 720,
            fps: 30,
            quality: 80,
            camera: CameraFacing::Back,
            rotation: Rotation::Deg0,
            flip_h: false,
            flip_v: false,
            torch: false,
            show_preview: true,
            minimize_to_tray: true,
            auto_track: false,
            track_zoom: 1.6,
            track_smooth: 0.08,
            color: ColorConfig::default(),
        }
    }
}

impl AppConfig {
    fn config_path() -> Option<PathBuf> {
        dirs::config_dir().map(|d| d.join("rustcam").join("config.json"))
    }

    pub fn load() -> Self {
        let Some(path) = Self::config_path() else {
            return Self::default();
        };
        match fs::read_to_string(&path) {
            Ok(data) => serde_json::from_str(&data).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self) {
        let Some(path) = Self::config_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = fs::write(path, json);
        }
    }
}
