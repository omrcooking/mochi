use libloading::{Library, Symbol};
use serde::Deserialize;
use std::ffi::{c_void, CStr, CString};
use std::os::raw::c_char;
use std::path::PathBuf;

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub enum EngineMode {
    Idle,
    Host,
    Client,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Deserialize)]
pub struct PeerSnapshot {
    pub name: String,
    pub virtual_ip: String,
    pub endpoint: String,
    pub connected: bool,
    pub rtt_ms: Option<u64>,
    pub tx_bytes: u64,
    pub rx_bytes: u64,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Deserialize)]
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

#[derive(Deserialize)]
struct ApiResponse {
    ok: bool,
    value: Option<String>,
    error: Option<String>,
}

type FnCreate = unsafe extern "C" fn() -> *mut c_void;
type FnDestroy = unsafe extern "C" fn(*mut c_void);
type FnStartHost = unsafe extern "C" fn(*mut c_void, *const c_char, u16) -> *mut c_char;
type FnJoinRoom =
    unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char, u16) -> *mut c_char;
type FnAddPeerCode = unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_char;
type FnStop = unsafe extern "C" fn(*mut c_void);
type FnPingPeers = unsafe extern "C" fn(*mut c_void);
type FnGetStatus = unsafe extern "C" fn(*mut c_void) -> *mut c_char;
type FnFreeString = unsafe extern "C" fn(*mut c_char);

pub struct MochiDll {
    _lib: Library,
    handle: *mut c_void,
    fn_destroy: FnDestroy,
    fn_start_host: FnStartHost,
    fn_join_room: FnJoinRoom,
    fn_add_peer_code: FnAddPeerCode,
    fn_stop: FnStop,
    fn_ping_peers: FnPingPeers,
    fn_get_status: FnGetStatus,
    fn_free_string: FnFreeString,
}

impl MochiDll {
    pub fn load() -> Result<Self, String> {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                candidates.push(dir.join("MochiNetwork.dll"));
            }
        }
        candidates.push(PathBuf::from("MochiNetwork.dll"));

        let mut last_err = String::new();
        let lib = candidates
            .into_iter()
            .find_map(|p| unsafe { Library::new(&p) }.map_err(|e| last_err = format!("{p:?}: {e}")).ok())
            .ok_or_else(|| format!("Failed to load MochiNetwork.dll ({last_err})"))?;

        unsafe {
            let fn_create: Symbol<FnCreate> = lib
                .get(b"mochi_create\0")
                .map_err(|e| format!("mochi_create bulunamadı: {e}"))?;
            let fn_destroy: FnDestroy = *lib
                .get(b"mochi_destroy\0")
                .map_err(|e| format!("mochi_destroy bulunamadı: {e}"))?;
            let fn_start_host: FnStartHost = *lib
                .get(b"mochi_start_host\0")
                .map_err(|e| format!("mochi_start_host bulunamadı: {e}"))?;
            let fn_join_room: FnJoinRoom = *lib
                .get(b"mochi_join_room\0")
                .map_err(|e| format!("mochi_join_room bulunamadı: {e}"))?;
            let fn_add_peer_code: FnAddPeerCode = *lib
                .get(b"mochi_add_peer_code\0")
                .map_err(|e| format!("mochi_add_peer_code bulunamadı: {e}"))?;
            let fn_stop: FnStop = *lib
                .get(b"mochi_stop\0")
                .map_err(|e| format!("mochi_stop bulunamadı: {e}"))?;
            let fn_ping_peers: FnPingPeers = *lib
                .get(b"mochi_ping_peers\0")
                .map_err(|e| format!("mochi_ping_peers bulunamadı: {e}"))?;
            let fn_get_status: FnGetStatus = *lib
                .get(b"mochi_get_status\0")
                .map_err(|e| format!("mochi_get_status bulunamadı: {e}"))?;
            let fn_free_string: FnFreeString = *lib
                .get(b"mochi_free_string\0")
                .map_err(|e| format!("mochi_free_string bulunamadı: {e}"))?;

            let handle = fn_create();
            if handle.is_null() {
                return Err("mochi_create null döndü".to_string());
            }

            Ok(Self {
                _lib: lib,
                handle,
                fn_destroy,
                fn_start_host,
                fn_join_room,
                fn_add_peer_code,
                fn_stop,
                fn_ping_peers,
                fn_get_status,
                fn_free_string,
            })
        }
    }

    fn take_c_string(&self, ptr: *mut c_char) -> String {
        if ptr.is_null() {
            return String::new();
        }
        unsafe {
            let s = CStr::from_ptr(ptr).to_string_lossy().into_owned();
            (self.fn_free_string)(ptr);
            s
        }
    }

    fn parse_api(&self, raw: String) -> Result<String, String> {
        let resp: ApiResponse =
            serde_json::from_str(&raw).map_err(|e| format!("DLL response error: {e}"))?;
        if resp.ok {
            Ok(resp.value.unwrap_or_default())
        } else {
            Err(resp.error.unwrap_or_else(|| "Unknown error".to_string()))
        }
    }

    pub fn start_host(&self, name: &str, game_port: u16) -> Result<String, String> {
        let c_name = CString::new(name).unwrap_or_else(|_| CString::new("Host").unwrap());
        let ptr = unsafe { (self.fn_start_host)(self.handle, c_name.as_ptr(), game_port) };
        let raw = self.take_c_string(ptr);
        self.parse_api(raw)
    }

    pub fn join_room(&self, name: &str, invite_code: &str, game_port: u16) -> Result<String, String> {
        let c_name = CString::new(name).unwrap_or_else(|_| CString::new("Player").unwrap());
        let c_code = CString::new(invite_code).map_err(|_| "Invalid character".to_string())?;
        let ptr = unsafe {
            (self.fn_join_room)(self.handle, c_name.as_ptr(), c_code.as_ptr(), game_port)
        };
        let raw = self.take_c_string(ptr);
        self.parse_api(raw)
    }

    pub fn add_peer_code(&self, peer_code: &str) -> Result<String, String> {
        let c_code = CString::new(peer_code).map_err(|_| "Invalid character".to_string())?;
        let ptr = unsafe { (self.fn_add_peer_code)(self.handle, c_code.as_ptr()) };
        let raw = self.take_c_string(ptr);
        self.parse_api(raw)
    }

    pub fn stop(&self) {
        unsafe { (self.fn_stop)(self.handle) };
    }

    pub fn ping_peers(&self) {
        unsafe { (self.fn_ping_peers)(self.handle) };
    }

    pub fn status(&self) -> Option<StatusSnapshot> {
        let ptr = unsafe { (self.fn_get_status)(self.handle) };
        let raw = self.take_c_string(ptr);
        serde_json::from_str(&raw).ok()
    }
}

impl Drop for MochiDll {
    fn drop(&mut self) {
        unsafe {
            (self.fn_destroy)(self.handle);
        }
    }
}
