use std::net::{IpAddr, Ipv4Addr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::time::Duration;

const STUN_SERVERS: &[&str] = &[
    "stun.l.google.com:19302",
    "stun.cloudflare.com:3478",
    "stun1.l.google.com:19302",
];

const STUN_MAGIC_COOKIE: u32 = 0x2112_A442;

pub struct StunInfo {
    pub public_addr: Option<SocketAddr>,
    pub is_symmetric: bool,
    pub alt_port: Option<u16>,
}

/// Queries two different public STUN servers using the provided UDP socket so
/// we get the external `SocketAddr` and detect Symmetric NAT (port changes per destination).
pub fn discover_nat_info(socket: &UdpSocket) -> StunInfo {
    let prev_timeout = socket.read_timeout().ok().flatten();
    let _ = socket.set_read_timeout(Some(Duration::from_millis(900)));

    let mut first: Option<SocketAddr> = None;
    let mut second: Option<SocketAddr> = None;

    for server in STUN_SERVERS {
        let Ok(addrs) = server.to_socket_addrs() else {
            continue;
        };
        for addr in addrs.filter(|a| a.is_ipv4()) {
            if let Some(mapped) = query_single_stun(socket, addr) {
                if first.is_none() {
                    first = Some(mapped);
                } else if second.is_none() {
                    second = Some(mapped);
                }
                break;
            }
        }
        if first.is_some() && second.is_some() {
            break;
        }
    }

    let _ = socket.set_read_timeout(prev_timeout);

    let is_symmetric = match (first, second) {
        (Some(a), Some(b)) => a.ip() != b.ip() || a.port() != b.port(),
        _ => false,
    };
    let alt_port = second.map(|b| b.port()).filter(|&p| Some(p) != first.map(|a| a.port()));

    StunInfo {
        public_addr: first,
        is_symmetric,
        alt_port,
    }
}

fn query_single_stun(socket: &UdpSocket, server: SocketAddr) -> Option<SocketAddr> {
    let mut tx_id = [0u8; 12];
    let _ = getrandom::getrandom(&mut tx_id);

    let mut req = [0u8; 20];
    // Binding Request: 0x0001, Length: 0x0000
    req[0] = 0x00;
    req[1] = 0x01;
    req[2] = 0x00;
    req[3] = 0x00;
    req[4..8].copy_from_slice(&STUN_MAGIC_COOKIE.to_be_bytes());
    req[8..20].copy_from_slice(&tx_id);

    if socket.send_to(&req, server).is_err() {
        return None;
    }

    let mut buf = [0u8; 512];
    if let Ok((len, _)) = socket.recv_from(&mut buf) {
        return parse_stun_response(&buf[..len], &tx_id);
    }
    None
}

fn parse_stun_response(data: &[u8], expected_tx: &[u8; 12]) -> Option<SocketAddr> {
    if data.len() < 20 {
        return None;
    }
    // Binding Success Response: 0x0101
    if data[0] != 0x01 || data[1] != 0x01 {
        return None;
    }
    if &data[4..8] != &STUN_MAGIC_COOKIE.to_be_bytes() {
        return None;
    }
    if &data[8..20] != expected_tx {
        return None;
    }

    let msg_len = u16::from_be_bytes([data[2], data[3]]) as usize;
    let end = (20 + msg_len).min(data.len());
    let mut offset = 20;

    while offset + 4 <= end {
        let attr_type = u16::from_be_bytes([data[offset], data[offset + 1]]);
        let attr_len = u16::from_be_bytes([data[offset + 2], data[offset + 3]]) as usize;
        let val_start = offset + 4;
        let val_end = val_start + attr_len;
        if val_end > end {
            break;
        }
        let val = &data[val_start..val_end];

        // 0x0020 = XOR-MAPPED-ADDRESS, 0x0001 = MAPPED-ADDRESS
        if attr_type == 0x0020 && val.len() >= 8 && val[1] == 0x01 {
            let port = u16::from_be_bytes([val[2], val[3]]) ^ ((STUN_MAGIC_COOKIE >> 16) as u16);
            let cookie_bytes = STUN_MAGIC_COOKIE.to_be_bytes();
            let ip = Ipv4Addr::new(
                val[4] ^ cookie_bytes[0],
                val[5] ^ cookie_bytes[1],
                val[6] ^ cookie_bytes[2],
                val[7] ^ cookie_bytes[3],
            );
            return Some(SocketAddr::new(IpAddr::V4(ip), port));
        } else if attr_type == 0x0001 && val.len() >= 8 && val[1] == 0x01 {
            let port = u16::from_be_bytes([val[2], val[3]]);
            let ip = Ipv4Addr::new(val[4], val[5], val[6], val[7]);
            return Some(SocketAddr::new(IpAddr::V4(ip), port));
        }

        // Attributes are padded to 4-byte boundaries
        let padded = (attr_len + 3) & !3;
        offset = val_start + padded;
    }

    None
}

/// Discovers the primary local LAN IPv4 address without sending packets.
pub fn discover_local_ip() -> Option<Ipv4Addr> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("8.8.8.8:80").ok()?;
    match sock.local_addr().ok()?.ip() {
        IpAddr::V4(v4) => Some(v4),
        IpAddr::V6(_) => None,
    }
}
