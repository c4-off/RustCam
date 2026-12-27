# RustCam (Linux Desktop)

**RustCam** is a free, open-source **DroidCam alternative built specifically for Linux in Rust**. It turns your Android phone into a low-latency virtual webcam on Linux over **Wi-Fi** or **USB (ADB)**, with real-time color correction, shader effects, and V4L2 format control.

> Looking for the Android companion app? Check the [`android`](https://github.com/c4-off/RustCam/tree/android) branch.

## Features
- **Transport**: Wi-Fi (TCP) or USB (`adb forward tcp:4747 tcp:4747`) with a 1-slot latest-frame mailbox to prevent buffer lag.
- **V4L2 Virtual Webcam**: Outputs to `/dev/videoX` in `YU12` (YUV420p), `YUYV` (YUY2), `RGB24`, or `MJPEG`.
- **Live Camera Control**: Resolution (`320x240` – `1920x1080`), target FPS (`15/24/30/60`), JPEG quality (`10–100%`), Back/Front camera switch, Torch, and Autofocus.
- **Transforms**: Rotate (`0°/90°/180°/270°`), Horizontal Mirror, Vertical Flip, and optional live preview toggle.
- **Real-Time Color Correction & Shaders**: Exposure, Brightness, Contrast, Saturation, Gamma, Temperature, Tint, Vignette, plus 11 shaders (Cinema, Sepia, Noir, Night Vision, Thermal, CRT Scanlines, Pixelate, Posterize, Neon Edges, RGB Glitch, Invert).
- **Telemetry**: Live FPS, bitrate (kbps), RTT latency (ms), phone model, and phone battery percentage/charging status.
- **One-Click Virtual Cam Setup**: Built-in `Create / Reload Virtual Cam (root)` button using `pkexec` to load `v4l2loopback` (`exclusive_caps=1`) or `v4l2loopback_dc`.

## Requirements
- **Linux kernel module**: `v4l2loopback-dkms` + `linux-headers` matching your kernel:
  - Arch / CachyOS: `sudo pacman -S v4l2loopback-dkms linux-headers`
  - Ubuntu / Debian: `sudo apt install v4l2loopback-dkms linux-headers-$(uname -r)`
  - Fedora: `sudo dnf install v4l2loopback`
- **USB mode (optional)**: `adb` (`android-tools` / `adb`) with USB Debugging enabled on the phone.
- **Virtual cam loading** (or use the button in the app):
  ```bash
  sudo modprobe v4l2loopback exclusive_caps=1 card_label="RustCam"
  ```
  *(Note: `exclusive_caps=1` is required for browsers, Discord, Fluxer, and Electron apps to detect the virtual camera.)*

## Build & Run
```bash
git clone https://github.com/c4-off/RustCam.git
cd RustCam
cargo build --release
./target/release/rustcam
```

## License
Licensed under the **PolyForm Noncommercial License 1.0.0** — see [LICENSE](LICENSE). Free to use, modify, and share for noncommercial purposes; commercial use or selling is prohibited.
