use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;

const CODE_PREFIX: &str = "MOCHI1:";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum InviteRole {
    Host,
    Peer,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InviteToken {
    pub v: u8,
    pub role: InviteRole,
    pub name: String,
    pub virtual_ip: [u8; 4],
    pub public_addr: Option<SocketAddr>,
    pub local_addr: Option<SocketAddr>,
    pub game_port: u16,
    pub key: [u8; 32],
}

impl InviteToken {
    pub fn encode(&self) -> Result<String, String> {
        let json = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        Ok(format!("{CODE_PREFIX}{}", URL_SAFE_NO_PAD.encode(json)))
    }

    pub fn decode(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        let payload = trimmed
            .strip_prefix(CODE_PREFIX)
            .ok_or_else(|| "Invalid Mochi code (must start with MOCHI1:)".to_string())?;
        let bytes = URL_SAFE_NO_PAD
            .decode(payload)
            .map_err(|e| format!("Failed to decode invite code: {e}"))?;
        let token: InviteToken =
            serde_json::from_slice(&bytes).map_err(|e| format!("Corrupted invite code: {e}"))?;
        if token.v != 1 {
            return Err("Unsupported Mochi code version".to_string());
        }
        Ok(token)
    }
}

pub fn generate_random_key() -> [u8; 32] {
    let mut key = [0u8; 32];
    let _ = getrandom::getrandom(&mut key);
    key
}

/// Generates a Hamachi-style 26.x.x.x virtual IPv4 address.
pub fn generate_virtual_ip(is_host: bool) -> [u8; 4] {
    if is_host {
        let mut b = [0u8; 2];
        let _ = getrandom::getrandom(&mut b);
        [26, b[0].max(1), b[1].max(1), 1]
    } else {
        let mut b = [0u8; 1];
        let _ = getrandom::getrandom(&mut b);
        [26, 0, 0, (b[0] % 200) + 2]
    }
}

pub fn encrypt_packet(key: &[u8; 32], plaintext: &[u8]) -> Option<Vec<u8>> {
    let cipher = ChaCha20Poly1305::new_from_slice(key).ok()?;
    let mut nonce_bytes = [0u8; 12];
    getrandom::getrandom(&mut nonce_bytes).ok()?;
    let nonce = Nonce::from_slice(&nonce_bytes);
    let ciphertext = cipher.encrypt(nonce, plaintext).ok()?;
    let mut out = Vec::with_capacity(12 + ciphertext.len());
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ciphertext);
    Some(out)
}

pub fn decrypt_packet(key: &[u8; 32], packet: &[u8]) -> Option<Vec<u8>> {
    if packet.len() < 12 + 16 {
        return None;
    }
    let cipher = ChaCha20Poly1305::new_from_slice(key).ok()?;
    let nonce = Nonce::from_slice(&packet[..12]);
    cipher.decrypt(nonce, &packet[12..]).ok()
}
