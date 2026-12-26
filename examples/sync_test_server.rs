//! Serveur de synchronisation d'essai (test d'interopérabilité avec MeloKit en Swift).
//! MELO_MORCEAUX=<dossier> : propose les .m4a de ce dossier ; MELO_ATTENTE=<ms> : lenteur de chaque envoi (conversion) ;
//! MELO_DUREE=<s> : durée du serveur (60 par défaut).
//! Affiche le lien de jumelage puis attend ; dépose ce qu'il reçoit dans un dossier temporaire.
use melodyx::merge::Backup;
use melodyx::model::*;
use melodyx::sync::*;
use std::sync::{Arc, Mutex};

static ECHEC: Mutex<Option<String>> = Mutex::new(None);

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
        std::thread::sleep(std::time::Duration::from_millis(env("MELO_ATTENTE", 0)));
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
    fn fetch_for_peer(&self, songs: Vec<Song>) { println!("DEMANDÉ {} titres", songs.len()); *ECHEC.lock().unwrap() = songs.first().map(|s| s.id.clone()) }
    /// Le premier titre demandé échoue toujours.
    fn alert(&self) -> serde_json::Value {
        ECHEC.lock().unwrap().as_ref().map(|id| serde_json::json!({"echecs": [{"id": id, "raison": "vidéo indisponible"}]})).unwrap_or(serde_json::json!({}))
    }
    fn log(&self, l: String) { println!("JOURNAL {l}") }
}

fn env(n: &str, d: u64) -> u64 { std::env::var(n).ok().and_then(|v| v.parse().ok()).unwrap_or(d) }

fn main() {
    let dir = std::env::temp_dir().join("melodyx-rust-test");
    let _ = std::fs::create_dir_all(&dir);
    std::fs::write(dir.join("rust.m4a"), vec![9u8; 2_000_000]).unwrap();
    let mut data = Backup::default();
    data.playlists = vec![Playlist { id: "rust-pl".into(), name: "Depuis Rust".into(), updated: 5, entries: vec![Entry { id: "rust".into(), title: "Titre Rust".into(), artist: "R".into(), at: 5, ..Default::default() }], ..Default::default() }];
    data.listens = vec![Listen { at: 1_700_000_000_000, id: "rust".into(), title: "Titre Rust".into(), artist: "R".into(), dur: 100 }];
    let mut dir = dir;
    let mut tracks = vec![TrackInfo { id: "rust".into(), name: "rust.m4a".into(), size: 2_000_000, title: "Titre Rust".into(), artist: "R".into(), ext: "m4a".into(), ..Default::default() }];
    if let Ok(d) = std::env::var("MELO_MORCEAUX") {
        dir = d.into();
        tracks = std::fs::read_dir(&dir).unwrap().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "m4a")).enumerate().map(|(i, e)| {
            let name = e.file_name().to_string_lossy().into_owned();
            let stem = name.trim_end_matches(".m4a").to_string();
            let (artist, title) = stem.split_once(" - ").unwrap_or(("", &stem));
            TrackInfo { id: format!("essai{i:06}"), size: e.metadata().map(|m| m.len() as i64).unwrap_or(0), title: title.into(), artist: artist.into(), dur: 180, ext: "m4a".into(), name, ..Default::default() }
        }).collect();
    }
    let host = Arc::new(Host { key: new_key(), peers: Mutex::new(vec![]), data: Mutex::new(data), dir: dir.clone(),
        tracks: Mutex::new(tracks) });
    let server = start_server(host.clone(), 0).unwrap();
    println!("LIEN {}", Peer::pairing_link(&host.me(), "localhost", "127.0.0.1", server.port, &host.key));
    std::thread::sleep(std::time::Duration::from_secs(env("MELO_DUREE", 60)));
}
