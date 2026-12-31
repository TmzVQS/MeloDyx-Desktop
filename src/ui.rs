//! La fenêtre de MeloDyx pour ordinateur (egui).

use crate::core::{self, Core, PeerState};
use crate::model::*;
use crate::player::{Player, Repeat};
use crate::services;
use crate::youtube::{self, Item, Kind, Page as OnlinePage};
use eframe::egui::{self, Color32, RichText, Ui};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use crate::theme::{self, accent, ic};

#[path = "now.rs"]
mod now;

#[derive(Clone, PartialEq, Debug)]
pub enum Page {
    /// Page « En lecture » : grande pochette et commandes à gauche ; à suivre, paroles ou similaires à droite.
    NowPlaying,
    Home, Search, Songs, Albums, Artists, Playlists, Playlist(String), Album(String), Artist(String), OnlinePlaylist(String),
    Browse(String, Option<String>, String), LocalAlbum(String), LocalArtist(String), Downloads, Devices, Settings, Recap, Trash, Duplicates, Health,
}

/// Résultats chargés en arrière-plan.
#[derive(Default)]
struct Cache {
    pages: HashMap<String, Result<Arc<OnlinePage>, String>>,
    search: HashMap<String, Result<(Vec<Item>, Option<String>), String>>,
    suggestions: Vec<String>,
    lyrics: HashMap<String, Option<services::Lyrics>>,
    streams: HashMap<String, Result<PathBuf, String>>,
}

pub struct App {
    /// Bandeau de mise à jour masqué jusqu'au prochain lancement.
    maj_plus_tard: bool,
    core: Arc<Core>,
    player: Player,
    page: Page,
    history: Vec<Page>,
    cache: Arc<Mutex<Cache>>,
    loading: HashSet<String>,
    /// Titres en ligne demandés d'avance (le suivant de la file) et dernier élément de la file préparé.
    ahead: HashSet<String>,
    ahead_key: u64,
    /// Élément de la file dont on attend le fichier (0 = aucun), et titres en échec d'affilée.
    waiting_key: u64,
    waiting_index: usize,
    fails: u32,
    /// Radio demandée : elle démarre (ou complète la file derrière son premier titre) dès que la liste arrive.
    radio: Option<Radio>,
    /// Vidéo d'un lien collé, dont on attend le titre et l'artiste.
    open_video: Option<String>,
    covers: crate::covers::Covers,
    /// Onglet de la page « En lecture » : 0 à suivre, 1 paroles, 2 similaires.
    now_tab: usize,
    /// Couleur moyenne de la pochette en cours (fond de la page « En lecture »).
    now_color: Option<Color32>,
    /// Suppression à confirmer.
    confirm: Option<Confirm>,
    /// Dernière ligne choisie (⇧ clic choisit jusqu'à elle).
    anchor: Option<String>,
    /// Suggestions : demandées quand la frappe s'arrête un instant, seule la dernière demande compte.
    sugg_due: Option<std::time::Instant>,
    sugg_seq: Arc<std::sync::atomic::AtomicU64>,
    query: String,
    submitted: String,
    filter: youtube::Filter,
    lib_filter: String,
    side: Side,
    pending_load: Option<(usize, bool, f64)>,
    pairing: Option<String>,
    pair_input: String,
    import_link: String,
    import_text: String,
    import_name: String,
    new_name: String,
    rename: Option<(String, String)>,
    rename_focused: bool,
    recap_period: usize,
    recap_cache: Option<((u64, usize, i64), services::Recap)>,
    dups: Option<Vec<Vec<crate::model::LocalTrack>>>,
    /// Copies en trop, comptées à part pour la barre latérale (version de la bibliothèque comptée, nombre).
    /// Dernier recalcul demandé par la page « Santé ».
    health_at: Option<std::time::Instant>,
    dup_count: Arc<std::sync::Mutex<(u64, usize)>>,
    dup_busy: Arc<std::sync::atomic::AtomicBool>,
    status: String,
    selected: HashSet<String>,
    edit: Option<(String, TrackEdit)>,
    media: crate::media::Media,
    /// Tri de la liste des morceaux : colonne et sens.
    sort: (SortBy, bool),
    settings_tab: usize,
    /// Vidéo choisie pour la vérification YouTube (lien ou identifiant), vide = celle refusée.
    robot_video: String,
    /// Navigateur choisi dans l'encadré de vérification (vide = celui des réglages).
    robot_browser: String,
    show_shortcuts: bool,
    outputs: Vec<String>,
    /// Liste des sorties audio en cours de lecture (en arrière-plan : elle peut prendre une seconde).
    outputs_rx: Option<std::sync::mpsc::Receiver<Vec<String>>>,
    outputs_loaded: bool,
    title_shown: String,
    focus_search: bool,
    settings_dirty: bool,
    maj_check: Arc<Mutex<String>>,
    views: LibViews,
    /// Zone du contenu (à droite de la barre latérale), pour centrer le mini-lecteur flottant.
    content_rect: egui::Rect,
    /// Artiste choisi dans la liste de la page Artistes.
    artist_sel: Option<String>,
    /// Paroles : (morceau, ligne vers laquelle on a défilé) et moment où l'utilisateur a fait défiler lui-même.
    lyrics_follow: (String, Option<usize>),
    lyrics_user_at: Option<std::time::Instant>,
}

/// Image d'une vignette ou d'un en-tête.
enum Art { Song(Song), Url(String), Icon(&'static str), Name(String) }

/// Options d'un tableau de morceaux.
#[derive(Default, Clone)]
struct Table { album: bool, sortable: bool, numbers: bool, reorder: bool, playlist: Option<String>, compact: bool }

#[derive(Clone, Copy, PartialEq, Debug)]
enum SortBy { Added, Title, Artist, Album, Duration, Plays }

#[derive(PartialEq)]
enum Side { None, Queue, Lyrics }

/// Listes de la bibliothèque prêtes à afficher, refaites seulement quand la bibliothèque (son numéro de version),
/// le filtre ou le tri changent : recalculées à chaque image, elles faisaient ramer toute la fenêtre.
#[derive(Default)]
struct LibViews {
    songs: Option<((u64, String, SortBy, bool), Arc<(Vec<LocalTrack>, Vec<Song>)>)>,
    /// Albums : morceaux dans l'ordre du disque, sous-titre (artiste · année).
    albums: Option<((u64, String), Arc<Vec<(Vec<LocalTrack>, String)>>)>,
    artists: Option<((u64, String), Arc<Vec<(String, Vec<LocalTrack>)>>)>,
    /// Accueil : écoutés récemment, plus écoutés, derniers ajouts, playlists épinglées.
    home: Option<((u64, Vec<String>), Arc<HomeLists>)>,
    /// Page Playlists : par dossier, chaque playlist avec ses titres.
    playlists: Option<(u64, Arc<Vec<(String, Vec<(Playlist, Vec<Song>)>)>>)>,
    /// Une playlist : la playlist, ses titres, ceux qui manquent sur l'ordinateur.
    playlist: Option<((u64, String), Arc<(Playlist, Vec<Song>, Vec<Song>)>)>,
    /// Page d'un album ou d'un artiste de la bibliothèque.
    group: Option<((u64, Option<String>, Option<String>), Arc<(Vec<LocalTrack>, Vec<Song>)>)>,
    /// Page d'un artiste en ligne : ses morceaux déjà sur l'ordinateur.
    mine: Option<((u64, String), Arc<Vec<Song>>)>,
    /// Page d'un album en ligne : ses titres absents de l'ordinateur.
    missing: Option<((u64, String), Arc<Vec<Song>>)>,
    /// Nombre d'écoutes par morceau (colonne « Lectures »).
    plays: Option<(u64, Arc<HashMap<String, usize>>)>,
    /// Playlists de la barre latérale : id, nom, intelligente, favoris, premier titre (pour la pochette).
    sidebar: Option<(u64, Arc<SidebarLists>)>,
    /// Les playlists intelligentes dépendent aussi de la date : listes refaites au moins toutes les 30 s.
    since: Option<std::time::Instant>,
}

type SidebarLists = Vec<(String, String, bool, bool, Option<Song>)>;
type HomeLists = (Vec<Song>, Vec<Song>, Vec<Song>, Vec<(String, String, Vec<Song>)>);

struct Radio { key: String, video: Option<String>, list: Option<String>, first: Option<Song> }

struct Confirm { title: String, text: String, button: &'static str, act: Act }
enum Act { Delete(HashSet<String>), EmptyTrash, ClearHistory, ClearHour, KeepBest }

/// Message de yt-dlp (en anglais, technique) dit simplement.
pub fn friendly(e: &str) -> String {
    let l = e.to_lowercase();
    let has = |w: &[&str]| w.iter().any(|x| l.contains(x));
    if crate::downloads::is_bot_check(e) { "YouTube demande une vérification (page Téléchargements)".into() }
    else if crate::downloads::is_age_restricted(e) { "Titre soumis à une limite d'âge".into() }
    else if has(&["private video"]) { "Vidéo privée".into() }
    else if has(&["not available", "unavailable", "removed", "terminated"]) { "Titre indisponible sur YouTube".into() }
    else if has(&["getaddrinfo", "resolve", "timed out", "network", "connection", "nodename"]) { "Pas de connexion à YouTube".into() }
    else { e.trim_start_matches("[youtube] ").to_string() }
}

/// Formats que le lecteur ne sait pas ouvrir, décodés d'abord en WAV.
fn needs_wav(p: &std::path::Path) -> bool {
    p.extension().is_some_and(|e| ["opus", "ogg", "webm"].contains(&e.to_string_lossy().to_lowercase().as_str()))
}

/// Pochette prête, ou un simple aplat le temps qu'elle arrive (avant : un grand cercle tournait à la place de chacune).
fn paint_cover(ui: &Ui, rect: egui::Rect, c: crate::covers::Cover, rounding: f32) -> Option<Color32> {
    let r = egui::CornerRadius::same(rounding.min(250.0) as u8);
    match c {
        crate::covers::Cover::Ready(id, color) => { egui::Image::new((id, rect.size())).corner_radius(r).paint_at(ui, rect); Some(color) }
        _ => { ui.painter().rect_filled(rect, r, theme::weak(ui).gamma_multiply(0.14)); None }
    }
}

impl App {
    pub fn new(cc: &eframe::CreationContext, core: Arc<Core>) -> App {
        egui_extras::install_image_loaders(&cc.egui_ctx);
        *core.ctx.lock().unwrap() = Some(cc.egui_ctx.clone());
        theme::install(&cc.egui_ctx);
        let output = core.settings.lock().unwrap().output.clone();
        let mut player = Player::with_output(core.data_dir.join("file.json"), &output);
        {
            let s = core.settings.lock().unwrap();
            player.crossfade = s.crossfade;
            player.set_speed(s.speed);
            player.volume = s.volume;
            player.muted = s.muted;
            theme::set_accent(&cc.egui_ctx, &s.accent);
            theme::set_mode(&cc.egui_ctx, &s.theme);
            cc.egui_ctx.set_zoom_factor(s.zoom.clamp(0.8, 1.5));
            let mut fx = player.effects.lock().unwrap();
            fx.eq_on = s.eq_on;
            fx.gains = core::eq_gains(&s.eq_preset, &s.eq_custom);
            fx.bass = s.bass;
            fx.preamp = s.preamp;
            fx.balance = s.balance;
            fx.mono = s.mono;
            fx.version += 1;
        }
        let (start, play_on_start) = { let s = core.settings.lock().unwrap(); (match s.start_tab.as_str() { "home" => Page::Home, "search" => Page::Search, "playlists" => Page::Playlists, "albums" => Page::Albums, _ => Page::Songs }, s.play_on_start) };
        let mut app = App {
            maj_plus_tard: false,
            core, player, page: start, history: vec![], cache: Default::default(), loading: HashSet::new(), ahead: HashSet::new(), ahead_key: 0, waiting_key: 0, waiting_index: 0, fails: 0, radio: None, open_video: None,
            covers: crate::covers::Covers::new(&cc.egui_ctx), now_tab: 0, now_color: None, confirm: None, anchor: None, sugg_due: None, sugg_seq: Default::default(), query: String::new(),
            submitted: String::new(), filter: youtube::Filter::Songs, lib_filter: String::new(), side: Side::None, pending_load: None,
            pairing: None, pair_input: String::new(), import_link: String::new(), import_text: String::new(), import_name: String::new(),
            new_name: String::new(), rename: None, rename_focused: false, recap_period: 1, recap_cache: None, dups: None, health_at: None, dup_count: Default::default(), dup_busy: Default::default(), status: String::new(), selected: HashSet::new(), edit: None,
            media: Default::default(), sort: (SortBy::Added, false), settings_tab: 0, robot_video: String::new(), robot_browser: String::new(), show_shortcuts: false, outputs: vec![], outputs_rx: None, outputs_loaded: false, title_shown: String::new(),
            focus_search: false, settings_dirty: false, maj_check: Default::default(), views: Default::default(), content_rect: egui::Rect::NOTHING, artist_sel: None, lyrics_follow: (String::new(), None), lyrics_user_at: None,
        };
        if app.player.current().is_some() { app.pending_load = Some((app.player.index, play_on_start, app.player.restore_position())) }
        app
    }

    /// Au lancement : l'accueil de YouTube Music est demandé tout de suite, il est prêt quand on ouvre la page.
    pub fn warm_up(&mut self) { let _ = self.fetch_page("home", || youtube::page("FEmusic_home", None)); }

    fn go(&mut self, p: Page) {
        if self.page != p {
            // Pages en échec (pas de réseau au lancement…) oubliées : elles sont redemandées en y revenant
            let loading = &mut self.loading;
            self.cache.lock().unwrap().pages.retain(|k, r| { if r.is_err() { loading.remove(k); } r.is_ok() });
            self.selected.clear();
            self.history.push(std::mem::replace(&mut self.page, p));
        }
    }

    // ───────────── Chargements en arrière-plan ─────────────

    fn fetch_page(&mut self, key: &str, f: impl FnOnce() -> anyhow::Result<OnlinePage> + Send + 'static) -> Option<Result<Arc<OnlinePage>, String>> {
        if let Some(r) = self.cache.lock().unwrap().pages.get(key) { return Some(r.clone()) }
        if self.loading.insert(key.to_string()) {
            let (cache, core, key) = (self.cache.clone(), self.core.clone(), key.to_string());
            std::thread::spawn(move || {
                let r = f().map(Arc::new).map_err(|e| e.to_string());
                cache.lock().unwrap().pages.insert(key, r);
                core.repaint();
            });
        }
        None
    }

    // ───────────── Lecture ─────────────

    fn play(&mut self, songs: Vec<Song>, start: usize, shuffled: bool) {
        if songs.is_empty() { return }
        self.player.set_queue(songs, start, shuffled);
        self.radio = None;
        self.waiting_key = 0;
        self.pending_load = Some((self.player.index, true, 0.0));
    }

    /// Fichier à lire : sur l'ordinateur, sinon téléchargé en cache par yt-dlp.
    fn resolve(&mut self, song: &Song) -> Option<Result<PathBuf, String>> {
        let local = { let lib = self.core.lib.lock().unwrap(); lib.find_song(song).map(|t| lib.path_of(t)) };
        if let Some(p) = local && p.exists() { return Some(Ok(p)) }
        let Some(id) = song.youtube_id().map(String::from) else { return Some(Err("Fichier introuvable".into())) };
        {
            let mut c = self.cache.lock().unwrap();
            match c.streams.get(&id) {
                Some(Ok(p)) => return Some(Ok(p.clone())),
                // Échec : montré une fois, puis oublié pour que le prochain essai relance vraiment
                // (échec d'une préparation à l'avance : personne n'attendait, on relance sans rien montrer)
                Some(Err(_)) if self.ahead.remove(&id) => { c.streams.remove(&id); self.loading.remove(&format!("stream:{id}")); }
                Some(Err(_)) => { let r = c.streams.remove(&id); self.loading.remove(&format!("stream:{id}")); return r }
                None => {}
            }
        }
        if self.loading.insert(format!("stream:{id}")) {
            let (cache, core) = (self.cache.clone(), self.core.clone());
            std::thread::spawn(move || {
                let dir = core.data_dir.join("ecoute");
                let _ = std::fs::create_dir_all(&dir);
                let out = dir.join(format!("{id}.m4a"));
                let fetch = || -> Result<PathBuf, String> {
                    let t0 = std::time::Instant::now();
                    let mut child = crate::tools::command(core.tools.ytdlp())
                        .arg(format!("https://music.youtube.com/watch?v={id}")).args(["--no-playlist", "-f", "bestaudio[ext=m4a]/bestaudio", "-x", "--audio-format", "m4a", "--newline", "--no-progress"])
                        .arg("--ffmpeg-location").arg(&core.tools.dir).arg("--js-runtimes").arg(format!("deno:{}", core.tools.deno().display())).args(core.tools.pot_args())
                        .args(core.downloads.cookie_args()).arg("-v")
                        .arg("-o").arg(dir.join(format!("{id}.partiel.%(ext)s")))
                        .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped())
                        .spawn().map_err(|e| e.to_string())?;
                    // Journal : chaque étape avec son heure depuis le clic, pour voir où passe le temps
                    let log = std::sync::Mutex::new((String::new(), None::<String>));
                    let note = |l: String| {
                        let mut g = log.lock().unwrap();
                        g.0.push_str(&format!("{:6.2}  {l}\n", t0.elapsed().as_secs_f32()));
                        if l.contains("ERROR") { g.1 = Some(l.replace("ERROR: ", "")) }
                    };
                    let (so, se) = (child.stdout.take(), child.stderr.take());
                    std::thread::scope(|s| {
                        s.spawn(|| so.into_iter().flat_map(crate::downloads::lossy_lines).for_each(&note));
                        se.into_iter().flat_map(crate::downloads::lossy_lines).for_each(&note);
                    });
                    // Mis à son nom seulement une fois complet : coupé en route, il passait pour prêt et s'arrêtait au milieu
                    let ok = child.wait().is_ok_and(|s| s.success());
                    let part = dir.join(format!("{id}.partiel.m4a"));
                    if ok { let _ = std::fs::rename(&part, &out); } else { let _ = std::fs::remove_file(&part); }
                    note(format!("[MeloDyx] prêt en {:.1} s", t0.elapsed().as_secs_f32()));
                    let (text, err) = log.into_inner().unwrap();
                    let _ = std::fs::write(core.data_dir.join("telechargements").join("journal-ecoute.txt"), text);
                    if out.exists() { Ok(out.clone()) } else { Err(err.unwrap_or("Lecture impossible".into())) }
                };
                let r = if out.exists() { Ok(out.clone()) } else if !core.tools.ready() { Err("Outils de téléchargement en cours d'installation…".to_string()) } else {
                    match fetch() {
                        // Cookies du navigateur illisibles : abandonnés (réglage compris), nouvel essai sans eux
                        Err(e) if crate::downloads::is_cookie_error(&e) => {
                            core.downloads.drop_cookies(e);
                            core.settings.lock().unwrap().cookies_browser.clear();
                            core.save_settings();
                            fetch()
                        }
                        r => r,
                    }
                };
                cache.lock().unwrap().streams.insert(id, r);
                core.repaint();
            });
        }
        None
    }

    /// Copie WAV d'un fichier Opus (faite une fois, en arrière-plan) ; None tant qu'elle n'est pas prête.
    fn decoded(&mut self, src: &std::path::Path) -> Option<Result<PathBuf, String>> {
        use sha2::Digest;
        let dir = self.core.data_dir.join("ecoute");
        let tag = hex::encode(&sha2::Sha256::digest(format!("{}|{}", src.display(), std::fs::metadata(src).map(|m| m.len()).unwrap_or(0)).as_bytes())[..8]);
        let wav = dir.join(format!("{tag}.wav"));
        let key = format!("wav:{tag}");
        if let Some(r) = self.cache.lock().unwrap().streams.get(&key) {
            if r.is_err() || wav.exists() { return Some(r.clone()) }
        }
        if wav.exists() { return Some(Ok(wav)) }
        if self.loading.insert(key.clone()) {
            let (cache, core, src) = (self.cache.clone(), self.core.clone(), src.to_path_buf());
            std::thread::spawn(move || {
                let _ = std::fs::create_dir_all(&dir);
                let r = if !core.tools.ffmpeg().exists() { Err("FFmpeg en cours d'installation, réessaie dans un instant".to_string()) }
                    else if core.tools.decode_to_wav(&src, &wav) { Ok(wav.clone()) } else { Err("Lecture impossible (fichier illisible)".to_string()) };
                // Les copies WAV sont grosses (≈ 50 Mo) : seules les 8 plus récentes sont gardées
                let mut wavs: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(&dir).into_iter().flatten().flatten()
                    .map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "wav"))
                    .filter_map(|p| Some((std::fs::metadata(&p).ok()?.modified().ok()?, p))).collect();
                wavs.sort_by(|a, b| b.0.cmp(&a.0));
                for (_, p) in wavs.into_iter().skip(8) { if p != wav { let _ = std::fs::remove_file(p); } }
                cache.lock().unwrap().streams.insert(key.clone(), r);
                core.repaint();
            });
        }
        None
    }

    /// Pendant la lecture, prépare le titre suivant de la file (téléchargement ou décodage) : il s'enchaîne sans attente.
    fn prepare_next(&mut self) {
        if !self.player.playing || self.pending_load.is_some() { return }
        let Some((key, song)) = self.player.up_next().first().map(|q| (q.key, q.song.clone())) else { return };
        if self.ahead_key == key { return }
        // YouTube demande une vérification, ou outils pas encore installés : pas de demande que personne n'attend
        if self.core.downloads.blocked().is_some() || !self.core.tools.ready() { return }
        self.ahead_key = key;
        match self.resolve(&song) {
            None => if let Some(id) = song.youtube_id() { self.ahead.insert(id.to_string()); },
            Some(Ok(p)) => if needs_wav(&p) { let _ = self.decoded(&p); },
            Some(Err(_)) => {}
        }
    }

    fn drive_player(&mut self) {
        self.prepare_next();
        self.drive_radio();
        // Fin naturelle (ou début du fondu) : l'ancien morceau finit de jouer pendant que le suivant se prépare
        let natural = self.player.tick();
        if let Some(i) = natural { self.pending_load = Some((i, true, 0.0)) }
        if let Some(s) = self.player.listen_to_record.take() { self.core.lib.lock().unwrap().record_listen(&s) }
        if self.player.ended && self.core.settings.lock().unwrap().autoplay {
            self.player.ended = false;
            if let Some(last) = self.player.queue.last().map(|q| q.song.clone()) && let Some(id) = last.youtube_id().map(String::from) {
                let key = format!("radio:{id}");
                if let Some(Ok(p)) = self.fetch_page(&key, move || Ok(OnlinePage { songs: youtube::next(Some(&id), None)?.0, ..Default::default() })) {
                    let recent: HashSet<String> = self.player.queue.iter().map(|q| q.song.id.clone()).collect();
                    let fresh: Vec<Song> = p.songs.iter().filter(|s| !recent.contains(&s.id)).take(10).cloned().collect();
                    if !fresh.is_empty() { self.player.add_to_queue(fresh, true); self.pending_load = Some((self.player.index + 1, true, 0.0)) }
                } else { self.player.ended = true }
            }
        }
        if let Some((mut i, autoplay, at)) = self.pending_load.clone() {
            // File modifiée pendant qu'on attend ce titre (un autre retiré ou déplacé avant lui) : on suit le titre, pas sa place
            if self.player.loading && self.waiting_key != 0 && i == self.waiting_index && self.player.current().is_some_and(|q| q.key == self.waiting_key) { i = self.player.index }
            self.waiting_index = i;
            self.pending_load = Some((i, autoplay, at));
            let Some((key, song)) = self.player.queue.get(i).map(|q| (q.key, q.song.clone())) else { self.pending_load = None; self.player.loading = false; return };
            self.player.index = i;
            match self.resolve(&song) {
                None => self.wait_for(key, at, autoplay, natural.is_some()),
                Some(Ok(path)) => {
                    // Opus/Ogg/WebM : le lecteur ne sait pas les ouvrir, décodés en WAV en arrière-plan (sans figer la fenêtre)
                    let path = if needs_wav(&path) {
                        match self.decoded(&path) {
                            None => { self.wait_for(key, at, autoplay, natural.is_some()); return }
                            Some(Err(e)) => { self.load_failed(e, autoplay); return }
                            Some(Ok(wav)) => wav,
                        }
                    } else { path };
                    self.pending_load = None;
                    self.waiting_key = 0;
                    let gain = if self.core.settings.lock().unwrap().normalize { self.core.lib.lock().unwrap().find_song(&song).and_then(|t| t.gain_db).unwrap_or(0.0) } else { 0.0 };
                    self.player.load(i, &path, gain, at, autoplay);
                    match self.player.error.clone() {
                        Some(e) if !self.player.no_output() => {
                            // Copie d'écoute abîmée : effacée, sinon ce titre ne se lirait plus jamais
                            if path.starts_with(self.core.data_dir.join("ecoute")) {
                                let _ = std::fs::remove_file(&path);
                                self.cache.lock().unwrap().streams.retain(|_, r| r.as_ref().is_ok_and(|p| *p != path));
                                self.loading.retain(|k| !k.starts_with("stream:") && !k.starts_with("wav:"));
                            }
                            self.load_failed(e, autoplay)
                        }
                        _ => self.fails = 0,
                    }
                }
                Some(Err(e)) => self.load_failed(e, autoplay),
            }
        }
    }

    fn wait_for(&mut self, key: u64, at: f64, autoplay: bool, natural: bool) {
        if self.waiting_key != key { self.waiting_key = key; self.player.wait_for(at, autoplay, !natural) }
    }

    /// Titre impossible à lire : on le dit et on passe au suivant, mais on s'arrête après trois échecs de suite (réseau
    /// coupé) ou si YouTube bloque l'ordinateur : avant, toute la file défilait pour rien.
    fn load_failed(&mut self, e: String, autoplay: bool) {
        self.pending_load = None;
        self.waiting_key = 0;
        self.player.stop();
        self.player.loading = false;
        self.fails += 1;
        let msg = friendly(&e);
        let next = self.player.index + 1;
        if autoplay && self.fails < 3 && next < self.player.queue.len() && self.player.repeat != Repeat::One && !crate::downloads::is_bot_check(&e) {
            let title = self.player.current().map(|c| c.song.title.clone()).unwrap_or_default();
            self.core.say(format!("« {title} » passé : {msg}"));
            self.pending_load = Some((next, true, 0.0));
        } else {
            self.fails = 0;
            self.player.error = Some(msg);
        }
    }

    /// Radio d'un titre (`first` joue tout de suite, le reste suit) ou d'un artiste (`list`).
    fn start_radio(&mut self, first: Option<Song>, video: Option<String>, list: Option<String>) {
        let key = format!("radio:{}", video.clone().or(list.clone()).unwrap_or_default());
        match &first { Some(s) => self.play(vec![s.clone()], 0, false), None => self.core.say("La radio démarre…") }
        self.radio = Some(Radio { key, video, list, first });
    }

    fn drive_radio(&mut self) {
        // Lien vers une vidéo : ses infos d'abord (avant, le titre se lisait sans nom, et entrait ainsi dans l'historique)
        if let Some(id) = self.open_video.clone() {
            let v = id.clone();
            match self.fetch_page(&format!("video:{id}"), move || Ok(OnlinePage { songs: youtube::next(Some(&v), None)?.0, ..Default::default() })) {
                None => {}
                Some(r) => {
                    self.open_video = None;
                    match r.as_ref().ok().and_then(|p| p.songs.iter().find(|s| s.id == id)) {
                        Some(s) => self.play(vec![s.clone()], 0, false),
                        None => {
                            self.cache.lock().unwrap().pages.remove(&format!("video:{id}"));
                            self.loading.remove(&format!("video:{id}"));
                            self.core.say("Titre introuvable")
                        }
                    }
                }
            }
        }
        let Some(r) = self.radio.take() else { return };
        let (v, l) = (r.video.clone(), r.list.clone());
        match self.fetch_page(&r.key, move || Ok(OnlinePage { songs: youtube::next(v.as_deref(), l.as_deref())?.0, ..Default::default() })) {
            None => self.radio = Some(r),
            Some(Err(e)) => {
                self.cache.lock().unwrap().pages.remove(&r.key);
                self.loading.remove(&r.key);
                self.core.say(format!("Radio indisponible : {e}"));
            }
            Some(Ok(p)) => match &r.first {
                // Autre chose a été lancé entre-temps : la radio n'a plus lieu d'être
                Some(f) => if self.player.queue.len() == 1 && self.player.current().is_some_and(|c| c.song.id == f.id) {
                    self.player.add_to_queue(p.songs.iter().filter(|s| s.id != f.id).cloned().collect(), false)
                },
                None => self.play(p.songs.clone(), 0, false),
            },
        }
    }

    // ───────────── Éléments communs ─────────────

    /// Pochette dessinée dans `rect` : celle du fichier, sinon la vignette en ligne, sinon un dégradé.
    /// Renvoie sa couleur moyenne quand elle est là.
    fn cover_at(&mut self, ui: &mut Ui, rect: egui::Rect, song: &Song, rounding: f32) -> Option<Color32> {
        use crate::covers::{Cover, Source};
        if !ui.is_rect_visible(rect) { return None }
        let px = rect.width() * ui.ctx().pixels_per_point();
        let local = { let lib = self.core.lib.lock().unwrap(); lib.track(&song.id).map(|t| (t.file_name.clone(), lib.path_of(t), t.thumbnail_url.clone())) };
        if let Some((name, path, _)) = &local {
            let c = self.covers.get(name, || Source::File(path.clone()), px);
            if !matches!(c, Cover::Missing) { return paint_cover(ui, rect, c, rounding) }
        }
        let url = if !song.thumb.is_empty() { song.thumb.clone() } else { local.map(|l| l.2).unwrap_or_default() };
        self.url_at(ui, rect, &url, rounding, ic::MUSIC_NOTE)
    }

    fn url_at(&mut self, ui: &mut Ui, rect: egui::Rect, url: &str, rounding: f32, icon: &str) -> Option<Color32> {
        use crate::covers::{Cover, Source};
        if !ui.is_rect_visible(rect) { return None }
        let c = if url.is_empty() { Cover::Missing } else { self.covers.get(url, || Source::Url(url.to_string()), rect.width() * ui.ctx().pixels_per_point()) };
        if matches!(c, Cover::Missing) { theme::placeholder(ui, rect, rounding, icon); return None }
        paint_cover(ui, rect, c, rounding)
    }

    fn art_at(&mut self, ui: &mut Ui, rect: egui::Rect, art: &Art, rounding: f32) {
        match art {
            Art::Song(s) => { self.cover_at(ui, rect, s, rounding); }
            Art::Url(u) => { self.url_at(ui, rect, u, rounding, ic::MUSIC_NOTES); }
            Art::Icon(i) => theme::placeholder(ui, rect, rounding, i),
            Art::Name(n) => theme::initials(ui, rect, n),
        }
    }

    /// Ligne compacte (accueil, étagères, file) : pochette, titre, artiste ; un clic lance la lecture.
    fn song_row(&mut self, ui: &mut Ui, song: &Song, list: &[Song], i: usize, playlist: Option<&str>) {
        let (local, fav, queued) = {
            let lib = self.core.lib.lock().unwrap();
            (lib.track(&song.id).map(|t| lib.display(t)), lib.is_favorite(&song.id), self.core.downloads.is_queued(&song.id))
        };
        let title = local.as_ref().map(|t| t.title.clone()).unwrap_or(song.title.clone());
        let artist = local.as_ref().map(|t| t.artist.clone()).unwrap_or(song.artist.clone());
        let current = self.player.current().is_some_and(|c| c.song.id == song.id);
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 52.0), egui::Sense::click());
        if !ui.is_rect_visible(rect) { return }
        let menu_rect = egui::Rect::from_center_size(egui::pos2(rect.right() - 18.0, rect.center().y), egui::vec2(28.0, 28.0));
        let menu = ui.interact(menu_rect, ui.scope_id().with(("menu", &song.id, i)), egui::Sense::click());
        let hot = resp.hovered() || menu.hovered();
        if hot { ui.painter().rect_filled(rect, 8, theme::hover_fill(ui)); }
        let cov = egui::Rect::from_min_size(rect.left_top() + egui::vec2(6.0, 6.0), egui::vec2(40.0, 40.0));
        self.cover_at(ui, cov, song, 5.0);
        if hot || current {
            ui.painter().rect_filled(cov, 5, Color32::from_black_alpha(if hot { 110 } else { 70 }));
            let icon = if current && self.player.playing { ic::SPEAKER_HIGH } else { ic::PLAY };
            ui.painter().text(cov.center(), egui::Align2::CENTER_CENTER, icon, egui::FontId::new(16.0, egui::FontFamily::Name("phosphor-fill".into())), Color32::WHITE);
        }
        let x = cov.right() + 10.0;
        let right = rect.right() - if fav { 58.0 } else { 38.0 };
        let ink = if current { accent() } else { theme::ink(ui) };
        theme::paint_text(ui, egui::Rect::from_min_max(egui::pos2(x, rect.top() + 8.0), egui::pos2(right, rect.top() + 26.0)), theme::w(&title, 590.0).size(13.0), ink);
        let d = local.as_ref().map(|t| t.duration_sec).unwrap_or(song.dur);
        let mut sub = artist.clone();
        if d > 0 { sub = format!("{sub} · {}", format_duration(d)) }
        if queued { sub = format!("{} {sub}", ic::DOWNLOAD_SIMPLE) } else if local.is_none() && song.youtube_id().is_some() { sub = format!("{} {sub}", ic::CLOUD) }
        theme::paint_text(ui, egui::Rect::from_min_max(egui::pos2(x, rect.top() + 26.0), egui::pos2(right, rect.top() + 44.0)), RichText::new(sub).size(11.5), theme::weak(ui));
        if fav { ui.painter().text(egui::pos2(rect.right() - 44.0, rect.center().y), egui::Align2::CENTER_CENTER, ic::HEART, egui::FontId::new(13.0, egui::FontFamily::Name("phosphor-fill".into())), accent()); }
        if hot { ui.painter().text(menu_rect.center(), egui::Align2::CENTER_CENTER, ic::DOTS_THREE, egui::FontId::proportional(18.0), theme::weak(ui)); }
        egui::Popup::menu(&menu).show(|ui| self.song_menu(ui, song, local.as_ref(), playlist));
        if resp.clicked() { self.play(list.to_vec(), i, false) }
        resp.context_menu(|ui| self.song_menu(ui, song, local.as_ref(), playlist));
    }

    /// Tableau de morceaux façon Musique : colonnes, lignes alternées, double-clic pour lire, glisser pour réordonner.
    fn track_table(&mut self, ui: &mut Ui, songs: &[Song], o: Table) {
        if o.compact { return self.song_list(ui, songs, o) }
        let row_h = 40.0;
        let w = ui.available_width();
        let (num_w, fav_w, dur_w, menu_w) = (38.0, 26.0, 56.0, 30.0);
        let rest = (w - num_w - fav_w - dur_w - menu_w).max(120.0);
        let (title_w, artist_w, album_w) = if o.album && rest > 560.0 { (rest * 0.42, rest * 0.29, rest * 0.29) } else { (rest * 0.58, rest * 0.42, 0.0) };
        let xs = [0.0, num_w, num_w + title_w, num_w + title_w + artist_w, num_w + title_w + artist_w + album_w, w - dur_w - menu_w, w - menu_w];
        let weak = theme::weak(ui);
        // En-tête (cliquable pour trier)
        let (hr, _) = ui.allocate_exact_size(egui::vec2(w, 26.0), egui::Sense::hover());
        let heads: [(&str, SortBy, f32, f32); 5] = [("#", SortBy::Added, xs[0], num_w), ("Titre", SortBy::Title, xs[1], title_w), ("Artiste", SortBy::Artist, xs[2], artist_w),
                                                     ("Album", SortBy::Album, xs[3], album_w), (ic::CLOCK, SortBy::Duration, xs[5] - 4.0, dur_w)];
        for (label, by, x, cw) in heads {
            if cw <= 0.0 { continue }
            let r = egui::Rect::from_min_size(egui::pos2(hr.left() + x, hr.top()), egui::vec2(cw, hr.height()));
            let active = o.sortable && self.sort.0 == by;
            let mut text = label.to_string();
            if active { text = format!("{text} {}", if self.sort.1 { ic::CARET_UP } else { ic::CARET_DOWN }) }
            let tr = if label == "#" { egui::Rect::from_center_size(r.center() - egui::vec2(4.0, 0.0), egui::vec2(24.0, r.height())) } else { r.shrink2(egui::vec2(4.0, 0.0)) };
            theme::paint_text(ui, tr, theme::w(text, 600.0).size(11.0), if active { theme::ink(ui) } else { weak });
            if o.sortable {
                let resp = ui.interact(r, ui.scope_id().with(("tri", label)), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                if resp.clicked() { self.sort = if self.sort.0 == by { (by, !self.sort.1) } else { (by, by != SortBy::Added) } }
            }
        }
        ui.painter().hline(hr.x_range(), hr.bottom(), theme::hairline(ui));
        // Lignes : seules celles à l'écran sont dessinées
        let n = songs.len();
        let (body, _) = ui.allocate_exact_size(egui::vec2(w, row_h * n as f32), egui::Sense::hover());
        let clip = ui.clip_rect();
        let first = (((clip.top() - body.top()) / row_h).floor().max(0.0) as usize).min(n);
        let last = ((((clip.bottom() - body.top()) / row_h).ceil().max(0.0)) as usize).min(n);
        let cur_id = self.player.current().map(|c| c.song.id.clone());
        let playing = self.player.playing;
        let mut action: Option<(usize, bool)> = None;
        let mut moved: Option<(usize, usize)> = None;
        for i in first..last {
            let song = &songs[i];
            let r = egui::Rect::from_min_size(egui::pos2(body.left(), body.top() + i as f32 * row_h), egui::vec2(w, row_h));
            let id = ui.scope_id().with(("ligne", i, &song.id));
            let resp = ui.interact(r, id, if o.reorder { egui::Sense::click_and_drag() } else { egui::Sense::click() });
            let (local, fav, queued) = {
                let lib = self.core.lib.lock().unwrap();
                (lib.track(&song.id).map(|t| lib.display(t)), lib.is_favorite(&song.id), self.core.downloads.is_queued(&song.id))
            };
            let current = cur_id.as_deref() == Some(song.id.as_str());
            let selected = self.selected.contains(&song.id);
            let cell = |k: usize, cw: f32| egui::Rect::from_min_size(egui::pos2(r.left() + xs[k], r.top()), egui::vec2(cw, row_h));
            let menu_rect = egui::Rect::from_center_size(cell(6, menu_w).center(), egui::vec2(26.0, 26.0));
            let menu = ui.interact(menu_rect, id.with("menu"), egui::Sense::click());
            let num_rect = egui::Rect::from_center_size(cell(0, num_w).center(), egui::vec2(28.0, 28.0));
            let hot = resp.hovered() || menu.hovered();
            let play_btn = if hot { Some(ui.interact(num_rect, id.with("lire"), egui::Sense::click())) } else { None };
            let p = ui.painter();
            if selected { p.rect_filled(r, 6, accent().gamma_multiply(0.22)); }
            else if hot { p.rect_filled(r, 6, theme::hover_fill(ui)); }
            else if i % 2 == 1 { p.rect_filled(r, 6, theme::stripe_fill(ui)); }
            // Numéro, ou état de lecture
            let fill = egui::FontFamily::Name("phosphor-fill".into());
            if hot { p.text(num_rect.center(), egui::Align2::CENTER_CENTER, ic::PLAY, egui::FontId::new(14.0, fill.clone()), theme::ink(ui)); }
            else if current { p.text(num_rect.center(), egui::Align2::CENTER_CENTER, if playing { ic::SPEAKER_HIGH } else { ic::SPEAKER_NONE }, egui::FontId::new(14.0, fill.clone()), accent()); }
            else {
                let num = if o.numbers { local.as_ref().map(|t| t.track_number).filter(|n| *n > 0).unwrap_or(i as i64 + 1) } else { i as i64 + 1 };
                p.text(num_rect.center(), egui::Align2::CENTER_CENTER, num.to_string(), egui::FontId::proportional(11.5), weak);
            }
            // Titre avec pochette
            let tc = cell(1, title_w);
            // Pistes d'un album (numérotées) : pas de pochette, comme dans Musique
            let cov = if o.numbers { egui::Rect::from_min_size(egui::pos2(tc.left() - 10.0, tc.center().y), egui::vec2(0.0, 0.0)) } else { egui::Rect::from_min_size(egui::pos2(tc.left(), tc.center().y - 15.0), egui::vec2(30.0, 30.0)) };
            if !o.numbers { self.cover_at(ui, cov, song, 4.0); }
            let title = local.as_ref().map(|t| t.title.clone()).unwrap_or(song.title.clone());
            let artist = local.as_ref().map(|t| t.artist.clone()).unwrap_or(song.artist.clone());
            let album = local.as_ref().map(|t| t.album.clone()).unwrap_or(song.album.clone());
            let badge = if queued { Some((ic::DOWNLOAD_SIMPLE, accent())) } else if local.is_none() && song.youtube_id().is_some() { Some((ic::CLOUD, weak)) } else { None };
            let tx = egui::Rect::from_min_max(egui::pos2(cov.right() + 10.0, tc.top()), egui::pos2(tc.right() - if badge.is_some() { 26.0 } else { 8.0 }, tc.bottom()));
            theme::paint_text(ui, tx, RichText::new(&title).size(13.0), if current { accent() } else { theme::ink(ui) });
            if let Some((b, c)) = badge { ui.painter().text(egui::pos2(tc.right() - 14.0, tc.center().y), egui::Align2::CENTER_CENTER, b, egui::FontId::proportional(13.0), c); }
            theme::paint_text(ui, cell(2, artist_w).shrink2(egui::vec2(4.0, 0.0)), RichText::new(&artist).size(12.5), weak);
            if album_w > 0.0 { theme::paint_text(ui, cell(3, album_w).shrink2(egui::vec2(4.0, 0.0)), RichText::new(&album).size(12.5), weak); }
            if fav { ui.painter().text(cell(4, fav_w).center(), egui::Align2::CENTER_CENTER, ic::HEART, egui::FontId::new(12.0, fill.clone()), accent()); }
            let d = local.as_ref().map(|t| t.duration_sec).unwrap_or(song.dur);
            if d > 0 { theme::paint_text(ui, cell(5, dur_w).shrink2(egui::vec2(4.0, 0.0)), RichText::new(format_duration(d)).size(12.0), weak); }
            if hot { theme::dots(ui, menu_rect.center(), theme::tint(), 1.6); }
            // Glisser pour réordonner
            if o.reorder {
                resp.dnd_set_drag_payload(i);
                if let Some(from) = resp.dnd_hover_payload::<usize>() && *from != i {
                    let y = if *from < i { r.bottom() } else { r.top() };
                    ui.painter().hline(r.x_range(), y, egui::Stroke::new(2.0, accent()));
                }
                if let Some(from) = resp.dnd_release_payload::<usize>() && *from != i { moved = Some((*from, i)) }
            }
            let pl = o.playlist.clone();
            egui::Popup::menu(&menu).show(|ui| self.row_menu(ui, songs, song, local.as_ref(), pl.as_deref()));
            resp.context_menu(|ui| self.row_menu(ui, songs, song, local.as_ref(), pl.as_deref()));
            if play_btn.is_some_and(|b| b.clicked()) || resp.double_clicked() { action = Some((i, true)) }
            else if resp.clicked() { action = Some((i, false)) }
        }
        if let Some((i, play)) = action {
            if play { self.play(songs.to_vec(), i, false) } else { self.pick(ui, songs, i) }
        }
        if let Some((from, to)) = moved && let Some(pid) = &o.playlist { self.core.lib.lock().unwrap().move_entry(pid, from, to) }
    }

    /// Liste « Morceaux » de la bibliothèque, comme dans Musique : lignes fines alternées, sans pochette, colonnes
    /// séparées par un filet, « ••• » de couleur sur chaque ligne ; clic pour choisir, double-clic pour lire.
    fn song_list(&mut self, ui: &mut Ui, songs: &[Song], o: Table) {
        let row_h = 24.0;
        let w = ui.available_width();
        let (gut, dots_w, dur_w, year_w, fav_w, plays_w) = (24.0, 30.0, 56.0, 56.0, 28.0, 70.0);
        let rest = (w - gut - dots_w - dur_w - year_w - fav_w - plays_w).max(240.0);
        let (title_w, artist_w, album_w) = (rest * 0.40, rest * 0.30, rest * 0.30);
        // Bords gauches des colonnes : titre, •••, durée, artiste, album, année, favori, lectures
        let mut xs = [0.0f32; 8];
        let widths = [title_w, dots_w, dur_w, artist_w, album_w, year_w, fav_w, plays_w];
        let mut x = gut;
        for k in 0..8 { xs[k] = x; x += widths[k]; }
        let plays = self.plays_view();
        let ink = theme::ink(ui);
        let weak = theme::weak(ui);
        // En-tête : libellés, filets verticaux, clic pour trier
        let (hr, _) = ui.allocate_exact_size(egui::vec2(w, 24.0), egui::Sense::hover());
        let n = songs.len();
        let (body, _) = ui.allocate_exact_size(egui::vec2(w, row_h * n as f32), egui::Sense::hover());
        let clip = ui.clip_rect();
        let first = (((clip.top() - body.top()) / row_h).floor().max(0.0) as usize).min(n);
        let last = ((((clip.bottom() - body.top()) / row_h).ceil().max(0.0)) as usize).min(n);
        let cur_id = self.player.current().map(|c| c.song.id.clone());
        let playing = self.player.playing;
        let fill = egui::FontFamily::Name("phosphor-fill".into());
        let mut action: Option<(usize, bool)> = None;
        for i in first..last {
            let song = &songs[i];
            let r = egui::Rect::from_min_size(egui::pos2(body.left(), body.top() + i as f32 * row_h), egui::vec2(w, row_h));
            let id = ui.scope_id().with(("ligne", i, &song.id));
            let resp = ui.interact(r, id, egui::Sense::click());
            let (local, fav, queued) = {
                let lib = self.core.lib.lock().unwrap();
                (lib.track(&song.id).map(|t| lib.display(t)), lib.is_favorite(&song.id), self.core.downloads.is_queued(&song.id))
            };
            let current = cur_id.as_deref() == Some(song.id.as_str());
            let selected = self.selected.contains(&song.id);
            let cell = |k: usize| egui::Rect::from_min_size(egui::pos2(r.left() + xs[k], r.top()), egui::vec2(widths[k], row_h)).shrink2(egui::vec2(8.0, 0.0));
            let dots_rect = egui::Rect::from_center_size(egui::pos2(r.left() + xs[1] + dots_w / 2.0, r.center().y), egui::vec2(26.0, 20.0));
            let menu = ui.interact(dots_rect, id.with("menu"), egui::Sense::click());
            let p = ui.painter();
            if selected { p.rect_filled(r, 5, theme::tint()); }
            else if resp.hovered() || menu.hovered() { p.rect_filled(r, 0, theme::hover_fill(ui)); }
            else if i % 2 == 1 { p.rect_filled(r, 0, theme::stripe_fill(ui)); }
            let (tc, sc) = if selected { (Color32::WHITE, Color32::WHITE) } else { (if current { accent() } else { ink }, ink) };
            let gc = egui::pos2(r.left() + gut / 2.0 + 2.0, r.center().y);
            if current { p.text(gc, egui::Align2::CENTER_CENTER, if playing { ic::SPEAKER_HIGH } else { ic::SPEAKER_NONE }, egui::FontId::new(12.0, fill.clone()), if selected { Color32::WHITE } else { accent() }); }
            else if queued { p.text(gc, egui::Align2::CENTER_CENTER, ic::DOWNLOAD_SIMPLE, egui::FontId::proportional(12.0), if selected { Color32::WHITE } else { accent() }); }
            let title = local.as_ref().map(|t| t.title.clone()).unwrap_or(song.title.clone());
            let artist = local.as_ref().map(|t| t.artist.clone()).unwrap_or(song.artist.clone());
            let album = local.as_ref().map(|t| t.album.clone()).unwrap_or(song.album.clone());
            let year = local.as_ref().map(|t| t.year).unwrap_or(0);
            let d = local.as_ref().map(|t| t.duration_sec).unwrap_or(song.dur);
            theme::paint_text(ui, cell(0), RichText::new(&title).size(13.0), tc);
            theme::dots(ui, dots_rect.center(), if selected { Color32::WHITE } else { theme::tint() }, 1.6);
            if d > 0 { theme::paint_text(ui, cell(2), RichText::new(format_duration(d)).size(13.0), sc); }
            theme::paint_text(ui, cell(3), RichText::new(&artist).size(13.0), sc);
            theme::paint_text(ui, cell(4), RichText::new(&album).size(13.0), sc);
            if year > 0 { theme::paint_text(ui, cell(5), RichText::new(year.to_string()).size(13.0), sc); }
            if fav { ui.painter().text(cell(6).center(), egui::Align2::CENTER_CENTER, ic::HEART, egui::FontId::new(12.0, fill.clone()), if selected { Color32::WHITE } else { accent() }); }
            let np = plays.get(&song.id).copied().unwrap_or(0);
            if np > 0 { ui.painter().text(cell(7).right_center(), egui::Align2::RIGHT_CENTER, np.to_string(), egui::FontId::proportional(13.0), sc); }
            let _ = weak;
            let pl = o.playlist.clone();
            egui::Popup::menu(&menu).show(|ui| self.row_menu(ui, songs, song, local.as_ref(), pl.as_deref()));
            resp.context_menu(|ui| self.row_menu(ui, songs, song, local.as_ref(), pl.as_deref()));
            if resp.double_clicked() { action = Some((i, true)) } else if resp.clicked() { action = Some((i, false)) }
        }
        // En-tête dessiné après les lignes : il reste collé en haut quand on descend dans une longue liste, comme dans Musique
        let stuck = ui.clip_rect().top() > hr.top();
        let hr = egui::Rect::from_min_size(egui::pos2(hr.left(), hr.top().max(ui.clip_rect().top())), hr.size());
        if stuck { ui.painter().rect_filled(hr.expand2(egui::vec2(8.0, 0.0)), 0, ui.visuals().panel_fill); }
        let heads: [(&str, Option<SortBy>, usize); 8] = [("Titre", Some(SortBy::Title), 0), ("", None, 1), ("Durée", Some(SortBy::Duration), 2), ("Artiste", Some(SortBy::Artist), 3),
            ("Album", Some(SortBy::Album), 4), ("Année", None, 5), (ic::HEART, None, 6), ("Lectures", Some(SortBy::Plays), 7)];
        let sep = theme::hairline(ui);
        for (label, by, k) in heads {
            let r = egui::Rect::from_min_size(egui::pos2(hr.left() + xs[k], hr.top()), egui::vec2(widths[k], hr.height()));
            if k != 1 { ui.painter().vline(r.left(), r.y_range().shrink(5.0), sep); }
            let active = o.sortable && by.is_some_and(|b| self.sort.0 == b);
            let mut text = label.to_string();
            if active { text = format!("{text} {}", if self.sort.1 { ic::CARET_UP } else { ic::CARET_DOWN }) }
            theme::paint_text(ui, r.shrink2(egui::vec2(8.0, 0.0)), RichText::new(text).size(12.5), ink);
            if o.sortable && let Some(by) = by {
                let resp = ui.interact(r, ui.scope_id().with(("tri", label)), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                if resp.clicked() { self.sort = if self.sort.0 == by { (by, !self.sort.1) } else { (by, by != SortBy::Added) } }
            }
        }
        ui.painter().hline(hr.x_range(), hr.bottom(), sep);
        if let Some((i, play)) = action {
            if play { self.play(songs.to_vec(), i, false) } else { self.pick(ui, songs, i) }
        }
    }

    /// Clic sur une ligne : elle seule ; ⌘ clic l'ajoute ou la retire ; ⇧ clic choisit jusqu'à la dernière cliquée.
    fn pick(&mut self, ui: &Ui, songs: &[Song], i: usize) {
        let m = ui.input(|i| i.modifiers);
        let id = songs[i].id.clone();
        if m.shift && let Some(a) = self.anchor.as_ref().and_then(|a| songs.iter().position(|s| &s.id == a)) {
            if !m.command { self.selected.clear() }
            self.selected.extend(songs[a.min(i)..=a.max(i)].iter().map(|s| s.id.clone()));
            return;
        }
        let only = self.selected.len() == 1 && self.selected.contains(&id);
        if !m.command { self.selected.clear(); if !only { self.selected.insert(id.clone()); } }
        else if !self.selected.remove(&id) { self.selected.insert(id.clone()); }
        self.anchor = Some(id);
    }

    /// Menu d'une ligne : celui du morceau, ou celui de tous les morceaux choisis si elle en fait partie.
    fn row_menu(&mut self, ui: &mut Ui, songs: &[Song], song: &Song, local: Option<&LocalTrack>, playlist: Option<&str>) {
        if self.selected.len() < 2 || !self.selected.contains(&song.id) { return self.song_menu(ui, song, local, playlist) }
        let chosen: Vec<Song> = songs.iter().filter(|s| self.selected.contains(&s.id)).cloned().collect();
        let ids: HashSet<String> = chosen.iter().map(|s| s.id.clone()).collect();
        let item = |ui: &mut Ui, icon: &str, label: &str| ui.button(format!("{icon}  {label}")).clicked();
        ui.label(RichText::new(format!("{} choisis", plural(chosen.len(), "morceau"))).color(theme::weak(ui)).size(11.0));
        if item(ui, ic::PLAY, "Lire") { self.play(chosen.clone(), 0, false); ui.close() }
        if item(ui, ic::ARROW_LINE_UP, "Lire ensuite") { self.player.play_next(chosen.clone()); ui.close() }
        if item(ui, ic::QUEUE, "Ajouter à la file") { self.player.add_to_queue(chosen.clone(), false); ui.close() }
        self.add_to_menu(ui, &chosen, "Nouvelle playlist");
        let missing = self.core.lib.lock().unwrap().missing_any(&chosen);
        ui.separator();
        if missing.iter().any(|s| s.youtube_id().is_some()) && item(ui, ic::DOWNLOAD_SIMPLE, "Télécharger") { let n = self.core.enqueue(missing); self.core.say(format!("{n} titre(s) à télécharger")); ui.close() }
        if let Some(pid) = playlist && item(ui, ic::MINUS_CIRCLE, "Retirer de la playlist") { self.core.lib.lock().unwrap().remove(pid, &ids); self.selected.clear(); ui.close() }
        let here: HashSet<String> = { let lib = self.core.lib.lock().unwrap(); ids.into_iter().filter(|i| lib.has(i)).collect() };
        if !here.is_empty() && item(ui, ic::TRASH, "Supprimer de l'ordinateur…") { self.ask_delete(here); ui.close() }
    }

    fn ask_delete(&mut self, ids: HashSet<String>) {
        let title = if ids.len() == 1 {
            let t = self.core.lib.lock().unwrap().display_of(ids.iter().next().unwrap()).map(|t| t.title).unwrap_or_default();
            format!("Supprimer « {t} » ?")
        } else { format!("Supprimer {} ?", plural(ids.len(), "morceau")) };
        self.confirm = Some(Confirm { title, button: "Supprimer", act: Act::Delete(ids),
            text: "Le fichier est effacé de l'ordinateur et retiré des playlists, ici et sur tes appareils jumelés.".into() });
    }

    fn add_to_menu(&mut self, ui: &mut Ui, songs: &[Song], new_name: &str) {
        ui.menu_button(format!("{}  Ajouter à une playlist", ic::LIST_PLUS), |ui| {
            if ui.button(format!("{}  Nouvelle playlist", ic::PLUS)).clicked() {
                let id = self.core.lib.lock().unwrap().create(new_name, songs);
                self.rename = Some((id, new_name.to_string()));
                ui.close();
            }
            ui.separator();
            let lists: Vec<(String, String)> = self.core.lib.lock().unwrap().playlists.iter().filter(|p| !p.is_smart()).map(|p| (p.id.clone(), p.name.clone())).collect();
            // Beaucoup de playlists : la liste défile au lieu de sortir de l'écran
            egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| for (id, name) in lists {
                if ui.button(&name).clicked() {
                    let n = self.core.lib.lock().unwrap().add(&id, songs);
                    self.core.say(match n { 0 => format!("Déjà dans « {name} »"), 1 => format!("Ajouté à « {name} »"), n => format!("{n} titres ajoutés à « {name} »") });
                    ui.close();
                }
            });
        });
    }

    fn song_menu(&mut self, ui: &mut Ui, song: &Song, local: Option<&LocalTrack>, playlist: Option<&str>) {
        let item = |ui: &mut Ui, icon: &str, label: &str| ui.button(format!("{icon}  {label}")).clicked();
        if item(ui, ic::PLAY, "Lire") { self.play(vec![song.clone()], 0, false); ui.close() }
        if item(ui, ic::ARROW_LINE_UP, "Lire ensuite") { self.player.play_next(vec![song.clone()]); ui.close() }
        if item(ui, ic::QUEUE, "Ajouter à la file") { self.player.add_to_queue(vec![song.clone()], false); ui.close() }
        self.add_to_menu(ui, std::slice::from_ref(song), &song.title);
        let fav = self.core.lib.lock().unwrap().is_favorite(&song.id);
        if item(ui, ic::HEART, if fav { "Retirer des favoris" } else { "Ajouter aux favoris" }) { self.core.lib.lock().unwrap().toggle_favorite(song); ui.close() }
        ui.separator();
        if local.is_none() && song.youtube_id().is_some() && item(ui, ic::DOWNLOAD_SIMPLE, "Télécharger") { self.core.enqueue(vec![song.clone()]); ui.close() }
        let artist_id = if song.artist_id.is_empty() { local.map(|t| t.artist_id.clone()).unwrap_or_default() } else { song.artist_id.clone() };
        if !artist_id.is_empty() && item(ui, ic::MICROPHONE_STAGE, "Voir l'artiste") { self.go(Page::Artist(artist_id)); ui.close() }
        let album_id = if song.album_id.is_empty() { local.map(|t| t.album_id.clone()).unwrap_or_default() } else { song.album_id.clone() };
        if !album_id.is_empty() && item(ui, ic::VINYL_RECORD, "Voir l'album") { self.go(Page::Album(album_id)); ui.close() }
        if let Some(id) = song.youtube_id() && item(ui, ic::RADIO, "Radio de ce titre") {
            self.start_radio(Some(song.clone()), Some(id.to_string()), None);
            ui.close();
        }
        if let Some(id) = song.youtube_id() && item(ui, ic::LINK, "Copier le lien") { ui.ctx().copy_text(format!("https://music.youtube.com/watch?v={id}")); ui.close() }
        if let Some(t) = local {
            if item(ui, ic::PENCIL_SIMPLE, "Modifier les infos") {
                let d = self.core.lib.lock().unwrap().display(t);
                self.edit = Some((t.file_name.clone(), TrackEdit { title: Some(d.title), artist: Some(d.artist), album: Some(d.album), year: Some(d.year), at: 0 }));
                ui.close();
            }
            if item(ui, ic::FOLDER_OPEN, "Afficher le fichier") { let p = self.core.lib.lock().unwrap().path_of(t); reveal(&p); ui.close() }
        }
        if playlist.is_some() || local.is_some() { ui.separator(); }
        if let Some(pid) = playlist && item(ui, ic::MINUS_CIRCLE, "Retirer de la playlist") {
            self.core.lib.lock().unwrap().remove(pid, &HashSet::from([song.id.clone()]));
            ui.close();
        }
        if let Some(t) = local && item(ui, ic::TRASH, "Supprimer de l'ordinateur…") {
            self.ask_delete(HashSet::from([t.id.clone()]));
            ui.close();
        }
    }

    /// Vignette (album, playlist, artiste) : image, titre, sous-titre ; bouton de lecture au survol.
    /// Renvoie (ouvrir, lire).
    fn tile(&mut self, ui: &mut Ui, w: f32, art: Art, round: bool, title: &str, sub: &str, playable: bool) -> (bool, bool) {
        // Comme Musique : pochette aux coins peu arrondis bordée d'un filet, titre sur deux lignes au plus, artiste en gris
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, w + 54.0), egui::Sense::click());
        if !ui.is_rect_visible(rect) { return (false, false) }
        let img = egui::Rect::from_min_size(rect.min, egui::vec2(w, w));
        let rr = if round { w / 2.0 } else { 7.0 };
        self.art_at(ui, img, &art, rr);
        if !round { ui.painter().rect_stroke(img, rr, egui::Stroke::new(1.0, Color32::from_black_alpha(22)), egui::StrokeKind::Inside); }
        let mut play = false;
        if resp.hovered() || resp.contains_pointer() {
            ui.painter().rect_filled(img, rr, Color32::from_black_alpha(46));
            if playable {
                let c = if round { egui::pos2(img.center().x, img.bottom() - 24.0) } else { img.left_bottom() + egui::vec2(24.0, -24.0) };
                let br = egui::Rect::from_center_size(c, egui::vec2(32.0, 32.0));
                let b = ui.interact(br, ui.scope_id().with(("tuile", title, sub)), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                ui.painter().circle_filled(c, 16.0, Color32::from_rgba_unmultiplied(60, 60, 60, if b.hovered() { 230 } else { 170 }));
                ui.painter().text(c + egui::vec2(1.0, 0.0), egui::Align2::CENTER_CENTER, ic::PLAY, egui::FontId::new(14.0, egui::FontFamily::Name("phosphor-fill".into())), Color32::WHITE);
                play = b.clicked();
            }
        }
        let ink = theme::ink(ui);
        let mut job = egui::text::LayoutJob::default();
        RichText::new(title).size(12.5).color(ink).append_to(&mut job, ui.style(), egui::FontSelection::Default, egui::Align::LEFT);
        job.wrap = egui::text::TextWrapping { max_width: w, max_rows: 2, break_anywhere: false, overflow_character: Some('…') };
        if round { job.halign = egui::Align::Center; }
        let g = ui.painter().layout_job(job);
        let gh = g.size().y;
        let tx = if round { img.center().x } else { img.left() };
        ui.painter().galley(egui::pos2(tx, img.bottom() + 7.0), g, ink);
        if !sub.is_empty() {
            let sr = egui::Rect::from_min_size(egui::pos2(img.left(), img.bottom() + 8.0 + gh), egui::vec2(w, 16.0));
            if round { ui.painter().text(sr.center(), egui::Align2::CENTER_CENTER, sub, egui::FontId::proportional(12.0), theme::weak(ui)); }
            else { theme::paint_text(ui, sr, RichText::new(sub).size(12.0), theme::weak(ui)); }
        }
        (resp.clicked() && !play, play)
    }

    /// Grille de vignettes qui remplit la largeur ; renvoie (colonnes, largeur d'une vignette).
    fn grid_cols(ui: &Ui, min: f32) -> (usize, f32) {
        let gap = 20.0;
        let avail = ui.available_width();
        let cols = ((avail + gap) / (min + gap)).floor().max(1.0) as usize;
        (cols, ((avail - gap * (cols as f32 - 1.0)) / cols as f32).min(min * 1.4))
    }

    fn item_card(&mut self, ui: &mut Ui, it: &Item, all: &[Item], w: f32) {
        let art = if it.thumb.is_empty() { if it.kind == Kind::Artist { Art::Name(it.title.clone()) } else { Art::Icon(ic::MUSIC_NOTES) } } else { Art::Url(it.thumb.clone()) };
        let (open, play) = self.tile(ui, w, art, it.kind == Kind::Artist, &it.title, &it.subtitle, matches!(it.kind, Kind::Song | Kind::Video));
        if open || play { self.open_item(it, all) }
    }

    fn open_item(&mut self, it: &Item, all: &[Item]) {
        match it.kind {
            Kind::Song | Kind::Video => {
                let songs: Vec<Song> = all.iter().filter_map(|i| i.song.clone()).collect();
                let i = songs.iter().position(|s| s.id == it.id).unwrap_or(0);
                self.play(songs, i, false);
            }
            Kind::Album => self.go(Page::Album(it.id.clone())),
            Kind::Artist => self.go(Page::Artist(it.id.clone())),
            Kind::Playlist => self.go(Page::OnlinePlaylist(it.id.trim_start_matches("VL").to_string())),
            Kind::Mood => self.go(Page::Browse(it.id.clone(), it.params.clone(), it.title.clone())),
        }
    }

    /// Titre de rubrique ; s'il mène à une page, suivi d'un chevron et cliquable (« Écoutés récemment › »).
    fn section_head(&mut self, ui: &mut Ui, t: &str, more: Option<Page>) {
        ui.add_space(18.0);
        match more {
            Some(p) => {
                let r = ui.add(egui::Label::new(theme::section(format!("{t}  {}", ic::CARET_RIGHT))).sense(egui::Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand);
                if r.clicked() { self.go(p) }
            }
            None => { ui.label(theme::section(t)); }
        }
        ui.add_space(6.0);
    }

    fn shelf(&mut self, ui: &mut Ui, s: &youtube::Shelf) {
        let more = s.more_id.as_ref().map(|m| Page::Browse(m.clone(), s.more_params.clone(), s.title.clone()));
        self.section_head(ui, &s.title, more);
        if s.items.iter().all(|i| i.song.is_some()) && s.items.len() > 4 {
            let songs: Vec<Song> = s.items.iter().filter_map(|i| i.song.clone()).collect();
            self.song_grid(ui, &songs, 12);
        } else {
            egui::ScrollArea::horizontal().id_salt(&s.title).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 20.0;
                    for it in &s.items.clone() { self.item_card(ui, it, &s.items, 160.0) }
                });
            });
        }
    }

    /// Étagère horizontale de pochettes (comme « Écoutés récemment » dans Musique) ; un clic lance la lecture.
    fn song_shelf(&mut self, ui: &mut Ui, id: &str, songs: &[Song]) {
        egui::ScrollArea::horizontal().id_salt(("etagere", id)).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 20.0;
                for (i, s) in songs.iter().enumerate() {
                    let (title, artist) = self.core.lib.lock().unwrap().display_of(&s.id).map(|t| (t.title, t.artist)).unwrap_or((s.title.clone(), s.artist.clone()));
                    let (open, play) = self.tile(ui, 170.0, Art::Song(s.clone()), false, &title, &artist, true);
                    if open || play { self.play(songs.to_vec(), i, false) }
                }
            });
        });
    }

    /// Morceaux en colonnes (2 ou 3 selon la largeur).
    fn song_grid(&mut self, ui: &mut Ui, songs: &[Song], max: usize) {
        let cols = if ui.available_width() > 1100.0 { 3 } else if ui.available_width() > 560.0 { 2 } else { 1 };
        let list: Vec<Song> = songs.iter().take(max).cloned().collect();
        ui.columns(cols, |c| { for (i, s) in list.iter().enumerate() { self.song_row(&mut c[i % cols], s, &list, i, None) } });
    }

    /// En-tête d'album, de playlist ou d'artiste : grande pochette, titre, boutons Lire et Aléatoire, puis `actions`.
    /// Renvoie vrai si le sous-titre (l'artiste) a été cliqué.
    #[allow(clippy::too_many_arguments)]
    fn header(&mut self, ui: &mut Ui, art: Art, kind: &str, title: &str, sub: &str, detail: &str, songs: &[Song], actions: &mut dyn FnMut(&mut App, &mut Ui)) -> bool {
        let mut sub_clicked = false;
        let size = if ui.available_width() > 760.0 { 210.0 } else { 160.0 };
        let round = matches!(art, Art::Name(_)) || kind == "ARTISTE";
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 24.0;
            let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
            let rr = if round { size / 2.0 } else { 12.0 };
            theme::shadow(ui, rect.shrink(4.0), rr);
            self.art_at(ui, rect, &art, rr);
            ui.vertical(|ui| {
                ui.set_min_height(size);
                ui.add_space((size - 150.0).max(0.0) / 2.0 + 10.0);
                ui.spacing_mut().item_spacing.y = 3.0;
                ui.label(theme::w(kind, 650.0).size(11.0).color(theme::weak(ui)));
                ui.add(egui::Label::new(theme::w(title, 750.0).size(if title.chars().count() > 34 { 22.0 } else { 30.0 }).strong()).truncate());
                if !sub.is_empty() && ui.add(egui::Label::new(theme::w(sub, 560.0).size(17.0).color(accent())).sense(egui::Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() { sub_clicked = true }
                if !detail.is_empty() { ui.label(RichText::new(detail).size(12.0).color(theme::weak(ui))); }
                ui.add_space(12.0);
                ui.horizontal_wrapped(|ui| {
                    if !songs.is_empty() {
                        if theme::primary(ui, ic::PLAY, "Lire").clicked() { self.play(songs.to_vec(), 0, false) }
                        if theme::secondary(ui, ic::SHUFFLE, "Aléatoire").clicked() { self.play(songs.to_vec(), 0, true) }
                    }
                    actions(self, ui);
                });
            });
        });
        ui.add_space(18.0);
        sub_clicked
    }

    // ───────────── Pages ─────────────

    fn page_home(&mut self, ui: &mut Ui) {
        use chrono::Timelike;
        let h = chrono::Local::now().hour();
        let _ = h;
        theme::page_title(ui, "Accueil", "");
        let lists = self.home_view();
        let (recent, top, added, pins) = &*lists;
        if !pins.is_empty() {
            self.section_head(ui, "Épinglées", None);
            let (_, w) = Self::grid_cols(ui, 150.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(22.0, 16.0);
                for (id, name, songs) in pins {
                    let art = songs.first().cloned().map(Art::Song).unwrap_or(Art::Icon(ic::PUSH_PIN));
                    let (open, play) = self.tile(ui, w, art, false, name, &plural(songs.len(), "titre"), !songs.is_empty());
                    if open { self.go(Page::Playlist(id.clone())) } else if play { self.play(songs.clone(), 0, false) }
                }
            });
        }
        for (title, list, more) in [("Écoutés récemment", recent, Some(Page::Recap)), ("Tes plus écoutés", top, Some(Page::Recap)), ("Derniers ajouts", added, Some(Page::Songs))] {
            if list.is_empty() { continue }
            self.section_head(ui, title, more);
            self.song_shelf(ui, title, list);
        }
        match self.fetch_page("home", || youtube::page("FEmusic_home", None)) {
            Some(Ok(p)) => for s in &p.shelves { self.shelf(ui, s) },
            Some(Err(e)) => { ui.add_space(10.0); ui.label(RichText::new(format!("{}  YouTube Music indisponible : {e}", ic::CLOUD_SLASH)).color(theme::weak(ui))); }
            None => { ui.add_space(20.0); ui.spinner(); }
        }
    }

    fn page_search(&mut self, ui: &mut Ui) {
        if self.submitted.is_empty() {
            // Le champ de recherche est dans la barre d'outils, en haut au centre (comme Musique)
            ui.add_space(14.0);
            if !self.query.trim().is_empty() {
                let sugg = self.cache.lock().unwrap().suggestions.clone();
                if !sugg.is_empty() { ui.label(theme::section("Suggestions")); ui.add_space(4.0); }
                for s in sugg.into_iter().take(8) {
                    if ui.add(egui::Button::new(RichText::new(format!("{}   {s}", ic::MAGNIFYING_GLASS)).size(14.0)).frame(false)).clicked() { self.query = s; self.submit_search() }
                }
                ui.add_space(10.0);
            }
            ui.label(theme::section("Parcourir les catégories"));
            ui.add_space(8.0);
            let mut cats: Vec<(String, String, Option<String>)> = vec![("Classements".into(), "FEmusic_charts".into(), None), ("Nouveautés".into(), "FEmusic_new_releases".into(), None),
                                                                       ("Humeurs et genres".into(), "FEmusic_moods_and_genres".into(), None)];
            if let Some(Ok(p)) = self.fetch_page("browse:FEmusic_moods_and_genres:", || youtube::page("FEmusic_moods_and_genres", None)) {
                for sh in &p.shelves { for it in sh.items.iter().filter(|i| i.kind == Kind::Mood) { cats.push((it.title.clone(), it.id.clone(), it.params.clone())) } }
            }
            self.category_grid(ui, &cats);
            ui.add_space(8.0);
            self.import_box(ui);
            return;
        }
        ui.horizontal(|ui| {
            ui.label(theme::title(format!("« {} »", self.submitted)));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::tool(ui, ic::X, "Effacer").clicked() { self.submitted.clear(); self.query.clear() }
            });
        });
        ui.add_space(6.0);
        let filters = [youtube::Filter::Songs, youtube::Filter::Videos, youtube::Filter::Albums, youtube::Filter::Artists, youtube::Filter::Playlists];
        let mut sel = filters.iter().position(|f| *f == self.filter).unwrap_or(0);
        if theme::segmented(ui, &mut sel, &["Titres", "Vidéos", "Albums", "Artistes", "Playlists"]) { self.filter = filters[sel]; self.submit_search() }
        ui.add_space(10.0);
        let key = format!("{:?}|{}", self.filter, self.submitted);
        let r = self.cache.lock().unwrap().search.get(&key).cloned();
        match r {
            None => { ui.add_space(20.0); ui.spinner(); }
            Some(Err(e)) => theme::empty_state(ui, ic::CLOUD_SLASH, "Recherche impossible", &e),
            Some(Ok((items, _))) if items.is_empty() => theme::empty_state(ui, ic::MAGNIFYING_GLASS, "Aucun résultat", "Essaie avec d'autres mots, ou un autre filtre."),
            Some(Ok((items, cont))) => {
                let songs: Vec<Song> = items.iter().filter_map(|i| i.song.clone()).collect();
                if !songs.is_empty() { self.track_table(ui, &songs, Table { album: true, ..Default::default() }) }
                let others: Vec<Item> = items.iter().filter(|i| i.song.is_none()).cloned().collect();
                if !others.is_empty() {
                    let (cols, w) = Self::grid_cols(ui, 160.0);
                    for row in others.chunks(cols) {
                        ui.horizontal_top(|ui| { ui.spacing_mut().item_spacing.x = 22.0; for it in row { self.item_card(ui, it, &others, w) } });
                        ui.add_space(14.0);
                    }
                }
                ui.add_space(10.0);
                if let Some(c) = cont && theme::tool(ui, ic::ARROW_DOWN, "Plus de résultats").clicked() {
                    let (cache, core, key) = (self.cache.clone(), self.core.clone(), key.clone());
                    std::thread::spawn(move || {
                        if let Ok((more, next)) = youtube::search_more(&c) {
                            let mut cache = cache.lock().unwrap();
                            if let Some(Ok((items, cont))) = cache.search.get_mut(&key) { items.extend(more); *cont = next; }
                        }
                        core.repaint();
                    });
                }
            }
        }
    }

    /// Grille de catégories colorées, texte blanc en bas à gauche (« Parcourir les catégories » de Musique).
    fn category_grid(&mut self, ui: &mut Ui, cats: &[(String, String, Option<String>)]) {
        const COULEURS: [(u8, u8, u8); 12] = [(198, 52, 74), (190, 182, 54), (162, 120, 226), (220, 178, 56), (98, 140, 232), (112, 120, 40),
            (224, 100, 136), (231, 58, 72), (236, 98, 100), (66, 160, 110), (58, 152, 196), (150, 90, 200)];
        let (cols, w) = Self::grid_cols(ui, 180.0);
        let h = (w * 0.56).round();
        for (r, row) in cats.chunks(cols).enumerate() {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 20.0;
                for (k, (label, id, params)) in row.iter().enumerate() {
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::click());
                    let (cr, cg, cb) = COULEURS[(r * cols + k) % COULEURS.len()];
                    let c = Color32::from_rgb(cr, cg, cb);
                    ui.painter().rect_filled(rect, 10, if resp.hovered() { theme::lerp_color(c, Color32::BLACK, 0.12) } else { c });
                    let tr = egui::Rect::from_min_max(egui::pos2(rect.left() + 13.0, rect.bottom() - 30.0), egui::pos2(rect.right() - 10.0, rect.bottom() - 8.0));
                    theme::paint_text(ui, tr, theme::w(label, 700.0).size(14.0), Color32::WHITE);
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() { self.go(Page::Browse(id.clone(), params.clone(), label.clone())) }
                }
            });
            ui.add_space(20.0);
        }
    }

    fn submit_search(&mut self) {
        let q = self.query.trim().to_string();
        if q.is_empty() { return }
        if q.contains("://") { self.open_link(&q); return }
        self.submitted = q.clone();
        let key = format!("{:?}|{}", self.filter, q);
        // Déjà là, sauf un échec : la même recherche refaite relance vraiment
        { let mut c = self.cache.lock().unwrap(); match c.search.get(&key) { Some(Ok(_)) => return, Some(Err(_)) => { c.search.remove(&key); } None => {} } }
        let (cache, core, filter) = (self.cache.clone(), self.core.clone(), self.filter);
        std::thread::spawn(move || {
            let r = youtube::search(&q, filter).map_err(|e| e.to_string());
            cache.lock().unwrap().search.insert(key, r);
            core.repaint();
        });
    }

    fn open_link(&mut self, link: &str) {
        match youtube::parse_link(link) {
            Some(youtube::Link::Video(id)) => { self.core.say("Lecture du lien…"); self.open_video = Some(id) }
            Some(youtube::Link::Playlist(id)) => self.go(Page::OnlinePlaylist(id)),
            Some(youtube::Link::Album(id)) => self.go(Page::Album(id)),
            Some(youtube::Link::Artist(id)) => self.go(Page::Artist(id)),
            None if services::source_of(link).is_some() => self.import(link.to_string(), None, true),
            None => self.core.say("Lien non reconnu"),
        }
    }

    /// Import en arrière-plan : lecture du lien ou de la liste, correspondance, playlist, téléchargements.
    fn import(&mut self, link: String, text: Option<(String, String)>, download: bool) {
        let core = self.core.clone();
        std::thread::spawn(move || {
            let (name, songs, source) = match &text {
                Some((name, t)) => (if name.is_empty() { "Ma liste".to_string() } else { name.clone() }, services::from_text(t), format!("text:{}", new_id())),
                None => match services::from_link(&link) {
                    Ok(i) => { if i.truncated { core.say("Spotify ne montre que les 100 premiers titres sans compte") } (if i.name.is_empty() { "Import".into() } else { i.name }, i.songs, services::source_key(&link)) }
                    Err(e) => { core.say(e.to_string()); return }
                },
            };
            let total = songs.len();
            let mut found = vec![];
            let mut missing = 0;
            for (i, r) in songs.iter().enumerate() {
                core.say(format!("Import « {name} » : {}/{total}", i + 1));
                // Un raté passager du réseau ne fait pas perdre le titre
                let hit = (0..4).find_map(|k| { if k > 0 { std::thread::sleep(std::time::Duration::from_millis(1500 * k)) } services::best_match(r).ok() }).flatten();
                match hit { Some(s) => found.push(s), None => missing += 1 }
            }
            if found.is_empty() { core.say(format!("« {name} » : aucun titre trouvé sur YouTube Music")); return }
            let (pid, n) = {
                let mut lib = core.lib.lock().unwrap();
                // Le même lien partagé deux fois porte un « ?si=… » différent : même playlist, pas une deuxième
                let same = lib.playlists.iter().map(|p| p.source.clone()).find(|s| services::source_of(s).is_some() && services::source_key(s) == source);
                lib.save_imported(&name, &same.unwrap_or(source), &found, Some(download))
            };
            if download { core.enqueue_for(found, Some(pid)); }
            core.say(format!("« {name} » : {n} titre(s) ajouté(s){}", if missing > 0 { format!(", {missing} introuvable(s)") } else { String::new() }));
        });
    }

    fn import_box(&mut self, ui: &mut Ui) {
        theme::group(ui, "Importer une playlist", |g| {
            g.full(|ui| {
                ui.label(RichText::new("Lien YouTube, Spotify, Deezer ou Apple Music : les titres sont retrouvés, réunis dans une playlist et téléchargés.").size(12.0).color(theme::weak(ui)));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.import_link).hint_text("https://…").desired_width((ui.available_width() - 130.0).max(200.0)).margin(egui::vec2(8.0, 6.0)));
                    if theme::primary(ui, ic::DOWNLOAD_SIMPLE, "Importer").clicked() && !self.import_link.trim().is_empty() {
                        let l = std::mem::take(&mut self.import_link);
                        if let Some(youtube::Link::Playlist(id)) = youtube::parse_link(&l) { self.go(Page::OnlinePlaylist(id)) } else { self.import(l, None, true) }
                    }
                });
            });
            g.full(|ui| {
                egui::CollapsingHeader::new("Ou coller une liste de titres").id_salt("liste").show(ui, |ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.import_name).hint_text("Nom de la playlist").desired_width(300.0).margin(egui::vec2(8.0, 5.0)));
                    ui.add(egui::TextEdit::multiline(&mut self.import_text).hint_text("Une ligne par titre : Artiste - Titre").desired_rows(5).desired_width(f32::INFINITY));
                    if theme::tool(ui, ic::LIST_PLUS, "Importer la liste").clicked() && !self.import_text.trim().is_empty() {
                        let t = (std::mem::take(&mut self.import_name), std::mem::take(&mut self.import_text));
                        self.import(String::new(), Some(t), true);
                    }
                });
            });
        });
    }

    fn lib_version(&self) -> u64 { self.core.lib.lock().unwrap().version }

    fn filtered_tracks(&self) -> Vec<LocalTrack> {
        let f = norm(&self.lib_filter);
        self.core.lib.lock().unwrap().display_tracks().into_iter()
            .filter(|t| f.is_empty() || norm(&t.title).contains(&f) || norm(&t.artist).contains(&f) || norm(&t.album).contains(&f)).collect()
    }

    fn sorted_tracks(&self) -> Vec<LocalTrack> {
        let mut v = self.filtered_tracks();
        let low = |s: &str| norm(s);
        // Clés calculées une fois par morceau (et non à chaque comparaison)
        match self.sort.0 {
            SortBy::Added => v.sort_by_key(|t| t.added_at),
            SortBy::Title => v.sort_by_cached_key(|t| low(&t.title)),
            SortBy::Artist => v.sort_by_cached_key(|t| (low(&main_artist(&t.artist)), low(&t.album), t.disc_number, t.track_number)),
            SortBy::Album => v.sort_by_cached_key(|t| (low(&t.album), t.disc_number, t.track_number)),
            SortBy::Duration => v.sort_by_key(|t| t.duration_sec),
            SortBy::Plays => {
                let mut n: HashMap<String, usize> = HashMap::new();
                for l in &self.core.lib.lock().unwrap().listens { *n.entry(l.id.clone()).or_default() += 1 }
                v.sort_by_key(|t| n.get(&t.id).copied().unwrap_or(0));
            }
        }
        if !self.sort.1 { v.reverse() }
        v
    }

    /// Morceaux filtrés et triés (page Morceaux), refaits seulement si quelque chose a changé.
    fn songs_view(&mut self) -> Arc<(Vec<LocalTrack>, Vec<Song>)> {
        let key = (self.lib_version(), self.lib_filter.clone(), self.sort.0, self.sort.1);
        if let Some((k, v)) = &self.views.songs && *k == key { return v.clone() }
        let tracks = self.sorted_tracks();
        let songs = tracks.iter().map(|t| t.song()).collect();
        let v = Arc::new((tracks, songs));
        self.views.songs = Some((key, v.clone()));
        v
    }

    fn albums_view(&mut self) -> Arc<Vec<(Vec<LocalTrack>, String)>> {
        let key = (self.lib_version(), self.lib_filter.clone());
        if let Some((k, v)) = &self.views.albums && *k == key { return v.clone() }
        let mut albums: HashMap<String, Vec<LocalTrack>> = HashMap::new();
        for t in self.filtered_tracks() { if !t.album.is_empty() { albums.entry(format!("{}|{}", norm(&t.album), norm(&main_artist(&t.artist)))).or_default().push(t) } }
        let mut list: Vec<Vec<LocalTrack>> = albums.into_values().collect();
        list.sort_by_cached_key(|a| norm(&a[0].album));
        let v: Vec<(Vec<LocalTrack>, String)> = list.into_iter().map(|mut a| {
            a.sort_by_key(|t| (t.disc_number, t.track_number));
            let year = a.iter().map(|t| t.year).max().unwrap_or(0);
            let sub = if year > 0 { format!("{} · {year}", main_artist(&a[0].artist)) } else { main_artist(&a[0].artist) };
            (a, sub)
        }).collect();
        let v = Arc::new(v);
        self.views.albums = Some((key, v.clone()));
        v
    }

    fn artists_view(&mut self) -> Arc<Vec<(String, Vec<LocalTrack>)>> {
        let key = (self.lib_version(), self.lib_filter.clone());
        if let Some((k, v)) = &self.views.artists && *k == key { return v.clone() }
        let mut by: std::collections::BTreeMap<String, (String, Vec<LocalTrack>)> = Default::default();
        for t in self.filtered_tracks() {
            let a = main_artist(&t.artist);
            // Nom sans lettres ni chiffres (« ¥$ ») : gardé tel quel au lieu d'être rangé avec les inconnus
            let k = { let n = norm(&a); if n.is_empty() { a.trim().to_lowercase() } else { n } };
            by.entry(k).or_insert_with(|| (a, vec![])).1.push(t)
        }
        // Les morceaux sans artiste en fin de liste, comme dans Musique
        let (mut v, unknown): (Vec<_>, Vec<_>) = by.into_values().partition(|(a, _)| !a.trim().is_empty());
        v.extend(unknown);
        let v = Arc::new(v);
        self.views.artists = Some((key, v.clone()));
        v
    }

    fn plays_view(&mut self) -> Arc<HashMap<String, usize>> {
        let key = self.lib_version();
        if let Some((k, v)) = &self.views.plays && *k == key { return v.clone() }
        let mut n: HashMap<String, usize> = HashMap::new();
        for l in &self.core.lib.lock().unwrap().listens { *n.entry(l.id.clone()).or_default() += 1 }
        let v = Arc::new(n);
        self.views.plays = Some((key, v.clone()));
        v
    }

    fn sidebar_view(&mut self) -> Arc<SidebarLists> {
        let key = self.lib_version();
        if let Some((k, v)) = &self.views.sidebar && *k == key { return v.clone() }
        let v = {
            let lib = self.core.lib.lock().unwrap();
            lib.playlists.iter().map(|p| (p.id.clone(), p.name.clone(), p.is_smart(), p.is_favorites(), if p.is_favorites() { None } else { lib.songs_of(p).into_iter().next() })).collect::<Vec<_>>()
        };
        let v = Arc::new(v);
        self.views.sidebar = Some((key, v.clone()));
        v
    }

    fn home_view(&mut self) -> Arc<HomeLists> {
        let pins = self.core.settings.lock().unwrap().pins.clone();
        let key = (self.lib_version(), pins);
        if let Some((k, v)) = &self.views.home && *k == key { return v.clone() }
        let v = {
            let lib = self.core.lib.lock().unwrap();
            let mut added: Vec<&LocalTrack> = lib.tracks.iter().collect();
            added.sort_by_key(|t| -t.added_at);
            let entry = |s: &PlayStat| Entry { id: s.id.clone(), title: s.title.clone(), artist: s.artist.clone(), dur: s.dur, thumb: s.thumb.clone(), at: 0 }.song();
            (lib.recent(12).iter().map(entry).collect::<Vec<_>>(), lib.top(12).iter().map(entry).collect::<Vec<_>>(),
             added.into_iter().take(12).map(|t| lib.display(t).song()).collect::<Vec<_>>(),
             key.1.iter().filter_map(|id| lib.playlist(id).map(|p| (p.id.clone(), p.name.clone(), lib.songs_of(p)))).collect::<Vec<_>>())
        };
        let v = Arc::new(v);
        self.views.home = Some((key, v.clone()));
        v
    }

    /// Vide les listes en cache quand elles ont plus de 30 s (règles « ajoutés depuis », « pas écoutés depuis »).
    fn expire_views(&mut self) {
        if self.views.since.is_none_or(|t| t.elapsed().as_secs() >= 30) { self.views = LibViews { since: Some(std::time::Instant::now()), ..Default::default() } }
    }

    fn playlists_view(&mut self) -> Arc<Vec<(String, Vec<(Playlist, Vec<Song>)>)>> {
        let key = self.lib_version();
        if let Some((k, v)) = &self.views.playlists && *k == key { return v.clone() }
        let v = {
            let lib = self.core.lib.lock().unwrap();
            let mut groups = vec![(String::new(), lib.playlists.iter().filter(|p| p.folder.is_empty()).map(|p| (p.clone(), lib.songs_of(p))).collect::<Vec<_>>())];
            for f in lib.folders() { let ps = lib.playlists.iter().filter(|p| p.folder == f).map(|p| (p.clone(), lib.songs_of(p))).collect(); groups.push((f, ps)) }
            groups
        };
        let v = Arc::new(v);
        self.views.playlists = Some((key, v.clone()));
        v
    }

    fn playlist_view(&mut self, id: &str) -> Option<Arc<(Playlist, Vec<Song>, Vec<Song>)>> {
        let key = (self.lib_version(), id.to_string());
        if let Some((k, v)) = &self.views.playlist && *k == key { return Some(v.clone()) }
        let v = {
            let lib = self.core.lib.lock().unwrap();
            let p = lib.playlist(id)?.clone();
            let songs = lib.songs_of(&p);
            let missing: Vec<Song> = lib.missing_any(&songs).into_iter().filter(|s| s.youtube_id().is_some()).collect();
            Arc::new((p, songs, missing))
        };
        self.views.playlist = Some((key, v.clone()));
        Some(v)
    }

    fn group_view(&mut self, album: Option<&str>, artist: Option<&str>) -> Arc<(Vec<LocalTrack>, Vec<Song>)> {
        let key = (self.lib_version(), album.map(String::from), artist.map(String::from));
        if let Some((k, v)) = &self.views.group && *k == key { return v.clone() }
        let mut tracks: Vec<LocalTrack> = self.core.lib.lock().unwrap().display_tracks().into_iter()
            .filter(|t| album.is_none_or(|a| t.album == a) && artist.is_none_or(|a| main_artist(&t.artist) == a)).collect();
        tracks.sort_by_cached_key(|t| (if artist.is_some() { norm(&t.album) } else { String::new() }, t.disc_number, t.track_number, norm(&t.title)));
        let songs = tracks.iter().map(|t| t.song()).collect();
        let v = Arc::new((tracks, songs));
        self.views.group = Some((key, v.clone()));
        v
    }

    fn mine_view(&mut self, artist: &str) -> Arc<Vec<Song>> {
        let key = (self.lib_version(), artist.to_string());
        if let Some((k, v)) = &self.views.mine && *k == key { return v.clone() }
        let a = norm(artist);
        let v: Vec<Song> = self.core.lib.lock().unwrap().display_tracks().into_iter().filter(|t| norm(&main_artist(&t.artist)) == a).map(|t| t.song()).collect();
        let v = Arc::new(v);
        self.views.mine = Some((key, v.clone()));
        v
    }

    fn missing_view(&mut self, page: &str, songs: &[Song]) -> Arc<Vec<Song>> {
        let key = (self.lib_version(), page.to_string());
        if let Some((k, v)) = &self.views.missing && *k == key { return v.clone() }
        let v = Arc::new(self.core.lib.lock().unwrap().missing_any(songs));
        self.views.missing = Some((key, v.clone()));
        v
    }

    /// Une rangée de vignettes hors de l'écran : sa place est gardée, rien n'est dessiné ni calculé.
    fn skip_row(ui: &mut Ui, h: f32) -> bool {
        let r = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(ui.available_width(), h));
        if ui.is_rect_visible(r) { return false }
        ui.allocate_exact_size(r.size(), egui::Sense::hover());
        true
    }

    fn page_songs(&mut self, ui: &mut Ui) {
        let view = self.songs_view();
        let (tracks, songs) = (&view.0, &view.1);
        let (bytes, total) = { let lib = self.core.lib.lock().unwrap(); (lib.total_bytes(), lib.tracks.len()) };
        let dur: i64 = tracks.iter().map(|t| t.duration_sec).sum();
        if total == 0 {
            theme::page_title(ui, "Morceaux", "");
            theme::empty_state(ui, ic::MUSIC_NOTES, "Ta bibliothèque est vide", "Cherche des titres et télécharge-les, synchronise ton téléphone (Mes appareils), ou dépose des fichiers dans le dossier MéloDyx.");
            ui.vertical_centered(|ui| { if theme::secondary(ui, ic::FOLDER_OPEN, "Ouvrir le dossier").clicked() { let d = self.core.lib.lock().unwrap().music_dir.clone(); open_path(&d) } });
            return;
        }
        if songs.is_empty() { theme::empty_state(ui, ic::FUNNEL, "Aucun morceau ne correspond", "Change ou efface le filtre."); return }
        self.track_table(ui, songs, Table { album: true, sortable: true, compact: true, ..Default::default() });
        let _ = (dur, bytes);
    }

    fn page_albums(&mut self, ui: &mut Ui) {
        let list = self.albums_view();
        ui.add_space(12.0);
        if list.is_empty() { theme::empty_state(ui, ic::VINYL_RECORD, "Aucun album", "Les albums apparaissent ici quand tes morceaux ont leurs infos d'album."); return }
        let (cols, w) = Self::grid_cols(ui, 190.0);
        for row in list.chunks(cols) {
            if !Self::skip_row(ui, w + 54.0) { ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 20.0;
                for (a, _) in row {
                    // Sous la pochette, l'artiste seul (comme dans Musique)
                    let sub = main_artist(&a[0].artist);
                    let (open, play) = self.tile(ui, w, Art::Song(a[0].song()), false, &a[0].album, &sub, true);
                    if open { self.go(Page::LocalAlbum(a[0].album.clone())) }
                    if play { self.play(a.iter().map(|t| t.song()).collect(), 0, false) }
                }
            }); }
            ui.add_space(16.0);
        }
    }

    /// Artistes comme dans Musique : liste à gauche (pastille ronde, nom), morceaux de l'artiste choisi à droite.
    fn page_artists(&mut self, ui: &mut Ui) {
        let list = self.artists_view();
        if list.is_empty() { theme::empty_state(ui, ic::MICROPHONE_STAGE, "Aucun artiste", "Tes artistes apparaissent ici dès que tu as des morceaux."); return }
        if self.artist_sel.as_ref().is_none_or(|s| !list.iter().any(|(a, _)| a == s)) { self.artist_sel = Some(list[0].0.clone()) }
        let sel = self.artist_sel.clone().unwrap_or_default();
        let full = ui.available_rect_before_wrap();
        let list_w = 250.0;
        let left = egui::Rect::from_min_max(full.min, egui::pos2(full.left() + list_w, full.bottom()));
        let right = egui::Rect::from_min_max(egui::pos2(left.right() + 1.0, full.top()), full.max);
        ui.painter().vline(left.right(), full.y_range(), theme::hairline(ui));
        ui.scope_builder(egui::UiBuilder::new().max_rect(left), |ui| {
            egui::ScrollArea::vertical().id_salt("artistes-liste").auto_shrink([false; 2]).show(ui, |ui| {
                ui.add_space(8.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                for (a, _) in list.iter() {
                    let name = if a.is_empty() { "Artiste inconnu".to_string() } else { a.clone() };
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(list_w - 12.0, 46.0), egui::Sense::click());
                    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, *a == sel, &name));
                    let on = *a == sel;
                    if on { ui.painter().rect_filled(rect, 8, theme::sidebar_sel(ui)); } else if resp.hovered() { ui.painter().rect_filled(rect, 8, theme::hover_fill(ui)); }
                    let c = egui::Rect::from_min_size(rect.left_top() + egui::vec2(8.0, 6.0), egui::vec2(34.0, 34.0));
                    theme::initials(ui, c, &name);
                    theme::paint_text(ui, egui::Rect::from_min_max(egui::pos2(c.right() + 10.0, rect.top()), rect.right_bottom() - egui::vec2(6.0, 0.0)), RichText::new(&name).size(13.0), theme::ink(ui));
                    if resp.clicked() { self.artist_sel = Some(a.clone()) }
                    if resp.double_clicked() { self.go(Page::LocalArtist(a.clone())) }
                }
                ui.add_space(90.0);
            });
        });
        ui.scope_builder(egui::UiBuilder::new().max_rect(right.shrink2(egui::vec2(0.0, 0.0))), |ui| {
            egui::ScrollArea::vertical().id_salt(("artiste", &sel)).auto_shrink([false; 2]).show(ui, |ui| {
                egui::Frame::new().inner_margin(egui::Margin { left: 30, right: 22, top: 18, bottom: 0 }).show(ui, |ui| {
                    let mut tracks = list.iter().find(|(a, _)| *a == sel).map(|(_, t)| t.clone()).unwrap_or_default();
                    tracks.sort_by_key(|t| (norm(&t.album), t.disc_number, t.track_number, norm(&t.title)));
                    let songs: Vec<Song> = tracks.iter().map(|t| t.song()).collect();
                    let name = if sel.is_empty() { "Artiste inconnu".to_string() } else { sel.clone() };
                    // Nom puis boutons à droite ; s'il manque de place, les boutons passent dessous (avant : ils recouvraient le nom)
                    let name_w = ui.fonts_mut(|f| f.layout_no_wrap(name.clone(), egui::FontId::proportional(30.0), Color32::WHITE).size().x) + 20.0;
                    let side = name_w + 240.0 <= ui.available_width();
                    let buttons = |ui: &mut Ui, app: &mut Self| {
                        if theme::primary(ui, ic::PLAY, "Lire").clicked() { app.play(songs.clone(), 0, false) }
                        if theme::secondary(ui, ic::SHUFFLE, "Aléatoire").clicked() { app.play(songs.clone(), 0, true) }
                    };
                    if side {
                        ui.horizontal(|ui| {
                            ui.label(theme::title(&name));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if theme::secondary(ui, ic::SHUFFLE, "Aléatoire").clicked() { self.play(songs.clone(), 0, true) }
                                if theme::primary(ui, ic::PLAY, "Lire").clicked() { self.play(songs.clone(), 0, false) }
                            });
                        });
                    } else {
                        ui.add(egui::Label::new(theme::title(&name)).wrap());
                        ui.add_space(6.0);
                        ui.horizontal(|ui| buttons(ui, self));
                    }
                    // Un bloc par album : pochette et titre, puis ses morceaux
                    let mut albums: Vec<(String, Vec<Song>, i64)> = vec![];
                    for t in &tracks {
                        match albums.last_mut() { Some((al, v, y)) if *al == t.album => { v.push(t.song()); *y = (*y).max(t.year) } _ => albums.push((t.album.clone(), vec![t.song()], t.year)) }
                    }
                    for (album, list, year) in albums {
                        ui.add_space(22.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 14.0;
                            let (r, resp) = ui.allocate_exact_size(egui::vec2(96.0, 96.0), egui::Sense::click());
                            self.cover_at(ui, r, &list[0], 6.0);
                            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !album.is_empty() { self.go(Page::LocalAlbum(album.clone())) }
                            ui.vertical(|ui| {
                                ui.add_space(26.0);
                                ui.label(theme::semibold(if album.is_empty() { "Sans album" } else { &album }).size(15.0));
                                if year > 0 { ui.label(RichText::new(year.to_string()).size(12.0).color(theme::weak(ui))); }
                            });
                        });
                        ui.add_space(6.0);
                        self.track_table(ui, &list, Table { numbers: true, ..Default::default() });
                    }
                    ui.add_space(90.0);
                });
            });
        });
    }

    fn page_local_group(&mut self, ui: &mut Ui, album: Option<&str>, artist: Option<&str>) {
        let view = self.group_view(album, artist);
        let (tracks, songs) = (&view.0, &view.1);
        let title = album.or(artist).unwrap_or("");
        let dur: i64 = tracks.iter().map(|t| t.duration_sec).sum();
        let year = tracks.iter().map(|t| t.year).max().unwrap_or(0);
        let detail = format!("{} titres · {}{}", tracks.len(), format_duration(dur), if year > 0 && album.is_some() { format!(" · {year}") } else { String::new() });
        let art = if artist.is_some() { Art::Name(title.to_string()) } else { songs.first().cloned().map(Art::Song).unwrap_or(Art::Icon(ic::VINYL_RECORD)) };
        let sub = if album.is_some() { tracks.first().map(|t| main_artist(&t.artist)).unwrap_or_default() } else { String::new() };
        let album_id = tracks.iter().find(|t| !t.album_id.is_empty()).map(|t| t.album_id.clone()).filter(|_| album.is_some());
        let artist_id = tracks.iter().find(|t| !t.artist_id.is_empty()).map(|t| t.artist_id.clone());
        let aid = album_id.clone();
        let arid = artist_id.clone().filter(|_| artist.is_some());
        let clicked = self.header(ui, art, if album.is_some() { "ALBUM" } else { "ARTISTE" }, title, &sub, &detail, songs, &mut |app, ui| {
            if let Some(id) = &aid && theme::tool(ui, ic::GLOBE, "Album complet en ligne").clicked() { app.go(Page::Album(id.clone())) }
            if let Some(id) = &arid && theme::tool(ui, ic::GLOBE, "Page de l'artiste").clicked() { app.go(Page::Artist(id.clone())) }
        });
        if clicked && let Some(a) = tracks.first().map(|t| main_artist(&t.artist)) { self.go(Page::LocalArtist(a)) }
        self.track_table(ui, songs, Table { album: artist.is_some(), numbers: album.is_some(), ..Default::default() });
    }

    fn page_playlists(&mut self, ui: &mut Ui) {
        let groups = self.playlists_view();
        let (count, trash) = { let lib = self.core.lib.lock().unwrap(); (lib.playlists.len(), lib.trash.len()) };
        let _ = count;
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.new_name).hint_text("Nom de la nouvelle playlist").desired_width(240.0).margin(egui::vec2(8.0, 6.0)));
            if theme::primary(ui, ic::PLUS, "Créer").clicked() && !self.new_name.trim().is_empty() {
                let n = std::mem::take(&mut self.new_name);
                let id = self.core.lib.lock().unwrap().create(n.trim(), &[]);
                self.go(Page::Playlist(id));
            }
            if theme::tool(ui, ic::SPARKLE, "Intelligente").on_hover_text("Se remplit toute seule selon des règles (artiste, écoutes, date…)").clicked() {
                let id = self.core.lib.lock().unwrap().create_smart(if self.new_name.trim().is_empty() { "Playlist intelligente" } else { self.new_name.trim() }, SmartRules::default());
                self.new_name.clear();
                self.go(Page::Playlist(id));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if trash > 0 && theme::tool(ui, ic::TRASH, &format!("Supprimées récemment ({trash})")).clicked() { self.go(Page::Trash) }
            });
        });
        ui.add_space(14.0);
        let (cols, w) = Self::grid_cols(ui, 160.0);
        for (folder, ps) in groups.iter() {
            if ps.is_empty() { continue }
            if !folder.is_empty() { self.section_head(ui, &format!("{}  {folder}", ic::FOLDER), None) }
            for row in ps.chunks(cols) {
                if !Self::skip_row(ui, w + 44.0) { ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 22.0;
                    for (p, songs) in row {
                        let art = if p.is_favorites() { Art::Icon(ic::HEART) } else { songs.first().cloned().map(Art::Song).unwrap_or(Art::Icon(if p.is_smart() { ic::SPARKLE } else { ic::MUSIC_NOTES_SIMPLE })) };
                        let sub = if p.is_smart() { format!("Intelligente · {}", plural(songs.len(), "titre")) } else { plural(songs.len(), "titre") };
                        let (open, play) = self.tile(ui, w, art, false, &p.name, &sub, !songs.is_empty());
                        if open { self.go(Page::Playlist(p.id.clone())) }
                        if play { self.play(songs.clone(), 0, false) }
                    }
                }); }
                ui.add_space(16.0);
            }
        }
        self.import_box(ui);
    }

    fn page_playlist(&mut self, ui: &mut Ui, id: &str) {
        let Some(view) = self.playlist_view(id) else { theme::empty_state(ui, ic::PLAYLIST, "Playlist introuvable", "Elle a peut-être été supprimée sur un autre appareil."); return };
        let (p, songs, missing) = (&view.0, &view.1, &view.2);
        let total: i64 = songs.iter().map(|s| s.dur).sum();
        let art = if p.is_favorites() { Art::Icon(ic::HEART) } else { songs.first().cloned().map(Art::Song).unwrap_or(Art::Icon(if p.is_smart() { ic::SPARKLE } else { ic::MUSIC_NOTES_SIMPLE })) };
        let kind = if p.is_smart() { "PLAYLIST INTELLIGENTE" } else { "PLAYLIST" };
        let pinned = self.core.settings.lock().unwrap().pins.contains(&p.id);
        let pp = p.clone();
        let songs2 = view.clone();
        self.header(ui, art, kind, &p.name, &p.folder, &format!("{} titres · {}", songs.len(), format_duration(total)), songs, &mut |app, ui| {
            if !missing.is_empty() && theme::tool(ui, ic::DOWNLOAD_SIMPLE, &format!("Télécharger les {} manquants", missing.len())).clicked() {
                let n = app.core.enqueue_for(missing.clone(), Some(pp.id.clone()));
                app.core.say(format!("{n} titre(s) à télécharger"));
            }
            let r = theme::tool(ui, ic::DOTS_THREE, "");
            egui::Popup::menu(&r).show(|ui| {
                if !pp.is_favorites() && ui.button(format!("{}  Renommer", ic::PENCIL_SIMPLE)).clicked() { app.rename = Some((pp.id.clone(), pp.name.clone())); ui.close() }
                if ui.button(format!("{}  {}", ic::PUSH_PIN, if pinned { "Désépingler de l'accueil" } else { "Épingler à l'accueil" })).clicked() {
                    { let mut s = app.core.settings.lock().unwrap(); if pinned { s.pins.retain(|x| x != &pp.id) } else { s.pins.insert(0, pp.id.clone()) } }
                    app.core.save_settings();
                    ui.close();
                }
                if !pp.removed_entries.is_empty() && ui.button(format!("{}  Remettre les {} retirés", ic::ARROW_COUNTER_CLOCKWISE, pp.removed_entries.len())).clicked() { app.core.lib.lock().unwrap().restore_removed(&pp.id); ui.close() }
                if ui.button(format!("{}  Exporter en M3U…", ic::EXPORT)).clicked() {
                    ui.close();
                    if let Some(path) = rfd::FileDialog::new().set_file_name(format!("{}.m3u", pp.name)).save_file() {
                        let lib = app.core.lib.lock().unwrap();
                        let mut out = format!("#EXTM3U\n#PLAYLIST:{}\n", pp.name);
                        for s in &songs2.1 {
                            out += &format!("#EXTINF:{},{} - {}\n", s.dur, s.artist, s.title);
                            out += &lib.find_song(s).map(|t| lib.path_of(t).display().to_string()).unwrap_or(format!("https://music.youtube.com/watch?v={}", s.id));
                            out.push('\n');
                        }
                        if let Err(e) = std::fs::write(path, out) { app.core.say(format!("Export impossible : {e}")) }
                    }
                }
                if !pp.is_favorites() {
                    ui.separator();
                    if ui.button(format!("{}  Supprimer la playlist", ic::TRASH)).clicked() { app.core.lib.lock().unwrap().delete_playlist(&pp.id); app.core.say("Playlist mise à la corbeille (30 jours)"); app.go(Page::Playlists); ui.close() }
                }
            });
        });
        // Options de synchronisation
        ui.horizontal_wrapped(|ui| {
            let mut auto_dl = p.auto_download;
            if theme::toggle(ui, &mut auto_dl).changed() { self.core.lib.lock().unwrap().set_sync_options(&p.id, p.auto_sync, auto_dl) }
            ui.label("Télécharger les nouveaux titres");
            if p.can_sync() {
                ui.add_space(16.0);
                let mut auto_sync = p.auto_sync;
                if theme::toggle(ui, &mut auto_sync).changed() { self.core.lib.lock().unwrap().set_sync_options(&p.id, auto_sync, p.auto_download) }
                ui.label("Synchronisée avec la source");
            }
        });
        if let Some(mut r) = p.smart.clone() {
            let mut changed = false;
            theme::group(ui, "Règles", |g| {
                changed |= g.row("Artiste contient", "", |ui| ui.add(egui::TextEdit::singleline(&mut r.artist).desired_width(220.0)).changed());
                changed |= g.row("Album contient", "", |ui| ui.add(egui::TextEdit::singleline(&mut r.album).desired_width(220.0)).changed());
                changed |= g.row("Titre contient", "", |ui| ui.add(egui::TextEdit::singleline(&mut r.title).desired_width(220.0)).changed());
                changed |= g.toggle("Favoris seulement", "", &mut r.favorites_only);
                changed |= g.row("Écoutés au moins", "", |ui| ui.add(egui::DragValue::new(&mut r.min_plays).range(0..=500).suffix(" fois")).changed());
                changed |= g.row("Ajoutés depuis", "0 = sans limite", |ui| ui.add(egui::DragValue::new(&mut r.added_within_days).range(0..=3650).suffix(" jours")).changed());
                changed |= g.row("Pas écoutés depuis", "0 = sans limite", |ui| ui.add(egui::DragValue::new(&mut r.not_played_for_days).range(0..=3650).suffix(" jours")).changed());
                changed |= g.row("Années", "0 = sans limite", |ui| {
                    let a = ui.add(egui::DragValue::new(&mut r.year_to).range(0..=2100)).changed();
                    ui.label("à");
                    a | ui.add(egui::DragValue::new(&mut r.year_from).range(0..=2100)).changed()
                });
                let orders = [("ADDED", "Date d'ajout"), ("MOST_PLAYED", "Les plus écoutés"), ("RECENTLY_PLAYED", "Écoutés récemment"), ("TITLE", "Titre"), ("ARTIST", "Artiste"), ("YEAR", "Année")];
                changed |= g.choice("Ordre", "", &mut r.sort, &orders);
                changed |= g.row("Limite", "0 = sans limite", |ui| ui.add(egui::DragValue::new(&mut r.limit).range(0..=1000).suffix(" titres")).changed());
            });
            if changed { self.core.lib.lock().unwrap().set_smart(&p.id, r) }
            ui.add_space(12.0);
        }
        ui.add_space(8.0);
        if songs.is_empty() {
            theme::empty_state(ui, ic::MUSIC_NOTES_PLUS, "Playlist vide", "Ajoute des titres avec le menu ••• ou un clic droit sur un morceau.");
            return;
        }
        let editable = !p.is_smart();
        self.track_table(ui, songs, Table { album: true, playlist: editable.then(|| p.id.clone()), reorder: editable, ..Default::default() });
        if editable { theme::footnote(ui, "Glisse un morceau pour changer sa place.") }
    }

    /// Nombre de copies en trop, recompté en arrière-plan quand la bibliothèque change (au plus toutes les 5 s).
    fn extra_copies(&self) -> usize {
        use std::sync::atomic::Ordering::SeqCst;
        let (seen, n) = *self.dup_count.lock().unwrap();
        if self.core.lib.lock().unwrap().version != seen && !self.dup_busy.swap(true, SeqCst) {
            let (core, out, busy) = (self.core.clone(), self.dup_count.clone(), self.dup_busy.clone());
            std::thread::spawn(move || {
                let (v, tracks, uses) = { let l = core.lib.lock().unwrap(); (l.version, l.display_tracks(), l.uses()) };
                let n = crate::library::find_duplicates(tracks, &uses).iter().map(|g| g.len() - 1).sum();
                *out.lock().unwrap() = (v, n);
                core.repaint();
                std::thread::sleep(std::time::Duration::from_secs(5));
                busy.store(false, SeqCst);
            });
        }
        n
    }

    fn page_duplicates(&mut self, ui: &mut Ui) {
        theme::page_title(ui, "Doublons", "");
        if self.dups.is_none() { self.dups = Some(self.core.lib.lock().unwrap().duplicates()) }
        let groups = self.dups.clone().unwrap_or_default();
        if groups.is_empty() { theme::empty_state(ui, ic::CHECK_CIRCLE, "Aucun doublon", "Chaque morceau n'est qu'une fois sur l'ordinateur."); return }
        ui.label(RichText::new(format!("{} en plusieurs exemplaires. La meilleure copie est en premier ; supprimer garde ses places dans les playlists, et la suppression vaut pour tes autres appareils.", plural(groups.len(), "titre"))).color(theme::weak(ui)));
        ui.add_space(8.0);
        if theme::primary(ui, ic::CHECK, &format!("Garder la meilleure copie partout ({} fichiers en moins)", groups.iter().map(|g| g.len() - 1).sum::<usize>())).clicked() {
            self.confirm = Some(Confirm { title: "Supprimer les copies en double ?".into(), button: "Supprimer", act: Act::KeepBest,
                text: format!("{} effacés, ici et sur tes appareils jumelés. La meilleure copie de chaque titre reste.", plural(groups.iter().map(|g| g.len() - 1).sum::<usize>(), "fichier")) });
            return;
        }
        let mut action: Option<(String, Vec<String>)> = None;
        let uses = self.core.lib.lock().unwrap().uses();
        for g in &groups {
            theme::group(ui, &format!("{} — {}", g[0].title, g[0].artist), |gr| {
                for (i, t) in g.iter().enumerate().take(6) {
                    let n = uses.get(&t.id).copied().unwrap_or(0);
                    let help = format!("{} kbit/s · {}:{:02} · {} playlist(s) · {}", t.bitrate_kbps, t.duration_sec / 60, t.duration_sec % 60, n, t.file_name);
                    gr.row(&format!("{}{}", t.ext().to_uppercase(), if i == 0 { "  · meilleure" } else { "" }), &help, |ui| {
                        if theme::tool(ui, "", "Garder celle-ci").clicked() { action = Some((t.id.clone(), g.iter().filter(|o| o.id != t.id).map(|o| o.id.clone()).collect())) }
                    });
                }
                if g.len() > 6 { gr.row(&format!("… et {} de plus", plural(g.len() - 6, "copie")), "", |_| {}) }
            });
        }
        if let Some((keep, others)) = action {
            let (n, folder) = { let mut l = self.core.lib.lock().unwrap(); (l.keep_only(&keep, &others), l.music_dir.is_dir()) };
            self.core.say(match n { 0 if folder => COPIES_CHANGED.to_string(), 0 => NO_FOLDER.to_string(), 1 => "Copie en double supprimée".into(), n => format!("{n} copies en double supprimées") });
            self.dups = None;
        }
    }

    /// État de la bibliothèque, une ligne par vérification, et le journal des échanges.
    fn page_health(&mut self, ui: &mut Ui) {
        use crate::sante::{Kind, Level};
        const SHOWN: usize = 30;
        theme::page_title(ui, "Santé", "");
        let extra = self.extra_copies();
        let s = self.core.health.summary.lock().unwrap().clone();
        // Tenu à jour tant que la page est ouverte
        if self.health_at.is_none_or(|t| t.elapsed().as_secs() >= 5) || (s.version != self.lib_version() && self.health_at.is_some_and(|t| t.elapsed().as_secs() >= 1)) {
            self.health_at = Some(std::time::Instant::now());
            self.core.refresh_health_soon();
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_secs(5));
        if !s.ready { ui.label(RichText::new("Vérification…").color(theme::weak(ui))); return }
        let lines = self.core.health_lines(extra);
        let bad = lines.iter().filter(|l| l.level == Level::Warn).count();
        let green = Color32::from_rgb(52, 168, 83);
        let color = |l: Level, ui: &Ui| match l { Level::Good => green, Level::Info => theme::weak(ui), Level::Warn => ui.visuals().warn_fg_color };
        let (icon, tint, big, small) = if bad == 0 { (ic::CHECK_CIRCLE, green, "Tout est en ordre".to_string(), "Rien à faire pour le moment.") }
            else { (ic::WARNING, ui.visuals().warn_fg_color, plural(bad, "point").to_string() + " à regarder", "Rien n'est supprimé ni changé tant que tu ne cliques pas.") };
        egui::Frame::new().fill(tint.gamma_multiply(0.14)).corner_radius(12).inner_margin(14).show(ui, |ui| {
            ui.set_width(ui.available_width().min(760.0));
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon).size(30.0).color(tint));
                ui.vertical(|ui| { ui.label(theme::semibold(big).size(15.0)); ui.label(RichText::new(small).size(12.0).color(theme::weak(ui))); });
            });
        });

        let running = self.core.health.running.lock().unwrap().is_some();
        let failed: Vec<Song> = self.core.downloads.snapshot().into_iter().filter(|j| matches!(j.state, crate::downloads::JobState::Failed(_))).map(|j| j.song).collect();
        theme::group(ui, "Vérifications", |g| {
            for l in &lines {
                let tint = color(l.level, g.ui());
                let icon = match l.level { Level::Good => ic::CHECK_CIRCLE, Level::Info => ic::INFO, Level::Warn => ic::WARNING };
                g.line(icon, tint, &l.title, &l.detail, |ui| match l.kind {
                    Kind::Duplicates => if extra > 0 && theme::secondary(ui, "", "Voir et choisir").clicked() { self.dups = None; self.go(Page::Duplicates) },
                    Kind::Missing => if l.level == Level::Warn && s.missing.iter().any(|x| x.youtube_id().is_some()) && theme::secondary(ui, ic::DOWNLOAD_SIMPLE, "Retélécharger").clicked() {
                        let n = self.core.enqueue(s.missing.clone());
                        self.core.say(if n == 0 { "Déjà demandé".to_string() } else { format!("{} à télécharger", plural(n, "titre")) });
                        self.health_at = None;
                    },
                    Kind::Damaged => if running { if theme::tool(ui, "", "Arrêter").clicked() { self.core.health.stop.store(true, std::sync::atomic::Ordering::SeqCst) } }
                        else if s.folder && s.tracks > 0 && s.checked_full < s.tracks && theme::tool(ui, "", "Vérifier à fond").on_hover_text(format!("Lit chaque morceau en entier : environ {} min. Tu peux continuer à écouter, et arrêter quand tu veux.", ((s.tracks - s.checked_full) / 100).max(1))).clicked() {
                            let c = self.core.clone();
                            std::thread::spawn(move || c.check_files(true));
                        },
                    Kind::Blocked => if self.core.downloads.blocked().is_some() { if theme::secondary(ui, "", "Voir").clicked() { self.go(Page::Downloads) } }
                        else if !failed.is_empty() && theme::secondary(ui, ic::ARROWS_CLOCKWISE, "Réessayer").clicked() { self.core.downloads.retry_failed(); self.health_at = None },
                    Kind::Loops => if l.level == Level::Warn && theme::tool(ui, "", "Compris").clicked() { let c = self.core.clone(); std::thread::spawn(move || c.loops_seen()); },
                    Kind::Device(i) => if let Some(p) = s.devices.get(i).and_then(|d| self.core.settings.lock().unwrap().peers.iter().find(|p| p.id == d.id).cloned()) {
                        let busy = matches!(self.core.peer_states.lock().unwrap().get(&p.id), Some(PeerState::Syncing(_)));
                        if !busy && theme::tool(ui, ic::ARROWS_CLOCKWISE, "Synchroniser").clicked() { let c = self.core.clone(); std::thread::spawn(move || c.sync_with(&p)); }
                    },
                    Kind::Disk => {}
                });
            }
        });

        if !s.damaged.is_empty() {
            theme::group(ui, "Fichiers abîmés", |g| {
                for (t, why) in s.damaged.iter().take(SHOWN) {
                    g.line("", Color32::TRANSPARENT, &format!("{} — {}", t.title, t.artist), &capital(why), |ui| {
                        if theme::tool(ui, "", "C'est normal").on_hover_text("Ne plus signaler ce fichier").clicked() { let (c, n) = (self.core.clone(), t.file_name.clone()); std::thread::spawn(move || c.accept_file(&n)); }
                        if t.song().youtube_id().is_none() {
                            if theme::tool(ui, "", "Montrer").clicked() { let p = self.core.lib.lock().unwrap().path_of(t); reveal(&p) }
                        } else if self.core.downloads.is_queued(&t.id) { ui.label(RichText::new("Copie neuve demandée").size(12.0).color(theme::weak(ui))); }
                        else if theme::secondary(ui, ic::DOWNLOAD_SIMPLE, "Retélécharger").clicked() { self.core.repair(std::slice::from_ref(&t.id)); }
                    });
                }
                if s.damaged.len() > SHOWN { g.row(&format!("… et {} de plus", s.damaged.len() - SHOWN), "", |_| {}) }
            });
            theme::footnote(ui, "Le fichier actuel reste en place jusqu'à ce que la copie neuve soit arrivée.");
        }
        if !s.missing.is_empty() && !s.wifi_only {
            theme::group(ui, "Fichiers manquants", |g| {
                for x in s.missing.iter().take(SHOWN) {
                    let help = if x.youtube_id().is_some() { "" } else { "Ajouté à la main : pas de lien pour le retélécharger" };
                    g.line("", Color32::TRANSPARENT, &format!("{} — {}", x.title, x.artist), help, |ui| {
                        if theme::tool(ui, "", "Oublier").on_hover_text("Ne plus le signaler ni le redemander").clicked() { let (c, x) = (self.core.clone(), x.clone()); std::thread::spawn(move || c.forget_lost(&[x])); }
                        if x.youtube_id().is_some() && theme::secondary(ui, ic::DOWNLOAD_SIMPLE, "Retélécharger").clicked() { self.core.enqueue(vec![x.clone()]); self.health_at = None }
                    });
                }
                if s.missing.len() > SHOWN { g.row(&format!("… et {} de plus", s.missing.len() - SHOWN), "", |_| {}) }
            });
        }
        if !failed.is_empty() {
            let why: HashMap<String, String> = self.core.downloads.failed().into_iter().collect();
            theme::group(ui, "Titres bloqués", |g| {
                for x in failed.iter().take(SHOWN) {
                    g.line("", Color32::TRANSPARENT, &format!("{} — {}", x.title, x.artist), &why.get(&x.id).map(|e| friendly(e)).unwrap_or_default(), |ui| {
                        if theme::tool(ui, "", "Ne plus demander").clicked() { let (c, x) = (self.core.clone(), x.clone()); std::thread::spawn(move || c.never_ask(vec![x])); }
                        if theme::secondary(ui, ic::ARROWS_CLOCKWISE, "Réessayer").clicked() { self.core.downloads.retry(&x.id); self.health_at = None }
                    });
                }
                if failed.len() > SHOWN { g.row(&format!("… et {} de plus", failed.len() - SHOWN), "", |_| {}) }
            });
        }
        let refused = self.core.health.refused();
        if !refused.is_empty() {
            ui.add_space(10.0);
            egui::CollapsingHeader::new(RichText::new(format!("Mis de côté ({})", refused.len())).color(theme::weak(ui))).id_salt("mis-de-cote").show(ui, |ui| {
                theme::group(ui, "", |g| for x in &refused {
                    g.line("", Color32::TRANSPARENT, &format!("{} — {}", x.title, x.artist), "", |ui| if theme::tool(ui, "", "Redemander").clicked() {
                        if self.core.enqueue(vec![x.clone()]) > 0 { self.core.say("Titre à télécharger") }
                        self.health_at = None;
                    });
                });
            });
        }

        let journal = self.core.health.journal();
        theme::group(ui, "Journal des échanges", |g| {
            if journal.is_empty() { g.full(|ui| { ui.label(RichText::new("Les morceaux reçus, envoyés ou refusés entre tes appareils s'afficheront ici.").color(theme::weak(ui))); }) }
            for (i, e) in journal.iter().enumerate() {
                g.full(|ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(theme::semibold(&e.name));
                        let when = chrono::DateTime::from_timestamp_millis(e.at).map(|t| t.with_timezone(&chrono::Local).format("%d/%m à %H:%M").to_string()).unwrap_or_default();
                        ui.label(RichText::new(when).size(11.0).color(theme::weak(ui)));
                    });
                    let mut parts = vec![];
                    if e.received > 0 { parts.push(format!("{} reçu{}", plural(e.received, "morceau"), if e.received > 1 { "s" } else { "" })) }
                    if e.sent > 0 { parts.push(format!("{} envoyé{}", plural(e.sent, "morceau"), if e.sent > 1 { "s" } else { "" })) }
                    if !e.refused.is_empty() { parts.push(format!("{} refusé{}", plural(e.refused.len(), "morceau"), if e.refused.len() > 1 { "s" } else { "" })) }
                    if !parts.is_empty() {
                        egui::CollapsingHeader::new(RichText::new(parts.join(", ")).size(12.5)).id_salt(("echange", i, e.peer.as_str())).show(ui, |ui| {
                            let mut list = |head: &str, titles: &[String], n: usize| if n > 0 {
                                let more = if n > titles.len() { format!(", et {} de plus", n - titles.len()) } else { String::new() };
                                ui.label(RichText::new(format!("{head} : {}{more}", titles.join(", "))).size(12.0).color(theme::weak(ui)));
                            };
                            list("Arrivés ici", &e.received_titles, e.received);
                            list("Partis", &e.sent_titles, e.sent);
                            for (t, why) in &e.refused { ui.label(RichText::new(format!("Refusé : « {t} », {why}")).size(12.0).color(ui.visuals().warn_fg_color)); }
                        });
                    }
                    if !e.error.is_empty() { ui.label(RichText::new(&e.error).size(12.0).color(ui.visuals().warn_fg_color)); }
                });
            }
        });
    }

    fn page_trash(&mut self, ui: &mut Ui) {
        theme::page_title(ui, "Supprimées récemment", "");
        let trash = self.core.lib.lock().unwrap().trash.clone();
        if trash.is_empty() { theme::empty_state(ui, ic::TRASH, "La corbeille est vide", "Les playlists supprimées restent ici 30 jours."); return }
        theme::group(ui, "", |g| {
            for p in &trash {
                g.row(&p.name, &format!("{} titres", p.entries.len()), |ui| { if theme::tool(ui, ic::ARROW_COUNTER_CLOCKWISE, "Restaurer").clicked() { self.core.lib.lock().unwrap().restore_deleted(&p.id) } });
            }
        });
        ui.add_space(10.0);
        if theme::danger(ui, ic::TRASH, "Vider la corbeille").clicked() {
            self.confirm = Some(Confirm { title: "Vider la corbeille ?".into(), text: format!("{} effacées pour de bon.", plural(trash.len(), "playlist")), button: "Vider", act: Act::EmptyTrash });
        }
    }

    fn page_online_album(&mut self, ui: &mut Ui, id: &str) {
        let key = format!("album:{id}");
        let idc = id.to_string();
        match self.fetch_page(&key, move || youtube::album(&idc)) {
            None => { ui.add_space(30.0); ui.spinner(); }
            Some(Err(e)) => theme::empty_state(ui, ic::CLOUD_SLASH, "Album indisponible", &e),
            Some(Ok(p)) => {
                let missing = self.missing_view(&key, &p.songs);
                let pid = id.to_string();
                let pp = p.clone();
                let detail = [p.subtitle.clone(), p.second_subtitle.clone()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
                let clicked = self.header(ui, Art::Url(p.thumb.clone()), "ALBUM", &p.title, p.artist_name.as_deref().unwrap_or(""), &detail, &p.songs, &mut |app, ui| {
                    if missing.is_empty() { ui.label(RichText::new(format!("{}  Sur l'ordinateur", ic::CHECK_CIRCLE)).color(Color32::from_rgb(52, 170, 90))); }
                    else if theme::tool(ui, ic::DOWNLOAD_SIMPLE, &format!("Télécharger ({})", missing.len())).clicked() { app.core.enqueue(missing.to_vec()); }
                    if theme::tool(ui, ic::PLUS, "Ajouter aux playlists").clicked() {
                        app.core.lib.lock().unwrap().save_imported(&pp.title, &format!("yt:{}", pp.playlist_id.clone().unwrap_or(pid.clone())), &pp.songs, None);
                        app.core.say("Enregistré dans tes playlists");
                    }
                });
                if clicked && let Some(a) = p.artist_id.clone() { self.go(Page::Artist(a)) }
                self.track_table(ui, &p.songs, Table { numbers: false, ..Default::default() });
                for s in &p.shelves { self.shelf(ui, s) }
            }
        }
    }

    fn page_online_playlist(&mut self, ui: &mut Ui, id: &str) {
        let key = format!("playlist:{id}");
        let idc = id.to_string();
        match self.fetch_page(&key, move || youtube::playlist(&idc)) {
            None => { ui.add_space(30.0); ui.spinner(); }
            Some(Err(e)) => theme::empty_state(ui, ic::CLOUD_SLASH, "Playlist indisponible", &e),
            Some(Ok(p)) => {
                let source = format!("yt:{}", p.playlist_id.clone().unwrap_or(id.to_string()));
                let pp = p.clone();
                self.header(ui, Art::Url(p.thumb.clone()), "PLAYLIST", &p.title, p.artist_name.as_deref().unwrap_or(""), &format!("{} titres", p.songs.len()), &p.songs, &mut |app, ui| {
                    if theme::tool(ui, ic::PLUS, "Enregistrer").on_hover_text("Reste synchronisée avec YouTube").clicked() { app.core.lib.lock().unwrap().save_imported(&pp.title, &source, &pp.songs, Some(false)); app.core.say("Playlist enregistrée") }
                    if theme::tool(ui, ic::DOWNLOAD_SIMPLE, "Enregistrer et télécharger").clicked() {
                        let (pid, _) = app.core.lib.lock().unwrap().save_imported(&pp.title, &source, &pp.songs, Some(true));
                        app.core.enqueue_for(pp.songs.clone(), Some(pid));
                    }
                });
                self.track_table(ui, &p.songs, Table { album: true, ..Default::default() });
            }
        }
    }

    fn page_artist(&mut self, ui: &mut Ui, id: &str) {
        let key = format!("artist:{id}");
        let idc = id.to_string();
        match self.fetch_page(&key, move || youtube::artist(&idc)) {
            None => { ui.add_space(30.0); ui.spinner(); }
            Some(Err(e)) => theme::empty_state(ui, ic::CLOUD_SLASH, "Artiste indisponible", &e),
            Some(Ok(p)) => {
                let art = if p.thumb.is_empty() { Art::Name(p.title.clone()) } else { Art::Url(p.thumb.clone()) };
                let radio = p.radio_id.clone();
                self.header(ui, art, "ARTISTE", &p.title, "", &p.subtitle, &[], &mut |app, ui| {
                    if let Some(r) = radio.clone() && theme::primary(ui, ic::RADIO, "Radio de l'artiste").clicked() {
                        app.start_radio(None, None, Some(r));
                    }
                });
                let mine = self.mine_view(&p.title);
                if !mine.is_empty() {
                    let title = p.title.clone();
                    self.section_head(ui, "Sur ton ordinateur", Some(Page::LocalArtist(main_artist(&title))));
                    let first: Vec<Song> = mine.iter().take(6).cloned().collect();
                    self.song_grid(ui, &first, 6);
                }
                for s in &p.shelves { self.shelf(ui, s) }
                if !p.description.is_empty() {
                    self.section_head(ui, "À propos", None);
                    ui.scope(|ui| { ui.set_max_width(760.0); ui.label(RichText::new(&p.description).color(theme::weak(ui))); });
                }
            }
        }
    }

    fn page_browse(&mut self, ui: &mut Ui, id: &str, params: Option<String>, title: &str) {
        theme::page_title(ui, title, "");
        let key = format!("browse:{id}:{}", params.clone().unwrap_or_default());
        let idc = id.to_string();
        match self.fetch_page(&key, move || youtube::page(&idc, params.as_deref())) {
            None => { ui.add_space(30.0); ui.spinner(); }
            Some(Err(e)) => theme::empty_state(ui, ic::CLOUD_SLASH, "Page indisponible", &e),
            Some(Ok(p)) => {
                if !p.songs.is_empty() { self.track_table(ui, &p.songs, Table { album: true, ..Default::default() }) }
                for s in &p.shelves {
                    if s.items.iter().all(|i| i.kind == Kind::Mood) {
                        self.section_head(ui, &s.title, None);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(10.0, 10.0);
                            for (k, it) in s.items.iter().enumerate() {
                                let c = theme::ACCENTS[k % 7].2;
                                let (rect, resp) = ui.allocate_exact_size(egui::vec2(180.0, 52.0), egui::Sense::click());
                                ui.painter().rect_filled(rect, 10, if resp.hovered() { c } else { c.gamma_multiply(0.85) });
                                theme::paint_text(ui, rect.shrink2(egui::vec2(14.0, 0.0)), theme::w(&it.title, 650.0).size(14.0), Color32::WHITE);
                                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() { self.go(Page::Browse(it.id.clone(), it.params.clone(), it.title.clone())) }
                            }
                        });
                    } else { self.shelf(ui, s) }
                }
            }
        }
    }

    fn page_downloads(&mut self, ui: &mut Ui) {
        let jobs = self.core.downloads.snapshot();
        theme::page_title(ui, "Téléchargements", &if jobs.is_empty() { String::new() } else { format!("{} en cours ou en attente", jobs.len()) });
        let st = self.core.tools_status.lock().unwrap().clone();
        if !st.is_empty() { ui.label(RichText::new(format!("{}  {st}", ic::INFO)).color(accent())); ui.add_space(6.0); }
        if let Some(e) = self.core.downloads.cookie_error.lock().unwrap().clone() {
            ui.label(RichText::new(format!("{}  Les cookies du navigateur n'ont pas pu être lus, MéloDyx télécharge sans eux. (macOS peut refuser à MéloDyx l'accès aux données du navigateur.) Détail : {e}", ic::INFO)).size(11.0).color(theme::weak(ui)));
            ui.add_space(6.0);
        }
        if let Some(b) = self.core.downloads.blocked() { self.robot_check(ui, &b) }
        // Boutons seulement quand ils servent : rien en attente → pas de « Mettre en pause » ni de « Réessayer »
        let mut paused = *self.core.downloads.paused.lock().unwrap();
        let failed = jobs.iter().any(|j| matches!(j.state, crate::downloads::JobState::Failed(_)));
        if !jobs.is_empty() || paused { ui.horizontal(|ui| {
            let (icon, label) = if paused { (ic::PLAY, "Reprendre") } else { (ic::PAUSE, "Mettre en pause") };
            if theme::tool(ui, icon, label).clicked() { paused = !paused; *self.core.downloads.paused.lock().unwrap() = paused }
            if failed && theme::tool(ui, ic::ARROWS_CLOCKWISE, "Réessayer les échecs").clicked() { self.core.downloads.retry_failed() }
            if !jobs.is_empty() && theme::danger(ui, ic::X, "Tout annuler").clicked() { self.core.downloads.clear() }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { ui.label(RichText::new(format!("yt-dlp {}", self.core.ytdlp_version())).size(11.0).color(theme::weak(ui))); });
        }); }
        if jobs.is_empty() { theme::empty_state(ui, ic::DOWNLOAD_SIMPLE, "Rien à télécharger", "Les titres que tu télécharges apparaissent ici pendant le téléchargement."); return }
        ui.add_space(6.0);
        let blocked = self.core.downloads.blocked().is_some();
        theme::group(ui, "", |g| {
            for j in jobs {
                let help = match &j.state {
                    crate::downloads::JobState::Waiting => "En attente".to_string(),
                    crate::downloads::JobState::Running(p) => format!("{} %", (p * 100.0).round()),
                    crate::downloads::JobState::Finishing => "Pochette et infos…".to_string(),
                    crate::downloads::JobState::Failed(e) => format!("Échec : {e}"),
                };
                g.row(&format!("{} — {}", j.song.title, j.song.artist), &help, |ui| {
                    if theme::icon_button(ui, ic::X, 13.0, theme::weak(ui)).on_hover_text("Annuler").clicked() { self.core.downloads.cancel(&j.song.id) }
                    // Bloqué par YouTube : chaque titre peut servir à la vérification, ouvert dans le navigateur choisi
                    if blocked && let Some(id) = j.song.youtube_id() {
                        let id = id.to_string();
                        let r = theme::icon_button(ui, ic::GLOBE, 14.0, accent()).on_hover_text("Ouvrir ce titre dans le navigateur pour la vérification");
                        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Ouvrir pour la vérification"));
                        if r.clicked() {
                            open_in_browser(&self.robot_browser(), &robot_url(&id, &id));
                            self.robot_video = id;
                        }
                    }
                    if let crate::downloads::JobState::Running(p) = j.state { ui.add(egui::ProgressBar::new(p).desired_width(160.0).desired_height(6.0).fill(accent()).corner_radius(3)); }
                });
            }
        });
    }

    /// YouTube demande de « confirmer que tu n'es pas un robot » : comme sur Android, la vérification se fait sans
    /// compte en ouvrant la vidéo refusée dans un navigateur ; yt-dlp reprend ensuite les cookies de ce navigateur.
    /// Navigateur de la vérification : celui choisi dans l'encadré, sinon celui des réglages, sinon le premier installé.
    fn robot_browser(&self) -> String {
        let browsers = cookie_browsers();
        let ok = |b: &str| !b.is_empty() && browsers.iter().any(|(id, _)| *id == b);
        if ok(&self.robot_browser) { return self.robot_browser.clone() }
        let saved = self.core.settings.lock().unwrap().cookies_browser.clone();
        if ok(&saved) { return saved }
        browsers.first().map(|(id, _)| id.to_string()).unwrap_or_default()
    }

    fn robot_check(&mut self, ui: &mut Ui, b: &crate::downloads::Blocked) {
        let browsers = cookie_browsers();
        let mut chosen = self.robot_browser();
        theme::group(ui, "YouTube demande une vérification", |g| {
            g.full(|ui| {
                ui.label(RichText::new(format!("{}  YouTube refuse les téléchargements de cet ordinateur tant qu'on n'a pas « confirmé ne pas être un robot » (depuis {}). Les titres attendent, rien n'est perdu : nouvel essai automatique à {}.",
                    ic::WARNING, ago(b.since), chrono::DateTime::from_timestamp_millis(b.next_try).map(|t| t.with_timezone(&chrono::Local).format("%H:%M").to_string()).unwrap_or_default()))
                    .color(ui.visuals().warn_fg_color));
                ui.add_space(4.0);
                ui.label(RichText::new("Pas besoin de compte : 1. ouvre la vidéo dans ton navigateur et lance-la quelques secondes (réponds à la vérification si YouTube en montre une) ; 2. touche « C'est fait ». MéloDyx reprend alors les cookies YouTube de ce navigateur, sur cet ordinateur seulement. Si le navigateur aussi demande de se connecter, c'est l'adresse internet de la maison qui est bloquée : sans compte il n'y a rien à valider, il faut attendre (essai automatique toutes les 30 min) ; ou bien connecte-toi à YouTube dans ce navigateur (un compte secondaire suffit), puis « C'est fait » : MéloDyx utilisera cette connexion.").color(theme::weak(ui)));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let l = ui.label(RichText::new("Vidéo à ouvrir").color(theme::weak(ui)));
                    ui.add(egui::TextEdit::singleline(&mut self.robot_video).desired_width(360.0)
                        .hint_text(format!("colle un lien YouTube (⌘V / Ctrl+V), vide = {}", b.video))).labelled_by(l.id);
                    if !robot_input_ok(&self.robot_video) { ui.label(RichText::new("pas un lien YouTube : c'est la vidéo refusée qui s'ouvrira").size(11.0).color(ui.visuals().warn_fg_color)); }
                });
                ui.label(RichText::new(format!("Ou touche {} à côté d'un titre de la liste ci-dessous pour l'ouvrir directement.", ic::GLOBE)).size(11.0).color(theme::weak(ui)));
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    let label = browsers.iter().find(|(id, _)| *id == chosen).map(|(_, n)| *n).unwrap_or("Navigateur");
                    let r = egui::ComboBox::from_id_salt("robot-navigateur").selected_text(label).width(170.0).show_ui(ui, |ui| {
                        for (id, n) in &browsers { ui.selectable_value(&mut chosen, id.to_string(), *n); }
                    });
                    r.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Navigateur"));
                    self.robot_browser = chosen.clone();
                    if theme::secondary(ui, ic::GLOBE, "Ouvrir la vidéo").clicked() { open_in_browser(&chosen, &robot_url(&self.robot_video, &b.video)) }
                    if theme::tool(ui, "", "Ouvrir YouTube").clicked() { open_in_browser(&chosen, "https://www.youtube.com/") }
                    if theme::primary(ui, ic::CHECK, "C'est fait, reprendre").clicked() {
                        self.core.settings.lock().unwrap().cookies_browser = chosen.clone();
                        self.core.save_settings();
                        *self.core.downloads.cookies_browser.lock().unwrap() = chosen.clone();
                        self.core.downloads.unblock();
                        self.core.say("Téléchargements repris");
                    }
                    if theme::tool(ui, ic::ARROWS_CLOCKWISE, "Réessayer sans cookies").clicked() {
                        self.core.settings.lock().unwrap().cookies_browser.clear();
                        self.core.save_settings();
                        self.core.downloads.cookies_browser.lock().unwrap().clear();
                        self.core.downloads.unblock();
                    }
                });
                if cfg!(target_os = "macos") && chosen == "safari" {
                    ui.label(RichText::new("Safari : MéloDyx a besoin de l'« Accès complet au disque » (Réglages Système › Confidentialité et sécurité) pour lire ses cookies.").size(11.0).color(theme::weak(ui)));
                } else if cfg!(target_os = "macos") && chosen != "firefox" {
                    ui.label(RichText::new("macOS va demander l'accès au trousseau pour ce navigateur : choisis « Toujours autoriser ».").size(11.0).color(theme::weak(ui)));
                }
                ui.label(RichText::new(format!("Message de YouTube : {}", b.error)).size(11.0).color(theme::weak(ui)));
            });
        });
        ui.add_space(8.0);
    }

    fn page_devices(&mut self, ui: &mut Ui) {
        theme::page_title(ui, "Mes appareils", "");
        ui.scope(|ui| { ui.set_max_width(760.0); ui.label(RichText::new("Playlists, favoris, historique et morceaux se synchronisent par le Wi-Fi avec MéloDyx sur ton iPhone, ton Android ou un autre ordinateur. Rien n'est remplacé : ce qui manque d'un côté est repris de l'autre.").color(theme::weak(ui))); });
        let mut changed = false;
        {
            let mut s = self.core.settings.lock().unwrap();
            theme::group(ui, "Cet ordinateur", |g| {
                g.row("Nom", "", |ui| changed |= ui.add(egui::TextEdit::singleline(&mut s.device_name).desired_width(220.0).margin(egui::vec2(8.0, 5.0))).changed());
                changed |= g.toggle("Synchronisation automatique", "toutes les 5 minutes, quand un appareil est sur le Wi-Fi", &mut s.sync_enabled);
                changed |= g.choice("Titres manquants", "d'où viennent les morceaux qui ne sont pas encore ici", &mut s.source, &[("internet", "Par internet"), ("wifi", "Mes appareils seulement"), ("both", "Mes appareils, sinon internet")]);
                changed |= g.choice("Recevoir", "morceaux copiés depuis mes autres appareils", &mut s.scope, &[("playlists", "Ceux de mes playlists"), ("all", "Tous"), ("none", "Aucun")]);
            });
        }
        if changed { self.core.save_settings() }

        let peers = self.core.settings.lock().unwrap().peers.clone();
        theme::group(ui, "Appareils jumelés", |g| {
            if peers.is_empty() { g.full(|ui| { ui.label(RichText::new("Aucun appareil pour l'instant. Jumelle ton téléphone ci-dessous.").color(theme::weak(ui))); }); }
            for p in &peers {
                g.full(|ui| {
                    ui.horizontal(|ui| {
                        let pl = p.platform.to_lowercase();
                        let icon = if pl.contains("ipad") { ic::DEVICE_TABLET } else if pl.contains("ios") || pl.contains("iphone") || pl.contains("android") { ic::DEVICE_MOBILE } else { ic::DESKTOP };
                        ui.label(RichText::new(icon).size(24.0).color(accent()));
                        ui.vertical(|ui| {
                            ui.label(theme::semibold(&p.name));
                            let st = self.core.peer_states.lock().unwrap().get(&p.id).cloned().unwrap_or(PeerState::Idle);
                            let (txt, col) = match st {
                                PeerState::Idle => (p.last_sync.map(|t| format!("{} · dernière synchro {}", p.platform, ago(t))).unwrap_or(format!("{} · jamais synchronisé", p.platform)), theme::weak(ui)),
                                PeerState::Syncing(m) => (m, accent()),
                                PeerState::Ok(t) => (format!("{} · synchronisé {}", p.platform, ago(t)), theme::weak(ui)),
                                PeerState::Failed(e) => (format!("{}  {e}", ic::WARNING), ui.visuals().warn_fg_color),
                            };
                            ui.label(RichText::new(txt).size(11.0).color(col));
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if theme::tool(ui, "", "Oublier").clicked() { self.core.forget_peer(&p.id) }
                            if theme::secondary(ui, ic::ARROWS_CLOCKWISE, "Synchroniser").clicked() { let (c, pp) = (self.core.clone(), p.clone()); std::thread::spawn(move || c.sync_with(&pp)); }
                        });
                    });
                    ui.add_space(4.0);
                    let (mut send, mut receive) = (p.send, p.receive);
                    let mut ch = false;
                    ui.horizontal(|ui| { ui.add_space(36.0); ch |= theme::toggle(ui, &mut send).changed(); ui.label(format!("Envoyer mes morceaux à {}", p.name)); });
                    ui.horizontal(|ui| { ui.add_space(36.0); ch |= theme::toggle(ui, &mut receive).changed(); ui.label("Recevoir ses morceaux"); });
                    if ch { self.core.set_peer_exchange(&p.id, send, receive) }
                });
            }
        });
        theme::footnote(ui, "Playlists, favoris et historique sont toujours réunis ; les interrupteurs ne règlent que l'échange des fichiers.");

        theme::group(ui, "Jumeler un appareil", |g| {
            g.full(|ui| {
                ui.label("Dans MéloDyx sur ton téléphone : Réglages › Mes appareils › Scanner un QR code.");
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if theme::primary(ui, ic::QR_CODE, "Afficher mon QR code").clicked() { self.pairing = self.core.begin_pairing() }
                    ui.add(egui::TextEdit::singleline(&mut self.pair_input).hint_text("ou colle un lien melodyx://jumeler…").desired_width(280.0).margin(egui::vec2(8.0, 6.0)));
                    if theme::secondary(ui, ic::LINK, "Jumeler").clicked() && !self.pair_input.is_empty() {
                        let (c, l) = (self.core.clone(), std::mem::take(&mut self.pair_input));
                        std::thread::spawn(move || match c.pair_with_link(&l) { Ok(p) => c.say(format!("Jumelé avec {}", p.name)), Err(e) => c.say(e) });
                    }
                });
                let paired = self.core.just_paired.lock().unwrap().clone();
                if let Some(name) = paired {
                    ui.add_space(10.0);
                    egui::Frame::new().fill(Color32::from_rgb(52, 168, 83).gamma_multiply(0.16)).corner_radius(12).inner_margin(14).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(ic::CHECK_CIRCLE).size(30.0).color(Color32::from_rgb(52, 168, 83)));
                            ui.vertical(|ui| {
                                ui.label(theme::semibold(format!("Jumelé avec {name}")));
                                ui.label(RichText::new("La synchronisation se fait toute seule quand les deux appareils sont sur le même Wi-Fi.").size(12.0).color(theme::weak(ui)));
                            });
                            if theme::tool(ui, "", "OK").clicked() { *self.core.just_paired.lock().unwrap() = None }
                        });
                    });
                }
                if let Some(link) = self.pairing.clone() {
                    if self.core.pairing_key.lock().unwrap().is_none() { self.pairing = None } else {
                        ui.add_space(10.0);
                        if let Ok(code) = qrcode::QrCode::new(link.as_bytes()) {
                            let img = code.render::<image::Luma<u8>>().min_dimensions(240, 240).build();
                            let ci = egui::ColorImage::from_gray([img.width() as usize, img.height() as usize], img.as_raw());
                            let tex = ui.ctx().load_texture("qr", ci, egui::TextureOptions::NEAREST);
                            egui::Frame::new().fill(Color32::WHITE).corner_radius(12).inner_margin(10).show(ui, |ui| { ui.image((tex.id(), egui::vec2(240.0, 240.0))); });
                        }
                        if ui.link("Copier le lien").clicked() { ui.ctx().copy_text(link) }
                    }
                }
            });
        });
        ui.add_space(10.0);
        egui::CollapsingHeader::new(RichText::new("Journal").color(theme::weak(ui))).show(ui, |ui| { for l in self.core.log.lock().unwrap().iter() { ui.label(RichText::new(l).monospace().small()); } });
    }

    fn page_settings(&mut self, ui: &mut Ui) {
        theme::page_title(ui, "Réglages", "");
        theme::segmented(ui, &mut self.settings_tab, &["Général", "Lecture", "Son", "Téléchargements", "Données", "À propos"]);
        ui.add_space(4.0);
        let mut s = self.core.settings.lock().unwrap().clone();
        let before = s.clone();
        let ctx = ui.ctx().clone();
        match self.settings_tab {
            0 => {
                theme::group(ui, "Apparence", |g| {
                    g.row("Thème", "", |ui| {
                        let modes = ["system", "light", "dark"];
                        let mut i = modes.iter().position(|m| *m == s.theme).unwrap_or(0);
                        if theme::segmented(ui, &mut i, &["Automatique", "Clair", "Sombre"]) { s.theme = modes[i].into() }
                    });
                    g.row("Couleur d'accent", "", |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        for (name, label, c) in theme::ACCENTS.iter().rev() {
                            let (r, resp) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::click());
                            ui.painter().circle_filled(r.center(), 9.0, *c);
                            if s.accent == *name { ui.painter().circle_stroke(r.center(), 10.5, egui::Stroke::new(2.0, ui.visuals().strong_text_color())); ui.painter().circle_filled(r.center(), 3.0, Color32::WHITE); }
                            if resp.on_hover_text(*label).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() { s.accent = name.to_string() }
                        }
                    });
                    g.row("Taille du texte", "aussi avec ⌘+ et ⌘−", |ui| {
                        let sizes = [0.9f32, 1.0, 1.1, 1.25];
                        let mut i = sizes.iter().position(|z| (z - s.zoom).abs() < 0.04).unwrap_or(usize::MAX);
                        if theme::segmented(ui, &mut i, &["Petite", "Normale", "Grande", "Très grande"]) { s.zoom = sizes[i] }
                    });
                });
                theme::group(ui, "Démarrage", |g| {
                    g.choice("Page d'ouverture", "", &mut s.start_tab, &[("home", "Accueil"), ("songs", "Morceaux"), ("albums", "Albums"), ("playlists", "Playlists"), ("search", "Explorer")]);
                    g.toggle("Reprendre la lecture", "le dernier morceau repart tout seul à l'ouverture", &mut s.play_on_start);
                });
                theme::group(ui, "Commandes", |g| {
                    g.toggle("Touches multimédia", "touches lecture, suivant, précédent du clavier et commandes du système (centre de contrôle, casque)", &mut s.media_keys);
                    g.toggle("Morceau dans le titre de la fenêtre", "visible dans la barre des tâches et le sélecteur de fenêtres", &mut s.title_now_playing);
                    g.row("Raccourcis clavier", "", |ui| { if theme::tool(ui, ic::KEYBOARD, "Afficher").clicked() { self.show_shortcuts = true } });
                });
            }
            1 => {
                theme::group(ui, "Enchaînement", |g| {
                    g.slider("Fondu enchaîné", "les morceaux se superposent en fondu", &mut s.crossfade, 0.0..=12.0, |v| if v < 0.05 { "Non".into() } else { format!("{v:.0} s") });
                    g.toggle("Lecture automatique", "titres dans le même esprit quand la file se termine", &mut s.autoplay);
                });
                theme::group(ui, "Lecture", |g| {
                    g.slider("Vitesse", "sans changer la hauteur pour les petites variations", &mut s.speed, 0.5..=2.0, |v| format!("{v:.2}×"));
                    g.row("Saut avec les flèches", "← et → dans la fenêtre, et les commandes du système", |ui| {
                        let steps = [5u32, 10, 15, 30];
                        let mut i = steps.iter().position(|x| *x == s.seek_step).unwrap_or(1);
                        if theme::segmented(ui, &mut i, &["5 s", "10 s", "15 s", "30 s"]) { s.seek_step = steps[i] }
                    });
                    g.toggle("Paroles", "LRCLIB (titre, artiste et durée envoyés)", &mut s.lyrics);
                });
                if s.speed != 1.0 && theme::tool(ui, ic::ARROW_COUNTER_CLOCKWISE, "Vitesse normale").clicked() { s.speed = 1.0 }
            }
            2 => {
                theme::group(ui, "Sortie", |g| {
                    g.row("Volume", "", |ui| {
                        ui.add_sized([64.0, 20.0], egui::Label::new(RichText::new(format!("{} %", (s.volume * 100.0).round())).size(12.0).color(theme::weak(ui))));
                        let mut v = s.volume;
                        if theme::thin_slider(ui, &mut v, 180.0).changed() { s.volume = v }
                    });
                    g.row("Sortie audio", "", |ui| {
                        if !self.outputs_loaded { self.refresh_outputs() }
                        let cur = if s.output.is_empty() { "Sortie du système".to_string() } else { s.output.clone() };
                        let r = egui::ComboBox::from_id_salt("sortie").selected_text(cur).width(240.0).show_ui(ui, |ui| {
                            ui.selectable_value(&mut s.output, String::new(), "Sortie du système");
                            for o in self.outputs.clone() { ui.selectable_value(&mut s.output, o.clone(), o); }
                        });
                        theme::named_by_row(ui, &r.response);
                        if theme::icon_button(ui, ic::ARROWS_CLOCKWISE, 13.0, theme::weak(ui)).on_hover_text("Actualiser la liste").clicked() { self.refresh_outputs() }
                    });
                    g.toggle("Égaliseur de volume", "même niveau sonore pour tous les morceaux", &mut s.normalize);
                    g.slider("Balance", "", &mut s.balance, -1.0..=1.0, |v| if v.abs() < 0.02 { "Centre".into() } else if v < 0.0 { format!("G {:.0} %", -v * 100.0) } else { format!("D {:.0} %", v * 100.0) });
                    g.toggle("Mono", "les deux canaux réunis (une seule oreillette, enceinte unique)", &mut s.mono);
                });
                if s.balance.abs() < 0.03 { s.balance = 0.0 }
                theme::group(ui, "Égaliseur", |g| {
                    g.toggle("Activer l'égaliseur", "", &mut s.eq_on);
                    let presets = [("FLAT", "Neutre"), ("BASS", "Basses"), ("VOCAL", "Voix"), ("ROCK", "Rock"), ("ELECTRO", "Électro"), ("POP", "Pop"), ("JAZZ", "Jazz"), ("CLASSICAL", "Classique"), ("CUSTOM", "Personnalisé")];
                    g.choice("Préréglage", "", &mut s.eq_preset, &presets);
                    g.full(|ui| {
                        let mut gains = core::eq_gains(&s.eq_preset, &s.eq_custom);
                        if theme::eq_editor(ui, &mut gains, s.eq_on) { s.eq_custom = gains; s.eq_preset = "CUSTOM".into(); s.eq_on = true }
                    });
                    g.slider("Pré-amplification", "baisse-la si le son sature avec l'égaliseur", &mut s.preamp, -12.0..=6.0, |v| format!("{v:+.1} dB"));
                    g.slider("Renfort des basses", "", &mut s.bass, 0.0..=12.0, |v| if v < 0.05 { "Non".into() } else { format!("+{v:.1} dB") });
                    g.full(|ui| { if theme::tool(ui, ic::ARROW_COUNTER_CLOCKWISE, "Tout remettre à zéro").clicked() { s.eq_preset = "FLAT".into(); s.preamp = 0.0; s.bass = 0.0; s.eq_custom = [0.0; 10] } });
                });
            }
            3 => {
                theme::group(ui, "Téléchargements", |g| {
                    g.row("Format", "", |ui| {
                        let r = egui::ComboBox::from_id_salt("format").selected_text(s.format.label()).width(250.0).show_ui(ui, |ui| {
                            for f in [crate::downloads::Format::M4A, crate::downloads::Format::OPUS, crate::downloads::Format::MP3] { ui.selectable_value(&mut s.format, f, f.label()); }
                        });
                        theme::named_by_row(ui, &r.response);
                    });
                    g.slider("Téléchargements simultanés", "", &mut s.parallel, 1..=6, |v| format!("{v}"));
                    g.row("Dossier de la musique", &s.music_dir.as_ref().map(|d| d.display().to_string()).unwrap_or_default(), |ui| {
                        if theme::tool(ui, "", "Changer…").clicked() && let Some(d) = rfd::FileDialog::new().pick_folder() { s.music_dir = Some(d) }
                        if theme::icon_button(ui, ic::FOLDER_OPEN, 14.0, theme::weak(ui)).on_hover_text("Ouvrir").clicked() { if let Some(d) = &s.music_dir { open_path(d) } }
                    });
                });
            }
            4 => {
                theme::group(ui, "Sauvegarde", |g| {
                    g.toggle("Sauvegarde automatique", "une par jour, les 7 dernières gardées", &mut s.auto_backup);
                    g.toggle("DomoTech", "envoyer mes statistiques d'écoute à DomoTech sur cet ordinateur", &mut s.domotech);
                    g.full(|ui| {
                        ui.horizontal(|ui| {
                            if theme::tool(ui, ic::EXPORT, "Exporter…").clicked() && let Some(p) = rfd::FileDialog::new().set_file_name(format!("MeloDyx-Ordinateur-{}.json", chrono::Local::now().format("%Y-%m-%d"))).save_file() {
                                let _ = std::fs::write(p, serde_json::to_vec(&self.core.export().to_json()).unwrap_or_default());
                                self.core.say("Sauvegarde exportée");
                            }
                            for (icon, label, merge) in [(ic::ARROWS_MERGE, "Fusionner…", true), (ic::ARROW_COUNTER_CLOCKWISE, "Restaurer…", false)] {
                                if theme::tool(ui, icon, label).clicked() && let Some(p) = rfd::FileDialog::new().add_filter("Sauvegarde MeloDyx", &["json"]).pick_file() {
                                    match std::fs::read(&p).map_err(anyhow::Error::from).and_then(|d| crate::merge::Backup::parse(&d)) {
                                        Ok(b) => { let me = self.core.me(); self.core.lib.lock().unwrap().import(&b, merge, Some(me)); self.core.say(format!("{} playlists, {} écoutes", b.playlists.len(), b.listens.len())) }
                                        Err(e) => self.core.say(e.to_string()),
                                    }
                                }
                            }
                        });
                        ui.label(RichText::new("Les sauvegardes de MéloDyx Android et iPhone sont lues aussi. « Fusionner » réunit tout sans rien perdre.").size(11.0).color(theme::weak(ui)));
                    });
                });
                theme::group(ui, "Historique d'écoute", |g| {
                    let n = self.core.lib.lock().unwrap().listens.len();
                    g.row(&format!("{n} écoutes enregistrées"), "elles servent au récap et aux playlists intelligentes", |ui| {
                        if theme::danger(ui, "", "Tout effacer").clicked() {
                            self.confirm = Some(Confirm { title: "Effacer tout l'historique ?".into(), text: format!("Les {n} écoutes et le récap sont effacés, ici et sur tes appareils jumelés."), button: "Tout effacer", act: Act::ClearHistory });
                        }
                        if theme::tool(ui, "", "Effacer la dernière heure").clicked() {
                            self.confirm = Some(Confirm { title: "Effacer la dernière heure ?".into(), text: "Les écoutes de la dernière heure sont effacées, ici et sur tes appareils jumelés.".into(), button: "Effacer", act: Act::ClearHour });
                        }
                    });
                });
            }
            _ => {
                theme::group(ui, "", |g| {
                    g.full(|ui| {
                        ui.horizontal(|ui| {
                            ui.add(egui::Image::new(egui::include_image!("../assets/icon-256.png")).fit_to_exact_size(egui::vec2(64.0, 64.0)));
                            ui.vertical(|ui| {
                                ui.add_space(8.0);
                                ui.label(theme::w("MéloDyx", 700.0).size(20.0).strong());
                                ui.label(RichText::new(format!("Version {} · {}", env!("CARGO_PKG_VERSION"), core::platform())).color(theme::weak(ui)));
                            });
                        });
                    });
                    let etat = self.core.maj.lock().unwrap().clone();
                    let verif = self.maj_check.lock().unwrap().clone();
                    let help = match &etat {
                        crate::maj::Etat::Dispo(o) => format!("La version {} est disponible.", o.version),
                        crate::maj::Etat::EnCours(m) => m.clone(),
                        crate::maj::Etat::Erreur(e) => format!("Mise à jour impossible : {e}"),
                        crate::maj::Etat::Rien => if verif.is_empty() { "Vérifiées chaque jour au lancement".into() } else { verif.clone() },
                    };
                    g.row("Mises à jour", &help, |ui| {
                        match etat {
                            crate::maj::Etat::Dispo(_) => { if theme::primary(ui, ic::DOWNLOAD_SIMPLE, "Installer").clicked() { self.maj_plus_tard = false; self.installer_maj() } }
                            crate::maj::Etat::EnCours(_) => { ui.spinner(); }
                            _ => {
                                let busy = verif == "Recherche en cours…";
                                if busy { ui.spinner(); } else if theme::secondary(ui, ic::ARROWS_CLOCKWISE, "Rechercher les mises à jour").clicked() { self.verifier_maj() }
                            }
                        }
                    });
                    g.row("Outils de téléchargement", &format!("yt-dlp {}", self.core.ytdlp_version()), |_| {});
                    g.row("Code source", "github.com/TmzVQS/MeloDyx-Desktop", |ui| {
                        if theme::tool(ui, ic::ARROW_SQUARE_OUT, "Ouvrir").clicked() { ui.ctx().open_url(egui::OpenUrl::new_tab("https://github.com/TmzVQS/MeloDyx-Desktop")) }
                    });
                });
            }
        }
        ui.add_space(20.0);
        if s.music_dir != before.music_dir && let Some(d) = &s.music_dir {
            let mut lib = self.core.lib.lock().unwrap();
            lib.music_dir = d.clone();
            let _ = std::fs::create_dir_all(d);
            lib.scan();
            let away = lib.tracks.iter().filter(|t| !lib.path_of(t).is_file()).count();
            drop(lib);
            if away > 0 { self.core.say(format!("{} resté{} dans l'ancien dossier : déplace les fichiers dans le nouveau, ils seront reconnus", plural(away, "morceau"), if away > 1 { "s" } else { "" })) }
        }
        if s.crossfade != before.crossfade { self.player.crossfade = s.crossfade }
        if s.speed != before.speed { self.player.set_speed(s.speed) }
        if s.volume != before.volume { self.player.set_volume(s.volume); s.muted = self.player.muted }
        if s.accent != before.accent { theme::set_accent(&ctx, &s.accent) }
        if s.theme != before.theme { theme::set_mode(&ctx, &s.theme) }
        if s.zoom != before.zoom { ctx.set_zoom_factor(s.zoom) }
        if s.eq_on != before.eq_on || s.eq_preset != before.eq_preset || s.eq_custom != before.eq_custom || s.bass != before.bass
            || s.preamp != before.preamp || s.balance != before.balance || s.mono != before.mono {
            let mut fx = self.player.effects.lock().unwrap();
            fx.eq_on = s.eq_on; fx.gains = core::eq_gains(&s.eq_preset, &s.eq_custom); fx.bass = s.bass;
            fx.preamp = s.preamp; fx.balance = s.balance; fx.mono = s.mono; fx.version += 1;
        }
        let output_changed = s.output != before.output;
        let changed = serde_json::to_string(&s).ok() != serde_json::to_string(&before).ok();
        if changed {
            {
                // Jumelage ou synchronisation arrivés pendant que la page était ouverte : gardés
                let mut cur = self.core.settings.lock().unwrap();
                if serde_json::to_string(&s.peers).ok() == serde_json::to_string(&before.peers).ok() { s.peers = cur.peers.clone() }
                if s.last_backup == before.last_backup { s.last_backup = cur.last_backup }
                *cur = s.clone();
            }
            // Curseurs : enregistrés quand on lâche la souris
            if ui.input(|i| i.pointer.any_down()) { self.settings_dirty = true } else { self.core.save_settings() }
        }
        if output_changed { self.set_output(&s.output) }
    }

    /// Recherche de mise à jour à la demande (Réglages › À propos).
    fn verifier_maj(&mut self) {
        *self.maj_check.lock().unwrap() = "Recherche en cours…".into();
        let (c, msg) = (self.core.clone(), self.maj_check.clone());
        std::thread::spawn(move || {
            let r = crate::maj::verifier();
            *msg.lock().unwrap() = match r {
                Ok(Some(o)) => { *c.maj.lock().unwrap() = crate::maj::Etat::Dispo(o); String::new() }
                Ok(None) => format!("MéloDyx est à jour (version {}).", env!("CARGO_PKG_VERSION")),
                Err(e) => format!("Recherche impossible : {e}"),
            };
            c.repaint();
        });
    }

    fn installer_maj(&mut self) {
        let crate::maj::Etat::Dispo(o) = self.core.maj.lock().unwrap().clone() else { return };
        let Some(ctx) = self.core.ctx.lock().unwrap().clone() else { return };
        let c = self.core.clone();
        *c.maj.lock().unwrap() = crate::maj::Etat::EnCours("Préparation…".into());
        std::thread::spawn(move || {
            let etape = |m: String| { *c.maj.lock().unwrap() = crate::maj::Etat::EnCours(m); ctx.request_repaint(); };
            match crate::maj::installer(&o, &etape) {
                // L'appli se ferme ; la nouvelle version prend sa place et s'ouvre toute seule
                Ok(()) => { c.save_settings(); ctx.send_viewport_cmd(egui::ViewportCommand::Close) }
                Err(e) => { *c.maj.lock().unwrap() = crate::maj::Etat::Erreur(e.to_string()); ctx.request_repaint(); }
            }
        });
    }

    fn page_recap(&mut self, ui: &mut Ui) {
        theme::page_title(ui, "Ton récap", "");
        theme::segmented(ui, &mut self.recap_period, &["7 jours", "Ce mois-ci", "Cette année", "Toujours"]);
        ui.add_space(12.0);
        use chrono::Datelike;
        let now = chrono::Local::now();
        let from = match self.recap_period {
            0 => now_ms() - 7 * 86_400_000,
            1 => chrono::NaiveDate::from_ymd_opt(now.year(), now.month(), 1).and_then(|d| d.and_hms_opt(0, 0, 0)).map(|d| d.and_local_timezone(chrono::Local).unwrap().timestamp_millis()).unwrap_or(0),
            2 => chrono::NaiveDate::from_ymd_opt(now.year(), 1, 1).and_then(|d| d.and_hms_opt(0, 0, 0)).map(|d| d.and_local_timezone(chrono::Local).unwrap().timestamp_millis()).unwrap_or(0),
            _ => 0,
        };
        // Recalculé seulement si l'historique ou la période change (à la minute), pas à chaque image
        let r = {
            let lib = self.core.lib.lock().unwrap();
            let key = (lib.version, self.recap_period, from / 60_000);
            if self.recap_cache.as_ref().is_none_or(|c| c.0 != key) { self.recap_cache = Some((key, services::recap(&lib.listens, from))) }
            self.recap_cache.as_ref().map(|c| c.1.clone()).unwrap_or_default()
        };
        if r.listens == 0 { theme::empty_state(ui, ic::CHART_BAR, "Pas encore d'écoutes", "Ton récap se remplit au fil de tes écoutes, ici et sur tes autres appareils."); return }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
            for (icon, v, l) in [(ic::CLOCK, format!("{} h {:02}", r.minutes / 60, r.minutes % 60), "temps d'écoute"), (ic::PLAY, r.listens.to_string(), "écoutes"), (ic::CALENDAR, r.days.to_string(), "jours"),
                                 (ic::FIRE, format!("{} j", r.streak), "série record"), (ic::MUSIC_NOTES, r.tracks.to_string(), "titres différents")] {
                egui::Frame::new().fill(theme::card_fill(ui)).stroke(theme::hairline(ui)).corner_radius(12).inner_margin(egui::Margin::symmetric(16, 12)).show(ui, |ui| {
                    ui.set_min_width(130.0);
                    ui.vertical(|ui| {
                        ui.label(RichText::new(icon).size(16.0).color(accent()));
                        ui.label(theme::w(v, 700.0).size(24.0).strong());
                        ui.label(RichText::new(l).size(11.5).color(theme::weak(ui)));
                    });
                });
            }
        });
        ui.add_space(8.0);
        ui.columns(2, |c| {
            c[0].label(theme::section("Artistes préférés"));
            for (i, (a, n, m)) in r.artists.iter().enumerate() {
                let a = if a.trim().is_empty() { "Artiste inconnu" } else { a.as_str() };
                c[0].label(format!("{}. {a} — {n} écoutes, {m} min", i + 1));
            }
            c[1].label(theme::section("Titres préférés"));
            for (i, (t, a, n)) in r.titles.iter().enumerate().take(10) {
                c[1].label(if a.trim().is_empty() { format!("{}. {t} ({n})", i + 1) } else { format!("{}. {t} — {a} ({n})", i + 1) });
            }
        });
        if !r.new_artists.is_empty() { self.section_head(ui, "Découvertes", None); ui.label(r.new_artists.join(", ")); }
        self.section_head(ui, "Mois par mois", None);
        bars(ui, &r.months.iter().map(|(l, n)| (l.clone(), *n as f32)).collect::<Vec<_>>());
        self.section_head(ui, "Heures d'écoute", None);
        bars(ui, &r.hours.iter().enumerate().map(|(h, n)| (format!("{h}"), *n as f32)).collect::<Vec<_>>());
        self.section_head(ui, "Jours de la semaine", None);
        bars(ui, &["lun", "mar", "mer", "jeu", "ven", "sam", "dim"].iter().zip(r.weekdays).map(|(d, n)| (d.to_string(), n as f32)).collect::<Vec<_>>());
    }

    // ───────────── Commandes de lecture ─────────────

    fn toggle_play(&mut self) {
        if self.player.current().is_none() { return }
        // Morceau en préparation : on choisit s'il partira ou non une fois prêt
        if self.player.loading && let Some(p) = &mut self.pending_load { p.1 = !p.1; self.player.playing = p.1; return }
        if self.player.playing { self.player.pause() }
        else if self.player.needs_load() { self.pending_load = Some((self.player.index, true, self.player.restore_position())) }
        else { self.player.play() }
    }

    fn previous(&mut self) {
        if self.player.current().is_none() { return }
        if self.player.position() > 3.0 || self.player.index == 0 { self.player.seek(0.0) } else { self.pending_load = Some((self.player.index - 1, true, 0.0)) }
    }

    fn next(&mut self) {
        if self.player.index + 1 < self.player.queue.len() { self.pending_load = Some((self.player.index + 1, true, 0.0)) }
        else if self.player.repeat == Repeat::All && !self.player.queue.is_empty() { self.pending_load = Some((0, true, 0.0)) }
    }

    fn cycle_repeat(&mut self) {
        self.player.repeat = match self.player.repeat { Repeat::Off => Repeat::All, Repeat::All => Repeat::One, Repeat::One => Repeat::Off };
    }

    fn set_volume(&mut self, v: f32) {
        self.player.set_volume(v);
        let mut s = self.core.settings.lock().unwrap();
        s.volume = self.player.volume;
        s.muted = self.player.muted;
        self.settings_dirty = true;
    }

    fn toggle_mute(&mut self) {
        if !self.player.muted && self.player.volume <= 0.0 { self.player.volume = 0.5 }
        self.player.toggle_mute();
        let mut s = self.core.settings.lock().unwrap();
        s.muted = self.player.muted;
        s.volume = self.player.volume;
        self.settings_dirty = true;
    }

    /// Relit la liste des sorties audio en arrière-plan (une seule lecture à la fois).
    fn refresh_outputs(&mut self) {
        if self.outputs_rx.is_some() { return }
        let (tx, rx) = std::sync::mpsc::channel();
        let core = self.core.clone();
        std::thread::spawn(move || { let _ = tx.send(crate::player::outputs()); core.repaint() });
        self.outputs_rx = Some(rx);
    }

    fn poll_outputs(&mut self) {
        let Some(rx) = &self.outputs_rx else { return };
        match rx.try_recv() {
            Ok(v) => { self.outputs = v; self.outputs_loaded = true; self.outputs_rx = None }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => { self.outputs_loaded = true; self.outputs_rx = None }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
    }

    fn set_output(&mut self, name: &str) {
        let (pos, playing) = self.player.set_output(name);
        self.player.set_speed(self.core.settings.lock().unwrap().speed);
        if self.player.current().is_some() { self.pending_load = Some((self.player.index, playing, pos)) }
        self.core.settings.lock().unwrap().output = name.to_string();
        self.core.save_settings();
    }

    fn seek_step(&self) -> f64 { self.core.settings.lock().unwrap().seek_step.max(1) as f64 }

    /// Raccourcis clavier (désactivés pendant la saisie de texte, sauf Échap).
    fn shortcuts(&mut self, ctx: &egui::Context) {
        use egui::{Key, Modifiers};
        let typing = ctx.egui_wants_keyboard_input();
        let cmd = Modifiers::COMMAND;
        let k = |m: Modifiers, key: Key| ctx.input_mut(|i| i.consume_key(m, key));
        if k(cmd, Key::F) { self.go(Page::Search); self.focus_search = true }
        if k(cmd, Key::Comma) { self.go(Page::Settings) }
        // ⌘W / Ctrl+W ferme la fenêtre sans quitter : la musique continue
        if k(cmd, Key::W) { close_window(ctx) }
        // Échap ferme d'abord un menu ouvert ou une fenêtre (renommer, infos) : elle leur est laissée
        let esc_owned = egui::Popup::is_any_open(ctx) || self.rename.is_some() || self.edit.is_some() || self.confirm.is_some();
        if !esc_owned && k(Modifiers::NONE, Key::Escape) {
            if self.show_shortcuts { self.show_shortcuts = false } else if self.page == Page::NowPlaying { self.toggle_now() } else if self.side != Side::None { self.side = Side::None } else { self.selected.clear() }
        }
        if typing { return }
        if k(Modifiers::NONE, Key::Space) { self.toggle_play() }
        if k(cmd, Key::ArrowRight) { self.next() }
        if k(cmd, Key::ArrowLeft) { self.previous() }
        if k(cmd, Key::ArrowUp) { let v = self.player.volume + 0.1; self.set_volume(v) }
        if k(cmd, Key::ArrowDown) { let v = self.player.volume - 0.1; self.set_volume(v) }
        let step = self.seek_step();
        if k(Modifiers::NONE, Key::ArrowRight) { self.player.seek_by(step) }
        if k(Modifiers::NONE, Key::ArrowLeft) { self.player.seek_by(-step) }
        if k(Modifiers::NONE, Key::M) { self.toggle_mute() }
        if k(Modifiers::NONE, Key::S) { self.player.toggle_shuffle() }
        if k(Modifiers::NONE, Key::R) { self.cycle_repeat() }
        if k(Modifiers::NONE, Key::L) || k(cmd, Key::L) { if self.page == Page::NowPlaying { self.now_tab = 1 } else { self.side = if self.side == Side::Lyrics { Side::None } else { Side::Lyrics } } }
        if k(Modifiers::NONE, Key::N) { self.toggle_now() }
        if k(Modifiers::NONE, Key::Q) || k(cmd, Key::U) { if self.page == Page::NowPlaying { self.now_tab = 0 } else { self.side = if self.side == Side::Queue { Side::None } else { Side::Queue } } }
        if (k(cmd, Key::OpenBracket) || k(Modifiers::ALT, Key::ArrowLeft) || k(Modifiers::NONE, Key::Backspace)) && let Some(p) = self.history.pop() { self.page = p }
        if k(cmd, Key::Slash) || k(Modifiers::SHIFT, Key::Questionmark) || k(Modifiers::NONE, Key::Questionmark) || k(Modifiers::NONE, Key::F1) { self.show_shortcuts = !self.show_shortcuts }
        if ctx.input(|i| i.pointer.button_clicked(egui::PointerButton::Extra1)) && let Some(p) = self.history.pop() { self.page = p }
    }

    /// Touches multimédia et commandes du système, plus le titre de la fenêtre.
    fn drive_media(&mut self, ctx: &egui::Context, hwnd: Option<*mut std::ffi::c_void>) {
        let (on, in_title) = { let s = self.core.settings.lock().unwrap(); (s.media_keys, s.title_now_playing) };
        if on && std::env::var_os("MELO_NO_MEDIA").is_none() { self.media.start(ctx, hwnd) } else if self.media.active() { self.media.stop() }
        use souvlaki::{MediaControlEvent as E, SeekDirection as D};
        for e in self.media.take_events() {
            let step = self.seek_step();
            match e {
                E::Play => { if !self.player.playing { self.toggle_play() } }
                E::Pause | E::Stop => { if self.player.playing { self.toggle_play() } }
                E::Toggle => self.toggle_play(),
                E::Next => self.next(),
                E::Previous => self.previous(),
                E::Seek(D::Forward) => self.player.seek_by(step),
                E::Seek(D::Backward) => self.player.seek_by(-step),
                E::SeekBy(D::Forward, d) => self.player.seek_by(d.as_secs_f64()),
                E::SeekBy(D::Backward, d) => self.player.seek_by(-d.as_secs_f64()),
                E::SetPosition(p) => self.player.seek(p.0.as_secs_f64()),
                E::SetVolume(v) => self.set_volume(v as f32),
                E::SetShuffle(on) => if on != self.player.shuffle { self.player.toggle_shuffle() },
                E::Raise => ctx.send_viewport_cmd(egui::ViewportCommand::Focus),
                E::Quit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                _ => {}
            }
        }
        let cur = self.player.current().map(|c| c.song.clone());
        if let Some(song) = &cur {
            let local = self.core.lib.lock().unwrap().display_of(&song.id);
            let title = local.as_ref().map(|t| t.title.clone()).unwrap_or(song.title.clone());
            let artist = local.as_ref().map(|t| t.artist.clone()).unwrap_or(song.artist.clone());
            let album = local.as_ref().map(|t| t.album.clone()).unwrap_or_default();
            let cover = if !song.thumb.is_empty() { song.thumb.clone() } else { local.map(|t| t.thumbnail_url).unwrap_or_default() };
            self.media.now_playing(&title, &artist, &album, &cover, self.player.duration);
            self.media.playback(self.player.playing, self.player.position());
            let t = if in_title && (self.player.playing || self.player.position() > 0.0) { format!("{title} — {artist}") } else { "MéloDyx".into() };
            if t != self.title_shown { ctx.send_viewport_cmd(egui::ViewportCommand::Title(t.clone())); self.title_shown = t }
        } else if self.title_shown != "MéloDyx" && !self.title_shown.is_empty() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title("MéloDyx".into()));
            self.title_shown = "MéloDyx".into();
        }
    }

    // ───────────── Barre de lecture et panneaux ─────────────

    /// Barre d'outils en haut du contenu, comme dans Musique : petit titre à gauche pour les vues de la bibliothèque,
    /// champ « Rechercher dans … » et bouton de tri à droite ; sur la page Rechercher, le champ est au centre.
    /// Sur Mac, la fenêtre se déplace en la glissant (il n'y a plus de barre de titre).
    fn toolbar(&mut self, ui: &mut Ui) {
        let mac = theme::mac_chrome();
        let h = if mac { 52.0 } else { 46.0 };
        let (rect, bg) = ui.allocate_exact_size(egui::vec2(ui.available_width(), h), egui::Sense::click_and_drag());
        if mac && bg.drag_started() { ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag) }
        if mac && bg.double_clicked() {
            let max = ui.input(|i| i.viewport().maximized.unwrap_or(false));
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
        }
        let page = self.page.clone();
        let title = match page { Page::Songs => "Morceaux", Page::Albums => "Albums", Page::Artists => "Artistes", Page::Playlists => "Toutes les playlists", _ => "" };
        let filterable = matches!(page, Page::Songs | Page::Albums | Page::Artists);
        let mut bar = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(egui::vec2(16.0, 0.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
        bar.spacing_mut().item_spacing.x = 6.0;
        if !self.history.is_empty() && theme::icon_button(&mut bar, ic::CARET_LEFT, 15.0, theme::ink(ui)).on_hover_text("Retour  (⌘[)").clicked() { self.page = self.history.pop().unwrap() }
        if !title.is_empty() {
            let c = if ui.visuals().dark_mode { Color32::from_gray(170) } else { Color32::from_gray(96) };
            bar.label(theme::w(title, 650.0).size(14.0).color(c));
            // Total toujours visible en haut (avant : tout en bas de la liste) ; « 12 sur 2 134 » quand on filtre
            let filtering = !self.lib_filter.trim().is_empty();
            let count = match page {
                Page::Songs => {
                    let total = self.core.lib.lock().unwrap().tracks.len();
                    let shown = self.songs_view().0.len();
                    let dur: i64 = self.songs_view().0.iter().map(|t| t.duration_sec).sum();
                    if total == 0 { String::new() }
                    else if filtering { format!("{} sur {}", nombre(shown), plural_n(total, "morceau")) }
                    else { format!("{} · {}", plural_n(total, "morceau"), duree_longue(dur)) }
                }
                Page::Albums => { let n = self.albums_view().len(); if n == 0 { String::new() } else { plural_n(n, "album") } }
                Page::Artists => { let n = self.artists_view().len(); if n == 0 { String::new() } else { plural_n(n, "artiste") } }
                Page::Playlists => { let n = self.core.lib.lock().unwrap().playlists.len(); plural_n(n, "playlist") }
                _ => String::new(),
            };
            if !count.is_empty() { bar.label(RichText::new(count).size(12.5).color(theme::weak(ui))); }
            let songs = page == Page::Songs;
            bar.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                if filterable { theme::search_field(ui, &mut self.lib_filter, &format!("Rechercher dans {title}"), 270.0, "filtre-bibliotheque"); }
                if songs { self.sort_button(ui) }
            });
        }
        if page == Page::Search {
            let w = (rect.width() - 200.0).clamp(240.0, 540.0);
            let r = egui::Rect::from_center_size(rect.center(), egui::vec2(w, 30.0));
            let mut c = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::left_to_right(egui::Align::Center)));
            let resp = theme::search_field(&mut c, &mut self.query, "Titres, artistes, albums, ou lien YouTube, Spotify, Deezer…", w - 16.0, "recherche");
            if self.focus_search { resp.request_focus(); self.focus_search = false }
            if resp.changed() {
                self.submitted.clear();
                if !self.query.contains("://") && !self.query.trim().is_empty() {
                    self.sugg_due = Some(std::time::Instant::now() + std::time::Duration::from_millis(180));
                }
            }
            // Suggestions : une demande quand la frappe s'arrête, pas une par lettre (les réponses arrivaient dans le désordre)
            if let Some(due) = self.sugg_due {
                let left = due.saturating_duration_since(std::time::Instant::now());
                if left.is_zero() {
                    self.sugg_due = None;
                    let n = self.sugg_seq.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                    let (q, cache, core, seq) = (self.query.clone(), self.cache.clone(), self.core.clone(), self.sugg_seq.clone());
                    std::thread::spawn(move || {
                        let s = youtube::suggestions(&q);
                        if seq.load(std::sync::atomic::Ordering::Relaxed) == n { cache.lock().unwrap().suggestions = s; core.repaint() }
                    });
                } else { ui.ctx().request_repaint_after(left) }
            }
            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) { self.submit_search() }
        }
        if !title.is_empty() || page == Page::Search { ui.painter().hline(rect.x_range(), rect.bottom(), theme::hairline(ui)); }
    }

    /// Bouton rond de tri et d'actions de la liste des morceaux.
    fn sort_button(&mut self, ui: &mut Ui) {
        let (rect, r) = ui.allocate_exact_size(egui::vec2(30.0, 30.0), egui::Sense::click());
        let r = r.on_hover_text("Trier et afficher").on_hover_cursor(egui::CursorIcon::PointingHand);
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Trier"));
        let fill = if ui.visuals().dark_mode { Color32::from_rgb(58, 58, 60) } else { Color32::WHITE };
        ui.painter().circle_filled(rect.center() + egui::vec2(0.0, 0.5), 15.0, Color32::from_black_alpha(18));
        ui.painter().circle(rect.center(), 14.5, if r.hovered() { theme::lerp_color(fill, Color32::GRAY, 0.12) } else { fill }, theme::hairline(ui));
        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, ic::FUNNEL_SIMPLE, egui::FontId::proportional(15.0), theme::ink(ui));
        egui::Popup::menu(&r).show(|ui| {
            ui.label(RichText::new("Trier par").color(theme::weak(ui)).size(11.0));
            let labels = [(SortBy::Added, "Date d'ajout"), (SortBy::Title, "Titre"), (SortBy::Artist, "Artiste"), (SortBy::Album, "Album"), (SortBy::Duration, "Durée"), (SortBy::Plays, "Nombre d'écoutes")];
            for (by, l) in labels { if ui.add(egui::Button::selectable(self.sort.0 == by, l)).clicked() { self.sort = (by, matches!(by, SortBy::Title | SortBy::Artist | SortBy::Album)) } }
            ui.separator();
            if ui.add(egui::Button::selectable(self.sort.1, "Ordre croissant")).clicked() { self.sort.1 = true }
            if ui.add(egui::Button::selectable(!self.sort.1, "Ordre décroissant")).clicked() { self.sort.1 = false }
            ui.separator();
            let songs: Vec<Song> = self.sorted_tracks().iter().map(|t| t.song()).collect();
            if !songs.is_empty() {
                if ui.button(format!("{}  Tout lire", ic::PLAY)).clicked() { self.play(songs.clone(), 0, false); ui.close() }
                if ui.button(format!("{}  Lecture aléatoire", ic::SHUFFLE)).clicked() { self.play(songs, 0, true); ui.close() }
            }
            if ui.button(format!("{}  Chercher les doublons", ic::COPY)).clicked() { self.dups = None; self.go(Page::Duplicates); ui.close() }
            if ui.button(format!("{}  Ouvrir le dossier de la musique", ic::FOLDER_OPEN)).clicked() { let d = self.core.lib.lock().unwrap().music_dir.clone(); open_path(&d); ui.close() }
        });
    }

    /// Mini-lecteur flottant en bas du contenu, comme dans Musique : commandes, pochette, titre, « Artiste — Album »,
    /// fine barre de progression, puis •••, paroles, file d'attente, sortie audio et volume.
    fn mini_player(&mut self, ctx: &egui::Context) {
        let area = self.content_rect;
        if !area.is_positive() { return }
        let w = (area.width() - 40.0).clamp(300.0, 720.0);
        let h = 54.0;
        let rect = egui::Rect::from_center_size(egui::pos2(area.center().x, area.bottom() - 12.0 - h / 2.0), egui::vec2(w, h));
        egui::Area::new(egui::Id::unique("mini-lecteur")).fixed_pos(rect.min).order(egui::Order::Middle).show(ctx, |ui| {
            let dark = ui.visuals().dark_mode;
            egui::Frame::new().fill(theme::glass_fill(ui)).stroke(egui::Stroke::new(1.0, if dark { Color32::from_white_alpha(20) } else { Color32::from_black_alpha(18) }))
                .corner_radius(27).inner_margin(egui::Margin { left: 12, right: 10, top: 0, bottom: 0 })
                .shadow(egui::Shadow { offset: [0, 8], blur: 30, spread: 0, color: Color32::from_black_alpha(if dark { 120 } else { 38 }) })
                .show(ui, |ui| {
                    ui.set_width(w - 24.0);
                    ui.set_height(h - 2.0);
                    ui.horizontal_centered(|ui| self.mini_player_contents(ui));
                });
        });
    }

    fn mini_player_contents(&mut self, ui: &mut Ui) {
        let cur = self.player.current().cloned();
        let ink = theme::ink(ui);
        let weak = theme::weak(ui);
        let has = cur.is_some();
        let dim = if has { ink } else { weak.gamma_multiply(0.6) };
        ui.spacing_mut().item_spacing.x = 0.0;
        let on = |b: bool| if b { accent() } else { weak };
        if theme::named(theme::icon_button(ui, ic::SHUFFLE, 14.0, on(self.player.shuffle)), "Aléatoire  (S)").clicked() { self.player.toggle_shuffle() }
        if theme::named(theme::icon_button_rt(ui, theme::filled(ic::REWIND, 19.0), 19.0, dim), "Précédent  (⌘←)").clicked() { self.previous() }
        let play = if self.player.loading { ic::SPINNER_GAP } else if self.player.playing { ic::PAUSE } else { ic::PLAY };
        if theme::named(theme::icon_button_rt(ui, theme::filled(play, 22.0), 22.0, dim), "Lecture / pause  (espace)").clicked() { self.toggle_play() }
        if theme::named(theme::icon_button_rt(ui, theme::filled(ic::FAST_FORWARD, 19.0), 19.0, dim), "Suivant  (⌘→)").clicked() { self.next() }
        let rep = if self.player.repeat == Repeat::One { ic::REPEAT_ONCE } else { ic::REPEAT };
        if theme::named(theme::icon_button(ui, rep, 14.0, on(self.player.repeat != Repeat::Off)), "Répéter  (R)").clicked() { self.cycle_repeat() }
        ui.add_space(10.0);
        let right_w = 5.0 * 31.0 + 4.0;
        let mid_w = (ui.available_width() - right_w).max(80.0);
        let (mid, _) = ui.allocate_exact_size(egui::vec2(mid_w, ui.available_height()), egui::Sense::hover());
        // Pochette
        let art = egui::Rect::from_min_size(egui::pos2(mid.left(), mid.center().y - 20.0), egui::vec2(36.0, 36.0));
        match &cur {
            Some(c) => { self.cover_at(ui, art, &c.song, 4.0); }
            None => { ui.painter().rect_filled(art, 4, weak.gamma_multiply(0.15)); ui.painter().text(art.center(), egui::Align2::CENTER_CENTER, ic::MUSIC_NOTES, egui::FontId::proportional(18.0), weak); }
        }
        // Un clic sur la pochette ouvre la page « En lecture »
        if has {
            let r = theme::named(ui.interact(art, egui::Id::unique("vers-en-lecture"), egui::Sense::click()), "Ouvrir « En lecture »  (N)");
            if r.hovered() {
                ui.painter().rect_filled(art, 4, Color32::from_black_alpha(110));
                ui.painter().text(art.center(), egui::Align2::CENTER_CENTER, ic::ARROWS_OUT_SIMPLE, egui::FontId::proportional(16.0), Color32::WHITE);
            }
            if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() { self.toggle_now() }
        }
        // Progression : fine ligne sous la pochette et le texte, cliquer ou glisser pour avancer
        let pos = self.player.position();
        let dur = self.player.duration.max(1.0);
        let line = egui::Rect::from_min_max(egui::pos2(art.left(), art.bottom() + 5.0), egui::pos2(mid.right() - 8.0, art.bottom() + 7.5));
        let pr = ui.interact(line.expand2(egui::vec2(0.0, 5.0)), egui::Id::unique("progression"), egui::Sense::click_and_drag());
        let drag_at = pr.interact_pointer_pos().map(|p| ((p.x - line.left()) / line.width()).clamp(0.0, 1.0));
        let shown = if pr.dragged() { drag_at.unwrap_or(0.0) } else { (pos / dur).clamp(0.0, 1.0) as f32 };
        let hot = has && (pr.hovered() || pr.dragged());
        let clock = |t: f64| { let t = t.max(0.0) as i64; if t >= 3600 { format!("{}:{:02}:{:02}", t / 3600, t % 3600 / 60, t % 60) } else { format!("{}:{:02}", t / 60, t % 60) } };
        // Texte
        let tx = art.right() + 10.0;
        let text_r = mid.right() - 8.0;
        let fav = cur.as_ref().is_some_and(|c| self.core.lib.lock().unwrap().is_favorite(&c.song.id));
        match &cur {
            Some(c) => {
                let local = self.core.lib.lock().unwrap().display_of(&c.song.id);
                let title = local.as_ref().map(|t| t.title.clone()).unwrap_or(c.song.title.clone());
                let artist = local.as_ref().map(|t| t.artist.clone()).unwrap_or(c.song.artist.clone());
                let album = local.as_ref().map(|t| t.album.clone()).filter(|a| !a.is_empty()).or(Some(c.song.album.clone()).filter(|a| !a.is_empty()));
                let sub = if hot { format!("{}  ·  -{}", clock(shown as f64 * dur), clock(dur - shown as f64 * dur)) }
                    else if self.player.loading { "Chargement…".to_string() }
                    else { self.player.error.clone().unwrap_or(match album { Some(a) => format!("{artist} — {a}"), None => artist }) };
                let col = if self.player.error.is_some() && !hot { ui.visuals().warn_fg_color } else { ink };
                let title = if fav { format!("{title}  {}", ic::HEART) } else { title };
                theme::paint_text(ui, egui::Rect::from_min_max(egui::pos2(tx, art.top() - 1.0), egui::pos2(text_r, art.center().y + 1.0)), theme::w(title, 600.0).size(13.0), ink);
                let sr = egui::Rect::from_min_max(egui::pos2(tx, art.center().y), egui::pos2(text_r, art.bottom() + 1.0));
                theme::paint_text(ui, sr, RichText::new(sub).size(12.5), col);
                let sresp = ui.interact(sr, egui::Id::unique("vers-artiste"), egui::Sense::click());
                if sresp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !c.song.artist_id.is_empty() { self.go(Page::Artist(c.song.artist_id.clone())) }
            }
            None => {
                theme::paint_text(ui, egui::Rect::from_min_max(egui::pos2(tx, art.top()), egui::pos2(text_r, art.bottom())), theme::semibold("MéloDyx").size(13.0), weak);
            }
        }
        let p = ui.painter();
        let lh = if hot { 4.0 } else { 2.5 };
        let track = egui::Rect::from_center_size(line.center(), egui::vec2(line.width(), lh));
        p.rect_filled(track, 2, weak.gamma_multiply(0.25));
        let done = egui::Rect::from_min_max(track.min, egui::pos2(track.left() + track.width() * shown, track.max.y));
        p.rect_filled(done, 2, if hot { accent() } else if has { weak.gamma_multiply(1.1) } else { Color32::TRANSPARENT });
        if hot { p.circle_filled(egui::pos2(done.right(), track.center().y), 5.0, ink); }
        if has && let Some(f) = drag_at && pr.hovered() && !pr.dragged() { pr.clone().on_hover_text_at_pointer(clock(f as f64 * dur)); }
        if has && (pr.drag_stopped() || pr.clicked()) && let Some(f) = drag_at { self.player.seek(f as f64 * dur) }
        if has { pr.on_hover_cursor(egui::CursorIcon::PointingHand); }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let tint = |b: bool| if b { theme::tint() } else { ink };
            // Volume : un clic ouvre le curseur
            let vi = if self.player.muted || self.player.volume <= 0.0 { ic::SPEAKER_SIMPLE_X } else if self.player.volume < 0.5 { ic::SPEAKER_SIMPLE_LOW } else { ic::SPEAKER_SIMPLE_HIGH };
            let r = theme::icon_button_rt(ui, theme::filled(vi, 17.0), 17.0, ink).on_hover_text(format!("Volume {} %  (⌘↑ ⌘↓, M pour couper)", (self.player.volume * 100.0).round()));
            egui::Popup::menu(&r).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
                ui.horizontal(|ui| {
                    let mi = if self.player.muted { ic::SPEAKER_SIMPLE_X } else { ic::SPEAKER_SIMPLE_LOW };
                    if theme::icon_button(ui, mi, 14.0, theme::weak(ui)).on_hover_text(if self.player.muted { "Rétablir le son" } else { "Couper le son" }).clicked() { self.toggle_mute() }
                    let mut v = if self.player.muted { 0.0 } else { self.player.volume };
                    if theme::thin_slider_wheel(ui, &mut v, 150.0).changed() { self.set_volume(v) }
                    ui.label(RichText::new(ic::SPEAKER_SIMPLE_HIGH).size(14.0).color(theme::weak(ui)));
                });
            });
            self.output_button(ui, ink);
            if theme::icon_button(ui, ic::LIST_BULLETS, 18.0, tint(self.side == Side::Queue)).on_hover_text("À suivre  (Q)").clicked() { self.side = if self.side == Side::Queue { Side::None } else { Side::Queue } }
            let lyr = self.side == Side::Lyrics;
            if theme::icon_button_rt(ui, if lyr { theme::filled(ic::CHAT_CENTERED_TEXT, 18.0) } else { RichText::new(ic::CHAT_CENTERED_TEXT) }, 18.0, tint(lyr)).on_hover_text("Paroles  (L)").clicked() { self.side = if lyr { Side::None } else { Side::Lyrics } }
            self.more_button(ui, &cur, ink);
        });
    }

    fn output_button(&mut self, ui: &mut Ui, ink: Color32) {
        // Sortie audio
        let r = theme::icon_button(ui, ic::BROADCAST, 18.0, if self.player.output.is_empty() { ink } else { theme::tint() }).on_hover_text("Sortie audio");
        if r.clicked() { self.refresh_outputs() }
        let mut pick = None;
        egui::Popup::menu(&r).show(|ui| {
            ui.label(RichText::new("Sortie audio").color(theme::weak(ui)).size(11.0));
            let cur = self.player.output.clone();
            if ui.add(egui::Button::selectable(cur.is_empty(), "Sortie du système")).clicked() { pick = Some(String::new()); ui.close() }
            for o in &self.outputs { if ui.add(egui::Button::selectable(&cur == o, o)).clicked() { pick = Some(o.clone()); ui.close() } }
        });
        if let Some(o) = pick && o != self.player.output { self.set_output(&o) }
    }

    fn more_button(&mut self, ui: &mut Ui, cur: &Option<crate::player::QueueItem>, ink: Color32) {
        let fav = cur.as_ref().is_some_and(|c| self.core.lib.lock().unwrap().is_favorite(&c.song.id));
        // ••• : favori, artiste, minuterie de sommeil
        let asleep = self.player.sleep_at.is_some() || self.player.sleep_end_of_track;
        let r = theme::dots_button(ui, if asleep { accent() } else { ink }).on_hover_text("Plus");
        egui::Popup::menu(&r).show(|ui| {
            if let Some(c) = cur {
                if ui.button(format!("{}  {}", ic::HEART, if fav { "Retirer des favoris" } else { "Ajouter aux favoris" })).clicked() { self.core.lib.lock().unwrap().toggle_favorite(&c.song); ui.close() }
                if !c.song.artist_id.is_empty() && ui.button(format!("{}  Voir l'artiste", ic::MICROPHONE_STAGE)).clicked() { self.go(Page::Artist(c.song.artist_id.clone())); ui.close() }
                let album = self.core.lib.lock().unwrap().display_of(&c.song.id).map(|t| t.album).filter(|a| !a.is_empty());
                if let Some(a) = album && ui.button(format!("{}  Voir l'album", ic::VINYL_RECORD)).clicked() { self.go(Page::LocalAlbum(a)); ui.close() }
                ui.separator();
            }
            let tip = match self.player.sleep_at { Some(t) => format!("Arrêt dans {} min", t.saturating_duration_since(std::time::Instant::now()).as_secs().div_ceil(60)), None if self.player.sleep_end_of_track => "Arrêt à la fin du morceau".into(), None => "Minuterie de sommeil".into() };
            ui.menu_button(format!("{}  {tip}", ic::MOON), |ui| {
                for m in [5u64, 15, 30, 45, 60, 90] { if ui.button(format!("Dans {m} minutes")).clicked() { self.player.sleep_at = Some(std::time::Instant::now() + std::time::Duration::from_secs(m * 60)); self.player.sleep_end_of_track = false; ui.close() } }
                if ui.button("À la fin du morceau").clicked() { self.player.sleep_end_of_track = true; self.player.sleep_at = None; ui.close() }
                if asleep { ui.separator(); if ui.button("Annuler la minuterie").clicked() { self.player.sleep_at = None; self.player.sleep_end_of_track = false; ui.close() } }
            });
        });
    }

    fn side_panel(&mut self, ui: &mut Ui) {
        match self.side {
            Side::Queue => { ui.add_space(4.0); self.queue_panel(ui, true) }
            Side::Lyrics => self.lyrics_panel(ui),
            Side::None => {}
        }
    }

    /// File d'attente (panneau de droite et page « En lecture »).
    fn queue_panel(&mut self, ui: &mut Ui, show_current: bool) {
                if show_current && let Some(c) = self.player.current().cloned() {
                    ui.label(theme::section("En cours"));
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 52.0), egui::Sense::hover());
                    let cov = egui::Rect::from_min_size(rect.left_top() + egui::vec2(4.0, 6.0), egui::vec2(40.0, 40.0));
                    self.cover_at(ui, cov, &c.song, 5.0);
                    let local = self.core.lib.lock().unwrap().display_of(&c.song.id);
                    let (t, a) = local.map(|t| (t.title, t.artist)).unwrap_or((c.song.title.clone(), c.song.artist.clone()));
                    let x = cov.right() + 10.0;
                    theme::paint_text(ui, egui::Rect::from_min_max(egui::pos2(x, rect.top() + 8.0), egui::pos2(rect.right(), rect.top() + 26.0)), theme::w(t, 600.0).size(13.0), accent());
                    theme::paint_text(ui, egui::Rect::from_min_max(egui::pos2(x, rect.top() + 26.0), egui::pos2(rect.right(), rect.top() + 44.0)), RichText::new(a).size(11.5), theme::weak(ui));
                    ui.add_space(8.0);
                }
                let next: Vec<_> = self.player.up_next().to_vec();
                ui.horizontal(|ui| {
                    // Page « En lecture » : l'onglet dit déjà « À suivre »
                    if show_current { ui.label(theme::section("À suivre")); } else if !next.is_empty() { ui.label(RichText::new(plural_n(next.len(), "titre")).size(12.5).color(theme::weak(ui))); }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if !next.is_empty() && ui.add(egui::Button::new(RichText::new("Effacer").color(accent())).frame(false)).clicked() { self.player.clear_up_next() }
                    });
                });
                if next.is_empty() { ui.add_space(20.0); ui.vertical_centered(|ui| ui.label(RichText::new("La file est vide.").color(theme::weak(ui)))); return }
                let mut moved = None;
                egui::ScrollArea::vertical().id_salt("file").auto_shrink([false; 2]).show(ui, |ui| {
                    for (k, q) in next.iter().enumerate() {
                        let i = self.player.index + 1 + k;
                        let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 46.0), egui::Sense::click_and_drag());
                        if !ui.is_rect_visible(rect) { continue }
                        let x_rect = egui::Rect::from_center_size(egui::pos2(rect.right() - 16.0, rect.center().y), egui::vec2(24.0, 24.0));
                        let x = ui.interact(x_rect, ui.scope_id().with(("retirer", q.key)), egui::Sense::click());
                        let hot = resp.hovered() || x.hovered();
                        if hot { ui.painter().rect_filled(rect, 7, theme::hover_fill(ui)); }
                        let cov = egui::Rect::from_min_size(rect.left_top() + egui::vec2(4.0, 5.0), egui::vec2(36.0, 36.0));
                        self.cover_at(ui, cov, &q.song, 4.0);
                        let tx = cov.right() + 9.0;
                        let right = rect.right() - 30.0;
                        let title = if q.suggested { format!("{} {}", ic::SPARKLE, q.song.title) } else { q.song.title.clone() };
                        theme::paint_text(ui, egui::Rect::from_min_max(egui::pos2(tx, rect.top() + 6.0), egui::pos2(right, rect.top() + 24.0)), theme::w(title, 560.0).size(12.5), theme::ink(ui));
                        theme::paint_text(ui, egui::Rect::from_min_max(egui::pos2(tx, rect.top() + 23.0), egui::pos2(right, rect.top() + 40.0)), RichText::new(&q.song.artist).size(11.5), theme::weak(ui));
                        if hot { ui.painter().text(x_rect.center(), egui::Align2::CENTER_CENTER, ic::X, egui::FontId::proportional(12.0), theme::weak(ui)); }
                        resp.dnd_set_drag_payload(i);
                        if let Some(from) = resp.dnd_hover_payload::<usize>() && *from != i { ui.painter().hline(rect.x_range(), if *from < i { rect.bottom() } else { rect.top() }, egui::Stroke::new(2.0, accent())); }
                        if let Some(from) = resp.dnd_release_payload::<usize>() && *from != i { moved = Some((*from, i)) }
                        if x.clicked() { self.player.remove(q.key) } else if resp.double_clicked() || resp.clicked() { self.pending_load = Some((i, true, 0.0)) }
                        resp.context_menu(|ui| {
                            if ui.button(format!("{}  Lire maintenant", ic::PLAY)).clicked() { self.pending_load = Some((i, true, 0.0)); ui.close() }
                            if i > self.player.index + 1 && ui.button(format!("{}  Monter", ic::ARROW_UP)).clicked() { self.player.move_item(i, i - 1); ui.close() }
                            if ui.button(format!("{}  Descendre", ic::ARROW_DOWN)).clicked() { self.player.move_item(i, i + 1); ui.close() }
                            if ui.button(format!("{}  Retirer de la file", ic::X)).clicked() { self.player.remove(q.key); ui.close() }
                        });
                    }
                });
                if let Some((from, to)) = moved { self.player.move_item(from, to) }
    }

    /// Paroles (panneau de droite et page « En lecture »).
    fn lyrics_panel(&mut self, ui: &mut Ui) {
                let Some(c) = self.player.current().cloned() else { theme::empty_state(ui, ic::QUOTES, "Rien en lecture", "Les paroles s'affichent ici pendant l'écoute."); return };
                if !self.core.settings.lock().unwrap().lyrics { theme::empty_state(ui, ic::QUOTES, "Paroles désactivées", "Active-les dans Réglages › Lecture."); return }
                let key = c.song.id.clone();
                let l = self.cache.lock().unwrap().lyrics.get(&key).cloned();
                match l {
                    None => {
                        if self.loading.insert(format!("lyrics:{key}")) {
                            let (cache, core, s) = (self.cache.clone(), self.core.clone(), c.song.clone());
                            let local = core.lib.lock().unwrap().display_of(&s.id);
                            std::thread::spawn(move || {
                                let (t, a, d) = local.map(|t| (t.title, t.artist, t.duration_sec)).unwrap_or((s.title.clone(), s.artist.clone(), s.dur));
                                let l = services::lyrics(&core.data_dir.join("paroles"), &t, &a, d);
                                cache.lock().unwrap().lyrics.insert(s.id, l);
                                core.repaint();
                            });
                        }
                        ui.add_space(30.0);
                        ui.vertical_centered(|ui| ui.spinner());
                    }
                    Some(None) => {
                        theme::empty_state(ui, ic::CLOUD_SLASH, "Paroles indisponibles", "Le service de paroles ne répond pas.");
                        ui.vertical_centered(|ui| if theme::secondary(ui, ic::ARROWS_CLOCKWISE, "Réessayer").clicked() {
                            self.cache.lock().unwrap().lyrics.remove(&key);
                            self.loading.remove(&format!("lyrics:{key}"));
                        });
                    }
                    Some(Some(l)) if l.is_empty() => theme::empty_state(ui, ic::QUOTES, "Pas de paroles", "Aucune parole trouvée pour ce titre."),
                    Some(Some(l)) => {
                        let now = (self.player.position() * 1000.0) as i64;
                        let cur = l.index_at(now);
                        // Suivre la ligne en cours seulement quand elle change, et pas pendant 5 s après que l'on a fait
                        // défiler soi-même (avant, la ligne était recentrée à chaque image : la molette était annulée).
                        if self.lyrics_follow.0 != key { self.lyrics_follow = (key.clone(), None); self.lyrics_user_at = None }
                        let area = ui.available_rect_before_wrap();
                        let touched = ui.rect_contains_pointer(area) && ui.input(|i| i.smooth_scroll_delta.y.abs() > 0.0
                            || (i.pointer.primary_down() && i.pointer.is_decidedly_dragging()));
                        if touched { self.lyrics_user_at = Some(std::time::Instant::now()); self.lyrics_follow.1 = None }
                        let follow = self.lyrics_user_at.is_none_or(|t| t.elapsed().as_secs_f32() > 5.0);
                        if !follow { ui.ctx().request_repaint_after(std::time::Duration::from_millis(500)) }
                        let mut seek = None;
                        egui::ScrollArea::vertical().id_salt("paroles").auto_shrink([false; 2]).show(ui, |ui| {
                            // Comme Musique : grandes lignes en gras, la ligne en cours bien noire, les autres estompées
                            ui.spacing_mut().item_spacing.y = 16.0;
                            ui.add_space(10.0);
                            if l.synced.is_empty() { ui.label(theme::w(&l.plain, 700.0).size(22.0)); }
                            for (i, (t, line)) in l.synced.iter().enumerate() {
                                let is = Some(i) == cur;
                                let col = if is { theme::ink(ui) } else { theme::ink(ui).gamma_multiply(0.28) };
                                let r = ui.add(egui::Label::new(theme::w(if line.is_empty() { "♪" } else { line }, 760.0).size(24.0).color(col)).sense(egui::Sense::click()))
                                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                                if is && follow && self.lyrics_follow.1 != Some(i) { r.scroll_to_me(Some(egui::Align::Center)); self.lyrics_follow.1 = Some(i) }
                                if r.clicked() { seek = Some(*t) }
                            }
                            ui.add_space(80.0);
                        });
                        // Un clic sur une ligne y va, et les paroles se remettent à suivre
                        if let Some(t) = seek { self.player.seek(t as f64 / 1000.0); self.lyrics_user_at = None; self.lyrics_follow.1 = None }
                    }
                }
    }
}

impl eframe::App for App {
    /// Appelé à chaque passe, et aussi quand la fenêtre est cachée (⌘W) ou réduite, où `ui` ne l'est plus :
    /// la lecture (morceau suivant, touches multimédia) doit donc avancer ici.
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        #[cfg(windows)]
        let hwnd = {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            frame.window_handle().ok().and_then(|h| match h.as_raw() { RawWindowHandle::Win32(w) => Some(w.hwnd.get() as *mut std::ffi::c_void), _ => None })
        };
        #[cfg(not(windows))]
        let (hwnd, _) = (None, frame);
        self.drive_media(ctx, hwnd);
        self.drive_player();
        if self.player.playing || self.player.loading { ctx.request_repaint_after(std::time::Duration::from_millis(250)) }
        // Fermer la sortie audio après une longue pause, même si la fenêtre ne bouge plus
        else if let Some(t) = self.player.rest() { ctx.request_repaint_after(t + std::time::Duration::from_millis(100)) }
    }
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        self.ui_app(ui, frame)
    }
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) { self.player.save(); if self.settings_dirty { self.core.save_settings() } }
}

impl App {
    /// Bandeau « nouvelle version » : mise à jour en un clic (téléchargée, installée à la place, relancée).
    fn bandeau_maj(&mut self, ui: &mut Ui) {
        use crate::maj::Etat;
        let etat = self.core.maj.lock().unwrap().clone();
        let (texte, offre) = match &etat {
            Etat::Rien => return,
            Etat::Dispo(o) => {
                if self.maj_plus_tard { return }
                (format!("MéloDyx {} est disponible (vous avez la {}).", o.version, env!("CARGO_PKG_VERSION")), Some(o.clone()))
            }
            Etat::EnCours(m) => (m.clone(), None),
            Etat::Erreur(e) => (format!("Mise à jour impossible : {e}"), None),
        };
        egui::Frame::new().fill(accent().gamma_multiply(0.12)).corner_radius(10.0).inner_margin(egui::Margin::symmetric(14, 10)).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(theme::semibold(&texte));
                if let Some(o) = &offre {
                    if theme::primary(ui, ic::DOWNLOAD_SIMPLE, "Mettre à jour").clicked() { let _ = o; self.installer_maj() }
                    if theme::secondary(ui, "", "Plus tard").clicked() { self.maj_plus_tard = true }
                } else if matches!(etat, Etat::Erreur(_)) && theme::secondary(ui, "", "Fermer").clicked() {
                    *self.core.maj.lock().unwrap() = Etat::Rien;
                }
            });
            if let Some(o) = offre.filter(|o| !o.notes.is_empty()) {
                ui.label(egui::RichText::new(o.notes.lines().next().unwrap_or_default()).size(12.0).weak());
            }
        });
        ui.add_space(10.0);
    }

    fn ui_app(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.shortcuts(&ctx);
        self.covers.begin(&ctx);
        self.poll_outputs();
        self.expire_views();
        // Lecture et touches multimédia : dans `logic`, qui tourne aussi fenêtre cachée
        // Réglages modifiés en continu (volume, zoom) : enregistrés quand on lâche la souris
        let zoom = ctx.zoom_factor();
        { let mut s = self.core.settings.lock().unwrap(); if (s.zoom - zoom).abs() > 0.01 { s.zoom = zoom; self.settings_dirty = true } }
        if self.settings_dirty && !ctx.input(|i| i.pointer.any_down()) { self.settings_dirty = false; self.core.save_settings() }
        let panel_fill = ui.visuals().panel_fill;
        let mac = theme::mac_chrome();
        let top_pad: i8 = if mac { 44 } else { 12 };
        egui::Panel::left("menu").resizable(true).default_size(220.0).size_range(190.0..=300.0)
            .frame(egui::Frame::new().fill(theme::sidebar_fill(ui)).inner_margin(egui::Margin { left: 10, right: 10, top: top_pad, bottom: 8 }))
            .show(ui, |ui| {
                // Haut de la barre latérale : là où sont les boutons de la fenêtre, on la déplace en glissant
                if mac {
                    let r = egui::Rect::from_min_max(ui.max_rect().min - egui::vec2(10.0, 44.0), egui::pos2(ui.max_rect().right() + 10.0, ui.max_rect().top() - 4.0));
                    if ui.interact(r, egui::Id::unique("deplacer-menu"), egui::Sense::click_and_drag()).drag_started() { ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag) }
                }
                ui.spacing_mut().item_spacing.y = 1.0;
                let n_dl = self.core.downloads.snapshot().len();
                let lists = self.sidebar_view();
                let bottom_h = 74.0;
                egui::ScrollArea::vertical().id_salt("menu").auto_shrink([false; 2]).max_height(ui.available_height() - bottom_h).show(ui, |ui| {
                    let nav = |ui: &mut Ui, app: &mut App, p: Page, icon: &str, label: &str, badge: Option<String>| {
                        if theme::sidebar_item(ui, icon, label, badge, app.page == p).clicked() {
                            app.history.clear();
                            app.selected.clear();
                            if p == Page::Search { app.focus_search = true; app.submitted.clear() }
                            app.page = p;
                        }
                    };
                    nav(ui, self, Page::Search, ic::MAGNIFYING_GLASS, "Rechercher", None);
                    nav(ui, self, Page::Home, ic::HOUSE, "Accueil", None);
                    nav(ui, self, Page::Recap, ic::CHART_BAR, "Récap", None);
                    theme::sidebar_header(ui, "Bibliothèque");
                    nav(ui, self, Page::Artists, ic::MICROPHONE_STAGE, "Artistes", None);
                    nav(ui, self, Page::Albums, ic::VINYL_RECORD, "Albums", None);
                    nav(ui, self, Page::Songs, ic::MUSIC_NOTE, "Morceaux", None);
                    nav(ui, self, Page::Downloads, ic::DOWNLOAD_SIMPLE, "Téléchargements", if self.core.downloads.blocked().is_some() { Some("!".into()) } else { (n_dl > 0).then(|| n_dl.to_string()) });
                    let extra = self.extra_copies();
                    if self.page != Page::Duplicates { self.dups = None }
                    nav(ui, self, Page::Duplicates, ic::COPY, "Doublons", (extra > 0).then(|| extra.to_string()));
                    // Pastille : ce qui demande un geste, sauf les doublons qui ont déjà la leur juste au-dessus
                    let n = self.core.health_lines(0).iter().filter(|l| l.level == crate::sante::Level::Warn).count();
                    nav(ui, self, Page::Health, ic::HEARTBEAT, "Santé", (n > 0).then(|| n.to_string()));
                    theme::sidebar_header(ui, "Playlists");
                    nav(ui, self, Page::Playlists, ic::DOTS_NINE, "Toutes les playlists", None);
                    for (id, name, smart, fav, first) in lists.iter() {
                        let (resp, icon) = theme::sidebar_row(ui, name, None, self.page == Page::Playlist(id.clone()));
                        match first {
                            // Petite pochette, comme les playlists de la barre latérale de Musique
                            Some(song) if !*fav => { self.cover_at(ui, icon.shrink(1.0), song, 4.0); }
                            _ => { ui.painter().text(icon.center(), egui::Align2::CENTER_CENTER, if *fav { ic::HEART } else if *smart { ic::SPARKLE } else { ic::MUSIC_NOTES_SIMPLE }, egui::FontId::proportional(18.0), theme::tint()); }
                        }
                        if resp.clicked() { self.go(Page::Playlist(id.clone())) }
                    }
                    ui.add_space(8.0);
                });
                // En bas, comme le compte dans Musique : appareils et réglages
                ui.add_space(4.0);
                ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), theme::hairline(ui));
                ui.add_space(5.0);
                let nav_b = |ui: &mut Ui, app: &mut App, p: Page, icon: &str, label: &str| { if theme::sidebar_item(ui, icon, label, None, app.page == p).clicked() { app.history.clear(); app.page = p } };
                nav_b(ui, self, Page::Devices, ic::DEVICES, "Mes appareils");
                nav_b(ui, self, Page::Settings, ic::GEAR_SIX, "Réglages");
            });
        // Filet entre la barre latérale et le contenu
        let side = self.side != Side::None && self.page != Page::NowPlaying;
        if side {
            egui::Panel::right("cote").resizable(true).default_size(300.0).size_range(250.0..=460.0)
                .frame(egui::Frame::new().fill(theme::sidebar_fill(ui)).inner_margin(egui::Margin { left: 22, right: 16, top: top_pad, bottom: 8 }))
                .show(ui, |ui| self.side_panel(ui));
        }
        egui::CentralPanel::default().frame(egui::Frame::new().fill(panel_fill)).show(ui, |ui| {
            let full = ui.max_rect();
            ui.painter().vline(full.left(), full.y_range(), theme::divider(ui));
            if side { ui.painter().vline(full.right(), full.y_range(), theme::divider(ui)); }
            self.content_rect = full;
            if self.page == Page::NowPlaying { self.now_background(ui, full) }
            self.toolbar(ui);
            if self.page == Page::NowPlaying { self.page_now(ui); return }
            let page = self.page.clone();
            if page == Page::Artists {
                self.page_artists(ui);
                return;
            }
            let side_margin: i8 = if page == Page::Songs { 14 } else { 34 };
            egui::ScrollArea::vertical().id_salt(format!("{page:?}")).auto_shrink([false; 2]).show(ui, |ui| {
                egui::Frame::new().inner_margin(egui::Margin { left: side_margin, right: side_margin.min(26), top: 0, bottom: 0 }).show(ui, |ui| {
                ui.set_max_width(ui.available_width());
                self.bandeau_maj(ui);
                match page {
                    Page::Home => self.page_home(ui),
                    Page::Search => self.page_search(ui),
                    Page::Songs => self.page_songs(ui),
                    Page::Albums => self.page_albums(ui),
                    Page::Artists | Page::NowPlaying => {}
                    Page::Playlists => self.page_playlists(ui),
                    Page::Playlist(id) => self.page_playlist(ui, &id),
                    Page::Album(id) => self.page_online_album(ui, &id),
                    Page::Artist(id) => self.page_artist(ui, &id),
                    Page::OnlinePlaylist(id) => self.page_online_playlist(ui, &id),
                    Page::Browse(id, params, title) => self.page_browse(ui, &id, params, &title),
                    Page::LocalAlbum(a) => self.page_local_group(ui, Some(&a), None),
                    Page::LocalArtist(a) => self.page_local_group(ui, None, Some(&a)),
                    Page::Downloads => self.page_downloads(ui),
                    Page::Devices => self.page_devices(ui),
                    Page::Settings => self.page_settings(ui),
                    Page::Recap => self.page_recap(ui),
                    Page::Trash => self.page_trash(ui),
                    Page::Duplicates => self.page_duplicates(ui),
                    Page::Health => self.page_health(ui),
                }
                // Place pour le mini-lecteur qui flotte au-dessus du contenu
                ui.add_space(96.0);
                });
            });
        });
        if self.page != Page::NowPlaying { self.mini_player(&ctx) }
        // Renommer une playlist
        if let Some((id, mut name)) = self.rename.take() {
            let (mut done, mut cancel) = (false, false);
            let m = egui::Modal::new(egui::Id::unique("renommer")).show(&ctx, |ui| {
                ui.set_width(340.0);
                ui.label(theme::section("Renommer la playlist"));
                ui.add_space(8.0);
                let r = ui.add(egui::TextEdit::singleline(&mut name).desired_width(f32::INFINITY).margin(egui::vec2(8.0, 6.0)));
                // Le champ reçoit le curseur à l'ouverture seulement (pas à chaque image : on peut cliquer ailleurs)
                if !self.rename_focused { r.request_focus(); self.rename_focused = true }
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) { done = true }
                ui.add_space(12.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::primary(ui, "", "Renommer").clicked() { done = true }
                    if theme::tool(ui, "", "Annuler").clicked() { cancel = true }
                });
            });
            if done && !name.trim().is_empty() { self.core.lib.lock().unwrap().rename(&id, name.trim()) } else if !cancel && !m.should_close() { self.rename = Some((id, name)) }
            if self.rename.is_none() { self.rename_focused = false }
        }
        // Modifier les infos d'un morceau
        if let Some((file, mut e)) = self.edit.take() {
            let (mut done, mut cancel) = (false, false);
            let m = egui::Modal::new(egui::Id::unique("infos")).show(&ctx, |ui| {
                ui.set_width(400.0);
                ui.label(theme::section("Infos du morceau"));
                ui.add_space(8.0);
                let mut t = e.title.clone().unwrap_or_default(); let mut a = e.artist.clone().unwrap_or_default(); let mut al = e.album.clone().unwrap_or_default();
                let mut y = e.year.unwrap_or(0);
                egui::Grid::new("edit").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                    for (l, v) in [("Titre", &mut t), ("Artiste", &mut a), ("Album", &mut al)] {
                        ui.label(RichText::new(l).color(theme::weak(ui)));
                        ui.add(egui::TextEdit::singleline(v).desired_width(300.0).margin(egui::vec2(8.0, 5.0)));
                        ui.end_row();
                    }
                    ui.label(RichText::new("Année").color(theme::weak(ui))); ui.add(egui::DragValue::new(&mut y).range(0..=2100)); ui.end_row();
                });
                e = TrackEdit { title: Some(t), artist: Some(a), album: Some(al), year: (y > 0).then_some(y), at: 0 };
                ui.add_space(6.0);
                ui.label(RichText::new("Le fichier n'est pas modifié : les infos corrigées se synchronisent avec tes autres appareils.").size(11.0).color(theme::weak(ui)));
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::primary(ui, "", "Enregistrer").clicked() { done = true }
                    if theme::tool(ui, "", "Annuler").clicked() { cancel = true }
                });
            });
            if done { self.core.lib.lock().unwrap().set_edit(&file, e) } else if !cancel && !m.should_close() { self.edit = Some((file, e)) }
        }
        if let Some(c) = self.confirm.take() { self.confirm_window(&ctx, c) }
        if self.show_shortcuts { self.shortcuts_window(&ctx) }
        // Messages : capsule au-dessus de la barre de lecture
        let toast = self.core.toast.lock().unwrap().clone();
        if let Some((t, at)) = toast {
            let age = at.elapsed().as_secs_f32();
            if age < 4.0 {
                let alpha = (age * 6.0).min(1.0).min((4.0 - age) * 3.0).clamp(0.0, 1.0);
                egui::Area::new(egui::Id::unique("toast")).anchor(egui::Align2::CENTER_BOTTOM, [0.0, -84.0]).interactable(false).show(&ctx, |ui| {
                    ui.set_opacity(alpha);
                    let fill = if ui.visuals().dark_mode { Color32::from_rgb(58, 58, 62) } else { Color32::from_rgb(40, 40, 44) };
                    egui::Frame::new().fill(fill).corner_radius(18).inner_margin(egui::Margin::symmetric(16, 9))
                        .shadow(egui::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(60) }).show(ui, |ui| {
                        ui.label(theme::semibold(t).color(Color32::WHITE));
                    });
                });
                ctx.request_repaint_after(std::time::Duration::from_millis(60));
            } else { *self.core.toast.lock().unwrap() = None }
        }
        let _ = &self.status;
        let _ = &self.selected;
    }

    fn confirm_window(&mut self, ctx: &egui::Context, c: Confirm) {
        let (mut done, mut cancel) = (false, false);
        let m = egui::Modal::new(egui::Id::unique("confirmer")).show(ctx, |ui| {
            ui.set_width(360.0);
            ui.label(theme::section(&c.title));
            ui.add_space(6.0);
            ui.label(RichText::new(&c.text).color(theme::weak(ui)));
            ui.add_space(14.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::danger(ui, "", c.button).clicked() { done = true }
                if theme::tool(ui, "", "Annuler").clicked() { cancel = true }
            });
        });
        if !done { if !cancel && !m.should_close() { self.confirm = Some(c) } return }
        let mut lib = self.core.lib.lock().unwrap();
        let msg = match c.act {
            Act::Delete(ids) => match lib.delete_tracks(&ids) {
                0 => NO_FOLDER.into(),
                n => { self.selected.clear(); format!("{} supprimé{}", plural(n, "morceau"), if n > 1 { "s" } else { "" }) }
            },
            Act::EmptyTrash => { lib.empty_trash(); "Corbeille vidée".into() }
            Act::ClearHistory => { lib.clear_history(0); "Historique effacé".into() }
            Act::ClearHour => { let n = lib.clear_history(now_ms() - 3_600_000); format!("{n} écoute(s) effacée(s)") }
            Act::KeepBest => {
                let all: Vec<_> = self.dups.take().unwrap_or_default().iter().map(|g| (g[0].id.clone(), g[1..].iter().map(|t| t.id.clone()).collect::<Vec<_>>())).collect();
                match lib.keep_all(&all) { 0 if lib.music_dir.is_dir() => COPIES_CHANGED.into(), 0 => NO_FOLDER.into(), n => format!("{n} fichier{} en double supprimé{}", if n > 1 { "s" } else { "" }, if n > 1 { "s" } else { "" }) }
            }
        };
        drop(lib);
        self.core.say(msg);
    }

    fn shortcuts_window(&mut self, ctx: &egui::Context) {
        let cmd = if cfg!(target_os = "macos") { "⌘" } else { "Ctrl+" };
        let m = egui::Modal::new(egui::Id::unique("raccourcis")).show(ctx, |ui| {
            ui.set_width(460.0);
            ui.horizontal(|ui| {
                ui.label(theme::section("Raccourcis clavier"));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { if theme::icon_button(ui, ic::X, 14.0, theme::weak(ui)).clicked() { self.show_shortcuts = false } });
            });
            ui.add_space(6.0);
            let rows: Vec<(String, &str)> = vec![
                ("Espace".into(), "Lecture / pause"),
                (format!("{cmd}→   {cmd}←"), "Morceau suivant / précédent"),
                ("→   ←".into(), "Avancer / reculer (durée dans Réglages)"),
                (format!("{cmd}↑   {cmd}↓"), "Monter / baisser le volume"),
                ("M".into(), "Couper / rétablir le son"),
                ("S   R".into(), "Aléatoire / répéter"),
                ("N".into(), "Page « En lecture »"),
                ("L   Q".into(), "Paroles / file d'attente"),
                (format!("{cmd}F"), "Rechercher"),
                (format!("{cmd}[   ⌫"), "Retour"),
                (format!("{cmd},"), "Réglages"),
                (format!("{cmd}W"), "Fermer la fenêtre (la musique continue)"),
                (format!("{cmd}+   {cmd}−   {cmd}0"), "Agrandir / réduire / taille normale"),
                ("?".into(), "Cette aide"),
            ];
            egui::Grid::new("kbd").num_columns(2).spacing([18.0, 8.0]).show(ui, |ui| {
                for (k, l) in rows {
                    egui::Frame::new().fill(ui.visuals().extreme_bg_color).corner_radius(5).inner_margin(egui::Margin::symmetric(7, 2)).show(ui, |ui| { ui.label(RichText::new(k).monospace().size(12.0)); });
                    ui.label(l);
                    ui.end_row();
                }
            });
            ui.add_space(8.0);
            ui.label(RichText::new("Les touches multimédia du clavier (lecture, suivant, précédent) et les commandes du système marchent aussi, fenêtre en arrière-plan.").size(11.0).color(theme::weak(ui)));
        });
        if m.should_close() { self.show_shortcuts = false }
    }
}

/// Ferme la fenêtre sans quitter, comme Musique d'Apple : sur Mac l'appli est masquée et
/// revient d'un clic sur son icône du Dock ; ailleurs la fenêtre est réduite dans la barre des tâches.
fn close_window(ctx: &egui::Context) {
    #[cfg(target_os = "macos")]
    if let Some(mtm) = objc2::MainThreadMarker::new() {
        objc2_app_kit::NSApplication::sharedApplication(mtm).hide(None);
        return;
    }
    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
}

fn bars(ui: &mut Ui, data: &[(String, f32)]) {
    let max = data.iter().map(|d| d.1).fold(1.0f32, f32::max);
    let h = 90.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width().min(760.0), h + 18.0), egui::Sense::hover());
    let w = rect.width() / data.len().max(1) as f32;
    for (i, (l, v)) in data.iter().enumerate() {
        let bh = h * v / max;
        let x = rect.left() + i as f32 * w;
        ui.painter().rect_filled(egui::Rect::from_min_size(egui::pos2(x + 2.0, rect.top() + h - bh), egui::vec2(w - 4.0, bh)), 3, accent());
        ui.painter().text(egui::pos2(x + w / 2.0, rect.top() + h + 9.0), egui::Align2::CENTER_CENTER, l, egui::FontId::proportional(10.0), ui.visuals().weak_text_color());
    }
}

/// « 1 titre », « 3 titres », « 2 morceaux ».
/// 2134 → « 2 134 » (espace insécable, à la française).
fn nombre(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() { if i > 0 && (s.len() - i) % 3 == 0 { out.push('\u{a0}') } out.push(c) }
    out
}

/// Comme `plural`, avec les milliers séparés.
fn plural_n(n: usize, word: &str) -> String {
    let w = if n <= 1 { word.to_string() } else if word.ends_with("eau") { format!("{word}x") } else { format!("{word}s") };
    format!("{} {w}", nombre(n))
}

/// Durée totale lisible : « 3 h 12 min », « 5 j 4 h ».
fn duree_longue(sec: i64) -> String {
    let (h, m) = (sec / 3600, sec % 3600 / 60);
    if h >= 48 { format!("{} j {} h", h / 24, h % 24) } else if h > 0 { format!("{h} h {m:02} min") } else { format!("{m} min") }
}

const COPIES_CHANGED: &str = "Rien supprimé : ces copies ont changé entre-temps, la liste vient d'être refaite";
const NO_FOLDER: &str = "Rien supprimé : le dossier de musique est introuvable ou protégé (disque débranché ?)";

fn plural(n: usize, word: &str) -> String {
    if n <= 1 { format!("{n} {word}") } else if word.ends_with("eau") { format!("{n} {word}x") } else { format!("{n} {word}s") }
}

use crate::sante::ago;

fn capital(s: &str) -> String { let mut c = s.chars(); c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default() }

/// Navigateurs dont yt-dlp sait lire les cookies (identifiant yt-dlp, nom), ceux installés d'abord sur Mac.
fn cookie_browsers() -> Vec<(&'static str, &'static str)> {
    let all = [("brave", "Brave", "Brave Browser"), ("chrome", "Chrome", "Google Chrome"), ("firefox", "Firefox", "Firefox"),
               ("edge", "Edge", "Microsoft Edge"), ("safari", "Safari", "Safari"), ("opera", "Opera", "Opera"),
               ("vivaldi", "Vivaldi", "Vivaldi"), ("chromium", "Chromium", "Chromium")];
    if cfg!(target_os = "macos") {
        let installed = |app: &str| ["/Applications", "/System/Applications", "/System/Cryptexes/App/System/Applications"].iter()
            .any(|d| std::path::Path::new(d).join(format!("{app}.app")).exists())
            || dirs_home().map(|h| h.join("Applications").join(format!("{app}.app")).exists()).unwrap_or(false);
        let mut v: Vec<_> = all.iter().filter(|(_, _, app)| installed(app)).map(|(id, n, _)| (*id, *n)).collect();
        if !v.iter().any(|(id, _)| *id == "safari") { v.push(("safari", "Safari")) }
        v
    } else if cfg!(windows) {
        all.iter().filter(|(id, _, _)| *id != "safari").map(|(id, n, _)| (*id, *n)).collect()
    } else {
        all.iter().filter(|(id, _, _)| !["safari", "edge"].contains(id)).map(|(id, n, _)| (*id, *n)).collect()
    }
}

fn dirs_home() -> Option<std::path::PathBuf> { std::env::var_os("HOME").map(std::path::PathBuf::from) }

/// Lien de la vidéo choisie : un lien YouTube collé, un identifiant, sinon la vidéo refusée.
pub fn robot_url(choice: &str, refused: &str) -> String {
    let watch = |id: &str| format!("https://www.youtube.com/watch?v={id}");
    let c = choice.trim();
    if c.is_empty() { return watch(refused) }
    if c.starts_with("http://") || c.starts_with("https://") { return c.to_string() }
    if c.contains("youtube.com") || c.contains("youtu.be") { return format!("https://{c}") }
    if is_video_id(c) { watch(c) } else { watch(refused) }
}

/// Lien YouTube ou identifiant de vidéo (11 caractères) : ce que le champ « Vidéo à ouvrir » accepte.
pub fn robot_input_ok(choice: &str) -> bool {
    let c = choice.trim();
    c.is_empty() || c.contains("youtube.com") || c.contains("youtu.be") || is_video_id(c)
}

fn is_video_id(c: &str) -> bool { c.len() == 11 && c.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_') }

/// Ouvre l'adresse dans ce navigateur (sur Mac), sinon dans le navigateur par défaut.
fn open_in_browser(browser: &str, url: &str) {
    // Tests de l'interface : on note l'adresse au lieu d'ouvrir un vrai navigateur
    if let Ok(f) = std::env::var("MELO_OUVERTURES") { let _ = std::fs::OpenOptions::new().create(true).append(true).open(f).and_then(|mut f| { use std::io::Write; writeln!(f, "{browser} {url}") }); return }
    let app = match browser { "brave" => "Brave Browser", "chrome" => "Google Chrome", "firefox" => "Firefox", "edge" => "Microsoft Edge",
                              "safari" => "Safari", "opera" => "Opera", "vivaldi" => "Vivaldi", "chromium" => "Chromium", _ => "" };
    if cfg!(target_os = "macos") && !app.is_empty() {
        let _ = std::process::Command::new("open").args(["-a", app, url]).spawn();
    } else if cfg!(windows) {
        let _ = std::process::Command::new("cmd").args(["/C", "start", "", url]).spawn();
    } else {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }
}

/// Montre le fichier dans le Finder, l'Explorateur ou le gestionnaire de fichiers.
fn reveal(p: &std::path::Path) {
    if cfg!(target_os = "macos") { let _ = std::process::Command::new("open").arg("-R").arg(p).spawn(); }
    else if cfg!(windows) { let _ = std::process::Command::new("explorer").arg(format!("/select,{}", p.display())).spawn(); }
    else if let Some(d) = p.parent() { open_path(d) }
}

fn open_path(p: &std::path::Path) {
    let cmd = if cfg!(target_os = "macos") { "open" } else if cfg!(windows) { "explorer" } else { "xdg-open" };
    let _ = std::process::Command::new(cmd).arg(p).spawn();
}
