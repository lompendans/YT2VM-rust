//! OBS scene switching and media control. Port of obs_reachable, _obs_note_fail,
//! _obs_scene_worker, obs_scene_guard, set_obs_scene and the obsws_python ReqClient
//! (OBS websocket v5) that yt2vm.py uses.

use crate::logging::{console_log, dbg, dbg_err, plog, plog_verbose};
use crate::state::now_f;
use base64::Engine;
use once_cell::sync::Lazy;
use parking_lot::{Condvar, Mutex, RwLock};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::net::TcpStream;
use std::time::Duration;
use tungstenite::{Message, WebSocket};

pub struct ObsConf {
    pub host: String,
    pub port: u16,
    pub password: String,
}

/// yt2vm.py globals obs_host / obs_port (4454 + instance) / obs_password.
pub static OBS: Lazy<RwLock<ObsConf>> = Lazy::new(|| {
    RwLock::new(ObsConf { host: "localhost".into(), port: 4454 + *crate::paths::INSTANCE_ID as u16, password: String::new() })
});

/// yt2vm.py `obs_available` (true when the websocket library loaded; always true here).
pub const OBS_AVAILABLE: bool = true;

fn suffix() -> &'static str {
    if crate::paths::is_multistream() { "2" } else { "" }
}
pub fn scene_main() -> String {
    format!("main{}", suffix())
}
pub fn scene_revert() -> String {
    format!("revert{}", suffix())
}
pub fn scene_error() -> String {
    format!("serverdown{}", suffix())
}
pub fn scene_changevm() -> String {
    format!("changevm{}", suffix())
}
pub fn scene_starting() -> String {
    format!("starting{}", suffix())
}

static DOWN: Lazy<Mutex<(f64, f64)>> = Lazy::new(|| Mutex::new((0.0, 0.0))); // (down_until, warned_at)

pub fn obs_reachable() -> bool {
    if now_f() < DOWN.lock().0 {
        return false;
    }
    let (host, port) = {
        let c = OBS.read();
        (c.host.clone(), c.port)
    };
    if crate::vmware::tcp_listening(&host, port, 0.6) {
        return true;
    }
    let mut d = DOWN.lock();
    d.0 = now_f() + 5.0;
    if now_f() - d.1 > 120.0 {
        d.1 = now_f();
        console_log("SYSTEM", &format!("obs not reachable on {host}:{port} - scene switching disabled until it is up."));
    }
    dbg("obs", &format!("port {host}:{port} refused; backing off 5s"));
    false
}

fn note_fail(e: &str) {
    let low = e.to_lowercase();
    if low.contains("refused") || e.contains("10061") || low.contains("timed out") {
        let mut d = DOWN.lock();
        if now_f() - d.1 > 60.0 {
            d.1 = now_f();
            let c = OBS.read();
            console_log("SYSTEM", &format!("obs not reachable on {}:{} (is OBS open with websocket enabled?)", c.host, c.port));
        }
        dbg("obs", &format!("connect refused: {}", e.chars().take(120).collect::<String>()));
    } else {
        dbg_err("obs", "obs error", Some(&e));
    }
}

/// OBS websocket v5 request client (obsws_python.ReqClient).
pub struct ObsClient {
    ws: WebSocket<TcpStream>,
    next_id: u64,
}

impl ObsClient {
    pub fn connect(host: &str, port: u16, password: &str, timeout: f64) -> Result<Self, String> {
        use std::net::ToSocketAddrs;
        let to = Duration::from_secs_f64(timeout);
        let addr = (host, port).to_socket_addrs().map_err(|e| e.to_string())?.next().ok_or("no address")?;
        let tcp = TcpStream::connect_timeout(&addr, to).map_err(|e| e.to_string())?;
        tcp.set_read_timeout(Some(to)).ok();
        tcp.set_write_timeout(Some(to)).ok();
        let (mut ws, _) = tungstenite::client(format!("ws://{host}:{port}"), tcp).map_err(|e| e.to_string())?;
        let hello = Self::read_json(&mut ws)?;
        let d = &hello["d"];
        let mut ident = json!({"op": 1, "d": {"rpcVersion": 1, "eventSubscriptions": 0}});
        if let Some(auth) = d.get("authentication") {
            let salt = auth["salt"].as_str().unwrap_or("");
            let challenge = auth["challenge"].as_str().unwrap_or("");
            let b64 = base64::engine::general_purpose::STANDARD;
            let secret = b64.encode(Sha256::digest(format!("{password}{salt}").as_bytes()));
            let resp = b64.encode(Sha256::digest(format!("{secret}{challenge}").as_bytes()));
            ident["d"]["authentication"] = resp.into();
        }
        ws.send(Message::Text(ident.to_string())).map_err(|e| e.to_string())?;
        let r = Self::read_json(&mut ws)?;
        if r["op"] != 2 {
            return Err(format!("obs identify failed: {r}"));
        }
        Ok(ObsClient { ws, next_id: 0 })
    }

    fn read_json(ws: &mut WebSocket<TcpStream>) -> Result<Value, String> {
        loop {
            match ws.read().map_err(|e| e.to_string())? {
                Message::Text(t) => return serde_json::from_str(&t).map_err(|e| e.to_string()),
                Message::Close(f) => return Err(format!("obs closed the connection: {f:?}")),
                _ => {}
            }
        }
    }

    /// Send a request and return responseData. Errors carry OBS's status code ("code 600: ...").
    pub fn request(&mut self, kind: &str, data: Value) -> Result<Value, String> {
        self.next_id += 1;
        let id = self.next_id.to_string();
        let msg = json!({"op": 6, "d": {"requestType": kind, "requestId": id, "requestData": data}});
        self.ws.send(Message::Text(msg.to_string())).map_err(|e| e.to_string())?;
        loop {
            let r = Self::read_json(&mut self.ws)?;
            if r["op"] == 7 && r["d"]["requestId"] == id.as_str() {
                let st = &r["d"]["requestStatus"];
                if st["result"] == true {
                    return Ok(r["d"].get("responseData").cloned().unwrap_or(Value::Null));
                }
                return Err(format!("Request {kind} returned code {}: {}", st["code"], st["comment"].as_str().unwrap_or("")));
            }
        }
    }

    pub fn current_scene(&mut self) -> Result<String, String> {
        let r = self.request("GetCurrentProgramScene", json!({}))?;
        for k in ["currentProgramSceneName", "sceneName"] {
            if let Some(v) = r.get(k).and_then(|v| v.as_str()).filter(|v| !v.is_empty()) {
                return Ok(v.to_string());
            }
        }
        Ok(String::new())
    }

    pub fn set_scene(&mut self, name: &str) -> Result<(), String> {
        self.request("SetCurrentProgramScene", json!({"sceneName": name})).map(|_| ())
    }

    pub fn media_action(&mut self, input: &str, action: &str) -> Result<(), String> {
        self.request("TriggerMediaInputAction", json!({"inputName": input, "mediaAction": action})).map(|_| ())
    }

    pub fn disconnect(mut self) {
        let _ = self.ws.close(None);
    }
}

/// obsws_python.ReqClient(host, port, password, timeout=3) with the current settings.
pub fn obs_client() -> Result<ObsClient, String> {
    let (h, p, pw) = {
        let c = OBS.read();
        (c.host.clone(), c.port, c.password.clone())
    };
    ObsClient::connect(&h, p, &pw, 3.0)
}

#[derive(Clone, Default, Debug)]
pub struct SceneState {
    pub want: String,
    pub t: f64,
    pub seq: u64,
    pub done_seq: u64,
    pub tries: u32,
    pub gave_up: String,
    pub cur: String,
    pub cur_t: f64,
    pub fixes: u32,
    pub guard: bool,
}

static SCENE: Lazy<Mutex<SceneState>> = Lazy::new(|| Mutex::new(SceneState { guard: true, ..Default::default() }));
static SCENE_EVT: Lazy<(Mutex<bool>, Condvar)> = Lazy::new(|| (Mutex::new(false), Condvar::new()));
static WORKER_STARTED: Lazy<Mutex<bool>> = Lazy::new(|| Mutex::new(false));

fn evt_set() {
    let (m, c) = &*SCENE_EVT;
    *m.lock() = true;
    c.notify_all();
}

fn evt_wait(secs: f64) {
    let (m, c) = &*SCENE_EVT;
    let mut g = m.lock();
    if !*g {
        c.wait_for(&mut g, Duration::from_secs_f64(secs));
    }
    *g = false;
}

fn managed_scenes() -> [String; 5] {
    [scene_main(), scene_revert(), scene_error(), scene_changevm(), scene_starting()]
}

fn scene_worker() {
    let mut cl: Option<ObsClient> = None;
    loop {
        let pending = {
            let s = SCENE.lock();
            s.seq != s.done_seq
        };
        evt_wait(if pending { 0.8 } else { 3.0 });
        let st = SCENE.lock().clone();
        let (want, seq) = (st.want.clone(), st.seq);
        if want.is_empty() || !OBS_AVAILABLE {
            continue;
        }
        let pending = seq != st.done_seq;
        let age = now_f() - st.t;
        if !pending && !st.guard {
            continue;
        }
        if st.gave_up == format!("{seq}:{want}") {
            continue;
        }
        if !obs_reachable() {
            cl = None;
            continue;
        }
        let r = (|| -> Result<(), String> {
            if cl.is_none() {
                cl = Some(obs_client()?);
            }
            let c = cl.as_mut().unwrap();
            let cur = c.current_scene()?;
            {
                let mut s = SCENE.lock();
                s.cur = cur.clone();
                s.cur_t = now_f();
            }
            if cur == want {
                if pending {
                    let mut s = SCENE.lock();
                    if s.seq == seq {
                        s.done_seq = seq;
                    }
                    drop(s);
                    if st.tries > 1 {
                        plog("OBS", format!("scene '{want}' confirmed after {} tries", st.tries));
                    }
                }
                return Ok(());
            }
            if !pending && !managed_scenes().contains(&cur) {
                return Ok(());
            }
            if !pending && age < 2.0 {
                return Ok(());
            }
            let tries = st.tries + 1;
            {
                let mut s = SCENE.lock();
                if s.seq != seq {
                    return Ok(());
                }
                s.tries = tries;
            }
            if pending && tries > 12 {
                SCENE.lock().gave_up = format!("{seq}:{want}");
                console_log("ERROR", &format!("obs stays on '{cur}' - it never switched to '{want}' after 12 tries. Does a scene called '{want}' exist in OBS?"));
                return Ok(());
            }
            if tries > 1 || !pending {
                if !pending {
                    SCENE.lock().fixes += 1;
                }
                plog("OBS", format!("scene is '{cur}' but should be '{want}' - switching again (try {tries})"));
            }
            c.set_scene(&want)?;
            plog("OBS", format!("scene switched -> {want}"));
            dbg("obs", &format!("scene -> {want} (was '{cur}', try {tries})"));
            evt_set();
            std::thread::sleep(Duration::from_millis(500));
            Ok(())
        })();
        if let Err(e) = r {
            note_fail(&e);
            let msg = e.to_lowercase();
            if msg.contains("600") || msg.contains("no source") || msg.contains("not found") {
                let mut s = SCENE.lock();
                if s.seq == seq {
                    s.gave_up = format!("{seq}:{want}");
                }
                drop(s);
                console_log("ERROR", &format!("obs has no scene called '{want}' - create it or rename it in OBS settings."));
            }
            if let Some(c) = cl.take() {
                c.disconnect();
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    }
}

/// Turn the "keep OBS on the right scene" guard on/off; returns the current state.
pub fn obs_scene_guard(on: Option<bool>) -> SceneState {
    let mut s = SCENE.lock();
    if let Some(o) = on {
        s.guard = o;
    }
    s.clone()
}

pub fn set_obs_scene(scene: &str) {
    if !OBS_AVAILABLE || scene.is_empty() {
        return;
    }
    {
        let mut s = SCENE.lock();
        s.want = scene.into();
        s.t = now_f();
        s.seq += 1;
        s.tries = 0;
    }
    plog_verbose("OBS", format!("scene switch requested -> {scene}"));
    let mut started = WORKER_STARTED.lock();
    if !*started {
        *started = std::thread::Builder::new().name("obs-scene".into()).spawn(scene_worker).is_ok();
    }
    drop(started);
    evt_set();
}

/// ChatPlaysApp.obs_media_action: control the "Media" source (runs on its own thread).
pub fn obs_media_action(action: &str) {
    let action = action.to_string();
    let _ = std::thread::Builder::new().name("obs-media".into()).spawn(move || {
        plog("OBS", format!("media action {}", action.replace("OBS_WEBSOCKET_MEDIA_INPUT_ACTION_", "")));
        if !OBS_AVAILABLE || !obs_reachable() {
            plog("OBS", "media action skipped - OBS websocket not reachable");
            return;
        }
        match obs_client().and_then(|mut c| c.media_action("Media", &action)) {
            Ok(()) => {}
            Err(e) => {
                plog("OBS", format!("media action failed: {e}"));
                crate::logging::trace("ChatPlaysApp.obs_media_action", &e);
            }
        }
    });
}
