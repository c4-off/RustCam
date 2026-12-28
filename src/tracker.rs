use image::imageops::FilterType;
use image::{DynamicImage, RgbImage};

/// Lightweight real-time head/face tracker using YCbCr skin-tone clustering + hysteresis EMA (zero overshoot).
pub struct HeadTracker {
    target_cx: f32,
    target_cy: f32,
    smooth_cx: f32,
    smooth_cy: f32,
    frames_without_face: u32,
    has_lock: bool,
}

impl Default for HeadTracker {
    fn default() -> Self {
        Self {
            target_cx: 0.5,
            target_cy: 0.5,
            smooth_cx: 0.5,
            smooth_cy: 0.5,
            frames_without_face: 0,
            has_lock: false,
        }
    }
}

impl HeadTracker {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Tracks head position with hysteresis deadzone (never oscillates) and fast bilinear crop+resize.
    pub fn process_and_resize(
        &mut self,
        img: &DynamicImage,
        zoom: f32,
        smoothness: f32,
        target_w: u32,
        target_h: u32,
    ) -> DynamicImage {
        let w = img.width();
        let h = img.height();
        if w < 64 || h < 64 {
            return img.resize_to_fill(target_w, target_h, FilterType::Triangle);
        }

        if let Some(rgb_ref) = img.as_rgb8() {
            let prev = if self.has_lock {
                Some((self.target_cx, self.target_cy))
            } else {
                None
            };
            if let Some((det_cx, det_cy)) =
                detect_head_ycbcr(rgb_ref.as_raw(), w as usize, h as usize, prev)
            {
                self.frames_without_face = 0;

                if !self.has_lock {
                    self.target_cx = det_cx;
                    self.target_cy = det_cy;
                    self.smooth_cx = det_cx;
                    self.smooth_cy = det_cy;
                    self.has_lock = true;
                } else {
                    // Hysteresis deadzone: target only updates if head moved > 4.5% away from target
                    let dx = det_cx - self.target_cx;
                    let dy = det_cy - self.target_cy;
                    let dist = (dx * dx + dy * dy).sqrt();
                    if dist > 0.045 {
                        // Move target gently toward detection (no sudden jumps)
                        self.target_cx += dx * 0.35;
                        self.target_cy += dy * 0.35;
                    }
                }
            } else {
                self.frames_without_face += 1;
                if self.frames_without_face > 45 {
                    self.target_cx = 0.5;
                    self.target_cy = 0.5;
                    if (self.smooth_cx - 0.5).abs() < 0.01 && (self.smooth_cy - 0.5).abs() < 0.01 {
                        self.has_lock = false;
                    }
                }
            }

            // Pure critically-damped EMA toward target (mathematically cannot oscillate/shake)
            let alpha = (smoothness * 0.5).clamp(0.01, 0.20);
            self.smooth_cx += (self.target_cx - self.smooth_cx) * alpha;
            self.smooth_cy += (self.target_cy - self.smooth_cy) * alpha;
        }

        let zoom = zoom.clamp(1.0, 2.5);
        if zoom <= 1.01 {
            return if w != target_w || h != target_h {
                img.resize_to_fill(target_w, target_h, FilterType::Triangle)
            } else {
                img.clone()
            };
        }

        let target_aspect = target_w as f32 / target_h.max(1) as f32;
        let mut crop_h = ((h as f32) / zoom).round().max(32.0);
        let mut crop_w = (crop_h * target_aspect).round();
        if crop_w > w as f32 {
            crop_w = (w as f32) / zoom;
            crop_h = (crop_w / target_aspect).round().min(h as f32);
        }
        let crop_w = (crop_w as u32).clamp(32, w);
        let crop_h = (crop_h as u32).clamp(32, h);

        let max_x = w.saturating_sub(crop_w) as f32;
        let max_y = h.saturating_sub(crop_h) as f32;
        let x0_f = (self.smooth_cx * w as f32 - crop_w as f32 * 0.5).clamp(0.0, max_x);
        let y0_f = (self.smooth_cy * h as f32 - crop_h as f32 * 0.5).clamp(0.0, max_y);

        if let Some(rgb_ref) = img.as_rgb8() {
            let out = fast_crop_resize_rgb(
                rgb_ref.as_raw(),
                w as usize,
                h as usize,
                x0_f,
                y0_f,
                crop_w as usize,
                crop_h as usize,
                target_w as usize,
                target_h as usize,
            );
            DynamicImage::ImageRgb8(out)
        } else {
            img.crop_imm(x0_f.round() as u32, y0_f.round() as u32, crop_w, crop_h)
                .resize_exact(target_w, target_h, FilterType::Triangle)
        }
    }
}

/// Ultra-fast 16.16 fixed-point subpixel bilinear crop+resize directly from a flat RGB24 slice.
#[allow(clippy::too_many_arguments)]
fn fast_crop_resize_rgb(
    src: &[u8],
    src_w: usize,
    src_h: usize,
    x0_f: f32,
    y0_f: f32,
    crop_w: usize,
    crop_h: usize,
    dst_w: usize,
    dst_h: usize,
) -> RgbImage {
    let mut dst = vec![0u8; dst_w * dst_h * 3];
    if dst_w == 0 || dst_h == 0 || crop_w == 0 || crop_h == 0 {
        return RgbImage::from_raw(dst_w as u32, dst_h as u32, dst).unwrap();
    }

    let x0_fp = (x0_f.max(0.0) * 65536.0) as usize;
    let y0_fp = (y0_f.max(0.0) * 65536.0) as usize;
    let x_step_fp = (((crop_w.saturating_sub(1)) as u64) << 16) / (dst_w.max(1) as u64);
    let y_step_fp = (((crop_h.saturating_sub(1)) as u64) << 16) / (dst_h.max(1) as u64);

    let mut x_map = Vec::with_capacity(dst_w);
    for dx in 0..dst_w {
        let pos = x0_fp + ((dx as u64 * x_step_fp) as usize);
        let sx0 = (pos >> 16).min(src_w - 1);
        let sx1 = (sx0 + 1).min(src_w - 1);
        let fx = ((pos >> 8) & 0xFF) as u32;
        x_map.push((sx0 * 3, sx1 * 3, fx, 256 - fx));
    }

    let row_stride = src_w * 3;
    for dy in 0..dst_h {
        let pos_y = y0_fp + ((dy as u64 * y_step_fp) as usize);
        let sy0 = (pos_y >> 16).min(src_h - 1);
        let sy1 = (sy0 + 1).min(src_h - 1);
        let fy = ((pos_y >> 8) & 0xFF) as u32;
        let iy = 256 - fy;

        let r0 = &src[sy0 * row_stride..sy0 * row_stride + row_stride];
        let r1 = &src[sy1 * row_stride..sy1 * row_stride + row_stride];
        let out_row = &mut dst[dy * dst_w * 3..(dy + 1) * dst_w * 3];

        for (dx, &(ox0, ox1, fx, ix)) in x_map.iter().enumerate() {
            let w00 = ix * iy;
            let w10 = fx * iy;
            let w01 = ix * fy;
            let w11 = fx * fy;

            let di = dx * 3;
            out_row[di] = ((r0[ox0] as u32 * w00
                + r0[ox1] as u32 * w10
                + r1[ox0] as u32 * w01
                + r1[ox1] as u32 * w11)
                >> 16) as u8;
            out_row[di + 1] = ((r0[ox0 + 1] as u32 * w00
                + r0[ox1 + 1] as u32 * w10
                + r1[ox0 + 1] as u32 * w01
                + r1[ox1 + 1] as u32 * w11)
                >> 16) as u8;
            out_row[di + 2] = ((r0[ox0 + 2] as u32 * w00
                + r0[ox1 + 2] as u32 * w10
                + r1[ox0 + 2] as u32 * w01
                + r1[ox1 + 2] as u32 * w11)
                >> 16) as u8;
        }
    }

    RgbImage::from_raw(dst_w as u32, dst_h as u32, dst).unwrap()
}

/// Samples the RGB buffer onto a 64x36 grid, denoises isolated cells, and finds the primary head cluster.
fn detect_head_ycbcr(
    rgb: &[u8],
    w: usize,
    h: usize,
    prev_pos: Option<(f32, f32)>,
) -> Option<(f32, f32)> {
    const GW: usize = 64;
    const GH: usize = 36;
    let mut raw_grid = [false; GW * GH];

    let step_x = (w / GW).max(1);
    let step_y = (h / GH).max(1);

    for gy in 0..GH {
        let py = (gy * step_y + step_y / 2).min(h - 1);
        for gx in 0..GW {
            let px = (gx * step_x + step_x / 2).min(w - 1);
            let idx = (py * w + px) * 3;
            let r = rgb[idx] as i32;
            let g = rgb[idx + 1] as i32;
            let b = rgb[idx + 2] as i32;

            let luma = (77 * r + 150 * g + 29 * b) >> 8;
            if luma < 35 || luma > 245 {
                continue;
            }

            let cb = 128 + ((-43 * r - 85 * g + 128 * b) >> 8);
            let cr = 128 + ((128 * r - 107 * g - 21 * b) >> 8);
            if (77..=127).contains(&cb) && (133..=173).contains(&cr) {
                raw_grid[gy * GW + gx] = true;
            }
        }
    }

    // Morphological denoise: keep cell only if it has >= 2 active 8-neighbors
    let mut grid = [false; GW * GH];
    for gy in 1..(GH - 1) {
        for gx in 1..(GW - 1) {
            if !raw_grid[gy * GW + gx] {
                continue;
            }
            let mut n = 0u8;
            for dy in [-1_isize, 0, 1] {
                for dx in [-1_isize, 0, 1] {
                    if dx == 0 && dy == 0 {
                        continue;
                    }
                    let ny = (gy as isize + dy) as usize;
                    let nx = (gx as isize + dx) as usize;
                    if raw_grid[ny * GW + nx] {
                        n += 1;
                    }
                }
            }
            if n >= 2 {
                grid[gy * GW + gx] = true;
            }
        }
    }

    let mut visited = [false; GW * GH];
    let mut best_score = 0.0_f32;
    let mut best_result: Option<(f32, f32)> = None;
    let mut stack = Vec::with_capacity(64);

    for sy in 0..GH {
        for sx in 0..GW {
            let start = sy * GW + sx;
            if !grid[start] || visited[start] {
                continue;
            }
            visited[start] = true;
            stack.push((sx, sy));

            let mut count = 0usize;
            let mut sum_x = 0usize;
            let mut sum_y = 0usize;

            while let Some((x, y)) = stack.pop() {
                count += 1;
                sum_x += x;
                sum_y += y;

                let neighbors = [
                    (x.wrapping_sub(1), y),
                    (x + 1, y),
                    (x, y.wrapping_sub(1)),
                    (x, y + 1),
                ];
                for (nx, ny) in neighbors {
                    if nx < GW && ny < GH {
                        let ni = ny * GW + nx;
                        if grid[ni] && !visited[ni] {
                            visited[ni] = true;
                            stack.push((nx, ny));
                        }
                    }
                }
            }

            if count < 6 {
                continue;
            }
            let cx = (sum_x as f32 / count as f32 + 0.5) / GW as f32;
            let cy = (sum_y as f32 / count as f32 + 0.5) / GH as f32;

            // If already locked, strongly favor clusters near the locked head position
            let prox_bonus = if let Some((px, py)) = prev_pos {
                let dist = ((cx - px).powi(2) + (cy - py).powi(2)).sqrt();
                if dist > 0.45 {
                    0.2
                } else {
                    1.0 + (1.0 - dist / 0.45) * 1.5
                }
            } else {
                1.0
            };
            let upper_bias = 1.25 - cy * 0.5;
            let score = (count as f32) * upper_bias * prox_bonus;
            if score > best_score {
                best_score = score;
                best_result = Some((cx, cy));
            }
        }
    }

    best_result
}
