use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShaderEffect {
    None,
    Cinema,
    Sepia,
    Grayscale,
    NightVision,
    Thermal,
    CrtScanlines,
    Pixelate,
    Posterize,
    EdgeDetect,
    Glitch,
    Invert,
}

impl ShaderEffect {
    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Cinema => "Cinema (Teal & Orange)",
            Self::Sepia => "Vintage Sepia",
            Self::Grayscale => "B&W Noir",
            Self::NightVision => "Night Vision (NVG)",
            Self::Thermal => "Thermal / Heatmap",
            Self::CrtScanlines => "CRT Scanlines + Chromatic",
            Self::Pixelate => "Pixelate",
            Self::Posterize => "Posterize",
            Self::EdgeDetect => "Neon Edges (Sobel)",
            Self::Glitch => "RGB Glitch",
            Self::Invert => "Negative / Invert",
        }
    }

    pub const ALL: [ShaderEffect; 12] = [
        Self::None,
        Self::Cinema,
        Self::Sepia,
        Self::Grayscale,
        Self::NightVision,
        Self::Thermal,
        Self::CrtScanlines,
        Self::Pixelate,
        Self::Posterize,
        Self::EdgeDetect,
        Self::Glitch,
        Self::Invert,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GradePreset {
    Default,
    TealAndOrange,
    Kodak2383,
    MoodyDark,
    WarmGolden,
    CleanBroadcast,
    BleachBypass,
}

impl GradePreset {
    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "Default (Neutral)",
            Self::TealAndOrange => "Teal & Orange",
            Self::Kodak2383 => "Kodak 2383 Film",
            Self::MoodyDark => "Moody Dark",
            Self::WarmGolden => "Warm Golden Hour",
            Self::CleanBroadcast => "Clean Broadcast",
            Self::BleachBypass => "Bleach Bypass",
        }
    }

    pub const ALL: [GradePreset; 7] = [
        Self::Default,
        Self::TealAndOrange,
        Self::Kodak2383,
        Self::MoodyDark,
        Self::WarmGolden,
        Self::CleanBroadcast,
        Self::BleachBypass,
    ];
}

/// DaVinci Resolve style color wheel state: (x, y) in unit circle + master luminance offset.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColorWheel {
    pub x: f32,
    pub y: f32,
    pub master: f32,
}

impl Default for ColorWheel {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            master: 0.0,
        }
    }
}

impl ColorWheel {
    pub fn is_neutral(&self) -> bool {
        self.x.abs() < 1e-3 && self.y.abs() < 1e-3 && self.master.abs() < 1e-3
    }

    /// Converts (x, y) wheel coordinates into zero-sum RGB tint offsets matching the drawn HSV wheel.
    pub fn rgb_offset(&self) -> [f32; 3] {
        let sat = (self.x * self.x + self.y * self.y).sqrt().min(1.0);
        if sat < 1e-4 {
            return [0.0, 0.0, 0.0];
        }
        // Screen Y is down, so negate y so top = +90 deg
        let mut hue = (-self.y).atan2(self.x) / std::f32::consts::TAU;
        if hue < 0.0 {
            hue += 1.0;
        }
        let (r, g, b) = hsv_to_rgb_f32(hue, 1.0, 1.0);
        let mean = (r + g + b) / 3.0;
        [(r - mean) * sat, (g - mean) * sat, (b - mean) * sat]
    }
}

pub fn hsv_to_rgb_f32(h: f32, s: f32, v: f32) -> (f32, f32, f32) {
    let h6 = (h.fract() + 1.0).fract() * 6.0;
    let i = h6.floor() as i32;
    let f = h6 - i as f32;
    let p = v * (1.0 - s);
    let q = v * (1.0 - s * f);
    let t = v * (1.0 - s * (1.0 - f));
    match i % 6 {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    }
}

pub const SELECTIVE_BANDS: [(&str, f32, [u8; 3]); 8] = [
    ("Red", 0.0, [229, 57, 53]),
    ("Orange", 30.0, [251, 140, 0]),
    ("Yellow", 60.0, [253, 216, 53]),
    ("Green", 120.0, [67, 160, 71]),
    ("Cyan", 180.0, [0, 172, 193]),
    ("Blue", 240.0, [30, 136, 229]),
    ("Purple", 275.0, [142, 36, 170]),
    ("Magenta", 315.0, [216, 27, 96]),
];

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SelectiveColor {
    pub hue_shift: f32,  // -60.0 .. 60.0 deg
    pub saturation: f32, // -1.0 .. 1.0
    pub luminance: f32,  // -1.0 .. 1.0
    pub range: f32,      // 15.0 .. 90.0 deg (default 40.0)
}

impl Default for SelectiveColor {
    fn default() -> Self {
        Self {
            hue_shift: 0.0,
            saturation: 0.0,
            luminance: 0.0,
            range: 40.0,
        }
    }
}

impl SelectiveColor {
    pub fn is_neutral(&self) -> bool {
        self.hue_shift.abs() < 1e-2
            && self.saturation.abs() < 1e-3
            && self.luminance.abs() < 1e-3
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GradingMode {
    Wheels,
    Curves,
}

impl Default for GradingMode {
    fn default() -> Self {
        Self::Wheels
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SplineCurve {
    pub points: Vec<(f32, f32)>,
}

impl Default for SplineCurve {
    fn default() -> Self {
        Self {
            points: vec![(0.0, 0.0), (1.0, 1.0)],
        }
    }
}

impl SplineCurve {
    pub fn is_identity(&self) -> bool {
        self.points.len() == 2
            && self.points[0].0.abs() < 1e-3
            && self.points[0].1.abs() < 1e-3
            && (self.points[1].0 - 1.0).abs() < 1e-3
            && (self.points[1].1 - 1.0).abs() < 1e-3
    }

    pub fn sort_points(&mut self) {
        self.points
            .sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    }

    /// Evaluates the curve at `x` in `[0.0, 1.0]` using Catmull-Rom / monotone-clamped interpolation.
    pub fn evaluate(&self, x: f32) -> f32 {
        let pts = &self.points;
        if pts.is_empty() {
            return x;
        }
        if pts.len() == 1 {
            return pts[0].1.clamp(0.0, 1.0);
        }
        let x = x.clamp(0.0, 1.0);
        if x <= pts[0].0 {
            return pts[0].1.clamp(0.0, 1.0);
        }
        let last = pts.len() - 1;
        if x >= pts[last].0 {
            return pts[last].1.clamp(0.0, 1.0);
        }

        // Find segment [i, i+1]
        let mut i = 0;
        while i + 1 < pts.len() && pts[i + 1].0 < x {
            i += 1;
        }
        let (x0, y0) = pts[i];
        let (x1, y1) = pts[i + 1];
        let dx = (x1 - x0).max(1e-5);
        let t = ((x - x0) / dx).clamp(0.0, 1.0);

        let y_prev = if i > 0 { pts[i - 1].1 } else { y0 - (y1 - y0) };
        let y_next = if i + 2 < pts.len() {
            pts[i + 2].1
        } else {
            y1 + (y1 - y0)
        };

        // Catmull-Rom spline
        let t2 = t * t;
        let t3 = t2 * t;
        let v = 0.5
            * ((2.0 * y0)
                + (-y_prev + y1) * t
                + (2.0 * y_prev - 5.0 * y0 + 4.0 * y1 - y_next) * t2
                + (-y_prev + 3.0 * y0 - 3.0 * y1 + y_next) * t3);
        v.clamp(0.0, 1.0)
    }

    pub fn build_lut(&self) -> [f32; 256] {
        let mut lut = [0.0_f32; 256];
        for (i, slot) in lut.iter_mut().enumerate() {
            *slot = self.evaluate(i as f32 / 255.0);
        }
        lut
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColorConfig {
    pub grading_mode: GradingMode,

    // DaVinci Resolve 4-Way Color Wheels
    pub lift: ColorWheel,   // Shadows
    pub gamma: ColorWheel,  // Midtones
    pub gain: ColorWheel,   // Highlights
    pub offset: ColorWheel, // Global offset

    // DaVinci Resolve Custom Curves (Y, R, G, B)
    pub curve_y: SplineCurve,
    pub curve_r: SplineCurve,
    pub curve_g: SplineCurve,
    pub curve_b: SplineCurve,

    // DaVinci Resolve Primaries
    pub contrast: f32,     // 0.2 .. 2.0 (default 1.0)
    pub pivot: f32,        // 0.0 .. 1.0 (default 0.435)
    pub saturation: f32,   // 0.0 .. 2.0 (default 1.0)
    pub color_boost: f32,  // -1.0 .. 1.0 (default 0.0)
    pub temperature: f32,  // -1.0 .. 1.0 (default 0.0)
    pub tint: f32,         // -1.0 .. 1.0 (default 0.0)
    pub shadows: f32,      // -1.0 .. 1.0 (default 0.0)
    pub highlights: f32,   // -1.0 .. 1.0 (default 0.0)
    pub hue: f32,          // -180.0 .. 180.0 (default 0.0)
    pub vignette: f32,     // 0.0 .. 1.0 (default 0.0)

    // 8-band Selective Color (Hue vs Hue/Sat/Lum)
    pub selective: [SelectiveColor; 8],

    // Shader FX
    pub effect: ShaderEffect,
    pub effect_intensity: f32,
}

impl Default for ColorConfig {
    fn default() -> Self {
        Self {
            grading_mode: GradingMode::Wheels,
            lift: ColorWheel::default(),
            gamma: ColorWheel::default(),
            gain: ColorWheel::default(),
            offset: ColorWheel::default(),
            curve_y: SplineCurve::default(),
            curve_r: SplineCurve::default(),
            curve_g: SplineCurve::default(),
            curve_b: SplineCurve::default(),
            contrast: 1.0,
            pivot: 0.435,
            saturation: 1.0,
            color_boost: 0.0,
            temperature: 0.0,
            tint: 0.0,
            shadows: 0.0,
            highlights: 0.0,
            hue: 0.0,
            vignette: 0.0,
            selective: [SelectiveColor::default(); 8],
            effect: ShaderEffect::None,
            effect_intensity: 1.0,
        }
    }
}

impl ColorConfig {
    pub fn apply_preset(&mut self, preset: GradePreset) {
        let fx = self.effect;
        let fx_int = self.effect_intensity;
        *self = Self::default();
        self.effect = fx;
        self.effect_intensity = fx_int;

        match preset {
            GradePreset::Default => {}
            GradePreset::TealAndOrange => {
                // Teal in shadows (cyan/blue at ~195 deg -> x < 0, y > 0)
                self.lift = ColorWheel { x: -0.35, y: 0.15, master: -0.04 };
                // Warm orange in highlights (~30 deg -> x > 0, y < 0)
                self.gain = ColorWheel { x: 0.35, y: -0.22, master: 0.08 };
                self.contrast = 1.16;
                self.pivot = 0.435;
                self.color_boost = 0.22;
                self.vignette = 0.25;
            }
            GradePreset::Kodak2383 => {
                self.lift = ColorWheel { x: -0.14, y: 0.06, master: 0.03 };
                self.gamma = ColorWheel { x: 0.12, y: -0.05, master: -0.02 };
                self.gain = ColorWheel { x: 0.22, y: -0.14, master: 0.05 };
                self.contrast = 1.22;
                self.pivot = 0.42;
                self.saturation = 1.08;
                self.highlights = -0.15;
                self.vignette = 0.30;
            }
            GradePreset::MoodyDark => {
                self.lift = ColorWheel { x: -0.20, y: 0.05, master: -0.08 };
                self.gamma = ColorWheel { x: -0.10, y: 0.0, master: -0.10 };
                self.contrast = 1.25;
                self.pivot = 0.48;
                self.saturation = 0.72;
                self.temperature = -0.15;
                self.vignette = 0.45;
            }
            GradePreset::WarmGolden => {
                self.gamma = ColorWheel { x: 0.26, y: -0.16, master: 0.06 };
                self.gain = ColorWheel { x: 0.30, y: -0.20, master: 0.10 };
                self.temperature = 0.25;
                self.contrast = 1.06;
                self.color_boost = 0.18;
            }
            GradePreset::CleanBroadcast => {
                self.contrast = 1.10;
                self.pivot = 0.435;
                self.color_boost = 0.15;
                self.shadows = 0.12;
                self.highlights = -0.10;
            }
            GradePreset::BleachBypass => {
                self.contrast = 1.38;
                self.pivot = 0.45;
                self.saturation = 0.45;
                self.lift = ColorWheel { x: -0.12, y: 0.05, master: -0.05 };
                self.vignette = 0.35;
            }
        }
    }

    pub fn is_identity(&self) -> bool {
        self.lift.is_neutral()
            && self.gamma.is_neutral()
            && self.gain.is_neutral()
            && self.offset.is_neutral()
            && (self.contrast - 1.0).abs() < 1e-3
            && (self.saturation - 1.0).abs() < 1e-3
            && self.color_boost.abs() < 1e-3
            && self.temperature.abs() < 1e-3
            && self.tint.abs() < 1e-3
            && self.shadows.abs() < 1e-3
            && self.highlights.abs() < 1e-3
            && self.hue.abs() < 1e-2
            && self.vignette < 1e-3
            && self.curve_y.is_identity()
            && self.curve_r.is_identity()
            && self.curve_g.is_identity()
            && self.curve_b.is_identity()
            && self.selective.iter().all(|s| s.is_neutral())
            && self.effect == ShaderEffect::None
    }
}

#[inline]
fn clamp_u8(v: f32) -> u8 {
    v.clamp(0.0, 255.0) as u8
}

#[inline]
fn lerp_u8(a: u8, b: u8, t: f32) -> u8 {
    clamp_u8(a as f32 + (b as f32 - a as f32) * t)
}

fn build_davinci_luts(cfg: &ColorConfig) -> ([u8; 256], [u8; 256], [u8; 256]) {
    let mut lut_r = [0u8; 256];
    let mut lut_g = [0u8; 256];
    let mut lut_b = [0u8; 256];

    let lift_rgb = cfg.lift.rgb_offset();
    let gamma_rgb = cfg.gamma.rgb_offset();
    let gain_rgb = cfg.gain.rgb_offset();
    let offset_rgb = cfg.offset.rgb_offset();

    let wb_gain = [
        1.0 + cfg.temperature * 0.28 + cfg.tint * 0.14,
        1.0 - cfg.tint * 0.22,
        1.0 - cfg.temperature * 0.28 + cfg.tint * 0.14,
    ];

    let pivot = cfg.pivot.clamp(0.05, 0.95);
    let contrast = cfg.contrast.clamp(0.1, 2.5);

    let y_curve_active = !cfg.curve_y.is_identity();
    let y_curve_lut = if y_curve_active {
        Some(cfg.curve_y.build_lut())
    } else {
        None
    };

    for ch in 0..3 {
        let lift = cfg.lift.master * 0.35 + lift_rgb[ch] * 0.28;
        let gamma = (1.0 + cfg.gamma.master * 0.75 + gamma_rgb[ch] * 0.55).clamp(0.2, 3.0);
        let inv_gamma = 1.0 / gamma;
        let gain = (1.0 + cfg.gain.master * 0.85 + gain_rgb[ch] * 0.55).max(0.05);
        let offset = cfg.offset.master * 0.30 + offset_rgb[ch] * 0.22;
        let wb = wb_gain[ch];
        let ch_curve = match ch {
            0 => &cfg.curve_r,
            1 => &cfg.curve_g,
            _ => &cfg.curve_b,
        };
        let ch_curve_lut = if !ch_curve.is_identity() {
            Some(ch_curve.build_lut())
        } else {
            None
        };

        let target = match ch {
            0 => &mut lut_r,
            1 => &mut lut_g,
            _ => &mut lut_b,
        };

        for i in 0..256 {
            let mut v = (i as f32) / 255.0;
            // 1. White balance (Temp / Tint)
            v *= wb;
            // 2. Lift (shadows): out = v + lift * (1 - v)
            v = v + lift * (1.0 - v);
            // 3. Gain (highlights)
            v *= gain;
            // 4. Offset (global)
            v += offset;
            // 5. Gamma (midtones)
            v = v.clamp(0.0, 1.0).powf(inv_gamma);
            // 6. Contrast around Pivot
            v = (v - pivot) * contrast + pivot;
            // 7. Shadows / Highlights recovery
            let vc = v.clamp(0.0, 1.0);
            if cfg.shadows.abs() > 1e-3 {
                let s_mask = (1.0 - vc) * (1.0 - vc);
                v += cfg.shadows * 0.35 * s_mask;
            }
            if cfg.highlights.abs() > 1e-3 {
                let h_mask = vc * vc;
                v += cfg.highlights * 0.35 * h_mask;
            }
            // 8. Master Luma Curve + Per-Channel RGB Curve
            if let Some(ylut) = &y_curve_lut {
                let idx = clamp_u8(v * 255.0) as usize;
                v = ylut[idx];
            }
            if let Some(clut) = &ch_curve_lut {
                let idx = clamp_u8(v * 255.0) as usize;
                v = clut[idx];
            }
            target[i] = clamp_u8(v * 255.0);
        }
    }

    (lut_r, lut_g, lut_b)
}

/// Precomputed 33x33x33 3D Color LUT (DaVinci Resolve style) for fast real-time grading.
pub struct BakedColorLut {
    table: Vec<u8>, // 33 * 33 * 33 * 3 bytes (~108 KB, fits in L2 cache)
}

const LUT_N: usize = 33;

const fn build_coord_table() -> [(u8, u16); 256] {
    let mut out = [(0u8, 0u16); 256];
    let mut c = 0usize;
    while c < 256 {
        let scaled = c * 32;
        let idx = scaled / 255;
        let rem = scaled % 255;
        if idx >= 32 {
            out[c] = (31, 256);
        } else {
            let frac = (rem * 256 + 127) / 255;
            out[c] = (idx as u8, frac as u16);
        }
        c += 1;
    }
    out
}

static COORD_LUT: [(u8, u16); 256] = build_coord_table();

impl BakedColorLut {
    pub fn bake(cfg: &ColorConfig) -> Self {
        let mut table = vec![0u8; LUT_N * LUT_N * LUT_N * 3];
        for r_i in 0..LUT_N {
            let r = ((r_i * 255 + 16) / 32) as u8;
            for g_i in 0..LUT_N {
                let g = ((g_i * 255 + 16) / 32) as u8;
                for b_i in 0..LUT_N {
                    let b = ((b_i * 255 + 16) / 32) as u8;
                    let idx = ((r_i * LUT_N + g_i) * LUT_N + b_i) * 3;
                    table[idx] = r;
                    table[idx + 1] = g;
                    table[idx + 2] = b;
                }
            }
        }
        apply_grading_slow(&mut table, cfg);
        Self { table }
    }

    /// Applies the baked 3D LUT in-place across multiple CPU threads using zero-division u32 interpolation.
    pub fn apply_rgb_parallel(&self, rgb: &mut [u8]) {
        let total_px = rgb.len() / 3;
        if total_px < 100_000 {
            self.apply_rgb(rgb);
            return;
        }
        let threads = std::thread::available_parallelism()
            .map(|n| n.get().clamp(2, 6))
            .unwrap_or(4);
        let px_per_chunk = (total_px + threads - 1) / threads;
        let bytes_per_chunk = px_per_chunk * 3;
        std::thread::scope(|s| {
            for chunk in rgb.chunks_mut(bytes_per_chunk) {
                s.spawn(move || {
                    self.apply_rgb(chunk);
                });
            }
        });
    }

    /// Applies the baked 3D LUT in-place on an RGB24 buffer using zero-division u32 trilinear interpolation.
    pub fn apply_rgb(&self, rgb: &mut [u8]) {
        const S1: usize = LUT_N * 3;
        const S2: usize = LUT_N * LUT_N * 3;
        let t = &self.table;

        for px in rgb.chunks_exact_mut(3) {
            let (r0, rf) = COORD_LUT[px[0] as usize];
            let (g0, gf) = COORD_LUT[px[1] as usize];
            let (b0, bf) = COORD_LUT[px[2] as usize];

            let rf = rf as u32;
            let gf = gf as u32;
            let bf = bf as u32;
            let ri = 256 - rf;
            let gi = 256 - gf;
            let bi = 256 - bf;

            let base = (r0 as usize) * S2 + (g0 as usize) * S1 + (b0 as usize) * 3;
            let i000 = base;
            let i001 = base + 3;
            let i010 = base + S1;
            let i011 = base + S1 + 3;
            let i100 = base + S2;
            let i101 = base + S2 + 3;
            let i110 = base + S2 + S1;
            let i111 = base + S2 + S1 + 3;

            let w000 = ri * gi * bi;
            let w001 = ri * gi * bf;
            let w010 = ri * gf * bi;
            let w011 = ri * gf * bf;
            let w100 = rf * gi * bi;
            let w101 = rf * gi * bf;
            let w110 = rf * gf * bi;
            let w111 = rf * gf * bf;

            let r = (t[i000] as u32 * w000
                + t[i001] as u32 * w001
                + t[i010] as u32 * w010
                + t[i011] as u32 * w011
                + t[i100] as u32 * w100
                + t[i101] as u32 * w101
                + t[i110] as u32 * w110
                + t[i111] as u32 * w111)
                >> 24;
            let g = (t[i000 + 1] as u32 * w000
                + t[i001 + 1] as u32 * w001
                + t[i010 + 1] as u32 * w010
                + t[i011 + 1] as u32 * w011
                + t[i100 + 1] as u32 * w100
                + t[i101 + 1] as u32 * w101
                + t[i110 + 1] as u32 * w110
                + t[i111 + 1] as u32 * w111)
                >> 24;
            let b = (t[i000 + 2] as u32 * w000
                + t[i001 + 2] as u32 * w001
                + t[i010 + 2] as u32 * w010
                + t[i011 + 2] as u32 * w011
                + t[i100 + 2] as u32 * w100
                + t[i101 + 2] as u32 * w101
                + t[i110 + 2] as u32 * w110
                + t[i111 + 2] as u32 * w111)
                >> 24;

            px[0] = r as u8;
            px[1] = g as u8;
            px[2] = b as u8;
        }
    }
}

impl ColorConfig {
    pub fn has_grading(&self) -> bool {
        !self.lift.is_neutral()
            || !self.gamma.is_neutral()
            || !self.gain.is_neutral()
            || !self.offset.is_neutral()
            || (self.contrast - 1.0).abs() >= 1e-3
            || (self.saturation - 1.0).abs() >= 1e-3
            || self.color_boost.abs() >= 1e-3
            || self.temperature.abs() >= 1e-3
            || self.tint.abs() >= 1e-3
            || self.shadows.abs() >= 1e-3
            || self.highlights.abs() >= 1e-3
            || self.hue.abs() >= 1e-2
            || !self.curve_y.is_identity()
            || !self.curve_r.is_identity()
            || !self.curve_g.is_identity()
            || !self.curve_b.is_identity()
            || self.selective.iter().any(|s| !s.is_neutral())
    }
}

/// Applies DaVinci Resolve style color grading (LUT-bakeable part) in-place on an RGB24 buffer.
fn apply_grading_slow(rgb: &mut [u8], cfg: &ColorConfig) {

    let (lut_r, lut_g, lut_b) = build_davinci_luts(cfg);
    let do_sat = (cfg.saturation - 1.0).abs() >= 1e-3;
    let do_boost = cfg.color_boost.abs() >= 1e-3;
    let do_hue = cfg.hue.abs() >= 1e-2;

    let sat = cfg.saturation;
    let boost = cfg.color_boost;

    // Precompute 3x3 hue rotation matrix if needed
    let hue_rad = cfg.hue.to_radians();
    let cos_a = hue_rad.cos();
    let sin_a = hue_rad.sin();
    let m00 = cos_a + (1.0 - cos_a) / 3.0;
    let m01 = (1.0 - cos_a) / 3.0 - (1.0_f32 / 3.0).sqrt() * sin_a;
    let m02 = (1.0 - cos_a) / 3.0 + (1.0_f32 / 3.0).sqrt() * sin_a;

    // Pass 1: DaVinci LUT + Saturation + Color Boost + Hue
    for px in rgb.chunks_exact_mut(3) {
        let mut r = lut_r[px[0] as usize] as f32;
        let mut g = lut_g[px[1] as usize] as f32;
        let mut b = lut_b[px[2] as usize] as f32;

        if do_hue {
            let nr = r * m00 + g * m01 + b * m02;
            let ng = r * m02 + g * m00 + b * m01;
            let nb = r * m01 + g * m02 + b * m00;
            r = nr;
            g = ng;
            b = nb;
        }

        if do_sat || do_boost {
            let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            let mut eff_sat = sat;
            if do_boost {
                let max_c = r.max(g).max(b);
                let min_c = r.min(g).min(b);
                let px_sat = if max_c > 1.0 { (max_c - min_c) / max_c } else { 0.0 };
                eff_sat *= 1.0 + boost * (1.0 - px_sat);
            }
            r = luma + (r - luma) * eff_sat;
            g = luma + (g - luma) * eff_sat;
            b = luma + (b - luma) * eff_sat;
        }

        px[0] = clamp_u8(r);
        px[1] = clamp_u8(g);
        px[2] = clamp_u8(b);
    }

    // Pass 1.5: 8-Band Selective Color (Hue vs Hue/Sat/Lum)
    if cfg.selective.iter().any(|s| !s.is_neutral()) {
        for px in rgb.chunks_exact_mut(3) {
            let r = px[0] as f32 / 255.0;
            let g = px[1] as f32 / 255.0;
            let b = px[2] as f32 / 255.0;
            let max_c = r.max(g).max(b);
            let min_c = r.min(g).min(b);
            let delta = max_c - min_c;
            if max_c < 0.02 || delta < 0.02 {
                continue;
            }
            let sat_px = delta / max_c;
            if sat_px < 0.05 {
                continue;
            }
            let mut h_deg = if (max_c - r).abs() < 1e-6 {
                60.0 * (((g - b) / delta) % 6.0)
            } else if (max_c - g).abs() < 1e-6 {
                60.0 * (((b - r) / delta) + 2.0)
            } else {
                60.0 * (((r - g) / delta) + 4.0)
            };
            if h_deg < 0.0 {
                h_deg += 360.0;
            }

            let sat_gate = (sat_px / 0.25).min(1.0);
            let mut h_shift = 0.0_f32;
            let mut s_adj = 0.0_f32;
            let mut v_adj = 0.0_f32;

            for (idx, band) in cfg.selective.iter().enumerate() {
                if band.is_neutral() {
                    continue;
                }
                let center = SELECTIVE_BANDS[idx].1;
                let mut d = (h_deg - center).abs();
                if d > 180.0 {
                    d = 360.0 - d;
                }
                let range = band.range.max(10.0);
                if d < range {
                    let t = 1.0 - d / range;
                    let w = t * t * (3.0 - 2.0 * t) * sat_gate; // smoothstep
                    h_shift += band.hue_shift * w;
                    s_adj += band.saturation * w;
                    v_adj += band.luminance * w;
                }
            }

            if h_shift.abs() > 1e-3 || s_adj.abs() > 1e-4 || v_adj.abs() > 1e-4 {
                let new_h = ((h_deg + h_shift) / 360.0).rem_euclid(1.0);
                let new_s = (sat_px * (1.0 + s_adj)).clamp(0.0, 1.0);
                let new_v = (max_c * (1.0 + v_adj * 0.65)).clamp(0.0, 1.0);
                let (nr, ng, nb) = hsv_to_rgb_f32(new_h, new_s, new_v);
                px[0] = clamp_u8(nr * 255.0);
                px[1] = clamp_u8(ng * 255.0);
                px[2] = clamp_u8(nb * 255.0);
            }
        }
    }
}

/// Applies shader effects and vignette (spatial / frame-dependent passes) in-place on an RGB24 buffer.
pub fn apply_shaders_and_vignette(rgb: &mut [u8], w: u32, h: u32, cfg: &ColorConfig, frame_idx: u64) {
    if w == 0 || h == 0 {
        return;
    }

    // Pass 2: Shader effect
    let intensity = cfg.effect_intensity.clamp(0.0, 1.0);
    if cfg.effect != ShaderEffect::None && intensity > 1e-3 {
        let wu = w as usize;
        let hu = h as usize;
        match cfg.effect {
            ShaderEffect::None => {}
            ShaderEffect::Invert => {
                for px in rgb.chunks_exact_mut(3) {
                    px[0] = lerp_u8(px[0], 255 - px[0], intensity);
                    px[1] = lerp_u8(px[1], 255 - px[1], intensity);
                    px[2] = lerp_u8(px[2], 255 - px[2], intensity);
                }
            }
            ShaderEffect::Grayscale => {
                for px in rgb.chunks_exact_mut(3) {
                    let y = clamp_u8(0.299 * px[0] as f32 + 0.587 * px[1] as f32 + 0.114 * px[2] as f32);
                    px[0] = lerp_u8(px[0], y, intensity);
                    px[1] = lerp_u8(px[1], y, intensity);
                    px[2] = lerp_u8(px[2], y, intensity);
                }
            }
            ShaderEffect::Sepia => {
                for px in rgb.chunks_exact_mut(3) {
                    let (r, g, b) = (px[0] as f32, px[1] as f32, px[2] as f32);
                    let sr = clamp_u8(0.393 * r + 0.769 * g + 0.189 * b);
                    let sg = clamp_u8(0.349 * r + 0.686 * g + 0.168 * b);
                    let sb = clamp_u8(0.272 * r + 0.534 * g + 0.131 * b);
                    px[0] = lerp_u8(px[0], sr, intensity);
                    px[1] = lerp_u8(px[1], sg, intensity);
                    px[2] = lerp_u8(px[2], sb, intensity);
                }
            }
            ShaderEffect::Cinema => {
                for px in rgb.chunks_exact_mut(3) {
                    let luma = (0.299 * px[0] as f32 + 0.587 * px[1] as f32 + 0.114 * px[2] as f32) / 255.0;
                    let shadow = (1.0 - luma).powf(1.5);
                    let high = luma.powf(1.5);
                    let cr = clamp_u8(px[0] as f32 * (1.0 + 0.22 * high - 0.14 * shadow));
                    let cg = clamp_u8(px[1] as f32 * (1.0 + 0.04 * high + 0.06 * shadow));
                    let cb = clamp_u8(px[2] as f32 * (1.0 - 0.20 * high + 0.22 * shadow));
                    px[0] = lerp_u8(px[0], cr, intensity);
                    px[1] = lerp_u8(px[1], cg, intensity);
                    px[2] = lerp_u8(px[2], cb, intensity);
                }
            }
            ShaderEffect::NightVision => {
                for (i, px) in rgb.chunks_exact_mut(3).enumerate() {
                    let row = i / wu;
                    let y = 0.299 * px[0] as f32 + 0.587 * px[1] as f32 + 0.114 * px[2] as f32;
                    let scan = if row % 2 == 0 { 1.0 } else { 0.80 };
                    let boosted = (y * 1.45 * scan).clamp(0.0, 255.0);
                    let nr = clamp_u8(boosted * 0.18);
                    let ng = clamp_u8(boosted);
                    let nb = clamp_u8(boosted * 0.22);
                    px[0] = lerp_u8(px[0], nr, intensity);
                    px[1] = lerp_u8(px[1], ng, intensity);
                    px[2] = lerp_u8(px[2], nb, intensity);
                }
            }
            ShaderEffect::Thermal => {
                for px in rgb.chunks_exact_mut(3) {
                    let t = (0.299 * px[0] as f32 + 0.587 * px[1] as f32 + 0.114 * px[2] as f32) / 255.0;
                    let (tr, tg, tb) = if t < 0.25 {
                        let k = t / 0.25;
                        (0.0, 0.0, 80.0 + 175.0 * k)
                    } else if t < 0.5 {
                        let k = (t - 0.25) / 0.25;
                        (180.0 * k, 0.0, 255.0 - 120.0 * k)
                    } else if t < 0.75 {
                        let k = (t - 0.5) / 0.25;
                        (180.0 + 75.0 * k, 180.0 * k, 135.0 * (1.0 - k))
                    } else {
                        let k = (t - 0.75) / 0.25;
                        (255.0, 180.0 + 75.0 * k, 220.0 * k)
                    };
                    px[0] = lerp_u8(px[0], clamp_u8(tr), intensity);
                    px[1] = lerp_u8(px[1], clamp_u8(tg), intensity);
                    px[2] = lerp_u8(px[2], clamp_u8(tb), intensity);
                }
            }
            ShaderEffect::Posterize => {
                let levels = (2.0 + (1.0 - intensity) * 10.0).round().max(2.0);
                let step = 255.0 / (levels - 1.0);
                for px in rgb.chunks_exact_mut(3) {
                    px[0] = clamp_u8(((px[0] as f32 / step).round()) * step);
                    px[1] = clamp_u8(((px[1] as f32 / step).round()) * step);
                    px[2] = clamp_u8(((px[2] as f32 / step).round()) * step);
                }
            }
            ShaderEffect::Pixelate => {
                let block = (2 + (intensity * 18.0) as usize).max(2);
                for by in (0..hu).step_by(block) {
                    for bx in (0..wu).step_by(block) {
                        let sy = (by + block / 2).min(hu - 1);
                        let sx = (bx + block / 2).min(wu - 1);
                        let si = (sy * wu + sx) * 3;
                        let (r, g, b) = (rgb[si], rgb[si + 1], rgb[si + 2]);
                        let y_end = (by + block).min(hu);
                        let x_end = (bx + block).min(wu);
                        for y in by..y_end {
                            for x in bx..x_end {
                                let di = (y * wu + x) * 3;
                                rgb[di] = r;
                                rgb[di + 1] = g;
                                rgb[di + 2] = b;
                            }
                        }
                    }
                }
            }
            ShaderEffect::CrtScanlines => {
                let shift = (1 + (intensity * 5.0) as usize).min(wu.saturating_sub(1));
                let orig = rgb.to_vec();
                for y in 0..hu {
                    let scan = if y % 3 == 0 { 1.0 - 0.45 * intensity } else { 1.0 };
                    for x in 0..wu {
                        let di = (y * wu + x) * 3;
                        let rx = (x + shift).min(wu - 1);
                        let bx = x.saturating_sub(shift);
                        let r = orig[(y * wu + rx) * 3] as f32 * scan;
                        let g = orig[di + 1] as f32 * scan;
                        let b = orig[(y * wu + bx) * 3 + 2] as f32 * scan;
                        rgb[di] = clamp_u8(r);
                        rgb[di + 1] = clamp_u8(g);
                        rgb[di + 2] = clamp_u8(b);
                    }
                }
            }
            ShaderEffect::Glitch => {
                let orig = rgb.to_vec();
                let max_shift = (4 + (intensity * 28.0) as usize).min(wu.saturating_sub(1));
                for y in 0..hu {
                    let hash = (y as u64)
                        .wrapping_mul(2654435761)
                        .wrapping_add(frame_idx.wrapping_mul(1013904223));
                    let band_glitch = (hash % 17) == 0;
                    let row_shift = if band_glitch {
                        (hash as usize % max_shift).max(2)
                    } else {
                        (intensity * 4.0) as usize
                    };
                    for x in 0..wu {
                        let di = (y * wu + x) * 3;
                        let rx = (x + row_shift) % wu;
                        let bx = (x + wu - (row_shift % wu)) % wu;
                        rgb[di] = orig[(y * wu + rx) * 3];
                        rgb[di + 1] = orig[di + 1];
                        rgb[di + 2] = orig[(y * wu + bx) * 3 + 2];
                    }
                }
            }
            ShaderEffect::EdgeDetect => {
                let orig = rgb.to_vec();
                let luma = |x: usize, y: usize| -> i32 {
                    let i = (y * wu + x) * 3;
                    (77 * orig[i] as i32 + 150 * orig[i + 1] as i32 + 29 * orig[i + 2] as i32) >> 8
                };
                for y in 1..hu.saturating_sub(1) {
                    for x in 1..wu.saturating_sub(1) {
                        let gx = -luma(x - 1, y - 1) + luma(x + 1, y - 1)
                            - 2 * luma(x - 1, y)
                            + 2 * luma(x + 1, y)
                            - luma(x - 1, y + 1)
                            + luma(x + 1, y + 1);
                        let gy = -luma(x - 1, y - 1) - 2 * luma(x, y - 1) - luma(x + 1, y - 1)
                            + luma(x - 1, y + 1)
                            + 2 * luma(x, y + 1)
                            + luma(x + 1, y + 1);
                        let mag = ((gx.abs() + gy.abs()).min(255)) as u8;
                        let di = (y * wu + x) * 3;
                        let nr = (mag as f32 * 0.25) as u8;
                        let ng = mag;
                        let nb = (mag as f32 * 0.90) as u8;
                        rgb[di] = lerp_u8(orig[di], nr, intensity);
                        rgb[di + 1] = lerp_u8(orig[di + 1], ng, intensity);
                        rgb[di + 2] = lerp_u8(orig[di + 2], nb, intensity);
                    }
                }
            }
        }
    }

    // Pass 3: Vignette
    if cfg.vignette > 1e-3 {
        let wu = w as usize;
        let hu = h as usize;
        let cx = (wu as f32) * 0.5;
        let cy = (hu as f32) * 0.5;
        let inv_max_r2 = 1.0 / (cx * cx + cy * cy).max(1.0);
        let strength = cfg.vignette * 0.95;
        for y in 0..hu {
            let dy = y as f32 - cy;
            let dy2 = dy * dy;
            for x in 0..wu {
                let dx = x as f32 - cx;
                let d2 = (dx * dx + dy2) * inv_max_r2;
                let atten = (1.0 - d2 * strength).clamp(0.05, 1.0);
                let i = (y * wu + x) * 3;
                rgb[i] = clamp_u8(rgb[i] as f32 * atten);
                rgb[i + 1] = clamp_u8(rgb[i + 1] as f32 * atten);
                rgb[i + 2] = clamp_u8(rgb[i + 2] as f32 * atten);
            }
        }
    }
}
