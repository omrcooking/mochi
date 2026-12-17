pub mod crypto;
pub mod engine;
pub mod protocol;
pub mod relay;
pub mod stun;

use engine::MochiEngine;
use serde::Serialize;
use std::ffi::{CStr, CString};
use std::os::raw::c_char;

pub struct MochiHandle {
    engine: MochiEngine,
}

#[derive(Serialize)]
struct ApiResponse {
    ok: bool,
    value: Option<String>,
    error: Option<String>,
}

fn to_c_json(resp: ApiResponse) -> *mut c_char {
    let json = serde_json::to_string(&resp)
        .unwrap_or_else(|_| r#"{"ok":false,"error":"JSON error"}"#.to_string());
    CString::new(json)
        .unwrap_or_else(|_| CString::new(r#"{"ok":false,"error":"CString error"}"#).unwrap())
        .into_raw()
}

fn cstr_to_string(ptr: *const c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned()
}

#[no_mangle]
pub extern "C" fn mochi_create() -> *mut MochiHandle {
    Box::into_raw(Box::new(MochiHandle {
        engine: MochiEngine::new(),
    }))
}

#[no_mangle]
pub unsafe extern "C" fn mochi_destroy(handle: *mut MochiHandle) {
    if !handle.is_null() {
        let boxed = Box::from_raw(handle);
        boxed.engine.stop();
    }
}

#[no_mangle]
pub unsafe extern "C" fn mochi_start_host(
    handle: *mut MochiHandle,
    name: *const c_char,
    game_port: u16,
) -> *mut c_char {
    if handle.is_null() {
        return to_c_json(ApiResponse {
            ok: false,
            value: None,
            error: Some("Invalid Mochi handle".to_string()),
        });
    }
    let name_str = cstr_to_string(name);
    let player_name = if name_str.trim().is_empty() {
        "Host".to_string()
    } else {
        name_str
    };
    match (*handle).engine.start_host(&player_name, game_port) {
        Ok(code) => to_c_json(ApiResponse {
            ok: true,
            value: Some(code),
            error: None,
        }),
        Err(e) => to_c_json(ApiResponse {
            ok: false,
            value: None,
            error: Some(e),
        }),
    }
}

#[no_mangle]
pub unsafe extern "C" fn mochi_join_room(
    handle: *mut MochiHandle,
    name: *const c_char,
    invite_code: *const c_char,
    game_port: u16,
) -> *mut c_char {
    if handle.is_null() {
        return to_c_json(ApiResponse {
            ok: false,
            value: None,
            error: Some("Invalid Mochi handle".to_string()),
        });
    }
    let name_str = cstr_to_string(name);
    let player_name = if name_str.trim().is_empty() {
        "Player".to_string()
    } else {
        name_str
    };
    let code_str = cstr_to_string(invite_code);
    match (*handle).engine.join_room(&player_name, &code_str, game_port) {
        Ok(resp_code) => to_c_json(ApiResponse {
            ok: true,
            value: Some(resp_code),
            error: None,
        }),
        Err(e) => to_c_json(ApiResponse {
            ok: false,
            value: None,
            error: Some(e),
        }),
    }
}

#[no_mangle]
pub unsafe extern "C" fn mochi_add_peer_code(
    handle: *mut MochiHandle,
    peer_code: *const c_char,
) -> *mut c_char {
    if handle.is_null() {
        return to_c_json(ApiResponse {
            ok: false,
            value: None,
            error: Some("Invalid Mochi handle".to_string()),
        });
    }
    let code_str = cstr_to_string(peer_code);
    match (*handle).engine.add_peer_code(&code_str) {
        Ok(peer_name) => to_c_json(ApiResponse {
            ok: true,
            value: Some(peer_name),
            error: None,
        }),
        Err(e) => to_c_json(ApiResponse {
            ok: false,
            value: None,
            error: Some(e),
        }),
    }
}

#[no_mangle]
pub unsafe extern "C" fn mochi_stop(handle: *mut MochiHandle) {
    if !handle.is_null() {
        (*handle).engine.stop();
    }
}

#[no_mangle]
pub unsafe extern "C" fn mochi_ping_peers(handle: *mut MochiHandle) {
    if !handle.is_null() {
        (*handle).engine.ping_peers();
    }
}

#[no_mangle]
pub unsafe extern "C" fn mochi_get_status(handle: *mut MochiHandle) -> *mut c_char {
    if handle.is_null() {
        return CString::new("{}").unwrap().into_raw();
    }
    let snap = (*handle).engine.snapshot();
    let json = serde_json::to_string(&snap).unwrap_or_else(|_| "{}".to_string());
    CString::new(json)
        .unwrap_or_else(|_| CString::new("{}").unwrap())
        .into_raw()
}

#[no_mangle]
pub unsafe extern "C" fn mochi_free_string(s: *mut c_char) {
    if !s.is_null() {
        let _ = CString::from_raw(s);
    }
}

#[cfg(test)]
mod tests {
    use super::crypto::{decrypt_packet, encrypt_packet, generate_random_key, InviteRole, InviteToken};
    use super::engine::MochiEngine;
    use std::net::UdpSocket;
    use std::time::Duration;

    #[test]
    fn invite_token_roundtrip() {
        let key = generate_random_key();
        let token = InviteToken {
            v: 1,
            role: InviteRole::Host,
            name: "Eren".to_string(),
            virtual_ip: [26, 12, 34, 1],
            public_addr: Some("1.2.3.4:55555".parse().unwrap()),
            local_addr: Some("192.168.1.10:55555".parse().unwrap()),
            game_port: 24642,
            key,
        };
        let encoded = token.encode().unwrap();
        assert!(encoded.starts_with("MOCHI1:"));
        let decoded = InviteToken::decode(&encoded).unwrap();
        assert_eq!(decoded.name, "Eren");
        assert_eq!(decoded.game_port, 24642);
        assert_eq!(decoded.key, key);
    }

    #[test]
    fn aead_encrypt_decrypt() {
        let key = generate_random_key();
        let msg = b"stardew-udp-test-payload";
        let enc = encrypt_packet(&key, msg).unwrap();
        let dec = decrypt_packet(&key, &enc).unwrap();
        assert_eq!(dec, msg);
    }

    #[test]
    fn local_stardew_tunnel_end_to_end() {
        // Simulated Stardew Valley Host server on a free local port
        let fake_stardew_host = UdpSocket::bind("127.0.0.1:0").unwrap();
        fake_stardew_host
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let host_game_port = fake_stardew_host.local_addr().unwrap().port();

        // Pick a free client proxy port
        let temp_bind = UdpSocket::bind("127.0.0.1:0").unwrap();
        let client_proxy_port = temp_bind.local_addr().unwrap().port();
        drop(temp_bind);

        let host_engine = MochiEngine::new();
        let invite = host_engine.start_host("HostTest", host_game_port).unwrap();

        let client_engine = MochiEngine::new();
        let _resp = client_engine
            .join_room("ClientTest", &invite, client_proxy_port)
            .unwrap();

        // Simulated Stardew Valley Client sends UDP packet to 127.0.0.1:<client_proxy_port>
        let fake_stardew_client = UdpSocket::bind("127.0.0.1:0").unwrap();
        fake_stardew_client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        fake_stardew_client
            .send_to(b"HELLO_STARDEW", format!("127.0.0.1:{client_proxy_port}"))
            .unwrap();

        let mut buf = [0u8; 256];
        let (n, peer_addr) = fake_stardew_host.recv_from(&mut buf).unwrap();
        assert_eq!(&buf[..n], b"HELLO_STARDEW");

        // Host replies back to the relay socket
        fake_stardew_host
            .send_to(b"WELCOME_FARMER", peer_addr)
            .unwrap();

        let (n2, _) = fake_stardew_client.recv_from(&mut buf).unwrap();
        assert_eq!(&buf[..n2], b"WELCOME_FARMER");

        client_engine.stop();
        host_engine.stop();
    }
}
