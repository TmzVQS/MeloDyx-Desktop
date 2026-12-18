//! Synchronisation entre appareils MeloDyx (docs/SYNCHRO.md) : même protocole que MeloKit (Swift).

use crate::merge::Backup;
use crate::model::*;
use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine;
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
#[allow(unused_imports)]
use std::io::Read;
use std::path::PathBuf;
use std::sync::Arc;

pub const SERVICE: &str = "_melodyx._tcp.local.";
pub const VERSION: i64 = 1;
const MAX_SKEW_MS: i64 = 600_000;
/// Port fixe du serveur de MeloDyx iPhone.
pub const IPHONE_PORT: u16 = 47412;

/// iPhone ou iPad (« iOS », « iPadOS ») : leur serveur écoute sur le port fixe IPHONE_PORT.
pub fn is_apple_mobile(platform: &str) -> bool {
    let p = platform.to_lowercase();
    p.starts_with("ios") || p.starts_with("ipad")
}

pub fn new_key() -> Vec<u8> {
    use rand::RngExt;
    let k: [u8; 32] = rand::rng().random();
    k.to_vec()
}

pub fn b64url(d: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(d)
}

pub fn from_b64url(s: &str) -> Option<Vec<u8>> {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(s.trim_end_matches('=')).ok()
}

pub fn sha256_hex(d: &[u8]) -> String {
    hex::encode(Sha256::digest(d))
}

pub fn signature(key: &[u8], method: &str, path: &str, time: &str, body_sha: &str) -> String {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(key).expect("clé");
    mac.update(format!("{}\n{}\n{}\n{}", method.to_uppercase(), path, time, body_sha).as_bytes());
    b64url(&mac.finalize().into_bytes())
}

/// AES-256-GCM : nonce (12) | données chiffrées | tag (16), comme `AES.GCM.SealedBox.combined` de CryptoKit.
pub fn seal(plain: &[u8], key: &[u8]) -> anyhow::Result<Vec<u8>> {
    use rand::RngExt;
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| anyhow::anyhow!("clé"))?;
    let nonce: [u8; 12] = rand::rng().random();
    let mut out = nonce.to_vec();
    out.extend(cipher.encrypt(&Nonce::<aes_gcm::aead::consts::U12>::try_from(&nonce[..]).unwrap(), plain).map_err(|_| anyhow::anyhow!("chiffrement"))?);
    Ok(out)
}

pub fn open(sealed: &[u8], key: &[u8]) -> anyhow::Result<Vec<u8>> {
    anyhow::ensure!(sealed.len() > 28, "données trop courtes");
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| anyhow::anyhow!("clé"))?;
    cipher.decrypt(&Nonce::<aes_gcm::aead::consts::U12>::try_from(&sealed[..12]).unwrap(), &sealed[12..]).map_err(|_| anyhow::anyhow!("déchiffrement refusé"))
}

/// Un appareil jumelé.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Peer {
    pub id: String,
    pub name: String,
    pub platform: String,
    /// Clé de jumelage (base64url).
    pub key: String,
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub ip: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub last_sync: Option<i64>,
    /// Envoyer mes morceaux à cet appareil.
    #[serde(default = "yes")]
    pub send: bool,
    /// Recevoir les morceaux de cet appareil.
    #[serde(default = "yes")]
    pub receive: bool,
}

fn yes() -> bool { true }

impl Default for Peer {
    fn default() -> Self {
        Peer { id: String::new(), name: String::new(), platform: String::new(), key: String::new(), host: None, ip: None, port: None,
               last_sync: None, send: true, receive: true }
    }
}

impl Peer {
    pub fn key_bytes(&self) -> Vec<u8> {
        from_b64url(&self.key).unwrap_or_default()
    }

    pub fn pairing_link(me: &DeviceInfo, host: &str, ip: &str, port: u16, key: &[u8]) -> String {
        let enc = |s: &str| -> String {
            s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
        };
        format!("melodyx://jumeler?n={}&id={}&pf={}&h={}&ip={}&p={}&k={}&v={}", enc(&me.name), enc(&me.id), enc(&me.platform),
                enc(host), enc(ip), port, b64url(key), VERSION)
    }

    pub fn from_link(link: &str) -> Option<Peer> {
        let rest = link.trim().strip_prefix("melodyx://jumeler?")?;
        let mut p = Peer::default();
        for kv in rest.split('&') {
            let (k, v) = kv.split_once('=')?;
            let v = percent_decode(v);
            match k {
                "n" => p.name = v,
                "id" => p.id = v,
                "pf" => p.platform = v,
                "h" => p.host = Some(v),
                "ip" => p.ip = Some(v),
                "p" => p.port = v.parse().ok(),
                "k" => p.key = v,
                _ => {}
            }
        }
        (!p.id.is_empty() && p.key_bytes().len() == 32).then_some(p)
    }

    pub fn bases(&self) -> Vec<String> {
        let Some(port) = self.port else { return vec![] };
        let mut out = vec![];
        if let Some(ip) = self.ip.as_ref().filter(|s| !s.is_empty()) {
            out.push(if ip.contains(':') { format!("http://[{ip}]:{port}") } else { format!("http://{ip}:{port}") });
        }
        if let Some(h) = self.host.as_ref().filter(|s| !s.is_empty()) { out.push(format!("http://{h}:{port}")) }
        out
    }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() + 0 && i + 2 <= b.len() - 1 {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) { out.push(v); i += 3; continue }
        }
        out.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Ce que la synchronisation demande à l'appli.
pub trait SyncHost: Send + Sync + 'static {
    fn me(&self) -> DeviceInfo;
    fn peers(&self) -> Vec<Peer>;
    fn pairing_key(&self) -> Option<Vec<u8>>;
    fn did_pair(&self, peer: Peer);
    fn export(&self) -> Backup;
    fn apply(&self, merged: Backup);
    fn manifest(&self) -> Vec<TrackInfo>;
    /// Fichier d'un morceau dans un format accepté (converti au besoin) ; None si absent ou impossible.
    fn file(&self, id: &str, accept: &[String]) -> Option<PathBuf>;
    fn wanted(&self, theirs: &[TrackInfo]) -> Vec<TrackInfo>;
    fn receive(&self, info: &TrackInfo, file: &std::path::Path) -> bool;
    /// Demande de téléchargement depuis YouTube (l'iPhone en mode « Wi-Fi seulement »).
    fn fetch_for_peer(&self, _songs: Vec<Song>) {}
    fn log(&self, line: String);
    /// Un autre appareil vient de se synchroniser avec celui-ci.
    fn received_from(&self, _id: &str) {}
    /// Un appareil jumelé vient d'appeler : son adresse actuelle (IP de la connexion, port annoncé).
    fn seen(&self, _id: &str, _ip: Option<String>, _port: Option<u16>) {}
    /// Port de mon serveur, annoncé dans chaque requête (X-Melo-Port) pour que l'autre puisse me rappeler.
    fn port(&self) -> u16 { 0 }
    /// Problème à signaler aux téléphones (ils le notifient) : {"code", "message", "depuis"}, ou {} si tout va bien.
    fn alert(&self) -> serde_json::Value { serde_json::json!({}) }
}

// ───────────────────────────── Serveur ─────────────────────────────

pub struct Server {
    pub port: u16,
    _server: Arc<tiny_http::Server>,
}

pub fn start_server(host: Arc<dyn SyncHost>, port: u16) -> anyhow::Result<Server> {
    let server = tiny_http::Server::http(("0.0.0.0", port)).or_else(|_| tiny_http::Server::http(("0.0.0.0", 0)))
        .map_err(|e| anyhow::anyhow!("serveur : {e}"))?;
    let port = server.server_addr().to_ip().map(|a| a.port()).unwrap_or(0);
    let server = Arc::new(server);
    // Une demande = un fil : un envoi interrompu en plein milieu (téléphone mis en veille, Wi-Fi perdu) attend la suite
    // sans fin, et avec 4 fils partagés, 4 envois bloqués suffisaient pour que plus rien ne réponde (jumelage compris).
    // Au-delà de 64 demandes en cours, les suivantes sont refusées tout de suite (503) au lieu d'attendre.
    static EN_COURS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    struct Fin;
    impl Drop for Fin { fn drop(&mut self) { EN_COURS.fetch_sub(1, std::sync::atomic::Ordering::SeqCst); } }
    let (s, h) = (server.clone(), host.clone());
    std::thread::spawn(move || {
        for req in s.incoming_requests() {
            if EN_COURS.fetch_add(1, std::sync::atomic::Ordering::SeqCst) >= 64 {
                EN_COURS.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                h.log("Synchro : trop de demandes en cours, une est refusée".into());
                reply(req, 503, vec![], "text/plain");
                continue;
            }
            let h = h.clone();
            std::thread::spawn(move || { let _fin = Fin; handle(&*h, req) });
        }
    });
    Ok(Server { port, _server: server })
}

fn header(req: &tiny_http::Request, name: &str) -> Option<String> {
    req.headers().iter().find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name)).map(|h| h.value.as_str().to_string())
}

fn reply(req: tiny_http::Request, code: u16, body: Vec<u8>, ctype: &str) {
    let h = tiny_http::Header::from_bytes(&b"Content-Type"[..], ctype.as_bytes()).unwrap();
    let _ = req.respond(tiny_http::Response::from_data(body).with_status_code(code).with_header(h));
}

fn handle(host: &dyn SyncHost, mut req: tiny_http::Request) {
    let method = req.method().as_str().to_uppercase();
    let target = req.url().to_string();
    let (path, query) = target.split_once('?').map(|(p, q)| (p.to_string(), q.to_string())).unwrap_or((target.clone(), String::new()));
    let path = percent_decode(&path);
    let device = header(&req, "X-Melo-Device").unwrap_or_default();
    let pairing = path == "/v1/jumeler";
    let caller = host.peers().into_iter().find(|p| p.id == device);
    let key = if pairing { host.pairing_key() } else { caller.as_ref().map(|p| p.key_bytes()) };
    // Réglages de cet appareil pour l'appelant : lui envoyer mes morceaux ? recevoir les siens ?
    let (send_to, receive_from) = caller.as_ref().map(|p| (p.send, p.receive)).unwrap_or((true, true));

    // Corps (gros fichiers dans un fichier temporaire)
    let len = req.body_length().unwrap_or(0);
    let mut body = Vec::new();
    let mut tmp: Option<PathBuf> = None;
    let mut hasher = Sha256::new();
    if len > 8 << 20 {
        let p = std::env::temp_dir().join(format!("melodyx-in-{}", new_id()));
        let Ok(mut f) = std::fs::File::create(&p) else { return reply(req, 500, vec![], "text/plain") };
        let mut buf = vec![0u8; 1 << 16];
        let r = req.as_reader();
        loop {
            let Ok(n) = r.read(&mut buf) else { break };
            if n == 0 { break }
            hasher.update(&buf[..n]);
            let _ = std::io::Write::write_all(&mut f, &buf[..n]);
        }
        tmp = Some(p);
    } else {
        let _ = req.as_reader().read_to_end(&mut body);
        hasher.update(&body);
    }
    let actual = hex::encode(hasher.finalize());
    let ok = (|| {
        let key = key.as_ref()?;
        let time = header(&req, "X-Melo-Time")?;
        let sig = header(&req, "X-Melo-Sig")?;
        let sha = header(&req, "X-Body-SHA256")?.to_lowercase();
        let ms: i64 = time.parse().ok()?;
        // Un morceau (GET/PUT /v1/morceaux/…) peut partir plus tard : transferts d'arrière-plan de l'iPhone
        let max = if path.starts_with("/v1/morceaux/") { 24 * 3_600_000 } else { MAX_SKEW_MS };
        if (now_ms() - ms).abs() > max || sha != actual { return None }
        (signature(key, &method, &target, &time, &sha) == sig).then_some(())
    })().is_some();
    let cleanup = |t: &Option<PathBuf>| { if let Some(p) = t { let _ = std::fs::remove_file(p); } };
    if !ok {
        cleanup(&tmp);
        return reply(req, 401, b"Signature refusee".to_vec(), "text/plain");
    }
    let key = key.unwrap();
    // Adresse actuelle de l'appelant (pour pouvoir l'appeler à mon tour)
    let caller_ip = req.remote_addr().map(|a| a.ip().to_canonical().to_string());
    let caller_port = header(&req, "X-Melo-Port").and_then(|p| p.trim().parse::<u16>().ok()).filter(|p| *p > 0);
    if !pairing && caller.is_some() { host.seen(&device, caller_ip.clone(), caller_port) }
    let sealed = |v: &[u8]| seal(v, &key).unwrap_or_default();
    let q = |name: &str| query.split('&').find_map(|kv| kv.split_once('=').filter(|(k, _)| *k == name).map(|(_, v)| percent_decode(v)));

    match (method.as_str(), path.as_str()) {
        ("GET", "/v1/etat") => {
            let me = host.me();
            reply(req, 200, serde_json::to_vec(&serde_json::json!({"id": me.id, "name": me.name, "platform": me.platform, "version": VERSION})).unwrap(), "application/json")
        }
        ("POST", "/v1/jumeler") => {
            let Some(v) = open(&body, &key).ok().and_then(|d| serde_json::from_slice::<serde_json::Value>(&d).ok()) else { return reply(req, 400, vec![], "text/plain") };
            let d = &v["device"];
            let id = d["id"].as_str().unwrap_or("").to_string();
            if id.is_empty() { return reply(req, 400, vec![], "text/plain") }
            let platform: String = d["platform"].as_str().unwrap_or("").into();
            let port = caller_port.or_else(|| is_apple_mobile(&platform).then_some(IPHONE_PORT));
            host.did_pair(Peer { id, name: d["name"].as_str().unwrap_or("Appareil").into(), platform, key: b64url(&key), ip: caller_ip.clone(), port, ..Default::default() });
            let me = host.me();
            reply(req, 200, sealed(&serde_json::to_vec(&serde_json::json!({"device": me})).unwrap()), "application/x-melodyx")
        }
        ("POST", "/v1/synchro") => {
            let Some(theirs) = open(&body, &key).ok().and_then(|d| Backup::parse(&d).ok()) else { return reply(req, 400, vec![], "text/plain") };
            let merged = Backup::merged(&host.export(), &theirs);
            host.apply(merged.clone());
            host.received_from(&device);
            host.log(format!("Synchronisé avec {}", theirs.device.map(|d| d.name).unwrap_or_else(|| "un appareil".into())));
            reply(req, 200, sealed(&serde_json::to_vec(&merged.to_json()).unwrap()), "application/x-melodyx")
        }
        ("GET", "/v1/morceaux") => {
            let list = if send_to { host.manifest() } else { Vec::new() };
            reply(req, 200, sealed(&serde_json::to_vec(&list).unwrap()), "application/x-melodyx")
        }
        ("POST", "/v1/souhaits") => {
            let Some(theirs) = open(&body, &key).ok().and_then(|d| serde_json::from_slice::<Vec<TrackInfo>>(&d).ok()) else { return reply(req, 400, vec![], "text/plain") };
            let ids: Vec<String> = if receive_from { host.wanted(&theirs).into_iter().map(|t| t.id).collect() } else { Vec::new() };
            reply(req, 200, sealed(&serde_json::to_vec(&ids).unwrap()), "application/x-melodyx")
        }
        ("POST", "/v1/telecharger") => {
            let Some(songs) = open(&body, &key).ok().and_then(|d| serde_json::from_slice::<Vec<Song>>(&d).ok()) else { return reply(req, 400, vec![], "text/plain") };
            let n = if send_to { songs.len() } else { 0 };
            if send_to { host.fetch_for_peer(songs) }
            reply(req, 200, sealed(&serde_json::to_vec(&serde_json::json!({"enFile": n})).unwrap()), "application/x-melodyx")
        }
        ("GET", "/v1/alertes") => {
            reply(req, 200, sealed(&serde_json::to_vec(&host.alert()).unwrap()), "application/x-melodyx")
        }
        ("GET", p) if p.starts_with("/v1/morceaux/") => {
            let id = &p["/v1/morceaux/".len()..];
            if !send_to { return reply(req, 403, b"Envoi coupe".to_vec(), "text/plain") }
            let accept: Vec<String> = q("formats").unwrap_or_default().split(',').filter(|s| !s.is_empty()).map(String::from).collect();
            let Some(file) = host.file(id, &accept) else { return reply(req, 404, b"Absent".to_vec(), "text/plain") };
            let Ok(f) = std::fs::File::open(&file) else { return reply(req, 404, vec![], "text/plain") };
            let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let enc: String = name.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
            let size = f.metadata().map(|m| m.len() as usize).ok();
            let resp = tiny_http::Response::new(200.into(), vec![
                tiny_http::Header::from_bytes(&b"Content-Type"[..], &b"application/octet-stream"[..]).unwrap(),
                tiny_http::Header::from_bytes(&b"X-Melo-Name"[..], enc.as_bytes()).unwrap(),
            ], f, size, None);
            let _ = req.respond(resp);
        }
        ("PUT", p) if p.starts_with("/v1/morceaux/") => {
            let Some(info) = header(&req, "X-Melo-Info").and_then(|s| from_b64url(&s)).and_then(|d| serde_json::from_slice::<TrackInfo>(&d).ok())
                else { cleanup(&tmp); return reply(req, 400, vec![], "text/plain") };
            let file = match &tmp {
                Some(p) => p.clone(),
                None => {
                    let p = std::env::temp_dir().join(format!("melodyx-in-{}.{}", new_id(), safe_ext(&info.ext)));
                    if std::fs::write(&p, &body).is_err() { return reply(req, 500, vec![], "text/plain") }
                    p
                }
            };
            let ok = receive_from && host.receive(&info, &file);
            let _ = std::fs::remove_file(&file);
            reply(req, if ok { 201 } else { 409 }, vec![], "text/plain")
        }
        _ => { cleanup(&tmp); reply(req, 404, vec![], "text/plain") }
    }
}

// ───────────────────────────── Client ─────────────────────────────

#[derive(Debug)]
pub enum SyncError {
    Unreachable,
    Refused(u16),
    Bad(String),
}

impl std::fmt::Display for SyncError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SyncError::Unreachable => write!(f, "Appareil injoignable (même Wi-Fi ? MeloDyx ouvert ?)"),
            SyncError::Refused(401) => write!(f, "L'autre appareil ne reconnaît plus celui-ci : jumelez-les de nouveau"),
            SyncError::Refused(c) => write!(f, "L'autre appareil a répondu {c}"),
            SyncError::Bad(m) => write!(f, "{m}"),
        }
    }
}

fn request(peer: &Peer, me: &str, my_port: u16, key: &[u8], method: &str, target: &str, body: &[u8], extra: &[(&str, String)], timeout: u64)
    -> Result<(Vec<u8>, Option<String>), SyncError> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(timeout)))
        .http_status_as_error(false).build().into();
    let mut last = SyncError::Unreachable;
    for base in peer.bases() {
        let time = now_ms().to_string();
        let sha = sha256_hex(body);
        let sig = signature(key, method, target, &time, &sha);
        let url = format!("{base}{target}");
        let mut rb = ureq::http::Request::builder().method(method).uri(&url)
            .header("X-Melo-Device", me).header("X-Melo-Port", my_port.to_string()).header("X-Melo-Time", &time).header("X-Body-SHA256", &sha).header("X-Melo-Sig", &sig);
        for (k, v) in extra { rb = rb.header(*k, v) }
        let Ok(r) = rb.body(body.to_vec()) else { continue };
        match agent.run(r) {
            Ok(mut resp) => {
                let code = resp.status().as_u16();
                if !(200..300).contains(&code) { return Err(SyncError::Refused(code)) }
                let name = resp.headers().get("X-Melo-Name").and_then(|v| v.to_str().ok()).map(percent_decode);
                let data = resp.body_mut().with_config().limit(4 << 30).read_to_vec().map_err(|e| SyncError::Bad(e.to_string()))?;
                return Ok((data, name));
            }
            Err(_) => last = SyncError::Unreachable,
        }
    }
    Err(last)
}

/// Termine un jumelage commencé en scannant (ou collant) le lien de l'autre appareil.
pub fn pair(host: &dyn SyncHost, peer: &Peer) -> Result<Peer, SyncError> {
    let me = host.me();
    let key = peer.key_bytes();
    let body = seal(&serde_json::to_vec(&serde_json::json!({"device": me})).unwrap(), &key).map_err(|e| SyncError::Bad(e.to_string()))?;
    let (data, _) = request(peer, &me.id, host.port(), &key, "POST", "/v1/jumeler", &body, &[], 20)?;
    let v: serde_json::Value = open(&data, &key).ok().and_then(|d| serde_json::from_slice(&d).ok()).ok_or(SyncError::Bad("réponse illisible".into()))?;
    let mut p = peer.clone();
    if let Some(n) = v["device"]["name"].as_str() { p.name = n.into() }
    if let Some(n) = v["device"]["platform"].as_str() { p.platform = n.into() }
    host.did_pair(p.clone());
    Ok(p)
}

#[derive(Default, Debug)]
pub struct Report {
    pub received: usize,
    pub sent: usize,
    pub failed: usize,
}

/// Une synchronisation complète : listes, puis morceaux dans les deux sens.
pub fn sync(host: &dyn SyncHost, peer: &Peer, playable: &[&str], progress: &dyn Fn(String)) -> Result<Report, SyncError> {
    let me = host.me();
    let key = peer.key_bytes();
    let bad = |e: anyhow::Error| SyncError::Bad(e.to_string());
    let mut report = Report::default();

    progress("Listes…".into());
    let mut mine = host.export();
    mine.device = Some(me.clone());
    let body = seal(&serde_json::to_vec(&mine.to_json()).unwrap(), &key).map_err(bad)?;
    let (data, _) = request(peer, &me.id, host.port(), &key, "POST", "/v1/synchro", &body, &[], 120)?;
    let merged = Backup::parse(&open(&data, &key).map_err(bad)?).map_err(bad)?;
    host.apply(merged);

    let (data, _) = request(peer, &me.id, host.port(), &key, "GET", "/v1/morceaux", &[], &[], 30)?;
    let theirs: Vec<TrackInfo> = serde_json::from_slice(&open(&data, &key).map_err(bad)?).map_err(|e| SyncError::Bad(e.to_string()))?;
    let wanted = if peer.receive { host.wanted(&theirs) } else { Vec::new() };
    // Interrupteurs relus à chaque morceau : les couper arrête aussi un échange déjà en cours
    let current = |f: fn(&Peer) -> bool| host.peers().iter().find(|x| x.id == peer.id).map(f).unwrap_or(false);
    for (i, t) in wanted.iter().enumerate() {
        if !current(|x| x.receive) { progress("Réception coupée".into()); break }
        progress(format!("Réception {}/{} : {}", i + 1, wanted.len(), t.title));
        let target = format!("/v1/morceaux/{}?formats={}", url_path(&t.id), playable.join(","));
        match request(peer, &me.id, host.port(), &key, "GET", &target, &[], &[], 600) {
            Ok((file, name)) => {
                let mut info = t.clone();
                if let Some(n) = name.filter(|n| !n.is_empty()) {
                    info.ext = std::path::Path::new(&n).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or(info.ext);
                    info.name = n;
                }
                info.size = file.len() as i64;
                let tmp = std::env::temp_dir().join(format!("melodyx-{}.{}", new_id(), safe_ext(&info.ext)));
                let ok = std::fs::write(&tmp, &file).is_ok() && host.receive(&info, &tmp);
                let _ = std::fs::remove_file(&tmp);
                if ok { report.received += 1 } else { report.failed += 1 }
            }
            Err(_) => report.failed += 1,
        }
    }

    let manifest = if current(|x| x.send) { host.manifest() } else { Vec::new() };
    let body = seal(&serde_json::to_vec(&manifest).unwrap(), &key).map_err(bad)?;
    let (data, _) = request(peer, &me.id, host.port(), &key, "POST", "/v1/souhaits", &body, &[], 60)?;
    let want: Vec<String> = serde_json::from_slice(&open(&data, &key).map_err(bad)?).unwrap_or_default();
    let to_send: Vec<&TrackInfo> = manifest.iter().filter(|t| want.contains(&t.id)).collect();
    for (i, t) in to_send.iter().enumerate() {
        if !current(|x| x.send) { progress("Envoi coupé".into()); break }
        progress(format!("Envoi {}/{} : {}", i + 1, to_send.len(), t.title));
        let Some(path) = host.file(&t.id, &[]) else { continue };
        let Ok(bytes) = std::fs::read(&path) else { continue };
        let info = b64url(&serde_json::to_vec(t).unwrap());
        match request(peer, &me.id, host.port(), &key, "PUT", &format!("/v1/morceaux/{}", url_path(&t.id)), &bytes,
                      &[("X-Melo-Info", info), ("Content-Type", "application/octet-stream".into())], 600) {
            Ok(_) => report.sent += 1,
            Err(_) => report.failed += 1,
        }
    }
    host.log(format!("Synchronisé avec {} : {} reçu(s), {} envoyé(s){}", peer.name, report.received, report.sent,
                     if report.failed > 0 { format!(", {} en échec", report.failed) } else { String::new() }));
    Ok(report)
}

fn url_path(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~:".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Ce qu'un appareil veut recevoir parmi les morceaux d'un autre.
/// Les morceaux d'un appareil reconnus par leur contenu (titre, artiste, durée à 3 s près) : un même son
/// n'a pas toujours le même identifiant d'un appareil à l'autre (fichiers importés, autre vidéo YouTube).
#[derive(Default)]
pub struct SongIndex(std::collections::HashMap<String, Vec<i64>>);

pub fn norm(s: &str) -> String {
    let mut out = String::new();
    let mut depth = 0;
    for c in s.to_lowercase().chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = (depth - 1).max(0),
            _ if depth > 0 => {}
            c if c.is_alphanumeric() => out.push(fold(c)),
            _ => if !out.ends_with(' ') { out.push(' ') },
        }
    }
    out.trim().to_string()
}

fn fold(c: char) -> char {
    match c {
        'à' | 'â' | 'ä' | 'á' | 'ã' | 'å' => 'a', 'é' | 'è' | 'ê' | 'ë' => 'e', 'î' | 'ï' | 'í' | 'ì' => 'i',
        'ô' | 'ö' | 'ó' | 'ò' | 'õ' => 'o', 'ù' | 'û' | 'ü' | 'ú' => 'u', 'ç' => 'c', 'ñ' => 'n', 'ÿ' => 'y', c => c,
    }
}

impl SongIndex {
    pub fn new<'a>(items: impl IntoIterator<Item = (&'a str, &'a str, i64)>) -> Self {
        let mut m: std::collections::HashMap<String, Vec<i64>> = Default::default();
        for (t, a, d) in items { m.entry(format!("{}|{}", norm(t), norm(a))).or_default().push(d) }
        SongIndex(m)
    }
    pub fn has(&self, title: &str, artist: &str, dur: i64) -> bool {
        if title.trim().is_empty() { return false }
        self.0.get(&format!("{}|{}", norm(title), norm(artist))).is_some_and(|v| v.iter().any(|d| (d - dur).abs() <= 3 || *d == 0 || dur == 0))
    }
}

pub fn wanted(scope: &str, mine: &std::collections::HashSet<String>, songs: &SongIndex, theirs: &[TrackInfo], playlists: &[Playlist], can_play: impl Fn(&str) -> bool) -> Vec<TrackInfo> {
    let missing = theirs.iter().filter(|t| !mine.contains(&t.id) && !songs.has(&t.title, &t.artist, t.dur) && can_play(&t.ext));
    match scope {
        "none" => vec![],
        "all" => missing.cloned().collect(),
        _ => {
            let w: std::collections::HashSet<&str> = playlists.iter().filter(|p| p.deleted_at == 0 && !p.is_smart()).flat_map(|p| p.entries.iter().map(|e| e.id.as_str())).collect();
            missing.filter(|t| w.contains(t.id.as_str())).cloned().collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crypto_and_links() {
        let key = new_key();
        let s = seal(b"bonjour", &key).unwrap();
        assert_eq!(open(&s, &key).unwrap(), b"bonjour");
        let me = DeviceInfo { id: "abc".into(), name: "Mac de Gui".into(), platform: "macOS".into() };
        let link = Peer::pairing_link(&me, "mac.local", "192.168.1.10", 41234, &key);
        let p = Peer::from_link(&link).unwrap();
        assert_eq!(p.name, "Mac de Gui");
        assert_eq!(p.port, Some(41234));
        assert_eq!(p.key_bytes(), key);
        // Valeurs fixes, vérifiées aussi côté Swift (SyncInteropTests)
        assert_eq!(signature(&[7u8; 32], "post", "/v1/synchro", "1765000000000", &sha256_hex(b"")),
                   signature(&[7u8; 32], "POST", "/v1/synchro", "1765000000000", "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"));
    }
}

#[cfg(test)]
mod song_index_tests {
    use super::*;
    #[test]
    fn meme_son_autre_identifiant() {
        let idx = SongIndex::new([("Go the Distance (From \"Hercules\")", "Michael Bolton", 200)]);
        assert!(idx.has("Go The Distance", "michael bolton", 202));
        assert!(!idx.has("Go The Distance", "michael bolton", 260));
        assert!(!idx.has("Zero to Hero", "Michael Bolton", 200));
        assert!(SongIndex::new([("Élégie", "Fauré", 100)]).has("elegie", "faure", 101));
    }
}
