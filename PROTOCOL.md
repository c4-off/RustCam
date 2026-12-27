# RustCam Wire Protocol (v1)

Transport: **TCP** (default port `4747`). Works identically over Wi-Fi and USB (`adb forward tcp:4747 tcp:4747`).

## Packet Framing

All multi-byte integers are **big-endian**.

| Offset | Size | Field       | Description |
|--------|------|-------------|-------------|
| 0      | 4    | `magic`     | ASCII `"RCAM"` (`0x52 0x43 0x41 0x4D`) |
| 4      | 1    | `msg_type`  | Packet type (see below) |
| 5      | 4    | `length`    | Payload length in bytes (`u32`) |
| 9      | 8    | `timestamp` | Monotonic timestamp in milliseconds (`u64`) |
| 17     | N    | `payload`   | `length` bytes |

## Message Types

- `0x01` (**VIDEO_FRAME**): Android -> PC. Payload is a single JPEG-encoded frame.
- `0x02` (**SET_CONFIG**): PC -> Android. Payload is UTF-8 JSON:
  ```json
  {
    "width": 1280,
    "height": 720,
    "fps": 30,
    "quality": 80,
    "camera": "back",
    "torch": false,
    "autofocus": false
  }
  ```
- `0x03` (**TELEMETRY**): Android -> PC. Payload is UTF-8 JSON with device info / active camera parameters:
  ```json
  {
    "device": "Pixel 7",
    "width": 1280,
    "height": 720,
    "fps": 30,
    "quality": 80,
    "camera": "back",
    "torch": false,
    "supported_resolutions": ["640x480", "1280x720", "1920x1080"]
  }
  ```
- `0x04` (**PING**): PC -> Android (empty or 8-byte token).
- `0x05` (**PONG**): Android -> PC (echoes PING timestamp/payload).
