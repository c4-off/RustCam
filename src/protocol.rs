use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};

pub const MAGIC: [u8; 4] = *b"RCAM";
pub const HEADER_SIZE: usize = 17;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum MsgType {
    VideoFrame = 0x01,
    SetConfig = 0x02,
    Telemetry = 0x03,
    Ping = 0x04,
    Pong = 0x05,
}

impl MsgType {
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0x01 => Some(Self::VideoFrame),
            0x02 => Some(Self::SetConfig),
            0x03 => Some(Self::Telemetry),
            0x04 => Some(Self::Ping),
            0x05 => Some(Self::Pong),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SetConfigPayload {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub quality: u8,
    pub camera: String,
    pub torch: bool,
    pub autofocus: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct TelemetryPayload {
    #[serde(default)]
    pub device: String,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub fps: u32,
    #[serde(default)]
    pub quality: u8,
    #[serde(default)]
    pub camera: String,
    #[serde(default)]
    pub torch: bool,
    #[serde(default)]
    pub battery: Option<i32>,
    #[serde(default)]
    pub charging: bool,
    #[serde(default)]
    pub supported_resolutions: Vec<String>,
}

pub struct Packet {
    pub msg_type: MsgType,
    pub timestamp: u64,
    pub payload: Vec<u8>,
}

pub fn write_packet<W: Write>(
    writer: &mut W,
    msg_type: MsgType,
    timestamp: u64,
    payload: &[u8],
) -> io::Result<()> {
    let mut header = [0u8; HEADER_SIZE];
    header[0..4].copy_from_slice(&MAGIC);
    header[4] = msg_type as u8;
    header[5..9].copy_from_slice(&(payload.len() as u32).to_be_bytes());
    header[9..17].copy_from_slice(&timestamp.to_be_bytes());
    writer.write_all(&header)?;
    if !payload.is_empty() {
        writer.write_all(payload)?;
    }
    writer.flush()
}

pub fn read_packet<R: Read>(reader: &mut R) -> io::Result<Packet> {
    let mut header = [0u8; HEADER_SIZE];
    reader.read_exact(&mut header)?;
    if header[0..4] != MAGIC {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid RCAM packet magic",
        ));
    }
    let msg_type = MsgType::from_u8(header[4]).ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidData, "Unknown packet message type")
    })?;
    let len = u32::from_be_bytes([header[5], header[6], header[7], header[8]]) as usize;
    if len > 16 * 1024 * 1024 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Packet payload too large",
        ));
    }
    let timestamp = u64::from_be_bytes([
        header[9], header[10], header[11], header[12], header[13], header[14], header[15],
        header[16],
    ]);
    let mut payload = vec![0u8; len];
    if len > 0 {
        reader.read_exact(&mut payload)?;
    }
    Ok(Packet {
        msg_type,
        timestamp,
        payload,
    })
}
