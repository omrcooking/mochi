use crate::crypto::{
    decrypt_packet, encrypt_packet, generate_random_key, generate_virtual_ip, InviteRole,
    InviteToken,
};
use crate::protocol::MochiPacket;
use crate::relay::{
    build_publish_packet, connect_relay, extract_publish_payload, read_mqtt_packet_with_flags,
    room_topic_id, MQTT_PINGREQ,
};
use crate::stun::{discover_local_ip, discover_nat_info};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Write;
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum EngineMode {
    Idle,
    Host,
    Client,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeerSnapshot {
    pub name: String,
    pub virtual_ip: String,
    pub endpoint: String,
    pub connected: bool,
    pub rtt_ms: Option<u64>,
    pub tx_bytes: u64,
    pub rx_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StatusSnapshot {
    pub mode: EngineMode,
    pub player_name: String,
    pub virtual_ip: String,
    pub public_addr: Option<String>,
    pub local_addr: Option<String>,
    pub game_port: u16,
    pub invite_code: Option<String>,
    pub response_code: Option<String>,
    pub peers: Vec<PeerSnapshot>,
    pub total_tx_bytes: u64,
    pub total_rx_bytes: u64,
    pub stardew_proxy_active: bool,
    pub logs: Vec<String>,
}

struct PeerState {
    name: String,
    virtual_ip: [u8; 4],
    candidates: Vec<SocketAddr>,
    active_endpoint: Option<SocketAddr>,
    via_relay: bool,
    added_at: Instant,
    last_seen: Option<Instant>,
    rtt_ms: Option<u64>,
    tx_bytes: u64,
    rx_bytes: u64,
    // For Host mode: dedicated local socket forwarding to 127.0.0.1:<game_port>
    host_relay_socket: Option<Arc<UdpSocket>>,
}

struct SharedState {
    mode: EngineMode,
    player_name: String,
    virtual_ip: [u8; 4],
    public_addr: Option<SocketAddr>,
    local_addr: Option<SocketAddr>,
    game_port: u16,
    room_key: [u8; 32],
    invite_code: Option<String>,
    response_code: Option<String>,
    peers: HashMap<[u8; 4], PeerState>,
    // For Client mode: remembers the local Stardew Valley client socket addr
    client_game_addr: Option<SocketAddr>,
    logs: Vec<String>,
}

impl SharedState {
    fn new() -> Self {
        Self {
            mode: EngineMode::Idle,
            player_name: "Player".to_string(),
            virtual_ip: [26, 0, 0, 1],
            public_addr: None,
            local_addr: None,
            game_port: 24642,
            room_key: [0u8; 32],
            invite_code: None,
            response_code: None,
            peers: HashMap::new(),
            client_game_addr: None,
            logs: vec!["Mochi network engine ready.".to_string()],
        }
    }

    fn log(&mut self, msg: impl Into<String>) {
        let entry = msg.into();
        self.logs.push(entry);
        if self.logs.len() > 60 {
            let excess = self.logs.len() - 60;
            self.logs.drain(0..excess);
        }
    }
}

struct RelayConn {
    writer: TcpStream,
    pub_topic: String,
}

pub struct MochiEngine {
    shared: Arc<Mutex<SharedState>>,
    running: Arc<AtomicBool>,
    tunnel_socket: Arc<Mutex<Option<Arc<UdpSocket>>>>,
    client_proxy_socket: Arc<Mutex<Option<Arc<UdpSocket>>>>,
    relay: Arc<Mutex<Option<RelayConn>>>,
    total_tx: Arc<AtomicU64>,
    total_rx: Arc<AtomicU64>,
    ping_seq: Arc<AtomicU64>,
}

impl MochiEngine {
    pub fn new() -> Self {
        Self {
            shared: Arc::new(Mutex::new(SharedState::new())),
            running: Arc::new(AtomicBool::new(false)),
            tunnel_socket: Arc::new(Mutex::new(None)),
            client_proxy_socket: Arc::new(Mutex::new(None)),
            relay: Arc::new(Mutex::new(None)),
            total_tx: Arc::new(AtomicU64::new(0)),
            total_rx: Arc::new(AtomicU64::new(0)),
            ping_seq: Arc::new(AtomicU64::new(1)),
        }
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::SeqCst);
        *self.tunnel_socket.lock().unwrap() = None;
        *self.client_proxy_socket.lock().unwrap() = None;
        if let Some(rc) = self.relay.lock().unwrap().take() {
            let _ = rc.writer.shutdown(Shutdown::Both);
        }
        let mut st = self.shared.lock().unwrap();
        st.mode = EngineMode::Idle;
        st.peers.clear();
        st.client_game_addr = None;
        st.invite_code = None;
        st.response_code = None;
        st.log("Connection closed.");
    }

    pub fn start_host(&self, player_name: &str, game_port: u16) -> Result<String, String> {
        self.stop();

        let socket = UdpSocket::bind("0.0.0.0:0")
            .map_err(|e| format!("Failed to bind UDP socket: {e}"))?;
        let _ = socket.set_read_timeout(Some(Duration::from_millis(150)));
        let local_port = socket
            .local_addr()
            .map(|a| a.port())
            .map_err(|e| format!("Failed to read local port: {e}"))?;

        let local_ip = discover_local_ip();
        let local_addr = local_ip.map(|ip| SocketAddr::new(ip.into(), local_port));
        let stun = discover_nat_info(&socket);
        let public_addr = stun.public_addr;

        let room_key = generate_random_key();
        let virtual_ip = generate_virtual_ip(true);
        let port = if game_port == 0 { 24642 } else { game_port };

        let token = InviteToken {
            v: 1,
            role: InviteRole::Host,
            name: player_name.trim().to_string(),
            virtual_ip,
            public_addr,
            local_addr,
            game_port: port,
            key: room_key,
        };
        let invite_code = token.encode()?;

        let sock_arc = Arc::new(socket);
        *self.tunnel_socket.lock().unwrap() = Some(sock_arc.clone());
        self.total_tx.store(0, Ordering::Relaxed);
        self.total_rx.store(0, Ordering::Relaxed);

        {
            let mut st = self.shared.lock().unwrap();
            st.mode = EngineMode::Host;
            st.player_name = player_name.trim().to_string();
            st.virtual_ip = virtual_ip;
            st.public_addr = public_addr;
            st.local_addr = local_addr;
            st.game_port = port;
            st.room_key = room_key;
            st.invite_code = Some(invite_code.clone());
            st.response_code = None;
            st.peers.clear();
            st.log(format!(
                "Host room created. Virtual IP: {}",
                Ipv4Addr::from(virtual_ip)
            ));
            if let Some(pub_a) = public_addr {
                st.log(format!("STUN Public Endpoint: {pub_a}"));
                if stun.is_symmetric {
                    let alt = stun
                        .alt_port
                        .map(|p| format!(" (alt port: {p})"))
                        .unwrap_or_default();
                    st.log(format!(
                        "NAT Type: Symmetric NAT{alt} — direct P2P may be blocked if peer is also Symmetric/CGNAT."
                    ));
                } else {
                    st.log("NAT Type: Cone NAT (P2P friendly).");
                }
            } else {
                st.log("STUN unreachable; using local network address.");
            }
            st.log(format!("Tunnel listening for game traffic (UDP {port})."));
        }

        self.running.store(true, Ordering::SeqCst);
        self.spawn_tunnel_loop(sock_arc.clone());
        self.spawn_keepalive_loop(sock_arc);
        self.spawn_relay_loop(room_key, true);

        Ok(invite_code)
    }

    pub fn join_room(
        &self,
        player_name: &str,
        invite_code: &str,
        game_port_override: u16,
    ) -> Result<String, String> {
        self.stop();

        let host_token = InviteToken::decode(invite_code)?;
        if host_token.role != InviteRole::Host {
            return Err("This is not a Host invite code.".to_string());
        }

        let tunnel_sock = UdpSocket::bind("0.0.0.0:0")
            .map_err(|e| format!("Failed to bind tunnel socket: {e}"))?;
        let _ = tunnel_sock.set_read_timeout(Some(Duration::from_millis(150)));
        let local_port = tunnel_sock
            .local_addr()
            .map(|a| a.port())
            .map_err(|e| format!("Failed to read local port: {e}"))?;

        let local_ip = discover_local_ip();
        let local_addr = local_ip.map(|ip| SocketAddr::new(ip.into(), local_port));
        let stun = discover_nat_info(&tunnel_sock);
        let public_addr = stun.public_addr;

        let game_port = if game_port_override == 0 {
            host_token.game_port
        } else {
            game_port_override
        };

        // Bind local Stardew Valley proxy on 127.0.0.1:<game_port>
        let proxy_bind = format!("127.0.0.1:{game_port}");
        let proxy_sock = UdpSocket::bind(&proxy_bind).map_err(|e| {
            format!("Could not bind 127.0.0.1:{game_port} ({e}). Another instance or game may be using it.")
        })?;
        let _ = proxy_sock.set_read_timeout(Some(Duration::from_millis(150)));

        let mut my_vip = generate_virtual_ip(false);
        my_vip[0] = host_token.virtual_ip[0];
        my_vip[1] = host_token.virtual_ip[1];
        my_vip[2] = host_token.virtual_ip[2];
        if my_vip[3] == host_token.virtual_ip[3] {
            my_vip[3] = if my_vip[3] < 250 { my_vip[3] + 1 } else { 2 };
        }

        let response_token = InviteToken {
            v: 1,
            role: InviteRole::Peer,
            name: player_name.trim().to_string(),
            virtual_ip: my_vip,
            public_addr,
            local_addr,
            game_port,
            key: host_token.key,
        };
        let response_code = response_token.encode()?;

        let mut candidates = Vec::new();
        if let Some(a) = host_token.public_addr {
            candidates.push(a);
        }
        if let Some(a) = host_token.local_addr {
            if !candidates.contains(&a) {
                candidates.push(a);
            }
        }

        let tunnel_arc = Arc::new(tunnel_sock);
        let proxy_arc = Arc::new(proxy_sock);
        *self.tunnel_socket.lock().unwrap() = Some(tunnel_arc.clone());
        *self.client_proxy_socket.lock().unwrap() = Some(proxy_arc.clone());
        self.total_tx.store(0, Ordering::Relaxed);
        self.total_rx.store(0, Ordering::Relaxed);

        {
            let mut st = self.shared.lock().unwrap();
            st.mode = EngineMode::Client;
            st.player_name = player_name.trim().to_string();
            st.virtual_ip = my_vip;
            st.public_addr = public_addr;
            st.local_addr = local_addr;
            st.game_port = game_port;
            st.room_key = host_token.key;
            st.invite_code = Some(invite_code.trim().to_string());
            st.response_code = Some(response_code.clone());
            st.peers.clear();
            st.peers.insert(
                host_token.virtual_ip,
                PeerState {
                    name: host_token.name.clone(),
                    virtual_ip: host_token.virtual_ip,
                    candidates,
                    active_endpoint: None,
                    via_relay: false,
                    added_at: Instant::now(),
                    last_seen: None,
                    rtt_ms: None,
                    tx_bytes: 0,
                    rx_bytes: 0,
                    host_relay_socket: None,
                },
            );
            st.log(format!(
                "Joined room. Virtual IP: {} | Host: {}",
                Ipv4Addr::from(my_vip),
                host_token.name
            ));
            if let Some(pub_a) = public_addr {
                st.log(format!("STUN Public Endpoint: {pub_a}"));
                if stun.is_symmetric {
                    let alt = stun
                        .alt_port
                        .map(|p| format!(" (alt port: {p})"))
                        .unwrap_or_default();
                    st.log(format!(
                        "NAT Type: Symmetric NAT{alt} — direct P2P may be blocked if Host is also Symmetric/CGNAT."
                    ));
                } else {
                    st.log("NAT Type: Cone NAT (P2P friendly).");
                }
            } else {
                st.log("STUN unreachable; using local network address.");
            }
            st.log(format!(
                "Join 127.0.0.1 in your game (UDP {game_port})."
            ));
        }

        self.running.store(true, Ordering::SeqCst);
        self.spawn_tunnel_loop(tunnel_arc.clone());
        self.spawn_keepalive_loop(tunnel_arc.clone());
        self.spawn_client_proxy_loop(proxy_arc, tunnel_arc, host_token.virtual_ip);
        self.spawn_relay_loop(host_token.key, false);

        Ok(response_code)
    }

    /// Host calls this if the friend is behind strict NAT and couldn't punch in automatically.
    pub fn add_peer_code(&self, peer_code: &str) -> Result<String, String> {
        let token = InviteToken::decode(peer_code)?;
        let mut st = self.shared.lock().unwrap();
        if st.mode != EngineMode::Host {
            return Err("Peer codes can only be added in Host mode.".to_string());
        }
        if token.key != st.room_key {
            return Err("This peer code does not match the current room.".to_string());
        }

        let mut candidates = Vec::new();
        if let Some(a) = token.public_addr {
            candidates.push(a);
        }
        if let Some(a) = token.local_addr {
            if !candidates.contains(&a) {
                candidates.push(a);
            }
        }

        let name = token.name.clone();
        let entry = st.peers.entry(token.virtual_ip).or_insert_with(|| PeerState {
            name: token.name.clone(),
            virtual_ip: token.virtual_ip,
            candidates: Vec::new(),
            active_endpoint: None,
            via_relay: false,
            added_at: Instant::now(),
            last_seen: None,
            rtt_ms: None,
            tx_bytes: 0,
            rx_bytes: 0,
            host_relay_socket: None,
        });
        for c in candidates {
            if !entry.candidates.contains(&c) {
                entry.candidates.push(c);
            }
        }
        st.log(format!(
            "Peer added (NAT punch started): {} ({})",
            name,
            Ipv4Addr::from(token.virtual_ip)
        ));
        Ok(name)
    }

    pub fn ping_peers(&self) {
        let sock_opt = self.tunnel_socket.lock().unwrap().clone();
        let Some(sock) = sock_opt else { return };
        self.send_pings(&sock);
    }

    pub fn snapshot(&self) -> StatusSnapshot {
        let st = self.shared.lock().unwrap();
        let now = Instant::now();
        let peers = st
            .peers
            .values()
            .map(|p| {
                let connected = p
                    .last_seen
                    .map(|t| now.duration_since(t) < Duration::from_secs(10))
                    .unwrap_or(false);
                let endpoint = if p.via_relay && p.active_endpoint.is_none() {
                    "Relay (TCP)".to_string()
                } else {
                    p.active_endpoint
                        .map(|a| a.to_string())
                        .or_else(|| p.candidates.first().map(|a| format!("{a} (searching)")))
                        .unwrap_or_else(|| "-".to_string())
                };
                PeerSnapshot {
                    name: p.name.clone(),
                    virtual_ip: Ipv4Addr::from(p.virtual_ip).to_string(),
                    endpoint,
                    connected,
                    rtt_ms: if connected { p.rtt_ms } else { None },
                    tx_bytes: p.tx_bytes,
                    rx_bytes: p.rx_bytes,
                }
            })
            .collect();

        StatusSnapshot {
            mode: st.mode.clone(),
            player_name: st.player_name.clone(),
            virtual_ip: Ipv4Addr::from(st.virtual_ip).to_string(),
            public_addr: st.public_addr.map(|a| a.to_string()),
            local_addr: st.local_addr.map(|a| a.to_string()),
            game_port: st.game_port,
            invite_code: st.invite_code.clone(),
            response_code: st.response_code.clone(),
            peers,
            total_tx_bytes: self.total_tx.load(Ordering::Relaxed),
            total_rx_bytes: self.total_rx.load(Ordering::Relaxed),
            stardew_proxy_active: self.running.load(Ordering::Relaxed),
            logs: st.logs.clone(),
        }
    }

    fn send_via_relay(relay: &Arc<Mutex<Option<RelayConn>>>, enc: &[u8]) -> bool {
        let mut guard = relay.lock().unwrap();
        let Some(rc) = guard.as_mut() else {
            return false;
        };
        let pkt = build_publish_packet(&rc.pub_topic, enc);
        if rc.writer.write_all(&pkt).is_ok() {
            true
        } else {
            *guard = None;
            false
        }
    }

    fn spawn_relay_loop(&self, room_key: [u8; 32], is_host: bool) {
        let running = self.running.clone();
        let shared = self.shared.clone();
        let client_proxy = self.client_proxy_socket.clone();
        let relay = self.relay.clone();
        let tunnel_sock_opt = self.tunnel_socket.clone();
        let total_tx = self.total_tx.clone();
        let total_rx = self.total_rx.clone();

        thread::spawn(move || {
            let rid = room_topic_id(&room_key);
            let (pub_topic, sub_topic, role_tag) = if is_host {
                (format!("mochi/v1/{rid}/h"), format!("mochi/v1/{rid}/p"), "h")
            } else {
                (format!("mochi/v1/{rid}/p"), format!("mochi/v1/{rid}/h"), "p")
            };

            while running.load(Ordering::Relaxed) {
                let suffix = format!("{role_tag}_{:x}", unix_ms() & 0xFFFF_FFFF);
                let mut reader = match connect_relay(&sub_topic, &suffix) {
                    Ok((stream, broker)) => {
                        let Ok(writer) = stream.try_clone() else {
                            thread::sleep(Duration::from_secs(2));
                            continue;
                        };
                        *relay.lock().unwrap() = Some(RelayConn {
                            writer,
                            pub_topic: pub_topic.clone(),
                        });
                        {
                            let mut st = shared.lock().unwrap();
                            st.log(format!("Relay ready ({broker}) — CGNAT fallback active."));
                        }
                        // Send initial Handshake over relay immediately
                        let (my_name, my_vip) = {
                            let st = shared.lock().unwrap();
                            (st.player_name.clone(), st.virtual_ip)
                        };
                        if let Some(raw) = (MochiPacket::Handshake {
                            name: my_name,
                            virtual_ip: my_vip,
                        })
                        .encode()
                        {
                            if let Some(enc) = encrypt_packet(&room_key, &raw) {
                                if Self::send_via_relay(&relay, &enc) {
                                    total_tx.fetch_add(enc.len() as u64, Ordering::Relaxed);
                                }
                            }
                        }
                        stream
                    }
                    Err(e) => {
                        {
                            let mut st = shared.lock().unwrap();
                            st.log(format!("Relay connect retrying: {e}"));
                        }
                        for _ in 0..20 {
                            if !running.load(Ordering::Relaxed) {
                                return;
                            }
                            thread::sleep(Duration::from_millis(150));
                        }
                        continue;
                    }
                };

                let mut last_ping = Instant::now();
                while running.load(Ordering::Relaxed) {
                    if last_ping.elapsed() >= Duration::from_secs(15) {
                        let mut guard = relay.lock().unwrap();
                        if let Some(rc) = guard.as_mut() {
                            if rc.writer.write_all(&MQTT_PINGREQ).is_err() {
                                *guard = None;
                                break;
                            }
                        } else {
                            break;
                        }
                        last_ping = Instant::now();
                    }

                    match read_mqtt_packet_with_flags(&mut reader) {
                        Ok((pkt_type, hdr_flags, body)) => {
                            if pkt_type == 3 {
                                if let Some(payload) = extract_publish_payload(hdr_flags, &body) {
                                    let udp_opt = tunnel_sock_opt.lock().unwrap().clone();
                                    if let Some(udp_sock) = udp_opt {
                                        Self::handle_encrypted_packet(
                                            payload,
                                            None,
                                            &running,
                                            &shared,
                                            &udp_sock,
                                            &client_proxy,
                                            &relay,
                                            &total_tx,
                                            &total_rx,
                                        );
                                    }
                                }
                            }
                        }
                        Err(e)
                            if e.kind() == std::io::ErrorKind::WouldBlock
                                || e.kind() == std::io::ErrorKind::TimedOut =>
                        {
                            continue;
                        }
                        Err(_) => {
                            *relay.lock().unwrap() = None;
                            break;
                        }
                    }
                }
            }
        });
    }

    fn spawn_tunnel_loop(&self, sock: Arc<UdpSocket>) {
        let running = self.running.clone();
        let shared = self.shared.clone();
        let client_proxy = self.client_proxy_socket.clone();
        let relay = self.relay.clone();
        let total_tx = self.total_tx.clone();
        let total_rx = self.total_rx.clone();

        thread::spawn(move || {
            let mut buf = [0u8; 65535];
            while running.load(Ordering::Relaxed) {
                let Ok((len, src_addr)) = sock.recv_from(&mut buf) else {
                    continue;
                };
                Self::handle_encrypted_packet(
                    &buf[..len],
                    Some(src_addr),
                    &running,
                    &shared,
                    &sock,
                    &client_proxy,
                    &relay,
                    &total_tx,
                    &total_rx,
                );
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_encrypted_packet(
        enc_bytes: &[u8],
        src_addr_opt: Option<SocketAddr>,
        running: &Arc<AtomicBool>,
        shared: &Arc<Mutex<SharedState>>,
        sock: &Arc<UdpSocket>,
        client_proxy: &Arc<Mutex<Option<Arc<UdpSocket>>>>,
        relay: &Arc<Mutex<Option<RelayConn>>>,
        total_tx: &Arc<AtomicU64>,
        total_rx: &Arc<AtomicU64>,
    ) {
        let len = enc_bytes.len();
        total_rx.fetch_add(len as u64, Ordering::Relaxed);

        let (room_key, mode, game_port, my_name, my_vip) = {
            let st = shared.lock().unwrap();
            (
                st.room_key,
                st.mode.clone(),
                st.game_port,
                st.player_name.clone(),
                st.virtual_ip,
            )
        };

        let Some(plain) = decrypt_packet(&room_key, enc_bytes) else {
            return;
        };
        let Some(pkt) = MochiPacket::decode(&plain) else {
            return;
        };

        match pkt {
            MochiPacket::Handshake { name, virtual_ip } => {
                if virtual_ip == my_vip {
                    return;
                }
                let mut is_new_connection = false;
                {
                    let mut st = shared.lock().unwrap();
                    let entry = st.peers.entry(virtual_ip).or_insert_with(|| {
                        is_new_connection = true;
                        PeerState {
                            name: name.clone(),
                            virtual_ip,
                            candidates: src_addr_opt.into_iter().collect(),
                            active_endpoint: src_addr_opt,
                            via_relay: src_addr_opt.is_none(),
                            added_at: Instant::now(),
                            last_seen: Some(Instant::now()),
                            rtt_ms: None,
                            tx_bytes: 0,
                            rx_bytes: 0,
                            host_relay_socket: None,
                        }
                    });
                    if entry.last_seen.is_none() {
                        is_new_connection = true;
                    }
                    entry.name = name.clone();
                    if let Some(src_addr) = src_addr_opt {
                        entry.active_endpoint = Some(src_addr);
                        entry.via_relay = false;
                        if !entry.candidates.contains(&src_addr) {
                            entry.candidates.push(src_addr);
                        }
                    } else if entry.active_endpoint.is_none() {
                        entry.via_relay = true;
                    }
                    entry.last_seen = Some(Instant::now());
                    entry.rx_bytes += len as u64;
                    if is_new_connection {
                        let via = src_addr_opt
                            .map(|a| a.to_string())
                            .unwrap_or_else(|| "Relay (TCP)".to_string());
                        st.log(format!(
                            "Peer connected: {} ({}) <- {via}",
                            name,
                            Ipv4Addr::from(virtual_ip)
                        ));
                    }
                }

                if is_new_connection {
                    if let Some(raw) = (MochiPacket::Handshake {
                        name: my_name,
                        virtual_ip: my_vip,
                    })
                    .encode()
                    {
                        if let Some(enc) = encrypt_packet(&room_key, &raw) {
                            let sent = match src_addr_opt {
                                Some(addr) => sock.send_to(&enc, addr).is_ok(),
                                None => Self::send_via_relay(relay, &enc),
                            };
                            if sent {
                                total_tx.fetch_add(enc.len() as u64, Ordering::Relaxed);
                            }
                        }
                    }
                }
            }
            MochiPacket::Ping { seq, sent_ms } => {
                {
                    let mut st = shared.lock().unwrap();
                    for p in st.peers.values_mut() {
                        let matches = match src_addr_opt {
                            Some(addr) => {
                                p.active_endpoint == Some(addr) || p.candidates.contains(&addr)
                            }
                            None => p.via_relay || p.active_endpoint.is_none(),
                        };
                        if matches {
                            if let Some(addr) = src_addr_opt {
                                p.active_endpoint = Some(addr);
                                p.via_relay = false;
                            } else if p.active_endpoint.is_none() {
                                p.via_relay = true;
                            }
                            p.last_seen = Some(Instant::now());
                            p.rx_bytes += len as u64;
                        }
                    }
                }
                if let Some(raw) = (MochiPacket::Pong { seq, sent_ms }).encode() {
                    if let Some(enc) = encrypt_packet(&room_key, &raw) {
                        let sent = match src_addr_opt {
                            Some(addr) => sock.send_to(&enc, addr).is_ok(),
                            None => Self::send_via_relay(relay, &enc),
                        };
                        if sent {
                            total_tx.fetch_add(enc.len() as u64, Ordering::Relaxed);
                        }
                    }
                }
            }
            MochiPacket::Pong { seq: _, sent_ms } => {
                let now_ms = unix_ms();
                let rtt = now_ms.saturating_sub(sent_ms);
                let mut st = shared.lock().unwrap();
                for p in st.peers.values_mut() {
                    let matches = match src_addr_opt {
                        Some(addr) => {
                            p.active_endpoint == Some(addr) || p.candidates.contains(&addr)
                        }
                        None => p.via_relay || p.active_endpoint.is_none(),
                    };
                    if matches {
                        if let Some(addr) = src_addr_opt {
                            p.active_endpoint = Some(addr);
                            p.via_relay = false;
                        } else if p.active_endpoint.is_none() {
                            p.via_relay = true;
                        }
                        p.last_seen = Some(Instant::now());
                        p.rtt_ms = Some(rtt);
                        p.rx_bytes += len as u64;
                    }
                }
            }
            MochiPacket::StardewUdp { payload } => {
                if mode == EngineMode::Host {
                    let relay_sock_opt = {
                        let mut st = shared.lock().unwrap();
                        let mut peer_key = match src_addr_opt {
                            Some(src_addr) => {
                                let mut pk = st
                                    .peers
                                    .iter()
                                    .find(|(_, p)| {
                                        p.active_endpoint == Some(src_addr)
                                            || p.candidates.contains(&src_addr)
                                    })
                                    .map(|(k, _)| *k);
                                if pk.is_none() {
                                    pk = st
                                        .peers
                                        .iter()
                                        .find(|(_, p)| {
                                            p.active_endpoint.map(|a| a.ip())
                                                == Some(src_addr.ip())
                                                || p.candidates
                                                    .iter()
                                                    .any(|a| a.ip() == src_addr.ip())
                                        })
                                        .map(|(k, _)| *k);
                                }
                                pk
                            }
                            None => st
                                .peers
                                .iter()
                                .find(|(_, p)| p.via_relay || p.active_endpoint.is_none())
                                .or_else(|| st.peers.iter().next())
                                .map(|(k, _)| *k),
                        };

                        if peer_key.is_none() {
                            let mut auto_vip = st.virtual_ip;
                            auto_vip[3] = (st.peers.len() as u8).saturating_add(10);
                            st.peers.insert(
                                auto_vip,
                                PeerState {
                                    name: "Friend".to_string(),
                                    virtual_ip: auto_vip,
                                    candidates: src_addr_opt.into_iter().collect(),
                                    active_endpoint: src_addr_opt,
                                    via_relay: src_addr_opt.is_none(),
                                    added_at: Instant::now(),
                                    last_seen: Some(Instant::now()),
                                    rtt_ms: None,
                                    tx_bytes: 0,
                                    rx_bytes: 0,
                                    host_relay_socket: None,
                                },
                            );
                            let via = src_addr_opt
                                .map(|a| a.to_string())
                                .unwrap_or_else(|| "Relay (TCP)".to_string());
                            st.log(format!("Peer connected (auto): {via}"));
                            peer_key = Some(auto_vip);
                        }

                        if let Some(pk) = peer_key {
                            let peer = st.peers.get_mut(&pk).unwrap();
                            if let Some(addr) = src_addr_opt {
                                peer.active_endpoint = Some(addr);
                                peer.via_relay = false;
                            } else if peer.active_endpoint.is_none() {
                                peer.via_relay = true;
                            }
                            peer.last_seen = Some(Instant::now());
                            peer.rx_bytes += len as u64;
                            if peer.host_relay_socket.is_none() {
                                if let Ok(rs) = UdpSocket::bind("127.0.0.1:0") {
                                    let _ = rs.set_read_timeout(Some(Duration::from_millis(150)));
                                    let rs_arc = Arc::new(rs);
                                    peer.host_relay_socket = Some(rs_arc.clone());
                                    Self::spawn_host_relay_loop(
                                        running.clone(),
                                        shared.clone(),
                                        rs_arc,
                                        sock.clone(),
                                        relay.clone(),
                                        pk,
                                        total_tx.clone(),
                                    );
                                }
                            }
                            peer.host_relay_socket.clone()
                        } else {
                            None
                        }
                    };

                    if let Some(rs) = relay_sock_opt {
                        let target = format!("127.0.0.1:{game_port}");
                        let _ = rs.send_to(&payload, target);
                    }
                } else if mode == EngineMode::Client {
                    let client_addr_opt = {
                        let mut st = shared.lock().unwrap();
                        for p in st.peers.values_mut() {
                            let matches = match src_addr_opt {
                                Some(addr) => {
                                    p.active_endpoint == Some(addr) || p.candidates.contains(&addr)
                                }
                                None => p.via_relay || p.active_endpoint.is_none(),
                            };
                            if matches {
                                if let Some(addr) = src_addr_opt {
                                    p.active_endpoint = Some(addr);
                                    p.via_relay = false;
                                } else if p.active_endpoint.is_none() {
                                    p.via_relay = true;
                                }
                                p.last_seen = Some(Instant::now());
                                p.rx_bytes += len as u64;
                            }
                        }
                        st.client_game_addr
                    };

                    if let Some(c_addr) = client_addr_opt {
                        if let Some(ps) = client_proxy.lock().unwrap().as_ref() {
                            let _ = ps.send_to(&payload, c_addr);
                        }
                    }
                }
            }
            MochiPacket::Keepalive => {
                let mut st = shared.lock().unwrap();
                for p in st.peers.values_mut() {
                    let matches = match src_addr_opt {
                        Some(addr) => {
                            p.active_endpoint == Some(addr) || p.candidates.contains(&addr)
                        }
                        None => p.via_relay || p.active_endpoint.is_none(),
                    };
                    if matches {
                        if let Some(addr) = src_addr_opt {
                            p.active_endpoint = Some(addr);
                            p.via_relay = false;
                        } else if p.active_endpoint.is_none() {
                            p.via_relay = true;
                        }
                        p.last_seen = Some(Instant::now());
                        p.rx_bytes += len as u64;
                    }
                }
            }
        }
    }

    fn spawn_host_relay_loop(
        running: Arc<AtomicBool>,
        shared: Arc<Mutex<SharedState>>,
        relay_sock: Arc<UdpSocket>,
        tunnel_sock: Arc<UdpSocket>,
        relay: Arc<Mutex<Option<RelayConn>>>,
        peer_vip: [u8; 4],
        total_tx: Arc<AtomicU64>,
    ) {
        thread::spawn(move || {
            let mut buf = [0u8; 65535];
            while running.load(Ordering::Relaxed) {
                let Ok((len, _)) = relay_sock.recv_from(&mut buf) else {
                    continue;
                };
                let (room_key, endpoint_opt, via_relay) = {
                    let st = shared.lock().unwrap();
                    let p = st.peers.get(&peer_vip);
                    (
                        st.room_key,
                        p.and_then(|x| x.active_endpoint),
                        p.map(|x| x.via_relay).unwrap_or(false),
                    )
                };
                if let Some(raw) = (MochiPacket::StardewUdp {
                    payload: buf[..len].to_vec(),
                })
                .encode()
                {
                    if let Some(enc) = encrypt_packet(&room_key, &raw) {
                        let sent = if let Some(ep) = endpoint_opt {
                            tunnel_sock.send_to(&enc, ep).is_ok()
                        } else if via_relay {
                            Self::send_via_relay(&relay, &enc)
                        } else {
                            false
                        };
                        if sent {
                            total_tx.fetch_add(enc.len() as u64, Ordering::Relaxed);
                            let mut st = shared.lock().unwrap();
                            if let Some(p) = st.peers.get_mut(&peer_vip) {
                                p.tx_bytes += enc.len() as u64;
                            }
                        }
                    }
                }
            }
        });
    }

    fn spawn_client_proxy_loop(
        &self,
        proxy_sock: Arc<UdpSocket>,
        tunnel_sock: Arc<UdpSocket>,
        host_vip: [u8; 4],
    ) {
        let running = self.running.clone();
        let shared = self.shared.clone();
        let relay = self.relay.clone();
        let total_tx = self.total_tx.clone();

        thread::spawn(move || {
            let mut buf = [0u8; 65535];
            while running.load(Ordering::Relaxed) {
                let Ok((len, game_client_addr)) = proxy_sock.recv_from(&mut buf) else {
                    continue;
                };
                let (room_key, endpoints, via_relay) = {
                    let mut st = shared.lock().unwrap();
                    if st.client_game_addr != Some(game_client_addr) {
                        st.client_game_addr = Some(game_client_addr);
                        st.log(format!("Local game client detected: {game_client_addr}"));
                    }
                    let (eps, vr) = st
                        .peers
                        .get(&host_vip)
                        .map(|p| {
                            let eps = if let Some(ep) = p.active_endpoint {
                                vec![ep]
                            } else {
                                p.candidates.clone()
                            };
                            (eps, p.via_relay)
                        })
                        .unwrap_or((Vec::new(), false));
                    (st.room_key, eps, vr)
                };

                if let Some(raw) = (MochiPacket::StardewUdp {
                    payload: buf[..len].to_vec(),
                })
                .encode()
                {
                    if let Some(enc) = encrypt_packet(&room_key, &raw) {
                        if via_relay && endpoints.is_empty() {
                            if Self::send_via_relay(&relay, &enc) {
                                total_tx.fetch_add(enc.len() as u64, Ordering::Relaxed);
                                let mut st = shared.lock().unwrap();
                                if let Some(p) = st.peers.get_mut(&host_vip) {
                                    p.tx_bytes += enc.len() as u64;
                                }
                            }
                        } else if via_relay {
                            if Self::send_via_relay(&relay, &enc) {
                                total_tx.fetch_add(enc.len() as u64, Ordering::Relaxed);
                                let mut st = shared.lock().unwrap();
                                if let Some(p) = st.peers.get_mut(&host_vip) {
                                    p.tx_bytes += enc.len() as u64;
                                }
                            }
                        } else {
                            for ep in endpoints {
                                if tunnel_sock.send_to(&enc, ep).is_ok() {
                                    total_tx.fetch_add(enc.len() as u64, Ordering::Relaxed);
                                    let mut st = shared.lock().unwrap();
                                    if let Some(p) = st.peers.get_mut(&host_vip) {
                                        p.tx_bytes += enc.len() as u64;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        });
    }

    fn spawn_keepalive_loop(&self, sock: Arc<UdpSocket>) {
        let running = self.running.clone();
        let shared = self.shared.clone();
        let relay = self.relay.clone();
        let total_tx = self.total_tx.clone();
        let ping_seq = self.ping_seq.clone();

        thread::spawn(move || {
            let mut tick: u64 = 0;
            while running.load(Ordering::Relaxed) {
                let any_disconnected = {
                    let st = shared.lock().unwrap();
                    let now = Instant::now();
                    st.peers.values().any(|p| {
                        !p.last_seen
                            .map(|t| now.duration_since(t) < Duration::from_secs(10))
                            .unwrap_or(false)
                    })
                };

                // Punch fast (every 300ms) while connecting; keepalive every 2s once connected
                if any_disconnected || tick % 7 == 0 {
                    Self::send_keepalive_and_ping(
                        &shared,
                        &sock,
                        &relay,
                        &total_tx,
                        &ping_seq,
                        tick,
                    );
                }
                tick = tick.wrapping_add(1);

                for _ in 0..3 {
                    if !running.load(Ordering::Relaxed) {
                        return;
                    }
                    thread::sleep(Duration::from_millis(100));
                }
            }
        });
    }

    fn send_pings(&self, sock: &UdpSocket) {
        Self::send_keepalive_and_ping(
            &self.shared,
            sock,
            &self.relay,
            &self.total_tx,
            &self.ping_seq,
            0,
        );
    }

    fn send_keepalive_and_ping(
        shared: &Arc<Mutex<SharedState>>,
        sock: &UdpSocket,
        relay: &Arc<Mutex<Option<RelayConn>>>,
        total_tx: &Arc<AtomicU64>,
        ping_seq: &Arc<AtomicU64>,
        tick: u64,
    ) {
        let now = Instant::now();
        let (room_key, my_name, my_vip, targets) = {
            let st = shared.lock().unwrap();
            let mut list: Vec<([u8; 4], Vec<SocketAddr>, bool, bool)> = Vec::new();
            for (vip, p) in &st.peers {
                let is_connected = p
                    .last_seen
                    .map(|t| now.duration_since(t) < Duration::from_secs(10))
                    .unwrap_or(false);
                let mut addrs = if let Some(ep) = p.active_endpoint {
                    if is_connected {
                        vec![ep]
                    } else {
                        p.candidates.clone()
                    }
                } else {
                    p.candidates.clone()
                };

                // Sequential Symmetric NAT port-prediction fallback:
                // after 2s without response, probe nearby ports (±1..=8) every ~1.2s
                if !is_connected
                    && now.duration_since(p.added_at) >= Duration::from_secs(2)
                    && tick % 4 == 0
                {
                    if let Some(first) = p.candidates.first().copied() {
                        let base_port = first.port();
                        for delta in 1i32..=8 {
                            for sign in [1i32, -1i32] {
                                let cand_port = base_port as i32 + sign * delta;
                                if (1..=65535).contains(&cand_port) {
                                    let probe = SocketAddr::new(first.ip(), cand_port as u16);
                                    if !addrs.contains(&probe) {
                                        addrs.push(probe);
                                    }
                                }
                            }
                        }
                    }
                }

                list.push((*vip, addrs, is_connected, p.via_relay));
            }
            (st.room_key, st.player_name.clone(), st.virtual_ip, list)
        };

        let seq = ping_seq.fetch_add(1, Ordering::Relaxed) as u32;
        let ping_raw = (MochiPacket::Ping {
            seq,
            sent_ms: unix_ms(),
        })
        .encode();
        let hs_raw = (MochiPacket::Handshake {
            name: my_name,
            virtual_ip: my_vip,
        })
        .encode();

        for (vip, addrs, is_connected, via_relay) in targets {
            let pkt_opt = if is_connected { &ping_raw } else { &hs_raw };
            let Some(raw) = pkt_opt else { continue };
            let Some(enc) = encrypt_packet(&room_key, raw) else {
                continue;
            };
            if via_relay || (!is_connected && tick % 4 == 0) {
                if Self::send_via_relay(relay, &enc) {
                    total_tx.fetch_add(enc.len() as u64, Ordering::Relaxed);
                    let mut st = shared.lock().unwrap();
                    if let Some(p) = st.peers.get_mut(&vip) {
                        p.tx_bytes += enc.len() as u64;
                    }
                }
            }
            if !via_relay {
                for addr in addrs {
                    if sock.send_to(&enc, addr).is_ok() {
                        total_tx.fetch_add(enc.len() as u64, Ordering::Relaxed);
                        let mut st = shared.lock().unwrap();
                        if let Some(p) = st.peers.get_mut(&vip) {
                            p.tx_bytes += enc.len() as u64;
                        }
                    }
                }
            }
        }
    }
}

fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
