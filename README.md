# RustCam (Android)

**RustCam** is a free, open-source **DroidCam alternative built specifically for Linux** (Rust desktop client on [`linux`](https://github.com/c4-off/RustCam/tree/linux)). This branch contains the **Android companion app** built with Java and the **Camera2 API**.

## Features
- **Camera2 Capture**: Captures `YUV_420_888` frames with fast semi-planar NV21 conversion and configurable JPEG quality (`10–100%`).
- **Screen-Off Background Streaming**: Runs inside a `ForegroundService` (`foregroundServiceType="camera"`) with a `PARTIAL_WAKE_LOCK`, allowing you to lock/turn off the phone screen while streaming continues uninterrupted without screen burn-in or excessive battery drain.
- **Wi-Fi & USB Ready**: Runs a TCP server on port `4747` (works over local Wi-Fi or USB via `adb forward tcp:4747 tcp:4747`).
- **Remote Control from PC**: Dynamically adjusts resolution, FPS, JPEG quality, Front/Back camera, Torch, and Autofocus from the Linux desktop app.
- **Device Telemetry**: Reports device model, active settings, and battery percentage / charging status to the PC.

## Build & Install
Requires Android SDK (API 34) and Gradle (or Android Studio):
```bash
git clone -b android https://github.com/c4-off/RustCam.git
cd RustCam
gradle assembleDebug
adb install -r app/build/outputs/apk/debug/app-debug.apk
```
Or open the cloned folder directly in **Android Studio** and run on your device.

## License
Licensed under the **PolyForm Noncommercial License 1.0.0** — see [LICENSE](LICENSE). Free to use, modify, and share for noncommercial purposes; commercial use or selling is prohibited.
