//! Synchronisation complète entre deux ordinateurs simulés, par de vrais serveurs HTTP locaux :
//! jumelage, adresses apprises dans les deux sens, listes fusionnées, morceaux échangés, refus des inconnus.

use melodyx::merge::Backup;
use melodyx::model::*;
use melodyx::sync::*;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, Mutex};

struct Host {
    me: DeviceInfo,
    key: Mutex<Option<Vec<u8>>>,
    peers: Mutex<Vec<Peer>>,
    data: Mutex<Backup>,
    dir: PathBuf,
    tracks: Mutex<Vec<TrackInfo>>,
    port: AtomicU16,
}

impl Host {
    fn new(name: &str, platform: &str) -> Arc<Host> {
        let dir = std::env::temp_dir().join(format!("melodyx-e2e-{}", new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let h = Arc::new(Host {
            me: DeviceInfo { id: new_id(), name: name.into(), platform: platform.into() },
            key: Mutex::new(None), peers: Mutex::new(vec![]), data: Mutex::new(Backup::default()), dir,
            tracks: Mutex::new(vec![]), port: AtomicU16::new(0),
        });
        let srv = start_server(h.clone(), 0).expect("serveur");
        h.port.store(srv.port, Ordering::Relaxed);
        std::mem::forget(srv);
        h
    }
    fn add_track(&self, id: &str, title: &str, bytes: usize) {
        let name = format!("{title}.m4a");
        std::fs::write(self.dir.join(&name), vec![7u8; bytes]).unwrap();
        self.tracks.lock().unwrap().push(TrackInfo { id: id.into(), name, size: bytes as i64, title: title.into(), artist: "Artiste".into(),
            dur: 200, ext: "m4a".into(), ..Default::default() });
    }
    fn link(&self) -> String {
        let key = new_key();
        *self.key.lock().unwrap() = Some(key.clone());
        Peer::pairing_link(&self.me, "inexistant.local", "127.0.0.1", self.port.load(Ordering::Relaxed), &key)
    }
    fn peer(&self, id: &str) -> Peer { self.peers.lock().unwrap().iter().find(|p| p.id == id).cloned().expect("appareil jumelé") }
}

impl SyncHost for Host {
    fn me(&self) -> DeviceInfo { self.me.clone() }
    fn peers(&self) -> Vec<Peer> { self.peers.lock().unwrap().clone() }
    fn pairing_key(&self) -> Option<Vec<u8>> { self.key.lock().unwrap().clone() }
    fn did_pair(&self, p: Peer) {
        let mut ps = self.peers.lock().unwrap();
        ps.retain(|x| x.id != p.id);
        ps.push(p);
        *self.key.lock().unwrap() = None;
    }
    fn export(&self) -> Backup { self.data.lock().unwrap().clone() }
    fn apply(&self, m: Backup) { *self.data.lock().unwrap() = m }
    fn manifest(&self) -> Vec<TrackInfo> { self.tracks.lock().unwrap().clone() }
    fn file(&self, id: &str, _: &[String]) -> Option<PathBuf> {
        self.tracks.lock().unwrap().iter().find(|t| t.id == id).map(|t| self.dir.join(&t.name))
    }
    fn wanted(&self, theirs: &[TrackInfo]) -> Vec<TrackInfo> {
        let mine: HashSet<String> = self.tracks.lock().unwrap().iter().map(|t| t.id.clone()).collect();
        wanted("all", &mine, &Default::default(), theirs, &[], |_| true)
    }
    fn receive(&self, info: &TrackInfo, file: &Path) -> bool {
        std::fs::copy(file, self.dir.join(&info.name)).is_ok() && { self.tracks.lock().unwrap().push(info.clone()); true }
    }
    fn log(&self, _: String) {}
    fn seen(&self, id: &str, ip: Option<String>, port: Option<u16>) {
        if let Some(p) = self.peers.lock().unwrap().iter_mut().find(|p| p.id == id) {
            if ip.is_some() { p.ip = ip }
            if port.is_some() { p.port = port }
        }
    }
    fn port(&self) -> u16 { self.port.load(Ordering::Relaxed) }
}

fn playlist(id: &str, name: &str) -> Playlist {
    Playlist { id: id.into(), name: name.into(), updated: 10, entries: vec![Entry { id: format!("{id}-t"), title: "T".into(), artist: "A".into(), at: 10, ..Default::default() }], ..Default::default() }
}

#[test]
fn jumelage_et_synchro_dans_les_deux_sens() {
    let mac = Host::new("Mac", "macOS");
    let pc = Host::new("PC", "Windows");
    mac.data.lock().unwrap().playlists = vec![playlist("pl-mac", "Du Mac")];
    pc.data.lock().unwrap().playlists = vec![playlist("pl-pc", "Du PC")];
    mac.add_track("m1", "Titre Mac", 300_000);
    pc.add_track("p1", "Titre PC", 9_500_000); // > 8 Mo : reçu dans un fichier temporaire par le serveur

    // Le PC scanne le QR code du Mac
    let peer = Peer::from_link(&mac.link()).expect("lien");
    let paired = pair(&*pc, &peer).expect("jumelage");
    pc.did_pair(paired);
    assert!(mac.pairing_key().is_none(), "le code de jumelage ne sert qu'une fois");

    // Le Mac a appris l'adresse ET le port du PC pendant le jumelage : il peut l'appeler sans Bonjour
    let pc_vu = mac.peer(&pc.me.id);
    assert_eq!(pc_vu.ip.as_deref(), Some("127.0.0.1"));
    assert_eq!(pc_vu.port, Some(pc.port()));

    // Synchro lancée par le PC (le nom « .local » de l'autre n'existe pas : l'IP doit suffire)
    let r = sync(&*pc, &pc.peer(&mac.me.id), &["m4a"], &|_| {}).expect("synchro PC → Mac");
    assert_eq!((r.received, r.sent, r.failed), (1, 1, 0));

    // Synchro lancée par le Mac, avec l'adresse apprise
    let r = sync(&*mac, &mac.peer(&pc.me.id), &["m4a"], &|_| {}).expect("synchro Mac → PC");
    assert_eq!((r.received, r.sent, r.failed), (0, 0, 0), "tout est déjà échangé");

    for h in [&mac, &pc] {
        let names: HashSet<String> = h.data.lock().unwrap().playlists.iter().map(|p| p.name.clone()).collect();
        assert_eq!(names, HashSet::from(["Du Mac".to_string(), "Du PC".to_string()]), "listes fusionnées sur {}", h.me.name);
        let ids: HashSet<String> = h.tracks.lock().unwrap().iter().map(|t| t.id.clone()).collect();
        assert_eq!(ids, HashSet::from(["m1".to_string(), "p1".to_string()]), "morceaux sur {}", h.me.name);
    }
    assert_eq!(std::fs::metadata(mac.dir.join("Titre PC.m4a")).unwrap().len(), 9_500_000, "gros fichier reçu en entier");
    assert_eq!(std::fs::metadata(pc.dir.join("Titre Mac.m4a")).unwrap().len(), 300_000);
}

#[test]
fn adresse_mise_a_jour_quand_l_autre_appelle() {
    let mac = Host::new("Mac", "macOS");
    let pc = Host::new("PC", "Linux");
    let paired = pair(&*pc, &Peer::from_link(&mac.link()).unwrap()).unwrap();
    pc.did_pair(paired);
    // Le Mac a une ancienne adresse du PC
    mac.peers.lock().unwrap().iter_mut().for_each(|p| { p.ip = Some("10.9.9.9".into()); p.port = Some(1) });
    sync(&*pc, &pc.peer(&mac.me.id), &["m4a"], &|_| {}).unwrap();
    let p = mac.peer(&pc.me.id);
    assert_eq!((p.ip.as_deref(), p.port), (Some("127.0.0.1"), Some(pc.port())), "adresse corrigée à l'appel suivant");
    sync(&*mac, &p, &["m4a"], &|_| {}).expect("le Mac rappelle le PC");
}

#[test]
fn inconnu_et_mauvaise_cle_refuses() {
    let mac = Host::new("Mac", "macOS");
    let intrus = Host::new("Intrus", "Linux");
    // Faux appareil jamais jumelé, avec une clé inventée
    let mut faux = Peer::from_link(&mac.link()).unwrap();
    *mac.key.lock().unwrap() = None; // le Mac n'attend plus de jumelage
    faux.key = b64url(&new_key());
    match sync(&*intrus, &faux, &["m4a"], &|_| {}) {
        Err(SyncError::Refused(401)) => {}
        other => panic!("attendu 401, reçu {:?}", other.map(|r| (r.received, r.sent)).map_err(|e| e.to_string())),
    }
    match pair(&*intrus, &faux) {
        Err(SyncError::Refused(401)) => {}
        other => panic!("jumelage sans code accepté : {:?}", other.map(|p| p.name).map_err(|e| e.to_string())),
    }
    assert!(mac.peers().is_empty());
}

#[test]
fn appareil_injoignable() {
    let pc = Host::new("PC", "Windows");
    let mut p = Peer::from_link(&pc.link()).unwrap();
    p.ip = Some("127.0.0.1".into());
    p.port = Some(1); // personne n'écoute
    p.host = Some("inexistant.invalid".into());
    assert!(matches!(sync(&*pc, &p, &["m4a"], &|_| {}), Err(SyncError::Unreachable)));
}

/// Des envois interrompus en plein milieu (téléphone mis en veille, Wi-Fi perdu) ne doivent pas bloquer le serveur :
/// avant, 4 envois bloqués suffisaient à ce que plus rien ne réponde, jumelage compris.
#[test]
fn envois_interrompus_ne_bloquent_pas_le_jumelage() {
    use std::io::Write;
    let mac = Host::new("Mac", "macOS");
    let port = mac.port.load(Ordering::Relaxed);
    let mut bloques = vec![];
    for _ in 0..8 {
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        // En-têtes annonçant 1 Mo, puis plus rien
        s.write_all(b"PUT /v1/morceaux/x HTTP/1.1\r\nHost: x\r\nContent-Length: 1000000\r\n\r\nabc").unwrap();
        bloques.push(s);
    }
    std::thread::sleep(std::time::Duration::from_millis(300));
    let pc = Host::new("PC", "Windows");
    let (tx, rx) = std::sync::mpsc::channel();
    let link = mac.link();
    let pc2 = pc.clone();
    std::thread::spawn(move || { let _ = tx.send(pair(&*pc2, &Peer::from_link(&link).unwrap()).is_ok()); });
    let ok = rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap_or(false);
    drop(bloques);
    assert!(ok, "le jumelage n'aboutit pas quand des envois sont restés en plan");
}
