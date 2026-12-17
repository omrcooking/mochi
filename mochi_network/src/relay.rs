use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

const RELAY_BROKERS: &[&str] = &["broker.emqx.io:1883", "broker.hivemq.com:1883"];

/// Derives a non-reversible hex topic ID from the 32-byte room key.
pub fn room_topic_id(room_key: &[u8; 32]) -> String {
    let mut h1: u64 = 0xcbf2_9ce4_8422_2325;
    let mut h2: u64 = 0x8422_2325_cbf2_9ce4;
    for (i, &b) in room_key.iter().enumerate() {
        h1 ^= (b as u64).wrapping_add(i as u64 * 31);
        h1 = h1.wrapping_mul(0x0100_0000_01b3);
        h2 ^= (b as u64).rotate_left((i % 13) as u32);
        h2 = h2.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
    format!("{h1:016x}{h2:016x}")
}

pub fn connect_relay(sub_topic: &str, client_suffix: &str) -> Result<(TcpStream, String), String> {
    let mut last_err = String::new();
    for broker in RELAY_BROKERS {
        match try_connect_broker(broker, sub_topic, client_suffix) {
            Ok(stream) => return Ok((stream, (*broker).to_string())),
            Err(e) => last_err = format!("{broker}: {e}"),
        }
    }
    Err(format!("All relays unreachable ({last_err})"))
}

fn try_connect_broker(
    addr: &str,
    sub_topic: &str,
    client_suffix: &str,
) -> Result<TcpStream, String> {
    use std::net::ToSocketAddrs;
    let sock_addr = addr
        .to_socket_addrs()
        .map_err(|e| format!("DNS error: {e}"))?
        .next()
        .ok_or_else(|| "No IP resolved".to_string())?;

    let mut stream = TcpStream::connect_timeout(&sock_addr, Duration::from_secs(4))
        .map_err(|e| format!("TCP connect failed: {e}"))?;
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(4)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(4)));

    // 1. MQTT CONNECT
    let client_id = format!("mochi_{client_suffix}");
    let connect_pkt = build_connect_packet(&client_id);
    stream
        .write_all(&connect_pkt)
        .map_err(|e| format!("Write CONNECT failed: {e}"))?;

    let (pkt_type, body) = read_mqtt_packet(&mut stream)?;
    if pkt_type != 2 || body.len() < 2 || body[1] != 0 {
        return Err(format!("CONNACK rejected (type={pkt_type})"));
    }

    // 2. MQTT SUBSCRIBE (QoS 0)
    let sub_pkt = build_subscribe_packet(1, sub_topic);
    stream
        .write_all(&sub_pkt)
        .map_err(|e| format!("Write SUBSCRIBE failed: {e}"))?;

    let (pkt_type, _) = read_mqtt_packet(&mut stream)?;
    if pkt_type != 9 {
        return Err(format!("Expected SUBACK, got {pkt_type}"));
    }

    let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
    Ok(stream)
}

pub fn build_publish_packet(topic: &str, payload: &[u8]) -> Vec<u8> {
    let tbytes = topic.as_bytes();
    let rem_len = 2 + tbytes.len() + payload.len();
    let mut out = Vec::with_capacity(1 + 4 + rem_len);
    out.push(0x30); // PUBLISH, QoS 0
    encode_rem_len(rem_len, &mut out);
    out.extend_from_slice(&(tbytes.len() as u16).to_be_bytes());
    out.extend_from_slice(tbytes);
    out.extend_from_slice(payload);
    out
}

pub const MQTT_PINGREQ: [u8; 2] = [0xC0, 0x00];

pub fn read_mqtt_packet(stream: &mut TcpStream) -> Result<(u8, Vec<u8>), String> {
    let mut hdr = [0u8; 1];
    stream
        .read_exact(&mut hdr)
        .map_err(|e| format!("Read header: {e}"))?;
    let pkt_type = hdr[0] >> 4;
    let rem_len = decode_rem_len(stream)?;
    if rem_len > 256 * 1024 {
        return Err("MQTT packet too large".to_string());
    }
    let mut body = vec![0u8; rem_len];
    if rem_len > 0 {
        stream
            .read_exact(&mut body)
            .map_err(|e| format!("Read body: {e}"))?;
    }
    Ok((pkt_type, body))
}

pub fn extract_publish_payload(hdr_flags: u8, body: &[u8]) -> Option<&[u8]> {
    if body.len() < 2 {
        return None;
    }
    let topic_len = u16::from_be_bytes([body[0], body[1]]) as usize;
    let qos = (hdr_flags >> 1) & 0x03;
    let start = 2 + topic_len + if qos > 0 { 2 } else { 0 };
    if start > body.len() {
        return None;
    }
    Some(&body[start..])
}

/// Reads an MQTT packet and returns `(pkt_type, hdr_flags, body)`.
pub fn read_mqtt_packet_with_flags(stream: &mut TcpStream) -> std::io::Result<(u8, u8, Vec<u8>)> {
    let mut hdr = [0u8; 1];
    stream.read_exact(&mut hdr)?;
    let pkt_type = hdr[0] >> 4;
    let hdr_flags = hdr[0] & 0x0F;
    let rem_len = decode_rem_len_io(stream)?;
    if rem_len > 256 * 1024 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "MQTT packet too large",
        ));
    }
    let mut body = vec![0u8; rem_len];
    if rem_len > 0 {
        stream.read_exact(&mut body)?;
    }
    Ok((pkt_type, hdr_flags, body))
}

fn build_connect_packet(client_id: &str) -> Vec<u8> {
    let cid = client_id.as_bytes();
    let var_hdr: [u8; 10] = [
        0x00, 0x04, b'M', b'Q', b'T', b'T', // Protocol Name
        0x04, // Protocol Level 3.1.1
        0x02, // Clean Session
        0x00, 0x1E, // Keep Alive = 30s
    ];
    let rem_len = var_hdr.len() + 2 + cid.len();
    let mut out = Vec::with_capacity(1 + 4 + rem_len);
    out.push(0x10); // CONNECT
    encode_rem_len(rem_len, &mut out);
    out.extend_from_slice(&var_hdr);
    out.extend_from_slice(&(cid.len() as u16).to_be_bytes());
    out.extend_from_slice(cid);
    out
}

fn build_subscribe_packet(packet_id: u16, topic: &str) -> Vec<u8> {
    let tbytes = topic.as_bytes();
    let rem_len = 2 + 2 + tbytes.len() + 1;
    let mut out = Vec::with_capacity(1 + 4 + rem_len);
    out.push(0x82); // SUBSCRIBE
    encode_rem_len(rem_len, &mut out);
    out.extend_from_slice(&packet_id.to_be_bytes());
    out.extend_from_slice(&(tbytes.len() as u16).to_be_bytes());
    out.extend_from_slice(tbytes);
    out.push(0x00); // QoS 0
    out
}

fn encode_rem_len(mut x: usize, out: &mut Vec<u8>) {
    loop {
        let mut b = (x % 128) as u8;
        x /= 128;
        if x > 0 {
            b |= 0x80;
        }
        out.push(b);
        if x == 0 {
            break;
        }
    }
}

fn decode_rem_len(stream: &mut TcpStream) -> Result<usize, String> {
    decode_rem_len_io(stream).map_err(|e| format!("Read length: {e}"))
}

fn decode_rem_len_io(stream: &mut TcpStream) -> std::io::Result<usize> {
    let mut mult = 1usize;
    let mut val = 0usize;
    let mut b = [0u8; 1];
    for _ in 0..4 {
        stream.read_exact(&mut b)?;
        val += ((b[0] & 0x7F) as usize) * mult;
        if (b[0] & 0x80) == 0 {
            return Ok(val);
        }
        mult *= 128;
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        "Malformed MQTT remaining length",
    ))
}
