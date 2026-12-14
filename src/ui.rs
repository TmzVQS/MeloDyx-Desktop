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

use crate::theme::{self, ACCENT};

#[derive(Clone, PartialEq, Debug)]
pub enum Page {
    Home, Search, Songs, Albums, Artists, Playlists, Playlist(String), Album(String), Artist(String), OnlinePlaylist(String),
    Browse(String, Option<String>, String), LocalAlbum(String), LocalArtist(String), Downloads, Devices, Settings, Recap, Trash, Duplicates,
}

/// Résultats chargés en arrière-plan.
#[derive(Default)]
struct Cache {
    pages: HashMap<String, Result<OnlinePage, String>>,
    search: HashMap<String, Result<(Vec<Item>, Option<String>), String>>,
    suggestions: Vec<String>,
    lyrics: HashMap<String, Option<services::Lyrics>>,
    streams: HashMap<String, Result<PathBuf, String>>,
    covers: HashMap<String, Option<Vec<u8>>>,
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
    recap_period: usize,
    dups: Option<Vec<Vec<crate::model::LocalTrack>>>,
    status: String,
    selected: HashSet<String>,
    edit: Option<(String, TrackEdit)>,
}

#[derive(PartialEq)]
enum Side { None, Queue, Lyrics }

impl App {
    pub fn new(cc: &eframe::CreationContext, core: Arc<Core>) -> App {
        egui_extras::install_image_loaders(&cc.egui_ctx);
        *core.ctx.lock().unwrap() = Some(cc.egui_ctx.clone());
        theme::install(&cc.egui_ctx);
        let mut player = Player::new(core.data_dir.join("file.json"));
        {
            let s = core.settings.lock().unwrap();
            player.crossfade = s.crossfade;
            player.set_speed(s.speed);
            let mut fx = player.effects.lock().unwrap();
            fx.eq_on = s.eq_on;
            fx.gains = core::eq_gains(&s.eq_preset, &s.eq_custom);
            fx.bass = s.bass;
            fx.version += 1;
        }
        let start = match core.settings.lock().unwrap().start_tab.as_str() { "home" => Page::Home, _ => Page::Songs };
        let mut app = App {
            maj_plus_tard: false,
            core, player, page: start, history: vec![], cache: Default::default(), loading: HashSet::new(), query: String::new(),
            submitted: String::new(), filter: youtube::Filter::Songs, lib_filter: String::new(), side: Side::None, pending_load: None,
            pairing: None, pair_input: String::new(), import_link: String::new(), import_text: String::new(), import_name: String::new(),
            new_name: String::new(), rename: None, recap_period: 1, dups: None, status: String::new(), selected: HashSet::new(), edit: None,
        };
        if app.player.current().is_some() { app.pending_load = Some((app.player.index, false, app.player.restore_position())) }
        app
    }

    fn go(&mut self, p: Page) {
        if self.page != p { self.history.push(std::mem::replace(&mut self.page, p)); }
    }

    // ───────────── Chargements en arrière-plan ─────────────

    fn fetch_page(&mut self, key: &str, f: impl FnOnce() -> anyhow::Result<OnlinePage> + Send + 'static) -> Option<Result<OnlinePage, String>> {
        if let Some(r) = self.cache.lock().unwrap().pages.get(key) { return Some(r.clone()) }
        if self.loading.insert(key.to_string()) {
            let (cache, core, key) = (self.cache.clone(), self.core.clone(), key.to_string());
            std::thread::spawn(move || {
                let r = f().map_err(|e| e.to_string());
                cache.lock().unwrap().pages.insert(key, r);
                core.repaint();
            });
        }
        None
    }

    fn cover_bytes(&mut self, t: &LocalTrack) -> Option<Vec<u8>> {
        let key = t.file_name.clone();
        if let Some(c) = self.cache.lock().unwrap().covers.get(&key) { return c.clone() }
        if self.loading.insert(format!("cover:{key}")) {
            let path = self.core.lib.lock().unwrap().path_of(t);
            let (cache, core) = (self.cache.clone(), self.core.clone());
            std::thread::spawn(move || {
                let c = crate::library::embedded_cover(&path);
                cache.lock().unwrap().covers.insert(key, c);
                core.repaint();
            });
        }
        None
    }

    fn cover(&mut self, ui: &mut Ui, song: &Song, size: f32) {
        let local = self.core.lib.lock().unwrap().track(&song.id).cloned();
        let rounding = egui::CornerRadius::same((size / 8.0) as u8);
        if let Some(t) = &local && let Some(bytes) = self.cover_bytes(t) {
            ui.add(egui::Image::from_bytes(format!("bytes://{}", t.file_name), bytes).fit_to_exact_size(egui::vec2(size, size)).corner_radius(rounding));
            return;
        }
        let url = if !song.thumb.is_empty() { song.thumb.clone() } else { local.map(|t| t.thumbnail_url).unwrap_or_default() };
        if url.is_empty() {
            let (r, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
            ui.painter().rect_filled(r, rounding, ACCENT.gamma_multiply(0.2));
            ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, "♪", egui::FontId::proportional(size * 0.4), ACCENT);
        } else {
            ui.add(egui::Image::new(url).fit_to_exact_size(egui::vec2(size, size)).corner_radius(rounding));
        }
    }

    // ───────────── Lecture ─────────────

    fn play(&mut self, songs: Vec<Song>, start: usize, shuffled: bool) {
        if songs.is_empty() { return }
        self.player.set_queue(songs, start, shuffled);
        self.pending_load = Some((self.player.index, true, 0.0));
    }

    /// Fichier à lire : sur l'ordinateur, sinon téléchargé en cache par yt-dlp.
    fn resolve(&mut self, song: &Song) -> Option<Result<PathBuf, String>> {
        let local = { let lib = self.core.lib.lock().unwrap(); lib.find_song(song).map(|t| lib.path_of(t)) };
        if let Some(p) = local && p.exists() { return Some(Ok(p)) }
        let Some(id) = song.youtube_id().map(String::from) else { return Some(Err("Fichier introuvable".into())) };
        if let Some(r) = self.cache.lock().unwrap().streams.get(&id) { return Some(r.clone()) }
        if self.loading.insert(format!("stream:{id}")) {
            let (cache, core) = (self.cache.clone(), self.core.clone());
            std::thread::spawn(move || {
                let dir = core.data_dir.join("ecoute");
                let _ = std::fs::create_dir_all(&dir);
                let out = dir.join(format!("{id}.m4a"));
                let r = if out.exists() { Ok(out) } else if !core.tools.ready() { Err("Outils de téléchargement en cours d'installation…".to_string()) } else {
                    let st = crate::tools::command(core.tools.ytdlp())
                        .arg(format!("https://music.youtube.com/watch?v={id}")).args(["--no-playlist", "-f", "bestaudio[ext=m4a]/bestaudio", "-x", "--audio-format", "m4a"])
                        .arg("--ffmpeg-location").arg(&core.tools.dir).arg("--js-runtimes").arg(format!("deno:{}", core.tools.deno().display()))
                        .arg("-o").arg(dir.join(format!("{id}.%(ext)s"))).output();
                    match st {
                        Ok(o) if out.exists() => { let _ = o; Ok(out) }
                        Ok(o) => Err(String::from_utf8_lossy(&o.stderr).lines().filter(|l| l.contains("ERROR")).last().unwrap_or("Lecture impossible").replace("ERROR: ", "")),
                        Err(e) => Err(e.to_string()),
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
        let tag = hex::encode(&sha2::Sha256::digest(src.to_string_lossy().as_bytes())[..8]);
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

    fn drive_player(&mut self) {
        if let Some(i) = self.player.tick() { self.pending_load = Some((i, true, 0.0)) }
        if let Some(s) = self.player.listen_to_record.take() { self.core.lib.lock().unwrap().record_listen(&s) }
        if self.player.ended && self.core.settings.lock().unwrap().autoplay {
            self.player.ended = false;
            if let Some(last) = self.player.queue.last().map(|q| q.song.clone()) && let Some(id) = last.youtube_id().map(String::from) {
                let key = format!("radio:{id}");
                if let Some(Ok(p)) = self.fetch_page(&key, move || Ok(OnlinePage { songs: youtube::next(Some(&id), None)?.0, ..Default::default() })) {
                    let recent: HashSet<String> = self.player.queue.iter().map(|q| q.song.id.clone()).collect();
                    let fresh: Vec<Song> = p.songs.into_iter().filter(|s| !recent.contains(&s.id)).take(10).collect();
                    if !fresh.is_empty() { self.player.add_to_queue(fresh, true); self.pending_load = Some((self.player.index + 1, true, 0.0)) }
                } else { self.player.ended = true }
            }
        }
        if let Some((i, autoplay, at)) = self.pending_load.clone() {
            let Some(song) = self.player.queue.get(i).map(|q| q.song.clone()) else { self.pending_load = None; return };
            self.player.index = i;
            match self.resolve(&song) {
                None => self.player.loading = true,
                Some(Ok(path)) => {
                    // Opus/Ogg/WebM : le lecteur ne sait pas les ouvrir, décodés en WAV en arrière-plan (sans figer la fenêtre)
                    let path = if ["opus", "ogg", "webm"].contains(&path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default().as_str()) {
                        match self.decoded(&path) {
                            None => { self.player.loading = true; return }
                            Some(Err(e)) => { self.pending_load = None; self.player.loading = false; self.player.error = Some(e); return }
                            Some(Ok(wav)) => wav,
                        }
                    } else { path };
                    self.pending_load = None;
                    let gain = if self.core.settings.lock().unwrap().normalize { self.core.lib.lock().unwrap().track(&song.id).and_then(|t| t.gain_db).unwrap_or(0.0) } else { 0.0 };
                    self.player.load(i, &path, gain, at, autoplay);
                }
                Some(Err(e)) => { self.pending_load = None; self.player.loading = false; self.player.error = Some(e) }
            }
        }
    }

    // ───────────── Éléments communs ─────────────

    fn song_row(&mut self, ui: &mut Ui, song: &Song, list: &[Song], i: usize, playlist: Option<&str>) {
        let (local, fav) = {
            let lib = self.core.lib.lock().unwrap();
            (lib.track(&song.id).map(|t| lib.display(t)), lib.is_favorite(&song.id))
        };
        let title = local.as_ref().map(|t| t.title.clone()).unwrap_or(song.title.clone());
        let artist = local.as_ref().map(|t| t.artist.clone()).unwrap_or(song.artist.clone());
        let current = self.player.current().is_some_and(|c| c.song.id == song.id);
        let row = ui.horizontal(|ui| {
            ui.set_min_height(46.0);
            self.cover(ui, song, 40.0);
            ui.vertical(|ui| {
                ui.label(RichText::new(&title).strong().variation(*b"wght", 590.0).color(if current { ACCENT } else { ui.visuals().strong_text_color() }));
                let mut sub = artist.clone();
                let d = local.as_ref().map(|t| t.duration_sec).unwrap_or(song.dur);
                if d > 0 { sub = format!("{sub} · {}", format_duration(d)) }
                if let Some(t) = &local { sub = format!("✓ {sub} · {}", t.format_label()) } else if self.core.downloads.is_queued(&song.id) { sub = format!("⬇ {sub}") }
                ui.label(RichText::new(sub).small().weak());
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.menu_button(RichText::new("•••").size(10.0), |ui| self.song_menu(ui, song, local.as_ref(), playlist));
                if fav { ui.label(RichText::new("♥").color(ACCENT)); }
            });
        }).response.interact(egui::Sense::click());
        if row.double_clicked() || row.clicked() { self.play(list.to_vec(), i, false) }
        row.context_menu(|ui| self.song_menu(ui, song, local.as_ref(), playlist));
    }

    fn song_menu(&mut self, ui: &mut Ui, song: &Song, local: Option<&LocalTrack>, playlist: Option<&str>) {
        if ui.button("Lire ensuite").clicked() { self.player.play_next(vec![song.clone()]); ui.close() }
        if ui.button("Ajouter à la file").clicked() { self.player.add_to_queue(vec![song.clone()], false); ui.close() }
        ui.menu_button("Ajouter à une playlist", |ui| {
            let lists: Vec<(String, String)> = self.core.lib.lock().unwrap().playlists.iter().filter(|p| !p.is_smart()).map(|p| (p.id.clone(), p.name.clone())).collect();
            for (id, name) in lists {
                if ui.button(&name).clicked() {
                    let n = self.core.lib.lock().unwrap().add(&id, std::slice::from_ref(song));
                    self.core.say(if n == 0 { format!("Déjà dans « {name} »") } else { format!("Ajouté à « {name} »") });
                    ui.close();
                }
            }
        });
        let fav = self.core.lib.lock().unwrap().is_favorite(&song.id);
        if ui.button(if fav { "Retirer des favoris" } else { "Favori ♥" }).clicked() { self.core.lib.lock().unwrap().toggle_favorite(song); ui.close() }
        if local.is_none() && song.youtube_id().is_some() && ui.button("Télécharger").clicked() { self.core.enqueue(vec![song.clone()]); ui.close() }
        let artist_id = if song.artist_id.is_empty() { local.map(|t| t.artist_id.clone()).unwrap_or_default() } else { song.artist_id.clone() };
        if !artist_id.is_empty() && ui.button("Voir l'artiste").clicked() { self.go(Page::Artist(artist_id)); ui.close() }
        let album_id = if song.album_id.is_empty() { local.map(|t| t.album_id.clone()).unwrap_or_default() } else { song.album_id.clone() };
        if !album_id.is_empty() && ui.button("Voir l'album").clicked() { self.go(Page::Album(album_id)); ui.close() }
        if let Some(id) = song.youtube_id() && ui.button("Radio de ce titre").clicked() {
            let id = id.to_string();
            let key = format!("radio:{id}");
            let first = song.clone();
            if let Some(Ok(p)) = self.fetch_page(&key, move || Ok(OnlinePage { songs: youtube::next(Some(&id), None)?.0, ..Default::default() })) {
                let mut list = vec![first.clone()];
                list.extend(p.songs.into_iter().filter(|s| s.id != first.id));
                self.play(list, 0, false);
            } else { self.play(vec![first], 0, false) }
            ui.close();
        }
        if let Some(id) = song.youtube_id() && ui.button("Copier le lien").clicked() { ui.ctx().copy_text(format!("https://music.youtube.com/watch?v={id}")); ui.close() }
        if let Some(t) = local && ui.button("Modifier les infos").clicked() {
            let d = self.core.lib.lock().unwrap().display(t);
            self.edit = Some((t.file_name.clone(), TrackEdit { title: Some(d.title), artist: Some(d.artist), album: Some(d.album), year: Some(d.year), at: 0 }));
            ui.close();
        }
        if let Some(pid) = playlist && ui.button("Retirer de la playlist").clicked() {
            self.core.lib.lock().unwrap().remove(pid, &HashSet::from([song.id.clone()]));
            ui.close();
        }
        if let Some(t) = local && ui.button("Supprimer de l'ordinateur").clicked() {
            self.core.lib.lock().unwrap().delete_tracks(&HashSet::from([t.id.clone()]));
            ui.close();
        }
    }

    fn item_card(&mut self, ui: &mut Ui, it: &Item, all: &[Item]) {
        let w = 150.0;
        ui.vertical(|ui| {
            ui.set_width(w);
            let rounding = if it.kind == Kind::Artist { egui::CornerRadius::same(75) } else { egui::CornerRadius::same(10) };
            let img = if it.thumb.is_empty() { None } else { Some(egui::Image::new(it.thumb.clone()).fit_to_exact_size(egui::vec2(w, w)).corner_radius(rounding).sense(egui::Sense::click())) };
            let clicked = match img {
                Some(i) => ui.add(i).clicked(),
                None => ui.add_sized([w, 40.0], egui::Button::new(RichText::new(&it.title).strong().variation(*b"wght", 590.0))).clicked(),
            };
            let t = ui.add(egui::Label::new(RichText::new(&it.title).strong().variation(*b"wght", 590.0)).truncate().sense(egui::Sense::click()));
            if !it.subtitle.is_empty() { ui.add(egui::Label::new(RichText::new(&it.subtitle).small().weak()).truncate()); }
            if clicked || t.clicked() { self.open_item(it, all) }
        });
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

    fn shelf(&mut self, ui: &mut Ui, s: &youtube::Shelf) {
        ui.horizontal(|ui| {
            ui.label(theme::section(s.title.clone()));
            if let Some(m) = &s.more_id && ui.link("Plus").clicked() { self.go(Page::Browse(m.clone(), s.more_params.clone(), s.title.clone())) }
        });
        if s.items.iter().all(|i| i.song.is_some()) && s.items.len() > 4 {
            let songs: Vec<Song> = s.items.iter().filter_map(|i| i.song.clone()).collect();
            ui.columns(2, |cols| {
                for (i, song) in songs.iter().enumerate().take(12) {
                    let songs2 = songs.clone();
                    self.song_row(&mut cols[i % 2], song, &songs2, i, None);
                }
            });
        } else {
            egui::ScrollArea::horizontal().id_salt(&s.title).show(ui, |ui| {
                ui.horizontal_top(|ui| { for it in &s.items.clone() { self.item_card(ui, it, &s.items) } });
            });
        }
        ui.add_space(14.0);
    }

    fn header(&mut self, ui: &mut Ui, thumb: &str, title: &str, sub: &str, detail: &str, songs: &[Song]) {
        ui.horizontal(|ui| {
            if !thumb.is_empty() { ui.add(egui::Image::new(thumb.to_string()).fit_to_exact_size(egui::vec2(180.0, 180.0)).corner_radius(14)); }
            ui.vertical(|ui| {
                ui.add_space(20.0);
                ui.label(RichText::new(title).size(28.0).strong().variation(*b"wght", 590.0));
                if !sub.is_empty() { ui.label(RichText::new(sub).color(ACCENT).size(16.0)); }
                if !detail.is_empty() { ui.label(RichText::new(detail).weak()); }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.add(egui::Button::new(RichText::new("▶  Lire").color(Color32::WHITE)).fill(ACCENT)).clicked() { self.play(songs.to_vec(), 0, false) }
                    if ui.button("🔀  Aléatoire").clicked() { self.play(songs.to_vec(), 0, true) }
                });
            });
        });
        ui.add_space(10.0);
    }

    // ───────────── Pages ─────────────

    fn page_home(&mut self, ui: &mut Ui) {
        ui.label(theme::title("Accueil"));
        let (recent, top, added, pins) = {
            let lib = self.core.lib.lock().unwrap();
            let pins = self.core.settings.lock().unwrap().pins.clone();
            let mut added: Vec<LocalTrack> = lib.display_tracks();
            added.sort_by_key(|t| -t.added_at);
            (lib.recent(12).iter().map(|s| Entry { id: s.id.clone(), title: s.title.clone(), artist: s.artist.clone(), dur: s.dur, thumb: s.thumb.clone(), at: 0 }.song()).collect::<Vec<_>>(),
             lib.top(12).iter().map(|s| Entry { id: s.id.clone(), title: s.title.clone(), artist: s.artist.clone(), dur: s.dur, thumb: s.thumb.clone(), at: 0 }.song()).collect::<Vec<_>>(),
             added.iter().take(12).map(|t| t.song()).collect::<Vec<_>>(),
             pins.iter().filter_map(|id| lib.playlist(id).map(|p| (p.id.clone(), p.name.clone()))).collect::<Vec<_>>())
        };
        if !pins.is_empty() {
            ui.horizontal_wrapped(|ui| { for (id, name) in pins { if ui.button(format!("📌 {name}")).clicked() { self.go(Page::Playlist(id)) } } });
        }
        for (title, list) in [("Écoutés récemment", recent), ("Tes plus écoutés", top), ("Derniers ajouts", added)] {
            if list.is_empty() { continue }
            ui.label(theme::section(title));
            ui.columns(2, |cols| { for (i, s) in list.iter().enumerate() { self.song_row(&mut cols[i % 2], s, &list, i, None) } });
            ui.add_space(12.0);
        }
        if ui.button("📊  Ton récap d'écoute").clicked() { self.go(Page::Recap) }
        ui.add_space(8.0);
        match self.fetch_page("home", || youtube::page("FEmusic_home", None)) {
            Some(Ok(p)) => for s in &p.shelves { self.shelf(ui, s) },
            Some(Err(e)) => { ui.label(RichText::new(format!("YouTube Music indisponible : {e}")).weak()); }
            None => { ui.spinner(); }
        }
    }

    fn page_search(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.query).hint_text("Titre, artiste, album, ou lien YouTube / Spotify / Deezer / Apple Music").desired_width(520.0));
            if r.changed() && !self.query.contains("://") {
                let (q, cache, core) = (self.query.clone(), self.cache.clone(), self.core.clone());
                std::thread::spawn(move || { let s = youtube::suggestions(&q); cache.lock().unwrap().suggestions = s; core.repaint() });
            }
            if (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) || ui.button("Rechercher").clicked() { self.submit_search() }
        });
        if self.submitted.is_empty() && !self.query.is_empty() {
            let sugg = self.cache.lock().unwrap().suggestions.clone();
            for s in sugg { if ui.link(&s).clicked() { self.query = s; self.submit_search() } }
        }
        if self.submitted.is_empty() {
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button("🎭 Humeurs et genres").clicked() { self.go(Page::Browse("FEmusic_moods_and_genres".into(), None, "Humeurs et genres".into())) }
                if ui.button("📈 Classements").clicked() { self.go(Page::Browse("FEmusic_charts".into(), None, "Classements".into())) }
                if ui.button("✨ Nouveautés").clicked() { self.go(Page::Browse("FEmusic_new_releases".into(), None, "Nouveautés".into())) }
            });
            ui.add_space(10.0);
            self.import_box(ui);
            return;
        }
        ui.horizontal(|ui| {
            for (f, l) in [(youtube::Filter::Songs, "Titres"), (youtube::Filter::Videos, "Vidéos"), (youtube::Filter::Albums, "Albums"), (youtube::Filter::Artists, "Artistes"), (youtube::Filter::Playlists, "Playlists")] {
                if ui.selectable_label(self.filter == f, l).clicked() { self.filter = f; self.submit_search() }
            }
        });
        let key = format!("{:?}|{}", self.filter, self.submitted);
        let r = self.cache.lock().unwrap().search.get(&key).cloned();
        match r {
            None => { ui.spinner(); }
            Some(Err(e)) => { ui.label(e); }
            Some(Ok((items, cont))) => {
                let songs: Vec<Song> = items.iter().filter_map(|i| i.song.clone()).collect();
                for it in &items {
                    if let Some(s) = &it.song {
                        let i = songs.iter().position(|x| x.id == s.id).unwrap_or(0);
                        self.song_row(ui, s, &songs, i, None);
                    } else {
                        let r = ui.horizontal(|ui| {
                            if !it.thumb.is_empty() { ui.add(egui::Image::new(it.thumb.clone()).fit_to_exact_size(egui::vec2(48.0, 48.0)).corner_radius(if it.kind == Kind::Artist { 24 } else { 6 })); }
                            ui.vertical(|ui| { ui.strong(&it.title); ui.label(RichText::new(&it.subtitle).small().weak()); });
                        }).response.interact(egui::Sense::click());
                        if r.clicked() { self.open_item(it, &items) }
                    }
                }
                if let Some(c) = cont && ui.button("Plus de résultats").clicked() {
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

    fn submit_search(&mut self) {
        let q = self.query.trim().to_string();
        if q.is_empty() { return }
        if q.contains("://") { self.open_link(&q); return }
        self.submitted = q.clone();
        let key = format!("{:?}|{}", self.filter, q);
        if self.cache.lock().unwrap().search.contains_key(&key) { return }
        let (cache, core, filter) = (self.cache.clone(), self.core.clone(), self.filter);
        std::thread::spawn(move || {
            let r = youtube::search(&q, filter).map_err(|e| e.to_string());
            cache.lock().unwrap().search.insert(key, r);
            core.repaint();
        });
    }

    fn open_link(&mut self, link: &str) {
        match youtube::parse_link(link) {
            Some(youtube::Link::Video(id)) => self.play(vec![Song { id, ..Default::default() }], 0, false),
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
                    Ok(i) => { if i.truncated { core.say("Spotify ne montre que les 100 premiers titres sans compte") } (if i.name.is_empty() { "Import".into() } else { i.name }, i.songs, link.clone()) }
                    Err(e) => { core.say(e.to_string()); return }
                },
            };
            let total = songs.len();
            let mut found = vec![];
            let mut missing = 0;
            for (i, r) in songs.iter().enumerate() {
                core.say(format!("Import « {name} » : {}/{total}", i + 1));
                match services::best_match(r) { Ok(Some(s)) => found.push(s), _ => missing += 1 }
            }
            let (pid, n) = core.lib.lock().unwrap().save_imported(&name, &source, &found, Some(download));
            if download { let have = core.lib.lock().unwrap().ids(); core.downloads.enqueue(found, Some(pid), &have); }
            core.say(format!("« {name} » : {n} titre(s) ajouté(s){}", if missing > 0 { format!(", {missing} introuvable(s)") } else { String::new() }));
        });
    }

    fn import_box(&mut self, ui: &mut Ui) {
        egui::CollapsingHeader::new("Importer une playlist (YouTube, Spotify, Deezer, Apple Music, liste de titres)").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.import_link).hint_text("Lien").desired_width(420.0));
                if ui.button("Importer et télécharger").clicked() && !self.import_link.is_empty() {
                    let l = std::mem::take(&mut self.import_link);
                    if let Some(youtube::Link::Playlist(id)) = youtube::parse_link(&l) { self.go(Page::OnlinePlaylist(id)) } else { self.import(l, None, true) }
                }
            });
            ui.add(egui::TextEdit::singleline(&mut self.import_name).hint_text("Nom de la playlist"));
            ui.add(egui::TextEdit::multiline(&mut self.import_text).hint_text("Une ligne par titre : Artiste - Titre").desired_rows(5));
            if ui.button("Importer la liste").clicked() && !self.import_text.is_empty() {
                let t = (std::mem::take(&mut self.import_name), std::mem::take(&mut self.import_text));
                self.import(String::new(), Some(t), true);
            }
        });
    }

    fn filtered_tracks(&self) -> Vec<LocalTrack> {
        let f = self.lib_filter.to_lowercase();
        let mut v: Vec<LocalTrack> = self.core.lib.lock().unwrap().display_tracks().into_iter()
            .filter(|t| f.is_empty() || t.title.to_lowercase().contains(&f) || t.artist.to_lowercase().contains(&f) || t.album.to_lowercase().contains(&f)).collect();
        v.sort_by_key(|t| -t.added_at);
        v
    }

    fn page_songs(&mut self, ui: &mut Ui) {
        let tracks = self.filtered_tracks();
        let bytes = self.core.lib.lock().unwrap().total_bytes();
        ui.horizontal(|ui| {
            ui.label(theme::title("Morceaux"));
            ui.label(RichText::new(format!("{} · {}", tracks.len(), file_size(bytes))).weak());
        });
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.lib_filter).hint_text("Filtrer").desired_width(260.0));
            let songs: Vec<Song> = tracks.iter().map(|t| t.song()).collect();
            if ui.add(egui::Button::new(RichText::new("▶ Lire").color(Color32::WHITE)).fill(ACCENT)).clicked() { self.play(songs.clone(), 0, false) }
            if ui.button("🔀 Aléatoire").clicked() { self.play(songs, 0, true) }
            if ui.button("📂 Ouvrir le dossier").clicked() { let d = self.core.lib.lock().unwrap().music_dir.clone(); open_path(&d) }
            if ui.button("🔍 Doublons").clicked() { self.dups = None; self.go(Page::Duplicates) }
        });
        if tracks.is_empty() {
            ui.add_space(30.0);
            ui.label("Aucun morceau pour l'instant : cherche des titres et télécharge-les, synchronise ton téléphone (Appareils), ou mets des fichiers dans le dossier MeloDyx.");
            return;
        }
        let songs: Vec<Song> = tracks.iter().map(|t| t.song()).collect();
        egui::ScrollArea::vertical().id_salt("songs").show_rows(ui, 48.0, songs.len(), |ui, range| {
            for i in range { let s = songs[i].clone(); self.song_row(ui, &s, &songs, i, None) }
        });
    }

    fn page_albums(&mut self, ui: &mut Ui) {
        ui.label(theme::title("Albums"));
        let mut albums: HashMap<String, Vec<LocalTrack>> = HashMap::new();
        for t in self.filtered_tracks() { if !t.album.is_empty() { albums.entry(format!("{}|{}", norm(&t.album), norm(&main_artist(&t.artist)))).or_default().push(t) } }
        let mut list: Vec<Vec<LocalTrack>> = albums.into_values().collect();
        list.sort_by_key(|a| a[0].album.to_lowercase());
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for a in list {
                    ui.vertical(|ui| {
                        ui.set_width(150.0);
                        self.cover(ui, &a[0].song(), 150.0);
                        if ui.add(egui::Label::new(RichText::new(&a[0].album).strong().variation(*b"wght", 590.0)).truncate().sense(egui::Sense::click())).clicked() { self.go(Page::LocalAlbum(a[0].album.clone())) }
                        ui.add(egui::Label::new(RichText::new(main_artist(&a[0].artist)).small().weak()).truncate());
                    });
                }
            });
        });
    }

    fn page_artists(&mut self, ui: &mut Ui) {
        ui.label(theme::title("Artistes"));
        let mut by: std::collections::BTreeMap<String, usize> = Default::default();
        for t in self.filtered_tracks() { *by.entry(main_artist(&t.artist)).or_default() += 1 }
        egui::ScrollArea::vertical().show(ui, |ui| {
            for (a, n) in by {
                if ui.add(egui::Label::new(format!("{}  ({n})", if a.is_empty() { "Artiste inconnu" } else { &a })).sense(egui::Sense::click())).clicked() { self.go(Page::LocalArtist(a)) }
            }
        });
    }

    fn page_local_group(&mut self, ui: &mut Ui, album: Option<&str>, artist: Option<&str>) {
        let mut tracks: Vec<LocalTrack> = self.core.lib.lock().unwrap().display_tracks().into_iter()
            .filter(|t| album.is_none_or(|a| t.album == a) && artist.is_none_or(|a| main_artist(&t.artist) == a)).collect();
        tracks.sort_by_key(|t| (t.disc_number, t.track_number, t.title.to_lowercase()));
        let songs: Vec<Song> = tracks.iter().map(|t| t.song()).collect();
        let title = album.or(artist).unwrap_or("");
        let thumb = tracks.first().map(|t| t.thumbnail_url.clone()).unwrap_or_default();
        self.header(ui, &thumb, title, artist.map(|_| "").unwrap_or(tracks.first().map(|t| t.artist.as_str()).unwrap_or("")), &format!("{} titres", tracks.len()), &songs);
        if let Some(id) = tracks.iter().find(|t| !t.album_id.is_empty()).map(|t| t.album_id.clone()) && album.is_some() && ui.link("Album complet en ligne").clicked() { self.go(Page::Album(id)) }
        if let Some(id) = tracks.iter().find(|t| !t.artist_id.is_empty()).map(|t| t.artist_id.clone()) && artist.is_some() && ui.link("Page de l'artiste (albums, radio, similaires)").clicked() { self.go(Page::Artist(id)) }
        for (i, s) in songs.iter().enumerate() { self.song_row(ui, s, &songs, i, None) }
    }

    fn page_playlists(&mut self, ui: &mut Ui) {
        ui.label(theme::title("Playlists"));
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.new_name).hint_text("Nom de la nouvelle playlist").desired_width(240.0));
            if ui.button("➕ Créer").clicked() && !self.new_name.trim().is_empty() {
                let n = std::mem::take(&mut self.new_name);
                let id = self.core.lib.lock().unwrap().create(&n, &[]);
                self.go(Page::Playlist(id));
            }
            if ui.button("🪄 Intelligente").clicked() {
                let id = self.core.lib.lock().unwrap().create_smart(if self.new_name.is_empty() { "Playlist intelligente" } else { &self.new_name }, SmartRules::default());
                self.new_name.clear();
                self.go(Page::Playlist(id));
            }
            if ui.button(format!("🗑 Supprimées récemment ({})", self.core.lib.lock().unwrap().trash.len())).clicked() { self.go(Page::Trash) }
        });
        self.import_box(ui);
        let (lists, folders) = { let lib = self.core.lib.lock().unwrap(); (lib.playlists.clone(), lib.folders()) };
        let row = |app: &mut App, ui: &mut Ui, p: &Playlist| {
            let label = format!("{}{}  ·  {}", if p.is_favorites() { "♥ " } else if p.is_smart() { "🪄 " } else { "" }, p.name,
                                if p.is_smart() { "intelligente".to_string() } else { format!("{} titres", p.entries.len()) });
            if ui.add(egui::Label::new(RichText::new(label).size(15.0)).sense(egui::Sense::click())).clicked() { app.go(Page::Playlist(p.id.clone())) }
        };
        for p in lists.iter().filter(|p| p.folder.is_empty()) { row(self, ui, p) }
        for f in folders {
            egui::CollapsingHeader::new(format!("📁 {f}")).default_open(true).show(ui, |ui| { for p in lists.iter().filter(|p| p.folder == f) { row(self, ui, p) } });
        }
    }

    fn page_playlist(&mut self, ui: &mut Ui, id: &str) {
        let Some(p) = self.core.lib.lock().unwrap().playlist(id).cloned() else { ui.label("Playlist introuvable"); return };
        let songs = self.core.lib.lock().unwrap().songs_of(&p);
        let total: i64 = songs.iter().map(|s| s.dur).sum();
        self.header(ui, songs.first().map(|s| s.thumb.as_str()).unwrap_or(""), &p.name, if p.folder.is_empty() { "" } else { &p.folder },
                    &format!("{} titres · {}", songs.len(), format_duration(total)), &songs);
        ui.horizontal_wrapped(|ui| {
            let (have, missing) = { let lib = self.core.lib.lock().unwrap(); (lib.ids(), lib.missing(&songs)) };
            let missing: Vec<Song> = missing.into_iter().filter(|s| s.youtube_id().is_some()).collect();
            if !missing.is_empty() && ui.button(format!("⬇ Télécharger les {} manquants", missing.len())).clicked() {
                let n = self.core.downloads.enqueue(missing, Some(p.id.clone()), &have);
                self.core.say(format!("{n} titre(s) à télécharger"));
            }
            if !p.removed_entries.is_empty() && ui.button(format!("↩ Remettre les {} retirés", p.removed_entries.len())).clicked() { self.core.lib.lock().unwrap().restore_removed(&p.id); }
            let pinned = self.core.settings.lock().unwrap().pins.contains(&p.id);
            if ui.button(if pinned { "📌 Désépingler" } else { "📌 Épingler à l'accueil" }).clicked() {
                { let mut s = self.core.settings.lock().unwrap(); if pinned { s.pins.retain(|x| x != &p.id) } else { s.pins.insert(0, p.id.clone()) } }
                self.core.save_settings();
            }
            if !p.is_favorites() {
                if ui.button("✏ Renommer").clicked() { self.rename = Some((p.id.clone(), p.name.clone())) }
                if ui.button("🗑 Supprimer").clicked() { self.core.lib.lock().unwrap().delete_playlist(&p.id); self.core.say("Playlist mise à la corbeille (30 jours)"); self.go(Page::Playlists) }
            }
            let mut auto_dl = p.auto_download;
            if ui.checkbox(&mut auto_dl, "Télécharger les nouveaux titres").changed() { self.core.lib.lock().unwrap().set_sync_options(&p.id, p.auto_sync, auto_dl) }
            if p.can_sync() {
                let mut auto_sync = p.auto_sync;
                if ui.checkbox(&mut auto_sync, "Synchronisée avec la source").changed() { self.core.lib.lock().unwrap().set_sync_options(&p.id, auto_sync, p.auto_download) }
            }
            if ui.button("📄 Exporter en M3U").clicked() && let Some(path) = rfd::FileDialog::new().set_file_name(format!("{}.m3u", p.name)).save_file() {
                let lib = self.core.lib.lock().unwrap();
                let mut out = format!("#EXTM3U\n#PLAYLIST:{}\n", p.name);
                for s in &songs {
                    out += &format!("#EXTINF:{},{} - {}\n", s.dur, s.artist, s.title);
                    out += &lib.track(&s.id).map(|t| lib.path_of(t).display().to_string()).unwrap_or(format!("https://music.youtube.com/watch?v={}", s.id));
                    out.push('\n');
                }
                let _ = std::fs::write(path, out);
            }
        });
        if let Some(mut r) = p.smart.clone() {
            egui::CollapsingHeader::new("Règles de la playlist intelligente").show(ui, |ui| {
                let mut changed = false;
                egui::Grid::new("rules").show(ui, |ui| {
                    ui.label("Artiste contient"); changed |= ui.text_edit_singleline(&mut r.artist).changed(); ui.end_row();
                    ui.label("Album contient"); changed |= ui.text_edit_singleline(&mut r.album).changed(); ui.end_row();
                    ui.label("Titre contient"); changed |= ui.text_edit_singleline(&mut r.title).changed(); ui.end_row();
                    ui.label("Favoris seulement"); changed |= ui.checkbox(&mut r.favorites_only, "").changed(); ui.end_row();
                    ui.label("Écoutés au moins"); changed |= ui.add(egui::DragValue::new(&mut r.min_plays).range(0..=500).suffix(" fois")).changed(); ui.end_row();
                    ui.label("Ajoutés depuis"); changed |= ui.add(egui::DragValue::new(&mut r.added_within_days).range(0..=3650).suffix(" jours")).changed(); ui.end_row();
                    ui.label("Pas écoutés depuis"); changed |= ui.add(egui::DragValue::new(&mut r.not_played_for_days).range(0..=3650).suffix(" jours")).changed(); ui.end_row();
                    ui.label("Années"); ui.horizontal(|ui| { changed |= ui.add(egui::DragValue::new(&mut r.year_from).range(0..=2100)).changed(); ui.label("à"); changed |= ui.add(egui::DragValue::new(&mut r.year_to).range(0..=2100)).changed(); }); ui.end_row();
                    ui.label("Ordre"); egui::ComboBox::from_id_salt("sort").selected_text(&r.sort).show_ui(ui, |ui| {
                        for s in ["ADDED", "MOST_PLAYED", "RECENTLY_PLAYED", "TITLE", "ARTIST", "YEAR"] { changed |= ui.selectable_value(&mut r.sort, s.to_string(), s).changed(); }
                    }); ui.end_row();
                    ui.label("Limite"); changed |= ui.add(egui::DragValue::new(&mut r.limit).range(0..=1000).suffix(" titres")).changed(); ui.end_row();
                });
                if changed { self.core.lib.lock().unwrap().set_smart(&p.id, r) }
            });
        }
        ui.separator();
        for (i, s) in songs.iter().enumerate() {
            ui.horizontal(|ui| {
                if !p.is_smart() {
                    if ui.small_button("↑").clicked() && i > 0 { self.core.lib.lock().unwrap().move_entry(&p.id, i, i - 1) }
                    if ui.small_button("↓").clicked() && i + 1 < songs.len() { self.core.lib.lock().unwrap().move_entry(&p.id, i, i + 1) }
                }
                ui.vertical(|ui| self.song_row(ui, s, &songs, i, (!p.is_smart()).then_some(p.id.as_str())));
            });
        }
    }

    fn page_duplicates(&mut self, ui: &mut Ui) {
        ui.label(theme::title("Doublons"));
        if self.dups.is_none() { self.dups = Some(self.core.lib.lock().unwrap().duplicates()) }
        let groups = self.dups.clone().unwrap_or_default();
        if groups.is_empty() { ui.label("Aucun doublon : chaque son n'est qu'une fois sur l'ordinateur."); return }
        ui.label(RichText::new(format!("{} titres en plusieurs exemplaires. La meilleure copie est en premier ; supprimer garde ses places dans les playlists, et la suppression vaut pour tes autres appareils.", groups.len())).weak());
        if ui.button(format!("Garder la meilleure copie partout ({} fichiers en moins)", groups.iter().map(|g| g.len() - 1).sum::<usize>())).clicked() {
            let mut lib = self.core.lib.lock().unwrap();
            for g in &groups { lib.keep_only(&g[0].id, &g[1..].iter().map(|t| t.id.clone()).collect::<Vec<_>>()) }
            drop(lib);
            self.core.say("Doublons supprimés");
            self.dups = None;
            return;
        }
        ui.add_space(8.0);
        let mut action: Option<(String, Vec<String>)> = None;
        egui::ScrollArea::vertical().id_salt("dups").show(ui, |ui| {
            for g in &groups {
                ui.label(RichText::new(format!("{} — {}", g[0].title, g[0].artist)).strong());
                for (i, t) in g.iter().enumerate() {
                    let n = self.core.lib.lock().unwrap().playlist_count(&t.id);
                    ui.horizontal(|ui| {
                        ui.label(format!("   {} · {} kbps · {}:{:02} · {} playlist(s) · {}", t.ext().to_uppercase(), t.bitrate_kbps, t.duration_sec / 60, t.duration_sec % 60, n, t.file_name));
                        if i == 0 { ui.label(RichText::new("meilleure").color(Color32::from_rgb(60, 170, 90))); }
                        if ui.button("Garder celle-ci").clicked() {
                            action = Some((t.id.clone(), g.iter().filter(|o| o.id != t.id).map(|o| o.id.clone()).collect()));
                        }
                    });
                }
                ui.add_space(6.0);
            }
        });
        if let Some((keep, others)) = action {
            self.core.lib.lock().unwrap().keep_only(&keep, &others);
            self.core.say("Copie en double supprimée");
            self.dups = None;
        }
    }

    fn page_trash(&mut self, ui: &mut Ui) {
        ui.label(theme::section("Supprimées récemment"));
        let trash = self.core.lib.lock().unwrap().trash.clone();
        if trash.is_empty() { ui.label("La corbeille est vide."); }
        for p in &trash {
            ui.horizontal(|ui| {
                ui.label(format!("{} ({} titres)", p.name, p.entries.len()));
                if ui.button("Restaurer").clicked() { self.core.lib.lock().unwrap().restore_deleted(&p.id) }
            });
        }
        if !trash.is_empty() && ui.button("Vider la corbeille").clicked() { self.core.lib.lock().unwrap().empty_trash(); }
    }

    fn page_online_album(&mut self, ui: &mut Ui, id: &str) {
        let key = format!("album:{id}");
        let idc = id.to_string();
        match self.fetch_page(&key, move || youtube::album(&idc)) {
            None => { ui.spinner(); }
            Some(Err(e)) => { ui.label(e); }
            Some(Ok(p)) => {
                self.header(ui, &p.thumb, &p.title, p.artist_name.as_deref().unwrap_or(""), &[p.subtitle.clone(), p.second_subtitle.clone()].join(" · "), &p.songs);
                let missing = self.core.lib.lock().unwrap().missing(&p.songs);
                ui.horizontal(|ui| {
                    if missing.is_empty() { ui.label(RichText::new("✓ Album complet sur l'ordinateur").color(Color32::from_rgb(60, 170, 90))); }
                    else if ui.button(format!("⬇ Télécharger les {} manquants", missing.len())).clicked() { self.core.enqueue(missing); }
                    if ui.button("➕ Enregistrer comme playlist").clicked() {
                        self.core.lib.lock().unwrap().save_imported(&p.title, &format!("yt:{}", p.playlist_id.clone().unwrap_or(id.to_string())), &p.songs, None);
                        self.core.say("Enregistré dans tes playlists");
                    }
                    if let Some(a) = p.artist_id.clone() && ui.link(format!("Plus de {}", p.artist_name.clone().unwrap_or_default())).clicked() { self.go(Page::Artist(a)) }
                });
                for (i, s) in p.songs.iter().enumerate() { self.song_row(ui, s, &p.songs, i, None) }
                for s in &p.shelves { self.shelf(ui, s) }
            }
        }
    }

    fn page_online_playlist(&mut self, ui: &mut Ui, id: &str) {
        let key = format!("playlist:{id}");
        let idc = id.to_string();
        match self.fetch_page(&key, move || youtube::playlist(&idc)) {
            None => { ui.spinner(); }
            Some(Err(e)) => { ui.label(e); }
            Some(Ok(p)) => {
                self.header(ui, &p.thumb, &p.title, p.artist_name.as_deref().unwrap_or(""), &format!("{} titres", p.songs.len()), &p.songs);
                ui.horizontal(|ui| {
                    let source = format!("yt:{}", p.playlist_id.clone().unwrap_or(id.to_string()));
                    if ui.button("➕ Enregistrer (synchronisée avec YouTube)").clicked() { self.core.lib.lock().unwrap().save_imported(&p.title, &source, &p.songs, Some(false)); self.core.say("Playlist enregistrée") }
                    if ui.button("⬇ Enregistrer et télécharger").clicked() {
                        let (pid, _) = self.core.lib.lock().unwrap().save_imported(&p.title, &source, &p.songs, Some(true));
                        let have = self.core.lib.lock().unwrap().ids();
                        self.core.downloads.enqueue(p.songs.clone(), Some(pid), &have);
                    }
                });
                for (i, s) in p.songs.iter().enumerate() { self.song_row(ui, s, &p.songs, i, None) }
            }
        }
    }

    fn page_artist(&mut self, ui: &mut Ui, id: &str) {
        let key = format!("artist:{id}");
        let idc = id.to_string();
        match self.fetch_page(&key, move || youtube::artist(&idc)) {
            None => { ui.spinner(); }
            Some(Err(e)) => { ui.label(e); }
            Some(Ok(p)) => {
                ui.horizontal(|ui| {
                    if !p.thumb.is_empty() { ui.add(egui::Image::new(p.thumb.clone()).fit_to_exact_size(egui::vec2(160.0, 160.0)).corner_radius(80)); }
                    ui.vertical(|ui| {
                        ui.label(RichText::new(&p.title).size(28.0).strong().variation(*b"wght", 590.0));
                        ui.label(RichText::new(&p.subtitle).weak());
                        if let Some(r) = p.radio_id.clone() && ui.add(egui::Button::new(RichText::new("📻 Radio de l'artiste").color(Color32::WHITE)).fill(ACCENT)).clicked() {
                            let key = format!("artistradio:{r}");
                            if let Some(Ok(pp)) = self.fetch_page(&key, move || Ok(OnlinePage { songs: youtube::next(None, Some(&r))?.0, ..Default::default() })) { self.play(pp.songs, 0, false) }
                        }
                    });
                });
                let mine: Vec<Song> = self.core.lib.lock().unwrap().display_tracks().into_iter().filter(|t| norm(&main_artist(&t.artist)) == norm(&p.title)).map(|t| t.song()).collect();
                if !mine.is_empty() {
                    ui.label(theme::section("Sur ton ordinateur"));
                    for (i, s) in mine.iter().enumerate().take(6) { self.song_row(ui, s, &mine, i, None) }
                }
                for s in &p.shelves { self.shelf(ui, s) }
                if !p.description.is_empty() { ui.label(RichText::new(&p.description).weak()); }
            }
        }
    }

    fn page_browse(&mut self, ui: &mut Ui, id: &str, params: Option<String>, title: &str) {
        ui.label(theme::title(title));
        let key = format!("browse:{id}:{}", params.clone().unwrap_or_default());
        let idc = id.to_string();
        match self.fetch_page(&key, move || youtube::page(&idc, params.as_deref())) {
            None => { ui.spinner(); }
            Some(Err(e)) => { ui.label(e); }
            Some(Ok(p)) => {
                for (i, s) in p.songs.iter().enumerate() { self.song_row(ui, s, &p.songs, i, None) }
                for s in &p.shelves {
                    if s.items.iter().all(|i| i.kind == Kind::Mood) {
                        ui.label(theme::section(s.title.clone()));
                        ui.horizontal_wrapped(|ui| { for it in &s.items { if ui.button(&it.title).clicked() { self.go(Page::Browse(it.id.clone(), it.params.clone(), it.title.clone())) } } });
                    } else { self.shelf(ui, s) }
                }
            }
        }
    }

    fn page_downloads(&mut self, ui: &mut Ui) {
        ui.label(theme::title("Téléchargements"));
        let st = self.core.tools_status.lock().unwrap().clone();
        if !st.is_empty() { ui.label(RichText::new(st).color(ACCENT)); }
        ui.horizontal(|ui| {
            let mut paused = *self.core.downloads.paused.lock().unwrap();
            if ui.checkbox(&mut paused, "En pause").changed() { *self.core.downloads.paused.lock().unwrap() = paused }
            if ui.button("Réessayer les échecs").clicked() { self.core.downloads.retry_failed() }
            if ui.button("Tout annuler").clicked() { self.core.downloads.clear() }
            ui.label(RichText::new(format!("yt-dlp {}", self.core.tools.version())).weak());
        });
        let jobs = self.core.downloads.snapshot();
        if jobs.is_empty() { ui.label("Rien à télécharger."); }
        egui::ScrollArea::vertical().show(ui, |ui| {
            for j in jobs {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("{} — {}", j.song.title, j.song.artist)).strong().variation(*b"wght", 590.0));
                    match j.state {
                        crate::downloads::JobState::Waiting => { ui.label("en attente"); }
                        crate::downloads::JobState::Running(p) => { ui.add(egui::ProgressBar::new(p).desired_width(160.0).show_percentage()); }
                        crate::downloads::JobState::Finishing => { ui.label("pochette et infos…"); }
                        crate::downloads::JobState::Failed(e) => { ui.label(RichText::new(format!("échec : {e}")).color(Color32::from_rgb(220, 120, 40))); }
                    }
                    if ui.small_button("✕").clicked() { self.core.downloads.cancel(&j.song.id) }
                });
            }
        });
    }

    fn page_devices(&mut self, ui: &mut Ui) {
        ui.label(theme::title("Mes appareils"));
        ui.label(RichText::new("Playlists, favoris, historique et morceaux se synchronisent par le Wi-Fi avec MéloDyx sur ton iPhone, ton Android ou un autre ordinateur. Rien n'est remplacé : ce qui manque d'un côté est repris de l'autre.").weak());
        let mut changed = false;
        {
            let mut s = self.core.settings.lock().unwrap();
            theme::group(ui, "Cet ordinateur", |g| {
                g.row("Nom", "", |ui| changed |= ui.add(egui::TextEdit::singleline(&mut s.device_name).desired_width(220.0)).changed());
                changed |= g.toggle("Synchronisation automatique", "toutes les 5 minutes, quand un appareil est sur le Wi-Fi", &mut s.sync_enabled);
                g.row("Titres manquants", "d'où viennent les morceaux qui ne sont pas encore ici", |ui| {
                    let label = match s.source.as_str() { "internet" => "Par internet", "wifi" => "Mes appareils seulement", _ => "Mes appareils, sinon internet" };
                    egui::ComboBox::from_id_salt("source").selected_text(label).width(220.0).show_ui(ui, |ui| {
                        for (v, l) in [("internet", "Par internet"), ("wifi", "Mes appareils seulement"), ("both", "Mes appareils, sinon internet")] {
                            changed |= ui.selectable_value(&mut s.source, v.to_string(), l).changed();
                        }
                    });
                });
                g.row("Recevoir", "morceaux copiés depuis mes autres appareils", |ui| {
                    let label = match s.scope.as_str() { "playlists" => "Ceux de mes playlists", "all" => "Tous", _ => "Aucun" };
                    egui::ComboBox::from_id_salt("scope").selected_text(label).width(220.0).show_ui(ui, |ui| {
                        for (v, l) in [("playlists", "Ceux de mes playlists"), ("all", "Tous"), ("none", "Aucun")] {
                            changed |= ui.selectable_value(&mut s.scope, v.to_string(), l).changed();
                        }
                    });
                });
            });
        }
        if changed { self.core.save_settings() }

        let peers = self.core.settings.lock().unwrap().peers.clone();
        theme::group(ui, "Appareils jumelés", |g| {
            if peers.is_empty() { g.full(|ui| { ui.label(RichText::new("Aucun appareil pour l'instant. Jumelle ton téléphone ci-dessous.").weak()); }); }
            for p in &peers {
                g.full(|ui| {
                    ui.horizontal(|ui| {
                        let icon = match p.platform.to_lowercase().as_str() { x if x.contains("ios") || x.contains("iphone") => "📱", x if x.contains("android") => "📱", _ => "💻" };
                        ui.label(RichText::new(icon).size(22.0));
                        ui.vertical(|ui| {
                            ui.label(theme::semibold(&p.name));
                            let st = self.core.peer_states.lock().unwrap().get(&p.id).cloned().unwrap_or(PeerState::Idle);
                            let (txt, col) = match st {
                                PeerState::Idle => (p.last_sync.map(|t| format!("{} · dernière synchro {}", p.platform, ago(t))).unwrap_or(format!("{} · jamais synchronisé", p.platform)), ui.visuals().weak_text_color()),
                                PeerState::Syncing(m) => (m, ACCENT),
                                PeerState::Ok(t) => (format!("{} · synchronisé {}", p.platform, ago(t)), ui.visuals().weak_text_color()),
                                PeerState::Failed(e) => (format!("⚠ {e}"), ui.visuals().warn_fg_color),
                            };
                            ui.label(RichText::new(txt).size(11.0).color(col));
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("Oublier").clicked() { self.core.forget_peer(&p.id) }
                            if theme::secondary(ui, "Synchroniser").clicked() { let (c, pp) = (self.core.clone(), p.clone()); std::thread::spawn(move || c.sync_with(&pp)); }
                        });
                    });
                    ui.add_space(4.0);
                    let (mut send, mut receive) = (p.send, p.receive);
                    let mut ch = false;
                    ui.horizontal(|ui| { ui.add_space(34.0); ch |= theme::toggle(ui, &mut send).changed(); ui.label(format!("Envoyer mes morceaux à {}", p.name)); });
                    ui.horizontal(|ui| { ui.add_space(34.0); ch |= theme::toggle(ui, &mut receive).changed(); ui.label("Recevoir ses morceaux"); });
                    if ch { self.core.set_peer_exchange(&p.id, send, receive) }
                });
            }
        });
        ui.label(RichText::new("Playlists, favoris et historique sont toujours réunis ; les interrupteurs ne règlent que l'échange des fichiers.").size(11.0).weak());

        theme::group(ui, "Jumeler un appareil", |g| {
            g.full(|ui| {
                ui.label("Dans MéloDyx sur ton téléphone : Réglages › Mes appareils › Scanner un QR code.");
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if theme::primary(ui, "Afficher mon QR code").clicked() { self.pairing = self.core.begin_pairing() }
                    ui.add(egui::TextEdit::singleline(&mut self.pair_input).hint_text("ou colle un lien melodyx://jumeler…").desired_width(300.0).margin(egui::vec2(8.0, 5.0)));
                    if theme::secondary(ui, "Jumeler").clicked() && !self.pair_input.is_empty() {
                        let (c, l) = (self.core.clone(), std::mem::take(&mut self.pair_input));
                        std::thread::spawn(move || match c.pair_with_link(&l) { Ok(p) => c.say(format!("Jumelé avec {}", p.name)), Err(e) => c.say(e) });
                    }
                });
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
        egui::CollapsingHeader::new(RichText::new("Journal").weak()).show(ui, |ui| { for l in self.core.log.lock().unwrap().iter() { ui.label(RichText::new(l).monospace().small()); } });
    }

    fn page_settings(&mut self, ui: &mut Ui) {
        ui.label(theme::title("Réglages"));
        let mut s = self.core.settings.lock().unwrap().clone();
        let before = s.clone();
        theme::group(ui, "Téléchargements", |g| {
            g.row("Format", "", |ui| {
                egui::ComboBox::from_id_salt("format").selected_text(s.format.label()).width(240.0).show_ui(ui, |ui| {
                    for f in [crate::downloads::Format::M4A, crate::downloads::Format::OPUS, crate::downloads::Format::MP3] { ui.selectable_value(&mut s.format, f, f.label()); }
                });
            });
            g.row("Téléchargements simultanés", "", |ui| { ui.add(egui::Slider::new(&mut s.parallel, 1..=6)); });
            g.row("Dossier de la musique", &s.music_dir.as_ref().map(|d| d.display().to_string()).unwrap_or_default(), |ui| {
                if ui.button("Changer…").clicked() && let Some(d) = rfd::FileDialog::new().pick_folder() { s.music_dir = Some(d) }
            });
        });
        theme::group(ui, "Lecture", |g| {
            g.row("Fondu enchaîné", "", |ui| { ui.add(egui::Slider::new(&mut s.crossfade, 0.0..=12.0).suffix(" s")); });
            g.row("Vitesse", "", |ui| { ui.add(egui::Slider::new(&mut s.speed, 0.5..=2.0).suffix("×")); });
            g.toggle("Égaliseur de volume", "même niveau sonore pour tous les morceaux", &mut s.normalize);
            g.toggle("Lecture automatique", "titres dans le même esprit quand la file se termine", &mut s.autoplay);
            g.toggle("Paroles", "LRCLIB (titre, artiste et durée envoyés)", &mut s.lyrics);
        });
        theme::group(ui, "Son", |g| {
            g.row("Égaliseur", "", |ui| {
                egui::ComboBox::from_id_salt("eq").selected_text(&s.eq_preset).width(130.0).show_ui(ui, |ui| {
                    for p in ["FLAT", "BASS", "VOCAL", "ROCK", "ELECTRO", "POP", "JAZZ", "CLASSICAL", "CUSTOM"] { ui.selectable_value(&mut s.eq_preset, p.to_string(), p); }
                });
                theme::toggle(ui, &mut s.eq_on);
            });
            if s.eq_preset == "CUSTOM" {
                g.full(|ui| { ui.horizontal(|ui| { for gain in s.eq_custom.iter_mut() { ui.add(egui::Slider::new(gain, -12.0..=12.0).vertical()); } }); });
            }
            g.row("Renfort des basses", "", |ui| { ui.add(egui::Slider::new(&mut s.bass, 0.0..=12.0).suffix(" dB")); });
        });
        theme::group(ui, "Sauvegarde et statistiques", |g| {
            g.toggle("Sauvegarde automatique", "une par jour, les 7 dernières gardées", &mut s.auto_backup);
            g.toggle("DomoTech", "envoyer mes statistiques d'écoute à DomoTech sur cet ordinateur", &mut s.domotech);
            g.full(|ui| {
                ui.horizontal(|ui| {
                    if ui.button("Exporter…").clicked() && let Some(p) = rfd::FileDialog::new().set_file_name(format!("MeloDyx-Ordinateur-{}.json", chrono::Local::now().format("%Y-%m-%d"))).save_file() {
                        let _ = std::fs::write(p, serde_json::to_vec(&self.core.export().to_json()).unwrap_or_default());
                    }
                    for (label, merge) in [("Fusionner…", true), ("Restaurer…", false)] {
                        if ui.button(label).clicked() && let Some(p) = rfd::FileDialog::new().add_filter("Sauvegarde MeloDyx", &["json"]).pick_file() {
                            match std::fs::read(&p).map_err(anyhow::Error::from).and_then(|d| crate::merge::Backup::parse(&d)) {
                                Ok(b) => { let me = self.core.me(); self.core.lib.lock().unwrap().import(&b, merge, Some(me)); self.core.say(format!("{} playlists, {} écoutes", b.playlists.len(), b.listens.len())) }
                                Err(e) => self.core.say(e.to_string()),
                            }
                        }
                    }
                });
                ui.label(RichText::new("Les sauvegardes de MéloDyx Android et iPhone sont lues aussi. « Fusionner » réunit tout sans rien perdre.").size(11.0).weak());
            });
        });
        theme::group(ui, "Historique d'écoute", |g| {
            g.full(|ui| {
                ui.horizontal(|ui| {
                    if ui.button("Effacer la dernière heure").clicked() { let n = self.core.lib.lock().unwrap().clear_history(now_ms() - 3_600_000); self.core.say(format!("{n} écoute(s) effacée(s)")) }
                    if ui.add(egui::Button::new(RichText::new("Tout effacer").color(ui.visuals().error_fg_color))).clicked() { self.core.lib.lock().unwrap().clear_history(0); }
                });
            });
        });
        ui.add_space(20.0);
        if s.music_dir != before.music_dir && let Some(d) = &s.music_dir {
            let mut lib = self.core.lib.lock().unwrap();
            lib.music_dir = d.clone();
            let _ = std::fs::create_dir_all(d);
            lib.scan();
        }
        if s.crossfade != before.crossfade { self.player.crossfade = s.crossfade }
        if s.speed != before.speed { self.player.set_speed(s.speed) }
        if s.eq_on != before.eq_on || s.eq_preset != before.eq_preset || s.eq_custom != before.eq_custom || s.bass != before.bass {
            let mut fx = self.player.effects.lock().unwrap();
            fx.eq_on = s.eq_on; fx.gains = core::eq_gains(&s.eq_preset, &s.eq_custom); fx.bass = s.bass; fx.version += 1;
        }
        let changed = serde_json::to_string(&s).ok() != serde_json::to_string(&before).ok();
        if changed { *self.core.settings.lock().unwrap() = s; self.core.save_settings(); }
    }

    fn page_recap(&mut self, ui: &mut Ui) {
        ui.label(theme::title("Ton récap"));
        ui.horizontal(|ui| { for (i, l) in ["7 jours", "Ce mois-ci", "Cette année", "Toujours"].iter().enumerate() { if ui.selectable_label(self.recap_period == i, *l).clicked() { self.recap_period = i } } });
        use chrono::Datelike;
        let now = chrono::Local::now();
        let from = match self.recap_period {
            0 => now_ms() - 7 * 86_400_000,
            1 => chrono::NaiveDate::from_ymd_opt(now.year(), now.month(), 1).and_then(|d| d.and_hms_opt(0, 0, 0)).map(|d| d.and_local_timezone(chrono::Local).unwrap().timestamp_millis()).unwrap_or(0),
            2 => chrono::NaiveDate::from_ymd_opt(now.year(), 1, 1).and_then(|d| d.and_hms_opt(0, 0, 0)).map(|d| d.and_local_timezone(chrono::Local).unwrap().timestamp_millis()).unwrap_or(0),
            _ => 0,
        };
        let r = services::recap(&self.core.lib.lock().unwrap().listens, from);
        ui.horizontal_wrapped(|ui| {
            for (v, l) in [(format!("{} h {:02}", r.minutes / 60, r.minutes % 60), "temps d'écoute"), (r.listens.to_string(), "écoutes"), (r.days.to_string(), "jours"),
                           (format!("{} j", r.streak), "série record"), (r.tracks.to_string(), "titres différents")] {
                egui::Frame::new().fill(ACCENT.gamma_multiply(0.12)).corner_radius(10).inner_margin(12).show(ui, |ui| {
                    ui.vertical(|ui| { ui.label(RichText::new(v).size(22.0).strong().variation(*b"wght", 590.0)); ui.label(RichText::new(l).weak()); });
                });
            }
        });
        ui.columns(2, |c| {
            c[0].label(theme::section("Artistes préférés"));
            for (i, (a, n, m)) in r.artists.iter().enumerate() { c[0].label(format!("{}. {a} — {n} écoutes, {m} min", i + 1)); }
            c[1].label(theme::section("Titres préférés"));
            for (i, (t, a, n)) in r.titles.iter().enumerate().take(10) { c[1].label(format!("{}. {t} — {a} ({n})", i + 1)); }
        });
        if !r.new_artists.is_empty() { ui.label(theme::section("Découvertes")); ui.label(r.new_artists.join(", ")); }
        ui.label(theme::section("Mois par mois"));
        bars(ui, &r.months.iter().map(|(l, n)| (l.clone(), *n as f32)).collect::<Vec<_>>());
        ui.label(theme::section("Heures d'écoute"));
        bars(ui, &r.hours.iter().enumerate().map(|(h, n)| (format!("{h}"), *n as f32)).collect::<Vec<_>>());
        ui.label(theme::section("Jours de la semaine"));
        bars(ui, &["lun", "mar", "mer", "jeu", "ven", "sam", "dim"].iter().zip(r.weekdays).map(|(d, n)| (d.to_string(), n as f32)).collect::<Vec<_>>());
    }

    // ───────────── Barre de lecture et panneaux ─────────────

    fn player_bar(&mut self, ui: &mut Ui) {
        let cur = self.player.current().cloned();
        let ink = ui.visuals().strong_text_color();
        let weak = ui.visuals().weak_text_color();
        let total = ui.available_width();
        ui.horizontal(|ui| {
            ui.set_min_height(54.0);
            ui.spacing_mut().item_spacing.x = 2.0;
            let start = ui.cursor().left();
            if theme::icon_button(ui, "🔀", 13.0, if self.player.shuffle { ACCENT } else { weak }).on_hover_text("Aléatoire").clicked() { self.player.toggle_shuffle() }
            if theme::icon_button(ui, "⏮", 18.0, ink).clicked() {
                if self.player.position() > 3.0 || self.player.index == 0 { self.player.seek(0.0) } else { self.pending_load = Some((self.player.index - 1, true, 0.0)) }
            }
            let playing = self.player.playing;
            if theme::icon_button(ui, if playing { "⏸" } else { "▶" }, 26.0, ink).clicked() {
                if playing { self.player.pause() } else if self.player.needs_load() { self.pending_load = Some((self.player.index, true, self.player.restore_position())) } else { self.player.play() }
            }
            if theme::icon_button(ui, "⏭", 18.0, ink).clicked() && self.player.index + 1 < self.player.queue.len() { self.pending_load = Some((self.player.index + 1, true, 0.0)) }
            let rep = if self.player.repeat == Repeat::One { "🔂" } else { "🔁" };
            if theme::icon_button(ui, rep, 13.0, if self.player.repeat == Repeat::Off { weak } else { ACCENT }).on_hover_text("Répéter").clicked() {
                self.player.repeat = match self.player.repeat { Repeat::Off => Repeat::All, Repeat::All => Repeat::One, Repeat::One => Repeat::Off };
            }
            let used = ui.cursor().left() - start;
            let right_w = 110.0;
            let lcd_w = (total - 2.0 * used.max(right_w) - 32.0).clamp(300.0, 640.0);
            ui.add_space(((total - used - lcd_w - right_w) / 2.0).max(8.0));

            // « Écran » central : pochette, titre, artiste, progression
            let lcd = if ui.visuals().dark_mode { Color32::from_rgb(44, 44, 47) } else { Color32::from_rgb(244, 244, 246) };
            egui::Frame::new().fill(lcd).stroke(theme::hairline(ui)).corner_radius(8).inner_margin(egui::Margin::same(4)).show(ui, |ui| {
                ui.set_width(lcd_w - 8.0);
                ui.set_height(46.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    match &cur {
                        Some(c) => self.cover(ui, &c.song, 46.0),
                        None => {
                            let (r, _) = ui.allocate_exact_size(egui::vec2(46.0, 46.0), egui::Sense::hover());
                            ui.painter().rect_filled(r, 5, ACCENT.gamma_multiply(0.15));
                            ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, "♪", egui::FontId::proportional(20.0), ACCENT);
                        }
                    }
                    let fav = cur.as_ref().is_some_and(|c| self.core.lib.lock().unwrap().is_favorite(&c.song.id));
                    let inner = ui.available_width() - 34.0;
                    ui.allocate_ui(egui::vec2(inner, 46.0), |ui| {
                        ui.vertical_centered(|ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            match &cur {
                                Some(c) => {
                                    let local = self.core.lib.lock().unwrap().display_of(&c.song.id);
                                    ui.add(egui::Label::new(theme::semibold(local.as_ref().map(|t| t.title.clone()).unwrap_or(c.song.title.clone())).size(12.0)).truncate());
                                    let artist = local.as_ref().map(|t| t.artist.clone()).unwrap_or(c.song.artist.clone());
                                    let sub = if self.player.loading { "Chargement…".to_string() } else { self.player.error.clone().unwrap_or(artist) };
                                    if ui.add(egui::Label::new(RichText::new(sub).size(11.0).color(weak)).truncate().sense(egui::Sense::click())).clicked() && !c.song.artist_id.is_empty() {
                                        self.go(Page::Artist(c.song.artist_id.clone()))
                                    }
                                }
                                None => { ui.add_space(6.0); ui.label(theme::semibold("MéloDyx").size(12.0).color(weak)); ui.label(RichText::new("Choisis un titre à écouter").size(11.0).color(weak)); }
                            }
                            // Progression : barre fine à hauteur fixe (cliquer ou glisser pour avancer)
                            let pos = self.player.position();
                            let dur = self.player.duration.max(1.0);
                            let (rect, r) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 12.0), egui::Sense::click_and_drag());
                            let font = egui::FontId::proportional(9.5);
                            // Compteur toujours lisible (0:00 au début, -0:00 à la fin) ; rien sans titre en cours
                            let clock = |t: f64| { let t = t.max(0.0) as i64; if t >= 3600 { format!("{}:{:02}:{:02}", t / 3600, t % 3600 / 60, t % 60) } else { format!("{}:{:02}", t / 60, t % 60) } };
                            let (l, rt) = if cur.is_some() && self.player.duration > 1.0 { (clock(pos), format!("-{}", clock(dur - pos))) } else { (String::new(), String::new()) };
                            let left = ui.painter().layout_no_wrap(l, font.clone(), weak);
                            let right = ui.painter().layout_no_wrap(rt, font, weak);
                            let track = egui::Rect::from_min_max(egui::pos2(rect.left() + 36.0, rect.center().y - 1.5), egui::pos2(rect.right() - 40.0, rect.center().y + 1.5));
                            let drag_at = r.interact_pointer_pos().map(|p| ((p.x - track.left()) / track.width()).clamp(0.0, 1.0));
                            let shown = if r.dragged() { drag_at.unwrap_or(0.0) } else { (pos / dur).clamp(0.0, 1.0) as f32 };
                            let p = ui.painter();
                            p.galley(egui::pos2(track.left() - 6.0 - left.size().x, rect.center().y - left.size().y / 2.0), left, weak);
                            p.galley(egui::pos2(track.right() + 6.0, rect.center().y - right.size().y / 2.0), right, weak);
                            p.rect_filled(track, 2, weak.gamma_multiply(0.35));
                            let done = egui::Rect::from_min_max(track.min, egui::pos2(track.left() + track.width() * shown, track.max.y));
                            p.rect_filled(done, 2, if cur.is_some() { weak } else { weak.gamma_multiply(0.35) });
                            if r.hovered() || r.dragged() { p.circle_filled(egui::pos2(done.right(), track.center().y), 4.5, ink); }
                            if cur.is_some() && (r.drag_stopped() || r.clicked()) && let Some(f) = drag_at { self.player.seek(f as f64 * dur) }
                        });
                    });
                    if let Some(c) = &cur && theme::icon_button(ui, if fav { "♥" } else { "♡" }, 14.0, ACCENT).clicked() { self.core.lib.lock().unwrap().toggle_favorite(&c.song); }
                });
            });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(8.0);
                if theme::icon_button(ui, "☰", 15.0, if self.side == Side::Queue { ACCENT } else { weak }).on_hover_text("À suivre").clicked() { self.side = if self.side == Side::Queue { Side::None } else { Side::Queue } }
                if theme::icon_button(ui, "💬", 14.0, if self.side == Side::Lyrics { ACCENT } else { weak }).on_hover_text("Paroles").clicked() { self.side = if self.side == Side::Lyrics { Side::None } else { Side::Lyrics } }
                let asleep = self.player.sleep_at.is_some() || self.player.sleep_end_of_track;
                ui.menu_button(RichText::new("🌙").size(14.0).color(if asleep { ACCENT } else { weak }), |ui| {
                    for m in [15u64, 30, 45, 60] { if ui.button(format!("{m} minutes")).clicked() { self.player.sleep_at = Some(std::time::Instant::now() + std::time::Duration::from_secs(m * 60)); ui.close() } }
                    if ui.button("Fin du morceau").clicked() { self.player.sleep_end_of_track = true; ui.close() }
                    if ui.button("Annuler").clicked() { self.player.sleep_at = None; self.player.sleep_end_of_track = false; ui.close() }
                });
            });
        });
    }

    fn side_panel(&mut self, ui: &mut Ui) {
        match self.side {
            Side::Queue => {
                ui.horizontal(|ui| { ui.label(theme::section("À suivre")); if ui.small_button("Vider").clicked() { self.player.clear_up_next() } });
                let next: Vec<_> = self.player.up_next().to_vec();
                egui::ScrollArea::vertical().show(ui, |ui| {
                    for (k, q) in next.iter().enumerate() {
                        ui.horizontal(|ui| {
                            let i = self.player.index + 1 + k;
                            if ui.add(egui::Label::new(format!("{}{} — {}", if q.suggested { "✨ " } else { "" }, q.song.title, q.song.artist)).truncate().sense(egui::Sense::click())).clicked() {
                                self.pending_load = Some((i, true, 0.0));
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.small_button("✕").clicked() { self.player.remove(q.key) }
                                if ui.small_button("↓").clicked() { self.player.move_item(i, i + 1) }
                                if ui.small_button("↑").clicked() && i > self.player.index + 1 { self.player.move_item(i, i - 1) }
                            });
                        });
                    }
                });
            }
            Side::Lyrics => {
                let Some(c) = self.player.current().cloned() else { return };
                if !self.core.settings.lock().unwrap().lyrics { ui.label("Paroles désactivées (Réglages)."); return }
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
                        ui.spinner();
                    }
                    Some(None) => { ui.label("Paroles indisponibles."); }
                    Some(Some(l)) if l.is_empty() => { ui.label("Pas de paroles pour ce titre."); }
                    Some(Some(l)) => {
                        let now = (self.player.position() * 1000.0) as i64;
                        let cur = l.index_at(now);
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            if l.synced.is_empty() { ui.label(&l.plain); }
                            for (i, (t, line)) in l.synced.iter().enumerate() {
                                let is = Some(i) == cur;
                                let r = ui.add(egui::Label::new(RichText::new(if line.is_empty() { "♪" } else { line }).size(if is { 20.0 } else { 16.0 })
                                    .color(if is { ACCENT } else { ui.visuals().weak_text_color() })).sense(egui::Sense::click()));
                                if is { r.scroll_to_me(Some(egui::Align::Center)) }
                                if r.clicked() { self.player.seek(*t as f64 / 1000.0) }
                            }
                        });
                    }
                }
            }
            Side::None => {}
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) { self.ui_app(ui, frame) }
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) { self.player.save() }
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
        egui::Frame::new().fill(ACCENT.gamma_multiply(0.12)).corner_radius(10.0).inner_margin(egui::Margin::symmetric(14, 10)).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(theme::semibold(&texte));
                if let Some(o) = &offre {
                    if theme::primary(ui, "Mettre à jour").clicked() {
                        let (c, o, ctx) = (self.core.clone(), o.clone(), ui.ctx().clone());
                        *c.maj.lock().unwrap() = Etat::EnCours("Préparation…".into());
                        std::thread::spawn(move || {
                            let etape = |m: String| { *c.maj.lock().unwrap() = Etat::EnCours(m); ctx.request_repaint(); };
                            match crate::maj::installer(&o, &etape) {
                                // L'appli se ferme ; la nouvelle version prend sa place et s'ouvre toute seule
                                Ok(()) => { c.save_settings(); ctx.send_viewport_cmd(egui::ViewportCommand::Close) }
                                Err(e) => { *c.maj.lock().unwrap() = Etat::Erreur(e.to_string()); ctx.request_repaint(); }
                            }
                        });
                    }
                    if theme::secondary(ui, "Plus tard").clicked() { self.maj_plus_tard = true }
                } else if matches!(etat, Etat::Erreur(_)) && theme::secondary(ui, "Fermer").clicked() {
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
        self.drive_player();
        if self.player.playing || self.player.loading { ctx.request_repaint_after(std::time::Duration::from_millis(250)) }
        // Barre de titre du système partout (le contenu sous une barre transparente était coupé en bas sur Mac)
        let mac = false;
        let panel_fill = ui.visuals().panel_fill;
        egui::Panel::bottom("lecteur").resizable(false)
            .frame(egui::Frame::new().fill(panel_fill).stroke(theme::hairline(ui)).inner_margin(egui::Margin::symmetric(12, 8)))
            .show(ui, |ui| self.player_bar(ui));
        egui::Panel::left("menu").resizable(false).exact_size(220.0)
            .frame(egui::Frame::new().fill(theme::sidebar_fill(ui)).inner_margin(egui::Margin { left: 10, right: 10, top: if mac { 40 } else { 12 }, bottom: 8 }))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                let n_dl = self.core.downloads.snapshot().len();
                let lists: Vec<(String, String, bool)> = self.core.lib.lock().unwrap().playlists.iter().map(|p| (p.id.clone(), p.name.clone(), p.is_smart())).collect();
                egui::ScrollArea::vertical().id_salt("menu").auto_shrink([false; 2]).show(ui, |ui| {
                    let nav = |ui: &mut Ui, app: &mut App, p: Page, icon: &str, label: &str, badge: Option<String>| {
                        if theme::sidebar_item(ui, icon, label, badge, app.page == p).clicked() { app.history.clear(); app.page = p }
                    };
                    nav(ui, self, Page::Home, "🏠", "Accueil", None);
                    nav(ui, self, Page::Search, "🔍", "Rechercher", None);
                    nav(ui, self, Page::Recap, "📊", "Récap", None);
                    theme::sidebar_header(ui, "Bibliothèque");
                    nav(ui, self, Page::Songs, "🎵", "Morceaux", None);
                    nav(ui, self, Page::Albums, "💿", "Albums", None);
                    nav(ui, self, Page::Artists, "🎤", "Artistes", None);
                    nav(ui, self, Page::Playlists, "📜", "Toutes les playlists", None);
                    nav(ui, self, Page::Downloads, "⬇", "Téléchargements", (n_dl > 0).then(|| n_dl.to_string()));
                    theme::sidebar_header(ui, "Appareils");
                    nav(ui, self, Page::Devices, "🔄", "Mes appareils", None);
                    nav(ui, self, Page::Settings, "⚙", "Réglages", None);
                    if !lists.is_empty() {
                        theme::sidebar_header(ui, "Playlists");
                        for (id, name, smart) in lists {
                            if theme::sidebar_item(ui, if smart { "🪄" } else { "♫" }, &name, None, self.page == Page::Playlist(id.clone())).clicked() { self.go(Page::Playlist(id)) }
                        }
                    }
                });
            });
        if self.side != Side::None {
            egui::Panel::right("cote").default_size(320.0)
                .frame(egui::Frame::new().fill(theme::sidebar_fill(ui)).inner_margin(egui::Margin { left: 14, right: 14, top: if mac { 34 } else { 12 }, bottom: 8 }))
                .show(ui, |ui| self.side_panel(ui));
        }
        egui::CentralPanel::default().frame(egui::Frame::new().fill(panel_fill).inner_margin(egui::Margin { left: 28, right: 20, top: if mac { 30 } else { 14 }, bottom: 0 })).show(ui, |ui| {
            self.bandeau_maj(ui);
            if !self.history.is_empty() {
                if ui.add(egui::Button::new(theme::semibold("‹ Retour").color(ACCENT)).frame(false)).clicked() { self.page = self.history.pop().unwrap() }
            }
            let page = self.page.clone();
            egui::ScrollArea::vertical().id_salt(format!("{page:?}")).auto_shrink([false; 2]).show(ui, |ui| match page {
                Page::Home => self.page_home(ui),
                Page::Search => self.page_search(ui),
                Page::Songs => self.page_songs(ui),
                Page::Albums => self.page_albums(ui),
                Page::Artists => self.page_artists(ui),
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
            });
        });
        // Renommer une playlist
        if let Some((id, mut name)) = self.rename.take() {
            let mut open = true;
            let mut done = false;
            egui::Window::new("Renommer").collapsible(false).open(&mut open).show(&ctx, |ui| {
                ui.text_edit_singleline(&mut name);
                if ui.button("OK").clicked() { done = true }
            });
            if done { self.core.lib.lock().unwrap().rename(&id, &name) } else if open { self.rename = Some((id, name)) }
        }
        // Modifier les infos d'un morceau
        if let Some((file, mut e)) = self.edit.take() {
            let mut open = true;
            let mut done = false;
            egui::Window::new("Modifier les infos").collapsible(false).open(&mut open).show(&ctx, |ui| {
                let mut t = e.title.clone().unwrap_or_default(); let mut a = e.artist.clone().unwrap_or_default(); let mut al = e.album.clone().unwrap_or_default();
                let mut y = e.year.unwrap_or(0);
                egui::Grid::new("edit").show(ui, |ui| {
                    ui.label("Titre"); ui.text_edit_singleline(&mut t); ui.end_row();
                    ui.label("Artiste"); ui.text_edit_singleline(&mut a); ui.end_row();
                    ui.label("Album"); ui.text_edit_singleline(&mut al); ui.end_row();
                    ui.label("Année"); ui.add(egui::DragValue::new(&mut y).range(0..=2100)); ui.end_row();
                });
                e = TrackEdit { title: Some(t), artist: Some(a), album: Some(al), year: (y > 0).then_some(y), at: 0 };
                ui.label(RichText::new("Le fichier n'est pas modifié.").weak());
                if ui.button("Enregistrer").clicked() { done = true }
            });
            if done { self.core.lib.lock().unwrap().set_edit(&file, e) } else if open { self.edit = Some((file, e)) }
        }
        // Messages
        let toast = self.core.toast.lock().unwrap().clone();
        if let Some((t, at)) = toast {
            if at.elapsed().as_secs() < 4 {
                egui::Area::new(ui.scope_id().with("toast")).anchor(egui::Align2::CENTER_TOP, [0.0, 12.0]).show(&ctx, |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| { ui.label(RichText::new(t).strong().variation(*b"wght", 590.0)); });
                });
                ctx.request_repaint_after(std::time::Duration::from_millis(500));
            } else { *self.core.toast.lock().unwrap() = None }
        }
        let _ = &self.status;
        let _ = &self.selected;
    }

}

fn bars(ui: &mut Ui, data: &[(String, f32)]) {
    let max = data.iter().map(|d| d.1).fold(1.0f32, f32::max);
    let h = 90.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width().min(760.0), h + 18.0), egui::Sense::hover());
    let w = rect.width() / data.len().max(1) as f32;
    for (i, (l, v)) in data.iter().enumerate() {
        let bh = h * v / max;
        let x = rect.left() + i as f32 * w;
        ui.painter().rect_filled(egui::Rect::from_min_size(egui::pos2(x + 2.0, rect.top() + h - bh), egui::vec2(w - 4.0, bh)), 3, ACCENT);
        ui.painter().text(egui::pos2(x + w / 2.0, rect.top() + h + 9.0), egui::Align2::CENTER_CENTER, l, egui::FontId::proportional(10.0), ui.visuals().weak_text_color());
    }
}

fn ago(ms: i64) -> String {
    let s = (now_ms() - ms) / 1000;
    if s < 90 { "à l'instant".into() } else if s < 3600 { format!("il y a {} min", s / 60) } else if s < 86_400 { format!("il y a {} h", s / 3600) } else { format!("il y a {} j", s / 86_400) }
}

fn open_path(p: &std::path::Path) {
    let cmd = if cfg!(target_os = "macos") { "open" } else if cfg!(windows) { "explorer" } else { "xdg-open" };
    let _ = std::process::Command::new(cmd).arg(p).spawn();
}
