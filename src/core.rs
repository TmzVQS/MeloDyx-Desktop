//! État partagé de l'appli (fenêtre + fils en arrière-plan) : bibliothèque, réglages, téléchargements,
//! synchronisation avec les autres appareils (serveur, Bonjour, synchronisation régulière).

use crate::downloads::{Downloads, Format};
use crate::library::Library;
use crate::merge::Backup;
use crate::model::*;
use crate::sync::{self, Peer, SyncHost};
use crate::tools::Tools;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub device_id: String,
    pub device_name: String,
    pub music_dir: Option<PathBuf>,
    pub format: Format,
    pub parallel: usize,
    pub crossfade: f32,
    pub normalize: bool,
    pub autoplay: bool,
    pub lyrics: bool,
    pub eq_on: bool,
    pub eq_preset: String,
    pub eq_custom: [f32; 10],
    pub bass: f32,
    pub speed: f32,
    pub theme: String,
    pub sync_enabled: bool,
    /// internet, wifi, both
    pub source: String,
    /// playlists, all, none
    pub scope: String,
    pub port: u16,
    pub peers: Vec<Peer>,
    pub auto_backup: bool,
    pub last_backup: i64,
    /// Dépose aussi la sauvegarde du jour dans DomoTech (même ordinateur), pour ses statistiques.
    pub domotech: bool,
    pub start_tab: String,
    pub pins: Vec<String>,
    /// Volume (0 à 1) et coupure du son.
    pub volume: f32,
    pub muted: bool,
    /// Sortie audio ("" = celle du système).
    pub output: String,
    /// Pré-amplification avant l'égaliseur (dB).
    pub preamp: f32,
    /// Balance gauche/droite (-1 à 1).
    pub balance: f32,
    pub mono: bool,
    /// Saut avant/arrière avec les flèches (secondes).
    pub seek_step: u32,
    /// Reprendre la lecture au lancement.
    pub play_on_start: bool,
    /// Couleur d'accent (rouge, rose, orange, vert, bleu, indigo, violet, graphite).
    pub accent: String,
    /// Taille de l'interface (100 % = 1.0).
    pub zoom: f32,
    /// Touches multimédia du clavier et commandes du système (centre de contrôle, barre des tâches, MPRIS).
    pub media_keys: bool,
    /// Le morceau en cours apparaît dans le titre de la fenêtre.
    pub title_now_playing: bool,
    /// Navigateur où YouTube a été vérifié : yt-dlp y lit les cookies YouTube (« brave », « chrome », « firefox », « safari »…).
    pub cookies_browser: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            device_id: new_id(), device_name: crate::core::computer_name(), music_dir: None, format: Format::M4A, parallel: 3,
            crossfade: 0.0, normalize: true, autoplay: true, lyrics: true, eq_on: false, eq_preset: "FLAT".into(), eq_custom: [0.0; 10],
            bass: 0.0, speed: 1.0, theme: "system".into(), sync_enabled: true, source: "both".into(), scope: "all".into(), port: 47410,
            peers: vec![], auto_backup: true, last_backup: 0, domotech: true, start_tab: "songs".into(), pins: vec![],
            volume: 0.8, muted: false, output: String::new(), preamp: 0.0, balance: 0.0, mono: false, seek_step: 10, play_on_start: false,
            accent: "rouge".into(), zoom: 1.0, media_keys: true, title_now_playing: true, cookies_browser: String::new(),
        }
    }
}

/// Dossier « ecoute » : titres écoutés sans être dans la bibliothèque (lecture automatique, recherche). Ce n'est
/// qu'un cache (jamais synchronisé) : on garde ce qui a servi dans la semaine, et au plus `max_bytes` (les plus récents).
pub fn clean_listen_cache(dir: &std::path::Path, max_age_s: u64, max_bytes: u64) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let now = std::time::SystemTime::now();
    let mut files: Vec<(std::path::PathBuf, std::time::SystemTime, u64)> = rd.flatten().filter_map(|e| {
        let m = e.metadata().ok()?;
        if !m.is_file() { return None }
        Some((e.path(), m.modified().or_else(|_| m.accessed()).ok()?, m.len()))
    }).collect();
    files.sort_by(|a, b| b.1.cmp(&a.1));
    let mut total = 0u64;
    for (p, t, len) in files {
        let old = now.duration_since(t).map(|d| d.as_secs() > max_age_s).unwrap_or(false);
        total += len;
        if old || total > max_bytes { let _ = std::fs::remove_file(p); }
    }
}

pub fn computer_name() -> String {
    let h = gethostname::gethostname().to_string_lossy().split('.').next().unwrap_or("").to_string();
    if h.is_empty() { "Ordinateur".into() } else { h }
}

pub fn platform() -> &'static str {
    if cfg!(target_os = "macos") { "macOS" } else if cfg!(windows) { "Windows" } else { "Linux" }
}

pub fn eq_gains(preset: &str, custom: &[f32; 10]) -> [f32; 10] {
    match preset {
        "BASS" => [6., 5., 4., 2., 0., 0., 0., 0., 0., 0.],
        "VOCAL" => [-2., -2., -1., 1., 3., 4., 3., 1., 0., -1.],
        "ROCK" => [4., 3., 2., 0., -1., -1., 1., 2., 3., 3.],
        "ELECTRO" => [5., 4., 1., 0., -2., 0., 1., 2., 4., 5.],
        "POP" => [-1., 0., 2., 3., 4., 3., 1., 0., -1., -1.],
        "JAZZ" => [3., 2., 1., 2., -1., -1., 0., 1., 2., 3.],
        "CLASSICAL" => [4., 3., 2., 1., 0., 0., 0., 1., 2., 3.],
        "CUSTOM" => *custom,
        _ => [0.0; 10],
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum PeerState { Idle, Syncing(String), Ok(i64), Failed(String) }

pub struct Core {
    pub data_dir: PathBuf,
    pub lib: Mutex<Library>,
    pub settings: Mutex<Settings>,
    pub downloads: Arc<Downloads>,
    pub tools: Tools,
    pub tools_status: Mutex<String>,
    pub pairing_key: Mutex<Option<Vec<u8>>>,
    /// Dernier appareil jumelé : confirmation qui reste affichée dans « Mes appareils » (le message bref passait inaperçu).
    pub just_paired: Mutex<Option<String>>,
    pub peer_states: Mutex<std::collections::HashMap<String, PeerState>>,
    pub log: Mutex<Vec<String>>,
    pub toast: Mutex<Option<(String, std::time::Instant)>>,
    pub port: Mutex<u16>,
    pub ctx: Mutex<Option<eframe::egui::Context>>,
    pub syncing: Mutex<bool>,
    /// Appareils vus par Bonjour (identifiant → adresse, port), jumelés ou pas encore.
    pub discovered: Mutex<std::collections::HashMap<String, (Option<String>, u16)>>,
    receiving: Mutex<()>,
    busy_peers: Mutex<std::collections::HashSet<String>>,
    settings_path: PathBuf,
    /// Mise à jour de l'appli : disponible, en cours, ou erreur.
    pub maj: Mutex<crate::maj::Etat>,
    /// Version de yt-dlp affichée : (date du fichier lue, version, lecture en cours).
    ytdlp_version: Mutex<(Option<std::time::SystemTime>, String, bool)>,
    /// Page « Santé ».
    pub health: crate::sante::Health,
}

impl Core {
    pub fn open() -> Arc<Core> {
        let dirs = directories::ProjectDirs::from("io.github", "tmzvqs", "MeloDyx");
        let data_dir = dirs.as_ref().map(|d| d.data_dir().to_path_buf()).unwrap_or_else(|| PathBuf::from(".melodyx"));
        let _ = std::fs::create_dir_all(&data_dir);
        let settings_path = data_dir.join("reglages.json");
        let saved = std::fs::read(&settings_path).ok();
        let read: Option<Settings> = saved.as_ref().and_then(|d| serde_json::from_slice(d).ok());
        // Réglages illisibles : gardés à côté, ils contiennent les jumelages
        if saved.is_some() && read.is_none() { let _ = std::fs::copy(&settings_path, settings_path.with_extension("json.abime")); }
        let mut settings = read.unwrap_or_default();
        let music = settings.music_dir.clone().unwrap_or_else(default_music_dir);
        settings.music_dir = Some(music.clone());
        crate::library::clean_hidden(&music);
        let lib = Library::open(data_dir.join("donnees"), music);
        let health = crate::sante::Health::open(&data_dir);
        let core = Arc::new(Core {
            health,
            tools: Tools::new(data_dir.join("outils")), lib: Mutex::new(lib), settings: Mutex::new(settings), downloads: Downloads::new(),
            tools_status: Mutex::new(String::new()), pairing_key: Mutex::new(None), just_paired: Mutex::new(None), peer_states: Mutex::new(Default::default()),
            log: Mutex::new(vec![]), toast: Mutex::new(None), port: Mutex::new(0), ctx: Mutex::new(None), syncing: Mutex::new(false),
            discovered: Mutex::new(Default::default()), receiving: Mutex::new(()), busy_peers: Mutex::new(Default::default()), data_dir, settings_path,
            maj: Mutex::new(Default::default()), ytdlp_version: Mutex::new((None, String::new(), false)),
        });
        core.save_settings();
        let ecoute = core.data_dir.join("ecoute");
        std::thread::spawn(move || clean_listen_cache(&ecoute, 7 * 24 * 3600, 500 << 20));
        core
    }

    pub fn save_settings(&self) {
        // Un seul enregistrement à la fois (la synchronisation enregistre aussi), pris avant la copie : sinon une version plus
        // ancienne pouvait être écrite en dernier, sans le jumelage tout juste fait
        static ONE: Mutex<()> = Mutex::new(());
        let _one = ONE.lock().unwrap();
        let s = self.settings.lock().unwrap().clone();
        if let Ok(d) = serde_json::to_vec_pretty(&s) { write_file(&self.settings_path, &d); }
    }

    /// Version de yt-dlp pour l'affichage, sans jamais bloquer la fenêtre : lancer yt-dlp prend une demi-seconde,
    /// elle est donc lue en arrière-plan, puis gardée tant que le fichier ne change pas (mise à jour quotidienne).
    pub fn ytdlp_version(self: &Arc<Self>) -> String {
        let modified = std::fs::metadata(self.tools.ytdlp()).and_then(|m| m.modified()).ok();
        let mut cache = self.ytdlp_version.lock().unwrap();
        if modified.is_none() || (cache.0 == modified) || cache.2 { return cache.1.clone() }
        cache.2 = true;
        let c = self.clone();
        std::thread::spawn(move || {
            let v = c.tools.version();
            *c.ytdlp_version.lock().unwrap() = (modified, v, false);
            c.repaint();
        });
        cache.1.clone()
    }

    /// Problème de téléchargement que les téléphones jumelés affichent en notification (GET /v1/alertes).
    /// Le problème général, et les titres que cet ordinateur n'arrive pas à télécharger (« echecs »).
    pub fn alert(&self) -> serde_json::Value {
        let mut a = self.problem();
        // « Ne plus demander » : le téléphone qui attend ce titre doit savoir qu'il ne viendra pas
        let refus = self.health.refused().into_iter().map(|s| (s.id, "Mis de côté sur l'ordinateur (« Ne plus demander »)".to_string()));
        let echecs: Vec<_> = self.downloads.failed().into_iter().chain(refus).take(200).map(|(id, raison)| serde_json::json!({ "id": id, "raison": raison })).collect();
        if !echecs.is_empty() { a["echecs"] = echecs.into() }
        a
    }

    fn problem(&self) -> serde_json::Value {
        let waiting = self.downloads.snapshot().len();
        let name = self.settings.lock().unwrap().device_name.clone();
        if let Some(b) = self.downloads.blocked() {
            return serde_json::json!({
                "code": "robot", "depuis": b.since, "enFile": waiting,
                "message": format!("YouTube bloque les téléchargements de {name} (« confirmer que tu n'es pas un robot »). {waiting} titre(s) en attente : ouvre MéloDyx sur l'ordinateur, page Téléchargements, et touche « Valider ». Nouvel essai automatique toutes les 30 min."),
            })
        }
        let tools = self.tools_status.lock().unwrap().clone();
        if tools.starts_with("Outils de téléchargement :") {
            return serde_json::json!({ "code": "outils", "depuis": 0, "enFile": waiting, "message": format!("{name} ne peut pas télécharger. {tools}") })
        }
        serde_json::json!({})
    }

    pub fn say(&self, text: impl Into<String>) {
        *self.toast.lock().unwrap() = Some((text.into(), std::time::Instant::now()));
        self.repaint();
    }

    pub fn repaint(&self) {
        if let Some(c) = self.ctx.lock().unwrap().as_ref() { c.request_repaint() }
    }

    pub fn note(&self, line: String) {
        let t = chrono::Local::now().format("%d/%m %H:%M");
        let mut l = self.log.lock().unwrap();
        l.insert(0, format!("{t}  {line}"));
        l.truncate(100);
    }

    pub fn me(&self) -> DeviceInfo {
        let s = self.settings.lock().unwrap();
        DeviceInfo { id: s.device_id.clone(), name: s.device_name.clone(), platform: platform().into() }
    }

    // ───────────── Démarrage des services ─────────────

    pub fn start(self: &Arc<Core>) {
        // Outils de téléchargement (et mise à jour quotidienne de yt-dlp)
        let c = self.clone();
        std::thread::spawn(move || loop {
            let r = c.tools.ensure(&|m| { *c.tools_status.lock().unwrap() = m; c.repaint() });
            let ok = r.is_ok();
            // Vérification anti-robot tout juste installée pendant un blocage : un essai tout de suite
            if c.tools.pot_ready() && let Some(b) = c.downloads.blocked.lock().unwrap().as_mut() { b.next_try = now_ms() }
            *c.tools_status.lock().unwrap() = match r { Ok(()) => String::new(), Err(e) => format!("Outils de téléchargement : {e}") };
            c.repaint();
            // Nouvel essai dans 5 minutes en cas d'échec (pas de réseau…), sinon vérification de yt-dlp toutes les 6 heures
            std::thread::sleep(Duration::from_secs(if ok { 6 * 3600 } else { 300 }));
        });
        // Fichiers déposés à la main dans le dossier de musique
        let c = self.clone();
        std::thread::spawn(move || loop {
            // Dossier lu sans bloquer la bibliothèque : un disque externe endormi met plusieurs secondes à répondre
            let (dir, known, v) = { let l = c.lib.lock().unwrap(); (l.music_dir.clone(), l.known_names(), l.version) };
            let list = crate::library::list_folder(&dir, &known, 5);
            let n = {
                let mut l = c.lib.lock().unwrap();
                // Bibliothèque modifiée entre-temps : la liste est périmée, relue au calme
                match list { Some(x) if l.version == v && l.music_dir == dir => l.apply_listing(x), Some(_) => l.scan(), None => 0 }
            };
            if n > 0 { c.say(format!("{n} morceau(x) ajouté(s) depuis le dossier")) }
            std::thread::sleep(Duration::from_secs(60));
        });
        // Téléchargements
        *self.downloads.cookies_browser.lock().unwrap() = self.settings.lock().unwrap().cookies_browser.clone();
        let c = self.clone();
        std::thread::spawn(move || loop {
            let parallel = c.settings.lock().unwrap().parallel.clamp(1, 6);
            // Disque de la musique débranché : la file attend, au lieu de tout télécharger pour rien
            let folder = c.lib.lock().unwrap().music_dir.is_dir();
            if c.tools.ready() && folder && let Some(song) = c.downloads.take_next(parallel) {
                let c2 = c.clone();
                std::thread::spawn(move || {
                    let (format, music) = { let s = c2.settings.lock().unwrap(); (s.format, s.music_dir.clone().unwrap_or_else(default_music_dir)) };
                    let work = c2.data_dir.join("telechargements");
                    // Un plantage ne doit pas laisser la file bloquée pour toujours
                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| c2.downloads.fetch(&c2.tools, &song, format, &music, &work)))
                        .unwrap_or_else(|_| Err("erreur interne".into()));
                    let r = r.and_then(|(t, tmp)| {
                        // Un seul morceau rangé à la fois, avec ceux que les téléphones envoient
                        let _one = c2.receiving.lock().unwrap();
                        let mut lib = c2.lib.lock().unwrap();
                        // Copie neuve d'un fichier abîmé (page Santé) : elle prend sa place
                        if lib.has(&song.id) && c2.health.replace.lock().unwrap().contains(&song.id) {
                            lib.replace_file(&song.id, &t, &tmp).map_err(|e| format!("Fichier abîmé non remplacé : {e}"))?;
                            c2.health.replace.lock().unwrap().remove(&song.id);
                            Downloads::note_done(&c2.done_file(), &song.id, now_ms());
                            return Ok(())
                        }
                        let new = lib.store(t.clone(), &tmp).map_err(|e| format!("Fichier non enregistré : {e}"))?;
                        if new { lib.relink_local_copies(&song.id) }
                        // Le même son est déjà là sous un autre lien : la playlist pointe dessus, sinon le titre resterait
                        // « manquant » et serait retéléchargé puis jeté chaque jour
                        else if !lib.has(&song.id) && let Some(id) = lib.same_as(&t) { lib.relink(&song.id, &id) }
                        Downloads::note_done(&c2.done_file(), &song.id, now_ms());
                        Ok(())
                    });
                    match r {
                        Ok(()) => {
                            c2.downloads.finished(&song.id, Ok(()));
                            // Demandé par un téléphone : il l'aura tout de suite, sans attendre la synchro des 5 minutes
                            if demandes().lock().unwrap().remove(&song.id) { c2.sync_soon() }
                        }
                        Err(e) => {
                            c2.note(format!("Échec « {} » ({}) : {e}", song.title, song.id));
                            c2.downloads.finished(&song.id, Err(e));
                            // Cookies illisibles : plus utilisés, même après un redémarrage
                            if c2.downloads.cookie_error.lock().unwrap().is_some() && c2.downloads.cookies_browser.lock().unwrap().is_empty()
                                && !c2.settings.lock().unwrap().cookies_browser.is_empty() {
                                c2.settings.lock().unwrap().cookies_browser.clear();
                                c2.save_settings();
                            }
                        }
                    }
                    c2.repaint();
                });
                continue;
            }
            std::thread::sleep(Duration::from_millis(700));
        });
        // Serveur de synchronisation + Bonjour
        let host: Arc<dyn SyncHost> = Arc::new(HostRef(self.clone()));
        let wanted_port = self.settings.lock().unwrap().port;
        match sync::start_server(host, wanted_port) {
            Ok(srv) => {
                *self.port.lock().unwrap() = srv.port;
                std::mem::forget(srv);
                self.advertise();
            }
            Err(e) => self.note(format!("Serveur de synchronisation : {e}")),
        }
        // Mise à jour de l'appli : vérifiée au démarrage puis toutes les 6 heures
        crate::maj::menage();
        let c = self.clone();
        std::thread::spawn(move || loop {
            if matches!(*c.maj.lock().unwrap(), crate::maj::Etat::Rien | crate::maj::Etat::Dispo(_)) {
                if let Ok(Some(o)) = crate::maj::verifier() { *c.maj.lock().unwrap() = crate::maj::Etat::Dispo(o); c.repaint(); }
            }
            std::thread::sleep(Duration::from_secs(6 * 3600));
        });
        self.start_health();
        // Synchronisation régulière (toutes les 5 minutes) et sauvegarde du jour
        let c = self.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(20));
            c.sync_all();
            c.auto_backup_if_due();
            c.refresh_sources();
            std::thread::sleep(Duration::from_secs(280));
        });
    }

    fn advertise(self: &Arc<Core>) {
        let Ok(mdns) = mdns_sd::ServiceDaemon::new() else { return };
        let me = self.me();
        let port = *self.port.lock().unwrap();
        let host = format!("{}.local.", gethostname::gethostname().to_string_lossy().replace(".local", ""));
        let ip = local_ip_address::local_ip().map(|i| i.to_string()).unwrap_or_default();
        let props = [("id", me.id.as_str()), ("pf", me.platform.as_str()), ("v", "1")];
        if let Ok(info) = mdns_sd::ServiceInfo::new(sync::SERVICE, &me.name, &host, ip.as_str(), port, &props[..]) {
            let _ = mdns.register(info.enable_addr_auto());
        }
        // Recherche des appareils jumelés (leur adresse peut changer)
        if let Ok(rx) = mdns.browse(sync::SERVICE) {
            let c = self.clone();
            std::thread::spawn(move || {
                while let Ok(ev) = rx.recv() {
                    if let mdns_sd::ServiceEvent::ServiceResolved(info) = ev {
                        let Some(id) = info.get_property_val_str("id").map(String::from) else { continue };
                        let ip = info.get_addresses_v4().iter().next().map(|a| a.to_string());
                        c.discovered.lock().unwrap().insert(id.clone(), (ip.clone(), info.get_port()));
                        if ip.is_none() { continue }
                        let mut changed = false;
                        {
                            let mut s = c.settings.lock().unwrap();
                            if let Some(p) = s.peers.iter_mut().find(|p| p.id == id) && (p.ip != ip || p.port != Some(info.get_port())) {
                                p.ip = ip; p.port = Some(info.get_port()); changed = true;
                            }
                        }
                        if changed { c.save_settings(); let c2 = c.clone(); std::thread::spawn(move || c2.sync_all()); }
                    }
                }
            });
        }
        std::mem::forget(mdns);
    }

    // ───────────── Jumelage et synchronisation ─────────────

    pub fn begin_pairing(&self) -> Option<String> {
        let key = sync::new_key();
        let ip = local_ip_address::local_ip().ok()?.to_string();
        let port = *self.port.lock().unwrap();
        if port == 0 { return None }
        let link = Peer::pairing_link(&self.me(), &format!("{}.local", computer_name()), &ip, port, &key);
        *self.pairing_key.lock().unwrap() = Some(key);
        *self.just_paired.lock().unwrap() = None;
        Some(link)
    }

    pub fn end_pairing(&self) { *self.pairing_key.lock().unwrap() = None }

    pub fn pair_with_link(self: &Arc<Core>, link: &str) -> Result<Peer, String> {
        let p = Peer::from_link(link).ok_or("Ce n'est pas un lien de jumelage MeloDyx.")?;
        let host = HostRef(self.clone());
        let paired = sync::pair(&host, &p).map_err(|e| e.to_string())?;
        let c = self.clone();
        let pp = paired.clone();
        std::thread::spawn(move || c.sync_with(&pp));
        Ok(paired)
    }

    /// Échange des morceaux avec un appareil : lui envoyer les miens, recevoir les siens.
    pub fn set_peer_exchange(&self, id: &str, send: bool, receive: bool) {
        if let Some(p) = self.settings.lock().unwrap().peers.iter_mut().find(|p| p.id == id) { p.send = send; p.receive = receive }
        self.save_settings();
    }

    pub fn forget_peer(&self, id: &str) {
        self.settings.lock().unwrap().peers.retain(|p| p.id != id);
        self.health.forget_device(id);
        self.save_settings();
    }

    /// Empreinte de ce que cet ordinateur a à échanger (listes, historique, morceaux).
    fn empreinte(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        // Sans l'heure de l'export : elle changeait à chaque fois, et tout était échangé toutes les 5 minutes pour rien
        serde_json::to_string(&Backup { created: 0, ..self.export() }.to_json()).unwrap_or_default().hash(&mut h);
        for t in &self.lib.lock().unwrap().tracks { t.file_name.hash(&mut h) }
        h.finish()
    }

    /// Synchronisation dans quelques secondes (regroupe les morceaux téléchargés à la suite) ; attend la fin
    /// d'un échange en cours plutôt que de l'abandonner.
    pub fn sync_soon(self: &Arc<Core>) {
        static PREVU: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if PREVU.swap(true, std::sync::atomic::Ordering::SeqCst) { return }
        let c = self.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(10));
            while *c.syncing.lock().unwrap() { std::thread::sleep(Duration::from_secs(5)) }
            PREVU.store(false, std::sync::atomic::Ordering::SeqCst);
            // Échange forcé, même si rien n'a changé ici (le téléphone attend ces morceaux)
            empreintes().lock().unwrap().clear();
            c.sync_all();
        });
    }

    /// Synchronisation régulière. Rien n'est échangé avec un appareil quand rien n'a changé ici depuis le dernier
    /// échange réussi (ses propres changements, il les envoie lui-même), sauf une fois par heure par sécurité :
    /// le téléphone n'est plus réveillé toutes les 5 minutes pour rien.
    pub fn sync_all(self: &Arc<Core>) {
        if !self.settings.lock().unwrap().sync_enabled { return }
        {
            let mut s = self.syncing.lock().unwrap();
            if *s { return }
            *s = true;
        }
        // Remis à la fin quoi qu'il arrive : une erreur au milieu arrêtait la synchronisation jusqu'au redémarrage
        struct Fin<'a>(&'a Core);
        impl Drop for Fin<'_> { fn drop(&mut self) { *self.0.syncing.lock().unwrap() = false } }
        let _fin = Fin(self);
        let e = self.empreinte();
        let peers = self.settings.lock().unwrap().peers.clone();
        for p in peers {
            let inchange = empreintes().lock().unwrap().get(&p.id) == Some(&e)
                && now_ms() - p.last_sync.unwrap_or(0) < 60 * 60_000;
            if !inchange { self.sync_with(&p) }
        }
    }

    pub fn sync_with(self: &Arc<Core>, p: &Peer) {
        // Une seule synchronisation à la fois avec un même appareil (bouton pendant la synchro automatique)
        if !self.busy_peers.lock().unwrap().insert(p.id.clone()) { return }
        struct Done<'a>(&'a Core, String);
        impl Drop for Done<'_> { fn drop(&mut self) { self.0.busy_peers.lock().unwrap().remove(&self.1); } }
        let _done = Done(self, p.id.clone());
        // Dernière adresse connue (elle a pu changer depuis que la liste a été lue)
        let p = &self.settings.lock().unwrap().peers.iter().find(|x| x.id == p.id).cloned().unwrap_or_else(|| p.clone());
        if p.bases().is_empty() {
            self.peer_states.lock().unwrap().insert(p.id.clone(), PeerState::Failed(format!(
                "Adresse de {} encore inconnue : lance une synchronisation depuis {} (même Wi-Fi), l'ordinateur la retiendra", p.name, p.name)));
            self.repaint();
            return;
        }
        self.peer_states.lock().unwrap().insert(p.id.clone(), PeerState::Syncing("Connexion…".into()));
        self.repaint();
        let host = HostRef(self.clone());
        let c = self.clone();
        let id = p.id.clone();
        let progress = move |m: String| { c.peer_states.lock().unwrap().insert(id.clone(), PeerState::Syncing(m)); c.repaint(); };
        let before = self.empreinte();
        let started = now_ms();
        let r = sync::sync(&host, p, &["m4a", "mp4", "aac", "mp3", "opus", "ogg", "webm", "flac", "wav"], &progress);
        let state = match r {
            Ok(rep) => {
                if rep.received > 0 { self.say(format!("{} morceau(x) reçu(s) de {}", rep.received, p.name)) }
                let mut s = self.settings.lock().unwrap();
                if let Some(x) = s.peers.iter_mut().find(|x| x.id == p.id) { x.last_sync = Some(now_ms()) }
                drop(s);
                self.save_settings();
                // Quelque chose a changé ici pendant l'échange (reçu de l'appareil, ou titre ajouté à cet instant, qui n'est
                // pas parti) : pas marqué « à jour », un dernier échange suit. Avant, cet ajout attendait jusqu'à une heure
                let e = self.empreinte();
                if e == before { empreintes().lock().unwrap().insert(p.id.clone(), e); } else { empreintes().lock().unwrap().remove(&p.id); }
                // Ce qui manque encore dans les playlists à télécharger : par internet si c'est permis
                if self.settings.lock().unwrap().source != "wifi" { self.download_missing_from_playlists(); }
                PeerState::Ok(now_ms())
            }
            Err(e) => {
                // Appareil simplement absent : rien à noter. Coupé en plein échange, ou refusé : dans le journal
                if !matches!(e, sync::SyncError::Unreachable) { self.health.failed(&p.id, &p.name, &e.to_string(), now_ms()) }
                else if self.health.moved_since(&p.id, started) { self.health.failed(&p.id, &p.name, "Connexion coupée en route, la suite au prochain échange", now_ms()) }
                PeerState::Failed(e.to_string())
            }
        };
        self.health.flush();
        self.refresh_health_soon();
        self.peer_states.lock().unwrap().insert(p.id.clone(), state);
        self.repaint();
    }

    pub fn download_missing_from_playlists(&self) -> usize {
        let (songs, have) = {
            let lib = self.lib.lock().unwrap();
            let have = lib.ids();
            let mut seen = HashSet::new();
            let songs: Vec<Song> = lib.playlists.iter().filter(|p| p.auto_download && !p.is_smart())
                .flat_map(|p| p.entries.iter()).filter(|e| !e.is_local() && seen.insert(e.id.clone()))
                .map(|e| e.song()).collect();
            // Déjà là sous un autre identifiant (reçu d'un autre appareil) : pas de second téléchargement
            (lib.missing(&songs), have)
        };
        self.downloads.enqueue(self.without_runaways(songs), None, &have)
    }

    pub(crate) fn done_file(&self) -> PathBuf { self.data_dir.join("telecharges-24h.json") }

    /// Demandes automatiques : sans ceux mis dans « Ne plus demander », ni les titres déjà téléchargés 2 fois en 24 h (voir [`Downloads::runaway`]).
    fn without_runaways(&self, mut songs: Vec<Song>) -> Vec<Song> {
        let (file, now) = (self.done_file(), now_ms());
        songs.retain(|s| !self.health.is_refused(&s.id));
        songs.retain(|s| {
            let stop = Downloads::runaway(&file, &s.id, now);
            static SAID: Mutex<Option<HashSet<String>>> = Mutex::new(None);
            if stop && SAID.lock().unwrap().get_or_insert_default().insert(s.id.clone()) { self.note(format!("« {} » déjà téléchargé 2 fois aujourd'hui : pas redemandé tout seul", s.title)) }
            !stop
        });
        songs
    }

    pub fn enqueue(&self, songs: Vec<Song>) -> usize { self.enqueue_for(songs, None) }

    /// Titres à télécharger (pour cette playlist) ; ceux déjà là, même sous un autre identifiant, sont laissés de côté.
    pub fn enqueue_for(&self, songs: Vec<Song>, playlist: Option<String>) -> usize {
        self.health.allow(&songs.iter().map(|s| s.id.clone()).collect());
        let (songs, have) = { let lib = self.lib.lock().unwrap(); (lib.missing_any(&songs), lib.ids()) };
        let n = self.downloads.enqueue(songs, playlist, &have);
        self.repaint();
        n
    }

    /// Playlists « Synchronisée avec la source » : les nouveaux titres arrivent (toutes les 12 h).
    pub fn refresh_sources(&self) {
        use crate::services;
        if self.downloads.blocked().is_some() { return }
        // Au plus un essai par heure et par playlist, même raté
        static TRIED: Mutex<Option<HashMap<String, i64>>> = Mutex::new(None);
        let due: Vec<Playlist> = {
            let mut tried = TRIED.lock().unwrap();
            let tried = tried.get_or_insert_default();
            let now = now_ms();
            let v: Vec<Playlist> = self.lib.lock().unwrap().playlists.iter()
                .filter(|p| p.auto_sync && p.can_sync() && !p.is_smart() && now - p.last_sync > 12 * 3_600_000 && now - tried.get(&p.id).copied().unwrap_or(0) > 3_600_000).cloned().collect();
            for p in &v { tried.insert(p.id.clone(), now); }
            v
        };
        // Titres de la source déjà cherchés sur YouTube : trouvés (plus jamais), ou introuvables (de nouveau après 7 jours)
        let file = self.data_dir.join("sources-cherchees.json");
        let mut seen: HashMap<String, i64> = std::fs::read(&file).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default();
        for p in due {
            let mut whole = true;
            let mut looked = vec![];
            let songs: Vec<Song> = if let Some(id) = p.source.strip_prefix("yt:") {
                match crate::youtube::playlist(id) { Ok(x) => x.songs, Err(_) => continue }
            } else if services::source_of(&p.source).is_some() {
                let Ok(i) = services::from_link(&p.source) else { continue };
                // Ni ceux déjà là, ni ceux retirés à la main (ils reviendraient sous une autre vidéo)
                let known: HashSet<String> = p.entries.iter().chain(&p.removed_entries).map(|e| title_key(&e.title)).collect();
                let mut out = vec![];
                for s in i.songs.iter().filter(|s| !known.contains(&title_key(&s.title))) {
                    let key = format!("{}|{}|{}", p.id, title_key(&s.title), norm(&s.artist));
                    if seen.get(&key).is_some_and(|t| now_ms() - t < 7 * 86_400_000) { continue }
                    match services::best_match(s) {
                        Ok(Some(x)) => { out.push(x); looked.push((key, i64::MAX / 2)) }
                        Ok(None) => looked.push((key, now_ms())),
                        // YouTube ne répond plus : inutile d'insister, le reste au prochain essai
                        Err(_) => { whole = false; break }
                    }
                }
                out
            } else { continue };
            let fresh = {
                let mut lib = self.lib.lock().unwrap();
                // Supprimée ou désynchronisée pendant la lecture de la source : elle serait recréée
                if !lib.playlists.iter().any(|x| x.id == p.id && x.source == p.source && x.auto_sync) { continue }
                // Titre arrivé d'un autre appareil pendant la recherche : pas ajouté sous une seconde vidéo
                let songs: Vec<Song> = if p.source.starts_with("yt:") { songs } else {
                    let now: HashSet<String> = lib.playlist(&p.id).into_iter().flat_map(|q| q.entries.iter().chain(&q.removed_entries)).map(|e| title_key(&e.title)).collect();
                    songs.into_iter().filter(|s| !now.contains(&title_key(&s.title))).collect()
                };
                // Même sans rien de nouveau : la date de vérification est notée, sinon la source était relue toutes les 5 minutes
                let (_, n) = lib.save_source(&p.name, &p.source, &songs, None, true);
                if !whole && let Some(q) = lib.playlists.iter_mut().find(|x| x.id == p.id) { q.last_sync = p.last_sync }
                match lib.playlist(&p.id) {
                    Some(q) if n > 0 && q.auto_download => q.entries[q.entries.len() - n..].iter().map(|e| e.song()).collect::<Vec<_>>(),
                    _ => vec![],
                }
            };
            if !looked.is_empty() {
                seen.extend(looked);
                if let Ok(d) = serde_json::to_vec(&seen) { write_file(&file, &d); }
            }
            if !fresh.is_empty() { self.enqueue_for(self.without_runaways(fresh), Some(p.id.clone())); }
        }
    }

    // ───────────── Sauvegardes ─────────────

    pub fn backup_dir(&self) -> PathBuf {
        let d = self.data_dir.join("Sauvegardes");
        let _ = std::fs::create_dir_all(&d);
        d
    }

    pub fn export(&self) -> Backup {
        let me = self.me();
        let format = format!("{:?}", self.settings.lock().unwrap().format);
        self.lib.lock().unwrap().export(Some(me), serde_json::json!({ "format": format }))
    }

    /// Sauvegarde du jour (les 7 dernières gardées), et copie pour DomoTech sur ce même ordinateur.
    pub fn auto_backup_if_due(&self) {
        let (on, last, domotech) = { let s = self.settings.lock().unwrap(); (s.auto_backup, s.last_backup, s.domotech) };
        if !on || now_ms() - last < 6 * 3_600_000 { return }
        let date = chrono::Local::now().format("%Y-%m-%d").to_string();
        let name = format!("MeloDyx-Ordinateur-{date}.json");
        let Ok(data) = serde_json::to_vec(&self.export().to_json()) else { return };
        let dir = self.backup_dir();
        let _ = std::fs::write(dir.join(&name), &data);
        let mut old: Vec<PathBuf> = std::fs::read_dir(&dir).map(|r| r.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect()).unwrap_or_default();
        old.sort();
        while old.len() > 7 { let _ = std::fs::remove_file(old.remove(0)); }
        if domotech && let Some(inbox) = domotech_inbox() {
            let _ = std::fs::write(inbox.join(&name), &data);
        }
        self.settings.lock().unwrap().last_backup = now_ms();
        self.save_settings();
    }
}

/// Dossier « À ranger » de DomoTech sur cet ordinateur (s'il est installé).
pub fn domotech_inbox() -> Option<PathBuf> {
    let home = directories::UserDirs::new()?.home_dir().to_path_buf();
    let root = home.join("Entrepôt MacDroid");
    root.is_dir().then(|| { let d = root.join("À ranger"); let _ = std::fs::create_dir_all(&d); d })
}

pub fn default_music_dir() -> PathBuf {
    directories::UserDirs::new().and_then(|d| d.audio_dir().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| directories::UserDirs::new().map(|d| d.home_dir().join("Music")).unwrap_or_else(|| PathBuf::from(".")))
        .join("MeloDyx")
}

/// Ce que la synchronisation demande à l'appli.
pub struct HostRef(pub Arc<Core>);

impl SyncHost for HostRef {
    fn me(&self) -> DeviceInfo { self.0.me() }
    fn peers(&self) -> Vec<Peer> { self.0.settings.lock().unwrap().peers.clone() }
    fn pairing_key(&self) -> Option<Vec<u8>> { self.0.pairing_key.lock().unwrap().clone() }
    fn did_pair(&self, mut peer: Peer) {
        {
            let mut s = self.0.settings.lock().unwrap();
            if let Some(old) = s.peers.iter().find(|p| p.id == peer.id) {
                peer.last_sync = old.last_sync;
                peer.send = old.send;
                peer.receive = old.receive;
                if peer.ip.is_none() { peer.ip = old.ip.clone() }
                if peer.port.is_none() { peer.port = old.port }
            }
            // Déjà vu par Bonjour avant le jumelage : son adresse est connue
            if let Some((ip, port)) = self.0.discovered.lock().unwrap().get(&peer.id).cloned() {
                if peer.ip.is_none() { peer.ip = ip }
                if peer.port.is_none() { peer.port = Some(port) }
            }
            s.peers.retain(|p| p.id != peer.id);
            s.peers.push(peer.clone());
        }
        *self.0.pairing_key.lock().unwrap() = None;
        self.0.save_settings();
        *self.0.just_paired.lock().unwrap() = Some(peer.name.clone());
        self.0.say(format!("Jumelé avec {}", peer.name));
    }
    fn export(&self) -> Backup { self.0.export() }
    fn apply(&self, merged: Backup) {
        // Réuni avec l'état du moment (il a pu changer pendant l'échange), sans tenir la bibliothèque pendant le calcul
        for _ in 0..3 {
            let (v, mine) = { let l = self.0.lib.lock().unwrap(); (l.version, l.export(None, serde_json::Value::Null)) };
            let m = Backup::merged(&mine, &merged);
            let mut l = self.0.lib.lock().unwrap();
            if l.version == v { l.commit(&m); drop(l); self.0.repaint(); return }
        }
        self.0.lib.lock().unwrap().apply(&merged);
        self.0.repaint()
    }
    fn manifest(&self) -> Vec<TrackInfo> { self.0.lib.lock().unwrap().tracks.iter().map(TrackInfo::of).collect() }
    fn file(&self, id: &str, accept: &[String]) -> Option<PathBuf> {
        let (path, ext) = {
            let lib = self.0.lib.lock().unwrap();
            let t = lib.track(id)?;
            (lib.path_of(t), t.ext())
        };
        if accept.is_empty() || accept.iter().any(|a| a == &ext) { return Some(path) }
        // L'autre ne lit pas ce format (iPhone et Opus) : conversion en M4A, gardée en cache
        if accept.iter().any(|a| a == "m4a") {
            // « v2 » : les copies d'avant n'avaient ni titre ni artiste (tags d'Opus non recopiés) : on les oublie
            let _ = std::fs::remove_dir_all(self.0.data_dir.join("conversions"));
            let cache = self.0.data_dir.join("conversions-v2");
            let _ = std::fs::create_dir_all(&cache);
            // Taille du fichier dans le nom : un morceau remplacé ne ressort pas l'ancienne copie
            let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            let stem: String = path.file_stem()?.to_string_lossy().chars().take(50).collect();
            let out = cache.join(format!("{stem} {size}.m4a"));
            if out.exists() { return Some(out) }
            if self.0.tools.convert_to_m4a(&path, &out) {
                // Copies gardées le temps d'être envoyées (un iPhone peut les reprendre plus tard) : les 60 plus récentes
                let mut files: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(&cache).into_iter().flatten().flatten()
                    .map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "m4a"))
                    .filter_map(|p| Some((std::fs::metadata(&p).ok()?.modified().ok()?, p))).collect();
                files.sort_by(|a, b| b.0.cmp(&a.0));
                for (_, p) in files.into_iter().skip(60) { if p != out { let _ = std::fs::remove_file(p); } }
                return Some(out)
            }
        }
        None
    }
    fn wanted(&self, theirs: &[TrackInfo]) -> Vec<TrackInfo> {
        let (scope, source) = { let s = self.0.settings.lock().unwrap(); (s.scope.clone(), s.source.clone()) };
        if source == "internet" { return vec![] }
        let mut lib = self.0.lib.lock().unwrap();
        // Mes fichiers sans lien YouTube que l'autre connaît : reliés, pas reçus une seconde fois
        lib.adopt(theirs);
        let songs = lib.song_index(&HashSet::new());
        // Pas ce qu'on a supprimé (ici ou ailleurs) depuis que l'autre appareil l'a
        let dead = lib.deleted_index();
        let theirs: Vec<TrackInfo> = theirs.iter().filter(|t| !dead.covers(&t.id, &t.title, &t.artist, t.dur, t.added)
            // Retiré comme doublon, mais l'autre copie n'est plus là non plus : on le reprend
            || (dead.only_as_copy(&t.id, &t.title, &t.artist, t.dur, t.added) && !songs.has_info(t))).cloned().collect();
        sync::wanted(&scope, &lib.ids(), &songs, &theirs, &lib.playlists, |_| true)
    }
    fn receive(&self, info: &TrackInfo, file: &std::path::Path) -> bool {
        // Un seul morceau reçu à la fois : pas deux copies du même son, ni deux fichiers au même nom
        let _one = self.0.receiving.lock().unwrap();
        let music_dir = {
            let lib = self.0.lib.lock().unwrap();
            // Déjà là, aussi sous un autre identifiant (même fichier, ou même titre, artiste et durée) : pas de copie
            if lib.has(&info.id) || lib.song_index(&HashSet::new()).has_info(info) { return true }
            lib.music_dir.clone()
        };
        // Copie et mesure du volume sans bloquer la bibliothèque (l'interface la lit à chaque image), sous un nom caché : la
        // vérification du dossier l'ajouterait sinon comme un nouveau morceau
        let ext = if info.ext.is_empty() { "m4a".to_string() } else { safe_ext(&info.ext) };
        let tmp = crate::library::hidden_name(&music_dir, &ext);
        let size = std::fs::copy(file, &tmp).ok().map(|n| n as i64);
        let Some(size) = size.filter(|n| *n > 0) else { let _ = std::fs::remove_file(&tmp); return false };
        // Le nom vient de l'autre appareil : jamais de dossier ni de caractère interdit
        let mut t = info.local_track(&safe_file_name(&info.name, &info.id, &info.ext), size);
        if t.duration_sec == 0 { t.duration_sec = crate::library::read_tags(&tmp).duration_sec }
        if let Some(l) = self.0.tools.loudness(&tmp) { t.gain_db = Some((-14.0 - l).clamp(-12.0, 9.0)) }
        if self.0.lib.lock().unwrap().store(t, &tmp).is_err() { return false }
        self.0.downloads.cancel(&info.id);
        self.0.repaint();
        true
    }
    fn fetch_for_peer(&self, songs: Vec<Song>) {
        let total = songs.len();
        // Demandé exprès par le téléphone : même un titre supprimé récemment (remis à la main là-bas)
        let songs = self.0.lib.lock().unwrap().missing_any(&songs);
        // Déjà tous ici : à envoyer tout de suite
        if songs.len() < total { self.0.sync_soon() }
        demandes().lock().unwrap().extend(songs.iter().map(|s| s.id.clone()));
        self.0.downloads.retry_requested(&songs.iter().map(|s| s.id.clone()).collect::<Vec<_>>(), now_ms());
        self.0.enqueue(self.0.without_runaways(songs));
    }
    fn log(&self, line: String) { self.0.note(line) }
    fn moved(&self, peer: &str, m: sync::Moved) {
        let name = self.0.settings.lock().unwrap().peers.iter().find(|p| p.id == peer).map(|p| p.name.clone()).unwrap_or_else(|| "Un appareil".into());
        let title = |id: &str| self.0.lib.lock().unwrap().display_of(id).map(|t| t.title).unwrap_or_else(|| id.to_string());
        let (h, now) = (&self.0.health, now_ms());
        match m {
            sync::Moved::Received(t) => h.received(peer, &name, t, now),
            sync::Moved::Sent(id) => h.sent(peer, &name, id, &title(id), now),
            sync::Moved::NotReceived(t, why) => h.refuse(peer, &name, t, why, now),
            sync::Moved::NotSent(id, why) => h.refuse(peer, &name, &title(id), why, now),
        }
    }
    fn compared(&self, peer: &str, theirs: &[TrackInfo], wants: Option<&HashSet<String>>, at: i64) { self.0.health.compared(peer, theirs, wants, at) }
    fn alert(&self) -> serde_json::Value { self.0.alert() }
    fn port(&self) -> u16 { *self.0.port.lock().unwrap() }
    fn seen(&self, id: &str, ip: Option<String>, port: Option<u16>) {
        let changed = {
            let mut s = self.0.settings.lock().unwrap();
            let Some(p) = s.peers.iter_mut().find(|p| p.id == id) else { return };
            let port = port.or(p.port).or_else(|| sync::is_apple_mobile(&p.platform).then_some(sync::IPHONE_PORT));
            let ip = ip.or(p.ip.clone());
            let changed = p.ip != ip || p.port != port;
            p.ip = ip; p.port = port;
            changed
        };
        if changed { self.0.save_settings() }
    }
    fn received_from(&self, id: &str) {
        self.0.peer_states.lock().unwrap().insert(id.to_string(), PeerState::Ok(now_ms()));
        if let Some(p) = self.0.settings.lock().unwrap().peers.iter_mut().find(|p| p.id == id) { p.last_sync = Some(now_ms()) }
        self.0.save_settings();
        self.0.repaint();
    }
}

/// Morceaux téléchargés à la demande d'un téléphone (voir `fetch_for_peer`).
fn demandes() -> &'static Mutex<std::collections::HashSet<String>> {
    static D: std::sync::OnceLock<Mutex<std::collections::HashSet<String>>> = std::sync::OnceLock::new();
    D.get_or_init(Default::default)
}

/// Empreinte au dernier échange réussi, par appareil (voir [`Core::sync_all`]).
fn empreintes() -> &'static Mutex<std::collections::HashMap<String, u64>> {
    static E: std::sync::OnceLock<Mutex<std::collections::HashMap<String, u64>>> = std::sync::OnceLock::new();
    E.get_or_init(Default::default)
}
