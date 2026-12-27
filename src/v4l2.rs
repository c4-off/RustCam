use crate::config::PixelFormat;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::io::AsRawFd;

const VIDIOC_QUERYCAP: libc::c_ulong = 0x8068_5600;
const VIDIOC_ENUM_FMT: libc::c_ulong = 0xC040_5602;
const VIDIOC_G_FMT: libc::c_ulong = 0xC0D0_5604;
const VIDIOC_S_FMT: libc::c_ulong = 0xC0D0_5605;

const V4L2_BUF_TYPE_VIDEO_OUTPUT: u32 = 2;
const V4L2_BUF_TYPE_VIDEO_CAPTURE: u32 = 1;
const V4L2_FIELD_NONE: u32 = 1;

#[repr(C)]
#[derive(Clone, Copy)]
struct V4l2Capability {
    driver: [u8; 16],
    card: [u8; 32],
    bus_info: [u8; 32],
    version: u32,
    capabilities: u32,
    device_caps: u32,
    reserved: [u32; 3],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct V4l2Fmtdesc {
    index: u32,
    buf_type: u32,
    flags: u32,
    description: [u8; 32],
    pixelformat: u32,
    mbus_code: u32,
    reserved: [u32; 3],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct V4l2PixFormat {
    width: u32,
    height: u32,
    pixelformat: u32,
    field: u32,
    bytesperline: u32,
    sizeimage: u32,
    colorspace: u32,
    priv_: u32,
    flags: u32,
    enc: u32,
    quantization: u32,
    xfer_func: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
union V4l2FormatUnion {
    pix: V4l2PixFormat,
    raw_data: [u8; 200],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct V4l2Format {
    buf_type: u32,
    _pad: u32,
    fmt: V4l2FormatUnion,
}

#[derive(Debug, Clone)]
pub struct V4l2DeviceInfo {
    pub path: String,
    pub card: String,
    pub driver: String,
    pub formats: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct NegotiatedFormat {
    pub width: u32,
    pub height: u32,
    pub format: PixelFormat,
    pub raw_fourcc: String,
}

fn cstr_from_bytes(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).trim().to_string()
}

fn fourcc_to_u32(fourcc: [u8; 4]) -> u32 {
    u32::from_le_bytes(fourcc)
}

fn fourcc_to_string(v: u32) -> String {
    let b = v.to_le_bytes();
    String::from_utf8_lossy(&b).to_string()
}

pub fn list_v4l2_devices() -> Vec<V4l2DeviceInfo> {
    let mut devices = Vec::new();
    let Ok(entries) = fs::read_dir("/dev") else {
        return devices;
    };

    let mut paths: Vec<String> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with("video") {
                Some(format!("/dev/{name}"))
            } else {
                None
            }
        })
        .collect();
    paths.sort();

    for path in paths {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .or_else(|_| OpenOptions::new().read(true).open(&path));
        let Ok(file) = file else {
            continue;
        };
        let fd = file.as_raw_fd();
        let mut cap: V4l2Capability = unsafe { std::mem::zeroed() };
        let rc = unsafe { libc::ioctl(fd, VIDIOC_QUERYCAP, &mut cap) };
        if rc < 0 {
            continue;
        }
        let card = cstr_from_bytes(&cap.card);
        let driver = cstr_from_bytes(&cap.driver);

        let mut formats = Vec::new();
        for buf_type in [V4L2_BUF_TYPE_VIDEO_CAPTURE, V4L2_BUF_TYPE_VIDEO_OUTPUT] {
            let mut idx = 0u32;
            loop {
                let mut fmtdesc: V4l2Fmtdesc = unsafe { std::mem::zeroed() };
                fmtdesc.index = idx;
                fmtdesc.buf_type = buf_type;
                if unsafe { libc::ioctl(fd, VIDIOC_ENUM_FMT, &mut fmtdesc) } < 0 {
                    break;
                }
                let code = fourcc_to_string(fmtdesc.pixelformat);
                if !formats.contains(&code) {
                    formats.push(code);
                }
                idx += 1;
            }
            if !formats.is_empty() {
                break;
            }
        }

        devices.push(V4l2DeviceInfo {
            path,
            card,
            driver,
            formats,
        });
    }
    devices
}

pub struct V4l2Output {
    file: File,
    pub negotiated: NegotiatedFormat,
    scratch: Vec<u8>,
}

impl V4l2Output {
    pub fn open(
        device_path: &str,
        req_width: u32,
        req_height: u32,
        req_format: PixelFormat,
    ) -> io::Result<Self> {
        let file = OpenOptions::new().read(true).write(true).open(device_path)?;
        let fd = file.as_raw_fd();

        // Try VIDEO_OUTPUT first (standard v4l2loopback), fallback to VIDEO_CAPTURE (v4l2loopback_dc)
        let mut negotiated = None;
        for buf_type in [V4L2_BUF_TYPE_VIDEO_OUTPUT, V4L2_BUF_TYPE_VIDEO_CAPTURE] {
            let mut fmt: V4l2Format = unsafe { std::mem::zeroed() };
            fmt.buf_type = buf_type;
            fmt.fmt.pix.width = req_width;
            fmt.fmt.pix.height = req_height;
            fmt.fmt.pix.pixelformat = fourcc_to_u32(req_format.fourcc());
            fmt.fmt.pix.field = V4L2_FIELD_NONE;

            if unsafe { libc::ioctl(fd, VIDIOC_S_FMT, &mut fmt) } == 0 {
                let pix = unsafe { fmt.fmt.pix };
                if pix.width > 0 && pix.height > 0 {
                    let actual_fmt = PixelFormat::from_fourcc(pix.pixelformat).unwrap_or(req_format);
                    negotiated = Some(NegotiatedFormat {
                        width: pix.width,
                        height: pix.height,
                        format: actual_fmt,
                        raw_fourcc: fourcc_to_string(pix.pixelformat),
                    });
                    break;
                }
            }
        }

        // Fallback: query current format via VIDIOC_G_FMT
        let negotiated = match negotiated {
            Some(n) => n,
            None => {
                let mut gfmt: Option<NegotiatedFormat> = None;
                for buf_type in [V4L2_BUF_TYPE_VIDEO_CAPTURE, V4L2_BUF_TYPE_VIDEO_OUTPUT] {
                    let mut fmt: V4l2Format = unsafe { std::mem::zeroed() };
                    fmt.buf_type = buf_type;
                    if unsafe { libc::ioctl(fd, VIDIOC_G_FMT, &mut fmt) } == 0 {
                        let pix = unsafe { fmt.fmt.pix };
                        if pix.width > 0 && pix.height > 0 {
                            let actual_fmt =
                                PixelFormat::from_fourcc(pix.pixelformat).unwrap_or(PixelFormat::Yu12);
                            gfmt = Some(NegotiatedFormat {
                                width: pix.width,
                                height: pix.height,
                                format: actual_fmt,
                                raw_fourcc: fourcc_to_string(pix.pixelformat),
                            });
                            break;
                        }
                    }
                }
                gfmt.ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::Other,
                        "Failed to negotiate or query V4L2 format on device",
                    )
                })?
            }
        };

        Ok(Self {
            file,
            negotiated,
            scratch: Vec::new(),
        })
    }

    pub fn write_rgb(&mut self, rgb: &[u8]) -> io::Result<()> {
        let w = self.negotiated.width as usize;
        let h = self.negotiated.height as usize;
        if rgb.len() < w * h * 3 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "RGB buffer smaller than negotiated frame size",
            ));
        }

        match self.negotiated.format {
            PixelFormat::Yu12 => {
                rgb_to_yu12(rgb, w, h, &mut self.scratch);
                self.file.write_all(&self.scratch)
            }
            PixelFormat::Yuyv => {
                rgb_to_yuyv(rgb, w, h, &mut self.scratch);
                self.file.write_all(&self.scratch)
            }
            PixelFormat::Rgb24 => self.file.write_all(&rgb[..w * h * 3]),
            PixelFormat::Mjpeg => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Use write_raw for MJPEG frames",
            )),
        }
    }

    pub fn write_raw(&mut self, data: &[u8]) -> io::Result<()> {
        self.file.write_all(data)
    }
}

#[inline]
fn clamp_u8(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

/// Converts RGB24 to planar YUV420p (YU12 / I420).
fn rgb_to_yu12(rgb: &[u8], w: usize, h: usize, out: &mut Vec<u8>) {
    let y_size = w * h;
    let uv_size = (w / 2) * (h / 2);
    out.resize(y_size + uv_size * 2, 0);

    let (y_plane, uv_planes) = out.split_at_mut(y_size);
    let (u_plane, v_plane) = uv_planes.split_at_mut(uv_size);

    for row in 0..h {
        let row_offset = row * w;
        for col in 0..w {
            let idx = (row_offset + col) * 3;
            let r = rgb[idx] as i32;
            let g = rgb[idx + 1] as i32;
            let b = rgb[idx + 2] as i32;
            let y = ((66 * r + 129 * g + 25 * b + 128) >> 8) + 16;
            y_plane[row_offset + col] = clamp_u8(y);
        }
    }

    let uv_w = w / 2;
    for row in (0..h).step_by(2) {
        let uv_row = (row / 2) * uv_w;
        for col in (0..w).step_by(2) {
            let idx = (row * w + col) * 3;
            let r = rgb[idx] as i32;
            let g = rgb[idx + 1] as i32;
            let b = rgb[idx + 2] as i32;
            let u = ((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128;
            let v = ((112 * r - 94 * g - 18 * b + 128) >> 8) + 128;
            let uv_idx = uv_row + (col / 2);
            u_plane[uv_idx] = clamp_u8(u);
            v_plane[uv_idx] = clamp_u8(v);
        }
    }
}

/// Converts RGB24 to packed YUYV (YUV 4:2:2).
fn rgb_to_yuyv(rgb: &[u8], w: usize, h: usize, out: &mut Vec<u8>) {
    out.resize(w * h * 2, 0);
    for row in 0..h {
        for col in (0..w).step_by(2) {
            let i0 = (row * w + col) * 3;
            let i1 = i0 + 3;
            let r0 = rgb[i0] as i32;
            let g0 = rgb[i0 + 1] as i32;
            let b0 = rgb[i0 + 2] as i32;
            let r1 = rgb[i1] as i32;
            let g1 = rgb[i1 + 1] as i32;
            let b1 = rgb[i1 + 2] as i32;

            let y0 = ((66 * r0 + 129 * g0 + 25 * b0 + 128) >> 8) + 16;
            let y1 = ((66 * r1 + 129 * g1 + 25 * b1 + 128) >> 8) + 16;
            let r = (r0 + r1) >> 1;
            let g = (g0 + g1) >> 1;
            let b = (b0 + b1) >> 1;
            let u = ((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128;
            let v = ((112 * r - 94 * g - 18 * b + 128) >> 8) + 128;

            let o = (row * w + col) * 2;
            out[o] = clamp_u8(y0);
            out[o + 1] = clamp_u8(u);
            out[o + 2] = clamp_u8(y1);
            out[o + 3] = clamp_u8(v);
        }
    }
}
