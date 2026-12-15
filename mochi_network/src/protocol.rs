#[derive(Debug, Clone)]
pub enum MochiPacket {
    Handshake {
        name: String,
        virtual_ip: [u8; 4],
    },
    Ping {
        seq: u32,
        sent_ms: u64,
    },
    Pong {
        seq: u32,
        sent_ms: u64,
    },
    StardewUdp {
        payload: Vec<u8>,
    },
    Keepalive,
}

impl MochiPacket {
    /// Compact binary encoding (keeps UDP packets well below 1500-byte MTU).
    pub fn encode(&self) -> Option<Vec<u8>> {
        match self {
            MochiPacket::Handshake { name, virtual_ip } => {
                let name_bytes = name.as_bytes();
                let len = name_bytes.len().min(64);
                let mut out = Vec::with_capacity(6 + len);
                out.push(0x01);
                out.extend_from_slice(virtual_ip);
                out.push(len as u8);
                out.extend_from_slice(&name_bytes[..len]);
                Some(out)
            }
            MochiPacket::Ping { seq, sent_ms } => {
                let mut out = Vec::with_capacity(13);
                out.push(0x02);
                out.extend_from_slice(&seq.to_le_bytes());
                out.extend_from_slice(&sent_ms.to_le_bytes());
                Some(out)
            }
            MochiPacket::Pong { seq, sent_ms } => {
                let mut out = Vec::with_capacity(13);
                out.push(0x03);
                out.extend_from_slice(&seq.to_le_bytes());
                out.extend_from_slice(&sent_ms.to_le_bytes());
                Some(out)
            }
            MochiPacket::StardewUdp { payload } => {
                let mut out = Vec::with_capacity(1 + payload.len());
                out.push(0x04);
                out.extend_from_slice(payload);
                Some(out)
            }
            MochiPacket::Keepalive => Some(vec![0x05]),
        }
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let &tag = bytes.first()?;
        match tag {
            0x01 => {
                if bytes.len() < 6 {
                    return None;
                }
                let virtual_ip = [bytes[1], bytes[2], bytes[3], bytes[4]];
                let len = bytes[5] as usize;
                if bytes.len() < 6 + len {
                    return None;
                }
                let name = String::from_utf8_lossy(&bytes[6..6 + len]).into_owned();
                Some(MochiPacket::Handshake { name, virtual_ip })
            }
            0x02 => {
                if bytes.len() < 13 {
                    return None;
                }
                let seq = u32::from_le_bytes(bytes[1..5].try_into().ok()?);
                let sent_ms = u64::from_le_bytes(bytes[5..13].try_into().ok()?);
                Some(MochiPacket::Ping { seq, sent_ms })
            }
            0x03 => {
                if bytes.len() < 13 {
                    return None;
                }
                let seq = u32::from_le_bytes(bytes[1..5].try_into().ok()?);
                let sent_ms = u64::from_le_bytes(bytes[5..13].try_into().ok()?);
                Some(MochiPacket::Pong { seq, sent_ms })
            }
            0x04 => Some(MochiPacket::StardewUdp {
                payload: bytes[1..].to_vec(),
            }),
            0x05 => Some(MochiPacket::Keepalive),
            _ => None,
        }
    }
}
