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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColorConfig {
    pub exposure: f32,    // -2.0 .. 2.0 (default 0.0)
    pub brightness: f32,  // -1.0 .. 1.0 (default 0.0)
    pub contrast: f32,    // 0.2 .. 2.5 (default 1.0)
    pub saturation: f32,  // 0.0 .. 2.5 (default 1.0)
    pub gamma: f32,       // 0.3 .. 2.5 (default 1.0)
    pub temperature: f32, // -1.0 .. 1.0 (default 0.0)
    pub tint: f32,        // -1.0 .. 1.0 (default 0.0)
    pub vignette: f32,    // 0.0 .. 1.0 (default 0.0)
    pub effect: ShaderEffect,
    pub effect_intensity: f32, // 0.0 .. 1.0 (default 1.0)
}

impl Default for ColorConfig {
    fn default() -> Self {
        Self {
            exposure: 0.0,
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            gamma: 1.0,
            temperature: 0.0,
            tint: 0.0,
            vignette: 0.0,
            effect: ShaderEffect::None,
            effect_intensity: 1.0,
        }
    }
}

impl ColorConfig {
    pub fn is_identity(&self) -> bool {
        self.exposure.abs() < 1e-3
            && self.brightness.abs() < 1e-3
            && (self.contrast - 1.0).abs() < 1e-3
            && (self.saturation - 1.0).abs() < 1e-3
            && (self.gamma - 1.0).abs() < 1e-3
            && self.temperature.abs() < 1e-3
            && self.tint.abs() < 1e-3
            && self.vignette < 1e-3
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

fn build_channel_luts(cfg: &ColorConfig) -> ([u8; 256], [u8; 256], [u8; 256]) {
    let mut lut_r = [0u8; 256];
    let mut lut_g = [0u8; 256];
    let mut lut_b = [0u8; 256];

    let exp_mul = 2.0_f32.powf(cfg.exposure);
    let inv_gamma = 1.0 / cfg.gamma.clamp(0.2, 3.0);

    let r_gain = 1.0 + cfg.temperature * 0.25 + cfg.tint * 0.12;
    let g_gain = 1.0 - cfg.tint * 0.20;
    let b_gain = 1.0 - cfg.temperature * 0.25 + cfg.tint * 0.12;

    for i in 0..256 {
        let base = (i as f32) / 255.0;
        let apply = |gain: f32| -> u8 {
            let mut v = base * exp_mul * gain;
            v = (v - 0.5) * cfg.contrast + 0.5 + cfg.brightness;
            v = v.clamp(0.0, 1.0).powf(inv_gamma);
            clamp_u8(v * 255.0)
        };
        lut_r[i] = apply(r_gain);
        lut_g[i] = apply(g_gain);
        lut_b[i] = apply(b_gain);
    }

    (lut_r, lut_g, lut_b)
}

/// Applies color correction and shader effects in-place on an RGB24 buffer.
pub fn apply_effects_rgb(rgb: &mut [u8], w: u32, h: u32, cfg: &ColorConfig, frame_idx: u64) {
    if cfg.is_identity() || w == 0 || h == 0 {
        return;
    }

    let (lut_r, lut_g, lut_b) = build_channel_luts(cfg);
    let do_sat = (cfg.saturation - 1.0).abs() >= 1e-3;
    let sat = cfg.saturation;

    // Pass 1: Fast LUT + Saturation
    for px in rgb.chunks_exact_mut(3) {
        let r = lut_r[px[0] as usize];
        let g = lut_g[px[1] as usize];
        let b = lut_b[px[2] as usize];

        if do_sat {
            let luma = 0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32;
            px[0] = clamp_u8(luma + (r as f32 - luma) * sat);
            px[1] = clamp_u8(luma + (g as f32 - luma) * sat);
            px[2] = clamp_u8(luma + (b as f32 - luma) * sat);
        } else {
            px[0] = r;
            px[1] = g;
            px[2] = b;
        }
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
                    // Push shadows toward teal, highlights toward warm orange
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
