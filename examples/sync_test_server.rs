//! Serveur de synchronisation d'essai (test d'interopérabilité avec MeloKit en Swift).
//! Affiche le lien de jumelage puis attend ; dépose ce qu'il reçoit dans un dossier temporaire.
use melodyx::merge::Backup;
use melodyx::model::*;
use melodyx::sync::*;
use std::sync::{Arc, Mutex};

struct Host { key: Vec<u8>, peers: Mutex<Vec<Peer>>, data: Mutex<Backup>, dir: std::path::PathBuf, tracks: Mutex<Vec<TrackInfo>> }

impl SyncHost for Host {
    fn me(&self) -> DeviceInfo { DeviceInfo { id: "rust-test".into(), name: "Ordinateur de test".into(), platform: "macOS".into() } }
    fn peers(&self) -> Vec<Peer> { self.peers.lock().unwrap().clone() }
    fn pairing_key(&self) -> Option<Vec<u8>> { Some(self.key.clone()) }
    fn did_pair(&self, p: Peer) { println!("JUMELÉ {}", p.name); self.peers.lock().unwrap().push(p) }
    fn export(&self) -> Backup { self.data.lock().unwrap().clone() }
    fn apply(&self, m: Backup) { println!("FUSION playlists={} écoutes={}", m.playlists.len(), m.listens.len()); *self.data.lock().unwrap() = m }
    fn manifest(&self) -> Vec<TrackInfo> { self.tracks.lock().unwrap().clone() }
    fn file(&self, id: &str, _: &[String]) -> Option<std::path::PathBuf> {
        self.tracks.lock().unwrap().iter().find(|t| t.id == id).map(|t| self.dir.join(&t.name))
    }
    fn wanted(&self, theirs: &[TrackInfo]) -> Vec<TrackInfo> {
        let mine: std::collections::HashSet<String> = self.tracks.lock().unwrap().iter().map(|t| t.id.clone()).collect();
        wanted("all", &mine, &Default::default(), theirs, &[], |_| true)
    }
    fn receive(&self, info: &TrackInfo, file: &std::path::Path) -> bool {
        println!("REÇU {} ({} octets)", info.name, std::fs::metadata(file).map(|m| m.len()).unwrap_or(0));
        let _ = std::fs::copy(file, self.dir.join(&info.name));
        self.tracks.lock().unwrap().push(info.clone());
        true
    }
    fn log(&self, l: String) { println!("JOURNAL {l}") }
}

fn main() {
    let dir = std::env::temp_dir().join("melodyx-rust-test");
    let _ = std::fs::create_dir_all(&dir);
    std::fs::write(dir.join("rust.m4a"), vec![9u8; 2_000_000]).unwrap();
    let mut data = Backup::default();
    data.playlists = vec![Playlist { id: "rust-pl".into(), name: "Depuis Rust".into(), updated: 5, entries: vec![Entry { id: "rust".into(), title: "Titre Rust".into(), artist: "R".into(), at: 5, ..Default::default() }], ..Default::default() }];
    data.listens = vec![Listen { at: 1_700_000_000_000, id: "rust".into(), title: "Titre Rust".into(), artist: "R".into(), dur: 100 }];
    let host = Arc::new(Host { key: new_key(), peers: Mutex::new(vec![]), data: Mutex::new(data), dir: dir.clone(),
        tracks: Mutex::new(vec![TrackInfo { id: "rust".into(), name: "rust.m4a".into(), size: 2_000_000, title: "Titre Rust".into(), artist: "R".into(), ext: "m4a".into(), ..Default::default() }]) });
    let server = start_server(host.clone(), 0).unwrap();
    println!("LIEN {}", Peer::pairing_link(&host.me(), "localhost", "127.0.0.1", server.port, &host.key));
    std::thread::sleep(std::time::Duration::from_secs(60));
}
