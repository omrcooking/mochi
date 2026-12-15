use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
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
    pub fn encode(&self) -> Option<Vec<u8>> {
        serde_json::to_vec(self).ok()
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        serde_json::from_slice(bytes).ok()
    }
}
