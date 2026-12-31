//! Bibliothèque de l'ordinateur : morceaux du dossier « MeloDyx », playlists, historique, corrections.
//! Mêmes fichiers et mêmes règles que MeloDyx Android et iPhone.

use crate::merge::{self, Backup};
use crate::model::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

pub const AUDIO_EXT: [&str; 13] = ["m4a", "mp4", "aac", "mp3", "opus", "ogg", "webm", "flac", "wav", "aif", "aiff", "caf", "alac"];
pub const TRASH_DAYS: i64 = 30;

#[derive(Default)]
pub struct Library {
    pub data_dir: PathBuf,
    pub music_dir: PathBuf,
    pub tracks: Vec<LocalTrack>,
    pub playlists: Vec<Playlist>,
    pub trash: Vec<Playlist>,
    pub tombstones: BTreeMap<String, Millis>,
    pub stats: HashMap<String, PlayStat>,
    pub listens: Vec<Listen>,
    pub edits: BTreeMap<String, TrackEdit>,
    /// Morceaux supprimés cette dernière année (transmis aux autres appareils).
    pub deleted: Vec<DeletedTrack>,
    /// Effacements de l'historique (transmis aux autres appareils).
    pub cleared: Vec<Cleared>,
    /// Morceaux par titre, pour retrouver un titre par son contenu sans tout relire (voir [`Library::find_song`]).
    by_title: std::cell::RefCell<(u64, usize, HashMap<String, Vec<usize>>)>,
    /// Incrémenté à chaque modification (l'interface et la synchronisation s'en servent).
    pub version: u64,
    /// Fiches retirées parce que leur fichier a disparu du dossier (reprises par la page Santé).
    pub vanished: Vec<LocalTrack>,
}

fn write_json<T: Serialize>(path: &Path, v: &T) {
    if let Ok(text) = serde_json::to_vec(v) {
        write_file(path, &text);
    }
}

fn read_json<T: for<'a> Deserialize<'a>>(path: &Path) -> Option<T> {
    // Erreur passagère du disque : réessayé, sinon le prochain enregistrement remplacerait le vrai fichier par du vide
    let data = (0..5).find_map(|k| match std::fs::read(path) {
        Ok(d) => Some(Some(d)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(None),
        Err(_) => { std::thread::sleep(std::time::Duration::from_millis(100 << k)); None }
    }).flatten()?;
    let v = serde_json::from_slice(&data).ok();
    // Fichier illisible : gardé à côté, sinon le prochain enregistrement l'effacerait pour de bon
    if v.is_none() { let _ = std::fs::copy(path, path.with_extension("json.abime")); }
    v
}

/// Playlists jetées depuis plus de 30 jours : effacées pour de bon. Sans cette marque, un appareil resté éteint tout ce
/// temps les ramenait.
fn expire(list: &[Playlist], limit: Millis, tombstones: &mut BTreeMap<String, Millis>) {
    for p in list.iter().filter(|p| p.deleted_at > 0 && p.deleted_at <= limit) {
        let t = tombstones.entry(p.id.clone()).or_insert(0);
        *t = (*t).max(p.deleted_at).max(p.updated);
    }
}

/// Un identifiant remplacé par un autre : l'ancien est marqué retiré (sans apparaître dans « Titres retirés »). Sans cette
/// marque, l'autre appareil le ramenait à la synchronisation suivante, à côté du nouveau : un doublon.
fn replaced(p: &mut Playlist, old: &HashSet<String>, new: &HashSet<String>) {
    let now = now_ms();
    for id in old { p.removed.insert(id.clone()); p.removed_at.insert(id.clone(), now); }
    for id in new { p.removed.remove(id); p.removed_at.remove(id); }
    p.removed_entries.retain(|e| !new.contains(&e.id) && !old.contains(&e.id));
    // Juste plus récente que la copie de l'autre appareil, sans remonter dans la liste
    p.updated += 1;
}

impl Library {
    pub fn open(data_dir: PathBuf, music_dir: PathBuf) -> Library {
        let _ = std::fs::create_dir_all(&data_dir);
        // Pas à la place d'un disque débranché (« /media/moi/Disque/Musique » sans le disque) : seulement si l'endroit existe
        if music_dir.ancestors().skip(1).take(2).any(|p| p.is_dir()) { let _ = std::fs::create_dir_all(&music_dir); }
        let all: Vec<Playlist> = read_json(&data_dir.join("playlists.json")).unwrap_or_default();
        let limit = now_ms() - TRASH_DAYS * 86_400_000;
        let mut tombstones: BTreeMap<String, Millis> = read_json(&data_dir.join("playlists-effacees.json")).unwrap_or_default();
        expire(&all, limit, &mut tombstones);
        let mut lib = Library {
            tracks: read_json(&data_dir.join("library.json")).unwrap_or_default(),
            playlists: all.iter().filter(|p| p.deleted_at == 0).cloned().collect(),
            trash: all.iter().filter(|p| p.deleted_at > limit).cloned().collect(),
            tombstones,
            cleared: read_json::<serde_json::Value>(&data_dir.join("historique-efface.json")).map(|v| Cleared::decode(&v)).unwrap_or_default(),
            by_title: Default::default(),
            stats: read_json::<Vec<PlayStat>>(&data_dir.join("history.json")).unwrap_or_default().into_iter().map(|s| (s.id.clone(), s)).collect(),
            listens: std::fs::read(data_dir.join("listens.tsv")).map(|t| parse_tsv(&String::from_utf8_lossy(&t))).unwrap_or_default(),
            edits: nfc_edits(read_json(&data_dir.join("track_edits.json")).unwrap_or_default()),
            deleted: merge_deleted(&read_json::<Vec<DeletedTrack>>(&data_dir.join("morceaux-supprimes.json")).unwrap_or_default(), &[], now_ms()),
            data_dir, music_dir, version: 1, vanished: vec![],
        };
        lib.ensure_favorites();
        lib.drop_deleted_from_playlists();
        lib.sort_playlists();
        lib
    }

    fn ensure_favorites(&mut self) {
        if !self.playlists.iter().any(|p| p.is_favorites()) {
            self.playlists.insert(0, Playlist { id: FAVORITES_ID.into(), name: "Favoris".into(), ..Default::default() });
        }
    }

    fn sort_playlists(&mut self) {
        self.playlists.sort_by(|a, b| b.is_favorites().cmp(&a.is_favorites()).then(b.updated.cmp(&a.updated)).then(a.id.cmp(&b.id)));
    }

    // ───────────── Enregistrement ─────────────

    pub fn save_playlists(&mut self) {
        self.sort_playlists();
        let all: Vec<&Playlist> = self.playlists.iter().chain(&self.trash).collect();
        write_json(&self.data_dir.join("playlists.json"), &all);
        write_json(&self.data_dir.join("playlists-effacees.json"), &self.tombstones);
        self.version += 1;
    }

    pub fn save_tracks(&mut self) {
        write_json(&self.data_dir.join("library.json"), &self.tracks);
        self.version += 1;
    }

    pub fn save_history(&mut self) {
        write_json(&self.data_dir.join("history.json"), &self.sorted_stats());
        write_json(&self.data_dir.join("historique-efface.json"), &Cleared::encode(&self.cleared));
        let text: String = self.listens.iter().map(tsv_line).collect();
        write_file(&self.data_dir.join("listens.tsv"), text.as_bytes());
        self.version += 1;
    }

    /// Totaux dans un ordre fixe (le plus récent d'abord).
    fn sorted_stats(&self) -> Vec<&PlayStat> {
        let mut stats: Vec<&PlayStat> = self.stats.values().collect();
        stats.sort_by(|a, b| b.last.cmp(&a.last).then(a.id.cmp(&b.id)));
        stats
    }

    pub fn save_edits(&mut self) {
        write_json(&self.data_dir.join("track_edits.json"), &self.edits);
        self.version += 1;
    }

    // ───────────── Morceaux ─────────────

    pub fn path_of(&self, t: &LocalTrack) -> PathBuf { self.music_dir.join(&t.file_name) }
    pub fn track(&self, id: &str) -> Option<&LocalTrack> { self.tracks.iter().find(|t| t.id == id) }
    /// Le fichier d'un titre : par son identifiant, sinon par son contenu (même titre et même version, artiste compatible,
    /// durée à 3 s près) : un même son n'a pas toujours le même identifiant d'un appareil à l'autre.
    pub fn find_song(&self, s: &Song) -> Option<&LocalTrack> {
        if let Some(t) = self.track(&s.id) { return Some(t) }
        if s.title.trim().is_empty() { return None }
        let mut m = self.by_title.borrow_mut();
        if m.0 != self.version || m.1 != self.tracks.len() {
            let mut by: HashMap<String, Vec<usize>> = HashMap::new();
            for (i, t) in self.tracks.iter().enumerate() {
                let k = title_key(&t.title);
                // Titre corrigé à la main : retrouvé sous les deux
                if let Some(e) = self.edit_of(&t.file_name).and_then(|e| e.title.as_ref()).map(|e| title_key(e)).filter(|e| *e != k) { by.entry(e).or_default().push(i) }
                by.entry(k).or_default().push(i);
            }
            *m = (self.version, self.tracks.len(), by);
        }
        let a = norm(&s.artist);
        m.2.get(&title_key(&s.title))?.iter().filter_map(|&i| self.tracks.get(i))
            .find(|x| (related_artists(&norm(&x.artist), &a) || related_artists(&norm(&self.display(x).artist), &a))
                && ((x.duration_sec - s.dur).abs() <= 3 || x.duration_sec == 0 || s.dur == 0))
    }
    /// Tous mes morceaux par leur contenu (infos du fichier, et infos corrigées à la main), sauf [without].
    pub fn song_index(&self, without: &HashSet<String>) -> crate::sync::SongIndex {
        let mut x = crate::sync::SongIndex::default();
        for t in self.tracks.iter().filter(|t| !without.contains(&t.id)) {
            x.add_track(t);
            if self.edit_of(&t.file_name).is_some_and(|e| !e.is_empty()) { let d = self.display(t); x.add(&d.title, &d.artist, d.duration_sec, 0, "") }
        }
        x
    }
    /// Les titres de la liste qui ne sont pas sur l'ordinateur (ni par identifiant, ni par contenu).
    pub fn missing(&self, songs: &[Song]) -> Vec<Song> {
        let dead = self.deleted_index();
        // Un titre supprimé ces derniers jours n'est pas retéléchargé automatiquement, sauf si on l'a remis
        // soi-même dans une playlist depuis
        self.missing_any(songs).into_iter().filter(|s| !dead.covers(&s.id, &s.title, &s.artist, s.dur, 0)
            || dead.only_as_copy(&s.id, &s.title, &s.artist, s.dur, 0) || self.readded(&s.id)).collect()
    }
    /// Demande explicite (un téléphone qui veut ces titres) : seulement ceux qui ne sont pas déjà là.
    pub fn missing_any(&self, songs: &[Song]) -> Vec<Song> {
        let idx = self.song_index(&HashSet::new());
        let have = self.ids();
        songs.iter().filter(|s| !have.contains(&s.id) && !idx.has(&s.title, &s.artist, s.dur)).cloned().collect()
    }
    /// Remis à la main dans une playlist après sa suppression : on le veut de nouveau.
    pub fn readded(&self, id: &str) -> bool {
        let Some(gone) = self.deleted.iter().filter(|d| d.id == id).map(|d| d.at).max() else { return false };
        self.playlists.iter().any(|p| p.entries.iter().any(|e| e.id == id && e.at > gone))
    }
    /// Le morceau tel qu'affiché (corrections appliquées), en une seule prise du verrou.
    pub fn display_of(&self, id: &str) -> Option<LocalTrack> { self.track(id).map(|t| self.display(t)) }
    pub fn has(&self, id: &str) -> bool { self.tracks.iter().any(|t| t.id == id) }
    pub fn ids(&self) -> HashSet<String> { self.tracks.iter().map(|t| t.id.clone()).collect() }

    /// Le morceau tel qu'affiché (corrections appliquées).
    pub fn display(&self, t: &LocalTrack) -> LocalTrack {
        let mut x = t.clone();
        if let Some(e) = self.edit_of(&t.file_name) {
            if let Some(v) = &e.title { x.title = v.clone() }
            if let Some(v) = &e.artist { x.artist = v.clone() }
            if let Some(v) = &e.album { x.album = v.clone() }
            if let Some(v) = e.year { x.year = v }
        }
        x
    }

    pub fn display_tracks(&self) -> Vec<LocalTrack> { self.tracks.iter().map(|t| self.display(t)).collect() }

    pub fn add_track(&mut self, t: LocalTrack) {
        let name = nfc(&t.file_name);
        self.tracks.retain(|x| x.id != t.id && nfc(&x.file_name) != name);
        self.tracks.push(t);
        self.save_tracks();
    }

    /// Range un fichier complet ([tmp], déjà dans le dossier de musique sous un nom caché) à son nom définitif, et l'ajoute.
    /// Le même son est arrivé entre-temps (reçu d'un téléphone pendant le téléchargement…) : pas de seconde copie.
    pub fn store(&mut self, mut t: LocalTrack, tmp: &Path) -> std::io::Result<bool> {
        if self.has(&t.id) || self.song_index(&HashSet::new()).has_track(&t) {
            let _ = std::fs::remove_file(tmp);
            return Ok(false)
        }
        t.file_name = self.free_name(&nfc(&t.file_name));
        if let Err(e) = std::fs::rename(tmp, self.music_dir.join(&t.file_name)) {
            let _ = std::fs::remove_file(tmp);
            return Err(e)
        }
        self.add_track(t);
        Ok(true)
    }

    /// Remplace le fichier abîmé de [id] par une copie neuve ([tmp], sous un nom caché dans le dossier). La fiche garde son
    /// titre, sa date et ses corrections ; l'ancien fichier ne part qu'une fois le nouveau en place.
    pub fn replace_file(&mut self, id: &str, new: &LocalTrack, tmp: &Path) -> std::io::Result<()> {
        let fail = |e| { let _ = std::fs::remove_file(tmp); Err(e) };
        let Some(i) = self.tracks.iter().position(|t| t.id == id) else { return fail(std::io::ErrorKind::NotFound.into()) };
        let old = self.tracks[i].file_name.clone();
        let (stem, ext) = (Path::new(&old).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(), new.ext());
        let name = if ext == self.tracks[i].ext() { old.clone() } else { self.free_name(&format!("{stem}.{ext}")) };
        if let Err(e) = std::fs::rename(tmp, self.music_dir.join(&name)) { return fail(e) }
        if name != old {
            // L'ancien résiste (fichier ouvert sous Windows) : on garde l'ancienne fiche, pas deux exemplaires
            if let Err(e) = std::fs::remove_file(self.music_dir.join(&old)) && e.kind() != std::io::ErrorKind::NotFound {
                let _ = std::fs::remove_file(self.music_dir.join(&name));
                return Err(e)
            }
            if let Some(e) = self.edit_of(&old).filter(|e| !e.is_empty()).cloned() {
                self.set_edit(&name, e);
                self.set_edit(&old, TrackEdit::default());
            }
        }
        let t = &mut self.tracks[i];
        t.file_name = name;
        t.size_bytes = new.size_bytes;
        t.bitrate_kbps = new.bitrate_kbps;
        if new.duration_sec > 0 { t.duration_sec = new.duration_sec }
        if new.gain_db.is_some() { t.gain_db = new.gain_db }
        self.save_tracks();
        Ok(())
    }

    /// Nom libre dans le dossier : « Titre.m4a », sinon « Titre (2).m4a »…
    fn free_name(&self, name: &str) -> String {
        let p = Path::new(name);
        let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let ext = p.extension().map(|s| format!(".{}", s.to_string_lossy())).unwrap_or_default();
        let known: HashSet<String> = self.tracks.iter().map(|t| nfc(&t.file_name).to_lowercase()).collect();
        (1..).map(|k| if k == 1 { name.to_string() } else { format!("{stem} ({k}){ext}") })
            .find(|n| !known.contains(&n.to_lowercase()) && !self.music_dir.join(n).exists()).unwrap()
    }

    /// Supprime des morceaux, ici et sur les autres appareils à la prochaine synchronisation. Renvoie le nombre supprimé
    /// (0 si le dossier de musique n'est pas là : disque externe débranché).
    pub fn delete_tracks(&mut self, ids: &HashSet<String>) -> usize {
        if !self.music_dir.is_dir() { return 0 }
        let now = now_ms();
        let left = self.song_index(ids);
        // Doublon retiré (le même son reste) : la suppression ne vaut que pour cet identifiant, sinon elle effacerait aussi la
        // copie gardée, ici et sur les autres appareils. Un « local:… » en double n'est pas annoncé du tout : ailleurs, cet
        // identifiant peut être le seul exemplaire.
        let gone: Vec<DeletedTrack> = self.tracks.iter().filter(|t| ids.contains(&t.id)).filter_map(|t| {
            let d = self.display(t);
            let mut g = DeletedTrack { id: t.id.clone(), title: d.title.clone(), artist: d.artist.clone(), dur: t.duration_sec, at: now };
            if left.has_track(t) || left.has(&d.title, &d.artist, t.duration_sec) {
                if t.id.starts_with(LOCAL_PREFIX) { return None }
                g.title.clear(); g.artist.clear();
            }
            Some(g)
        }).collect();
        let names: HashMap<String, String> = self.tracks.iter().filter(|t| ids.contains(&t.id)).map(|t| (t.id.clone(), t.file_name.clone())).collect();
        let done = self.remove_files(ids);
        let gone: Vec<DeletedTrack> = gone.into_iter().filter(|g| done.contains(&g.id)).collect();
        // Vraiment supprimé (pas un doublon) : sa correction part avec lui, sinon un futur fichier du même nom en hériterait
        for g in gone.iter().filter(|g| !g.title.is_empty()) {
            if let Some(n) = names.get(&g.id) && self.edit_of(n).is_some_and(|e| !e.is_empty()) { self.set_edit(n, TrackEdit::default()) }
        }
        self.deleted = merge_deleted(&self.deleted, &gone, now);
        write_json(&self.data_dir.join("morceaux-supprimes.json"), &self.deleted);
        self.drop_deleted_from_playlists();
        self.save_playlists();
        done.len()
    }

    /// Titres supprimés (ici ou ailleurs) qui traînent dans des playlists : retirés (retrait synchronisé). Sinon ils
    /// restent « à télécharger » et reviennent en double plus tard.
    pub fn drop_deleted_from_playlists(&mut self) {
        let have = self.ids();
        // Un doublon retiré (sans titre) n'est pas un morceau supprimé : sans autre copie ici, la playlist le garde
        let mut dead: HashMap<String, (Millis, bool)> = HashMap::new();
        for d in self.deleted.iter().filter(|d| !have.contains(&d.id)) {
            let e = dead.entry(d.id.clone()).or_insert((0, false));
            if d.at >= e.0 { *e = (d.at, d.title.is_empty()) }
        }
        if dead.is_empty() { return }
        let mut changed = false;
        for i in 0..self.playlists.len() {
            if self.playlists[i].is_smart() { continue }
            // Un titre remis à la main après sa suppression (ajouté plus tard) reste : c'est un choix
            let gone: Vec<Entry> = self.playlists[i].entries.iter().filter(|e| dead.get(&e.id).is_some_and(|d| e.at <= d.0)).cloned().collect();
            if gone.is_empty() { continue }
            // Doublon supprimé dont l'autre copie est gardée : la playlist pointe vers la copie au lieu de perdre le titre
            let swaps: HashMap<String, Entry> = gone.iter().filter_map(|e| {
                let t = self.find_song(&e.song())?;
                let d = self.display(t);
                let thumb = if d.thumbnail_url.is_empty() { e.thumb.clone() } else { d.thumbnail_url.clone() };
                Some((e.id.clone(), Entry { id: d.id, title: d.title, artist: d.artist, dur: d.duration_sec, thumb, at: now_ms() }))
            }).collect();
            let drop: HashSet<String> = gone.iter().filter(|e| !swaps.contains_key(&e.id) && !dead[&e.id].1).map(|e| e.id.clone()).collect();
            let p = &mut self.playlists[i];
            if !swaps.is_empty() {
                let mut present: HashSet<String> = p.entries.iter().map(|e| e.id.clone()).collect();
                p.entries = std::mem::take(&mut p.entries).into_iter().filter_map(|e| match swaps.get(&e.id) {
                    None => Some(e),
                    Some(n) => present.insert(n.id.clone()).then(|| n.clone()),
                }).collect();
                replaced(p, &swaps.keys().cloned().collect(), &p.entries.iter().map(|e| e.id.clone()).collect());
                changed = true;
            }
            if !drop.is_empty() { remove_entries(p, &drop); p.updated = now_ms().max(p.updated + 1); changed = true }
        }
        if changed { self.save_playlists() }
    }

    /// Ce morceau a-t-il été supprimé (ici ou sur un autre appareil) ces derniers jours ?
    pub fn was_deleted(&self, id: &str, title: &str, artist: &str, dur: i64, added: Millis) -> bool {
        self.deleted.iter().any(|d| d.covers(id, title, artist, dur, added))
    }

    /// Pour vérifier beaucoup de morceaux d'un coup (même réponse que `was_deleted`).
    pub fn deleted_index(&self) -> DeletedIndex { DeletedIndex::new(&self.deleted) }

    /// Efface les fichiers. Celui qui résiste (dossier protégé, fichier ouvert sous Windows) garde sa fiche : sans elle, il
    /// revenait au passage suivant comme un nouveau morceau, sans son lien YouTube.
    fn remove_files(&mut self, ids: &HashSet<String>) -> HashSet<String> {
        if !self.music_dir.is_dir() { return HashSet::new() }
        let done: HashSet<String> = self.tracks.iter().filter(|t| ids.contains(&t.id)).filter(|t| match std::fs::remove_file(self.music_dir.join(&t.file_name)) {
            Ok(()) => true,
            Err(e) => e.kind() == std::io::ErrorKind::NotFound,
        }).map(|t| t.id.clone()).collect();
        if done.is_empty() { return done }
        self.tracks.retain(|t| !done.contains(&t.id));
        self.save_tracks();
        done
    }

    pub fn total_bytes(&self) -> i64 { self.tracks.iter().map(|t| t.size_bytes).sum() }

    /// La copie déjà là qui a fait refuser [t] par [`Library::store`].
    pub fn same_as(&self, t: &LocalTrack) -> Option<String> {
        self.tracks.iter().find(|x| { let mut i = crate::sync::SongIndex::default(); i.add_track(x); i.has_track(t) }).map(|x| x.id.clone())
    }

    pub fn known_names(&self) -> HashSet<String> { self.tracks.iter().map(|t| nfc(&t.file_name)).collect() }

    /// Fichiers ajoutés à la main dans le dossier, et fiches dont le fichier a disparu.
    pub fn scan(&mut self) -> usize {
        match list_folder(&self.music_dir, &self.known_names(), 0) { Some(l) => self.apply_listing(l), None => 0 }
    }

    /// Le dossier lu par [`list_folder`] (sans bloquer la bibliothèque), appliqué.
    pub fn apply_listing(&mut self, Listing { present, mut fresh }: Listing) -> usize {
        // Comparés sous une même forme : un disque Mac (HFS+) rend « é » en deux caractères (e + accent). Sans ça, chaque
        // titre accentué passait pour disparu puis pour un nouveau fichier, et était retéléchargé en « (2) », « (3) »…
        let known = self.known_names();
        fresh.retain(|t| !known.contains(&nfc(&t.file_name)));
        let added = fresh.len();
        // Aucun de mes fichiers dans le dossier : c'est un disque débranché dont il ne reste que le dossier vide, pas une
        // bibliothèque effacée fichier par fichier
        // La marque dit que c'est bien le dossier de cette bibliothèque. Sans elle (dossier vide à la place du disque, nouveau
        // dossier choisi dans les réglages), un seul fichier arrivé là suffisait pour que tous les autres soient oubliés
        let here = known.iter().filter(|k| present.contains_key(*k)).count();
        let mark = self.music_dir.join(FOLDER_MARK);
        let marked = mark.is_file();
        let ours = (marked || here * 2 >= known.len()) && (known.len() < 5 || here > 0);
        if ours && !marked { let _ = std::fs::write(&mark, b"Dossier de musique de MeloDyx"); }
        let before = self.tracks.len() + added;
        let mut renamed = false;
        let mut vanished = vec![];
        self.tracks.retain_mut(|t| match present.get(&nfc(&t.file_name)) {
            Some(name) => { if *name != t.file_name { t.file_name = name.clone(); renamed = true } true }
            None => { if ours { vanished.push(t.clone()) } !ours }
        });
        self.vanished.extend(vanished);
        self.tracks.extend(fresh);
        let found = self.restore_ids();
        if added > 0 || renamed || found > 0 || before != self.tracks.len() { self.save_tracks() }
        added
    }

    /// Fichiers qui ont perdu leur lien YouTube (« local:… ») alors qu'une playlist ou l'historique l'attend encore :
    /// même nom de fichier, ou même titre et artiste, et durée à 3 s près. Sinon le titre serait retéléchargé en double.
    fn restore_ids(&mut self) -> usize {
        if !self.tracks.iter().any(|t| t.id.starts_with(LOCAL_PREFIX)) { return 0 }
        let mut taken = self.ids();
        taken.extend(self.deleted.iter().map(|d| d.id.clone()));
        let mut lost: Vec<Song> = vec![];
        for s in self.playlists.iter().flat_map(|p| p.entries.iter().map(|e| e.song()))
            .chain(self.sorted_stats().into_iter().map(|s| Song { id: s.id.clone(), title: s.title.clone(), artist: s.artist.clone(), dur: s.dur, thumb: s.thumb.clone(), ..Default::default() })) {
            if !s.id.is_empty() && !s.id.starts_with(LOCAL_PREFIX) && !s.title.trim().is_empty() && s.dur > 0 && taken.insert(s.id.clone()) { lost.push(s) }
        }
        if lost.is_empty() { return 0 }
        let song_key = |t: &str, a: &str| format!("{}|{}", nfc(t).to_lowercase(), nfc(a).to_lowercase());
        let stem = |n: &str| nfc(&Path::new(n).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()).to_lowercase();
        let copy = regex::Regex::new(r" \(\d{1,3}\)$").unwrap();
        let mut by_key: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, t) in self.tracks.iter().enumerate().filter(|(_, t)| t.id.starts_with(LOCAL_PREFIX)) {
            let s = stem(&t.file_name);
            let base = copy.replace(&s, "").into_owned();
            if base != s { by_key.entry(base).or_default().push(i) }
            by_key.entry(s).or_default().push(i);
            by_key.entry(song_key(&t.title, &t.artist)).or_default().push(i);
        }
        let mut n = 0;
        for s in lost {
            let keys = [stem(&s.file_name("m4a")), song_key(&s.title, &s.artist)];
            // Le fichier d'origine (le plus ancien) plutôt qu'une copie numérotée
            let best = keys.iter().filter_map(|k| by_key.get(k)).flatten().copied()
                .filter(|&i| self.tracks[i].id.starts_with(LOCAL_PREFIX) && (self.tracks[i].duration_sec - s.dur).abs() <= 3)
                .min_by_key(|&i| (copy.is_match(&stem(&self.tracks[i].file_name)), self.tracks[i].added_at));
            let Some(i) = best else { continue };
            let old = std::mem::replace(&mut self.tracks[i].id, s.id.clone());
            if self.tracks[i].thumbnail_url.is_empty() { self.tracks[i].thumbnail_url = s.thumb.clone() }
            self.relink_quiet(&old, &s.id);
            n += 1;
        }
        if n > 0 { self.save_playlists(); self.save_history() }
        n
    }

    /// Fichiers sans lien YouTube que l'autre appareil connaît : même fichier, même nom, ou même titre et artiste, et même
    /// durée. Le lien revient au lieu d'un second exemplaire.
    pub fn adopt(&mut self, theirs: &[TrackInfo]) -> usize {
        if !self.tracks.iter().any(|t| t.id.starts_with(LOCAL_PREFIX)) { return 0 }
        let mut used = self.ids();
        used.extend(self.deleted.iter().map(|d| d.id.clone()));
        let song = |t: &str, a: &str| format!("{}|{}", nfc(t).to_lowercase(), nfc(a).to_lowercase());
        let copy = regex::Regex::new(r" \(\d{1,3}\)$").unwrap();
        let stem = |n: &str| { let s = nfc(&Path::new(n).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()).to_lowercase(); copy.replace(&s, "").into_owned() };
        let (mut by_file, mut by_stem, mut by_song): (HashMap<_, Vec<&TrackInfo>>, HashMap<String, Vec<&TrackInfo>>, HashMap<String, Vec<&TrackInfo>>) = Default::default();
        for t in theirs.iter().filter(|t| !t.id.starts_with(LOCAL_PREFIX) && !used.contains(&t.id)) {
            if let Some(k) = crate::sync::file_key(t.size, &t.ext) { by_file.entry(k).or_default().push(t) }
            by_stem.entry(stem(&t.name)).or_default().push(t);
            if !t.title.is_empty() { by_song.entry(song(&t.title, &t.artist)).or_default().push(t) }
        }
        let mut found = vec![];
        for m in self.tracks.iter().filter(|t| t.id.starts_with(LOCAL_PREFIX)) {
            let pick = |v: Option<&Vec<&TrackInfo>>, near: i64| v.and_then(|v| v.iter().find(|t| !used.contains(&t.id) && t.dur > 0 && (t.dur - m.duration_sec).abs() <= near).map(|t| (*t).clone()));
            let Some(t) = pick(crate::sync::file_key(m.size_bytes, &m.ext()).and_then(|k| by_file.get(&k)), 1)
                .or_else(|| pick(by_stem.get(&stem(&m.file_name)), 3)).or_else(|| pick(by_song.get(&song(&m.title, &m.artist)), 3)) else { continue };
            used.insert(t.id.clone());
            found.push((m.id.clone(), t));
        }
        self.reconnect(&found.iter().map(|(old, t)| (old.clone(), t.id.clone(), t.thumb.clone().unwrap_or_default())).collect::<Vec<_>>())
    }

    /// Redonne leur lien YouTube à des fichiers : (ancien identifiant, nouveau, pochette).
    fn reconnect(&mut self, found: &[(String, String, String)]) -> usize {
        let mut n = 0;
        for (old, new, thumb) in found {
            if self.has(new) { continue }
            let Some(t) = self.tracks.iter_mut().find(|t| t.id == *old) else { continue };
            t.id = new.clone();
            if t.thumbnail_url.is_empty() { t.thumbnail_url = thumb.clone() }
            self.relink_quiet(old, new);
            n += 1;
        }
        if n > 0 { self.save_tracks(); self.save_playlists(); self.save_history() }
        n
    }

    pub fn set_edit(&mut self, file_name: &str, mut e: TrackEdit) {
        for v in [&mut e.title, &mut e.artist, &mut e.album] { *v = v.take().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) }
        e.at = now_ms();
        // Vide : gardée avec sa date (« infos d'origine »), sinon l'ancienne correction revenait de l'autre appareil
        self.edits.insert(nfc(file_name), e);
        self.save_edits();
    }

    /// La correction d'un fichier (rangée sous son nom en NFC, quel que soit le nom rendu par le disque).
    pub fn edit_of(&self, file_name: &str) -> Option<&TrackEdit> { if file_name.is_ascii() { self.edits.get(file_name) } else { self.edits.get(&nfc(file_name)) } }

    // ───────────── Playlists ─────────────

    pub fn playlist(&self, id: &str) -> Option<&Playlist> { self.playlists.iter().find(|p| p.id == id).or_else(|| self.trash.iter().find(|p| p.id == id)) }

    fn update(&mut self, id: &str, f: impl FnOnce(&mut Playlist)) {
        if let Some(p) = self.playlists.iter_mut().find(|p| p.id == id) {
            let before = p.updated;
            f(p);
            // Toujours plus récente que la version d'avant, même si l'horloge de l'autre appareil avance
            p.updated = now_ms().max(before + 1);
            self.save_playlists();
        }
    }

    pub fn create(&mut self, name: &str, songs: &[Song]) -> String {
        let mut p = Playlist::new(if name.trim().is_empty() { "Playlist" } else { name.trim() });
        let now = now_ms();
        let mut seen = HashSet::new();
        p.entries = songs.iter().filter(|s| seen.insert(s.id.clone())).map(|s| Entry::of(s, now)).collect();
        let id = p.id.clone();
        self.playlists.push(p);
        self.save_playlists();
        id
    }

    pub fn create_smart(&mut self, name: &str, rules: SmartRules) -> String {
        let mut p = Playlist::new(name);
        p.smart = Some(rules);
        let id = p.id.clone();
        self.playlists.push(p);
        self.save_playlists();
        id
    }

    /// Collection importée : nouveaux titres ajoutés à la fin, ceux retirés à la main ne reviennent pas.
    pub fn save_imported(&mut self, name: &str, source: &str, songs: &[Song], auto_download: Option<bool>) -> (String, usize) { self.save_source(name, source, songs, auto_download, false) }

    /// [refresh] : mise à jour automatique d'une playlist synchronisée, pas une action de l'utilisateur.
    pub fn save_source(&mut self, name: &str, source: &str, songs: &[Song], auto_download: Option<bool>, refresh: bool) -> (String, usize) {
        let now = now_ms();
        if !source.is_empty() && let Some(p) = self.playlists.iter_mut().find(|p| p.source == source) {
            let known: HashSet<String> = p.entries.iter().map(|e| e.id.clone()).collect();
            let fresh: Vec<Entry> = songs.iter().filter(|s| !known.contains(&s.id) && !p.removed.contains(&s.id)).map(|s| Entry::of(s, now)).collect();
            let n = fresh.len();
            p.entries.extend(fresh);
            // Juste après la version connue, pas « maintenant » : sinon une playlist supprimée ailleurs entre-temps revenait
            if n > 0 { p.updated = if refresh { p.updated + 1 } else { now } }
            p.last_sync = now;
            if let Some(a) = auto_download { p.auto_download = a }
            let id = p.id.clone();
            self.save_playlists();
            return (id, n);
        }
        let mut p = Playlist::new(if name.is_empty() { "Playlist" } else { name });
        p.source = source.into();
        let mut seen = HashSet::new();
        p.entries = songs.iter().filter(|s| seen.insert(s.id.clone())).map(|s| Entry::of(s, now)).collect();
        p.auto_sync = p.can_sync();
        p.auto_download = auto_download.unwrap_or(false);
        p.last_sync = now;
        let (id, n) = (p.id.clone(), p.entries.len());
        self.playlists.push(p);
        self.save_playlists();
        (id, n)
    }

    pub fn add(&mut self, id: &str, songs: &[Song]) -> usize {
        let mut count = 0;
        self.update(id, |p| {
            let known: HashSet<String> = p.entries.iter().map(|e| e.id.clone()).collect();
            let now = now_ms();
            for s in songs {
                if known.contains(&s.id) || p.entries.iter().any(|e| e.id == s.id) { continue }
                p.entries.push(Entry::of(s, now));
                p.removed.remove(&s.id);
                p.removed_at.remove(&s.id);
                p.removed_entries.retain(|e| e.id != s.id);
                count += 1;
            }
        });
        count
    }

    pub fn remove(&mut self, id: &str, ids: &HashSet<String>) {
        self.update(id, |p| {
            remove_entries(p, ids);
        });
    }

    pub fn restore_removed(&mut self, id: &str) -> usize {
        let mut n = 0;
        self.update(id, |p| {
            let known: HashSet<String> = p.entries.iter().map(|e| e.id.clone()).collect();
            let now = now_ms();
            let back: Vec<Entry> = p.removed_entries.iter().filter(|e| !known.contains(&e.id)).map(|e| Entry { at: now, ..e.clone() }).collect();
            n = back.len();
            p.entries.extend(back);
            p.removed.clear(); p.removed_entries.clear(); p.removed_at.clear();
        });
        n
    }

    pub fn move_entry(&mut self, id: &str, from: usize, to: usize) {
        self.update(id, |p| {
            if from < p.entries.len() && to < p.entries.len() && !p.is_smart() {
                let e = p.entries.remove(from);
                p.entries.insert(to, e);
            }
        });
    }

    pub fn rename(&mut self, id: &str, name: &str) {
        if id != FAVORITES_ID && !name.trim().is_empty() { self.update(id, |p| p.name = name.trim().to_string()) }
    }

    pub fn set_folder(&mut self, id: &str, folder: &str) { self.update(id, |p| p.folder = folder.trim().to_string()) }
    pub fn set_smart(&mut self, id: &str, rules: SmartRules) { self.update(id, |p| p.smart = Some(rules)) }
    pub fn set_sync_options(&mut self, id: &str, auto_sync: bool, auto_download: bool) {
        self.update(id, |p| { p.auto_sync = auto_sync && p.can_sync(); p.auto_download = auto_download });
    }

    pub fn folders(&self) -> Vec<String> {
        let mut f: Vec<String> = self.playlists.iter().map(|p| p.folder.clone()).filter(|f| !f.is_empty()).collect::<HashSet<_>>().into_iter().collect();
        f.sort();
        f
    }

    pub fn delete_playlist(&mut self, id: &str) {
        if id == FAVORITES_ID { return }
        if let Some(i) = self.playlists.iter().position(|p| p.id == id) {
            let mut p = self.playlists.remove(i);
            p.deleted_at = now_ms().max(p.updated + 1);
            p.updated = p.deleted_at;
            self.trash.insert(0, p);
            self.save_playlists();
        }
    }

    pub fn restore_deleted(&mut self, id: &str) {
        if let Some(i) = self.trash.iter().position(|p| p.id == id) {
            let mut p = self.trash.remove(i);
            // La même playlist (même lien) a été réimportée entre-temps : réunies, pas une deuxième
            if !p.source.is_empty() && let Some(twin) = self.playlists.iter_mut().find(|x| x.source == p.source) {
                let known: HashSet<String> = twin.entries.iter().map(|e| e.id.clone()).collect();
                let back: Vec<Entry> = p.entries.drain(..).filter(|e| !known.contains(&e.id)).collect();
                for e in &back { twin.removed.remove(&e.id); twin.removed_at.remove(&e.id); }
                twin.removed_entries.retain(|e| !back.iter().any(|b| b.id == e.id));
                twin.entries.extend(back.into_iter().map(|e| Entry { at: now_ms(), ..e }));
                twin.updated = now_ms().max(twin.updated + 1);
                self.tombstones.insert(p.id.clone(), now_ms().max(p.updated));
            } else {
                p.deleted_at = 0;
                p.updated = now_ms().max(p.updated + 1);
                self.playlists.push(p);
            }
            self.save_playlists();
        }
    }

    pub fn empty_trash(&mut self) -> Vec<Playlist> {
        let gone = std::mem::take(&mut self.trash);
        for p in &gone { self.tombstones.insert(p.id.clone(), now_ms().max(p.updated)); }
        self.save_playlists();
        gone
    }

    pub fn is_favorite(&self, id: &str) -> bool {
        self.playlists.iter().find(|p| p.is_favorites()).is_some_and(|p| p.entries.iter().any(|e| e.id == id))
    }

    pub fn toggle_favorite(&mut self, s: &Song) -> bool {
        if self.is_favorite(&s.id) {
            self.remove(FAVORITES_ID, &HashSet::from([s.id.clone()]));
            false
        } else {
            let e = Entry::of(s, now_ms());
            self.update(FAVORITES_ID, |p| { p.entries.insert(0, e); p.removed.remove(&s.id); p.removed_at.remove(&s.id); p.removed_entries.retain(|x| x.id != s.id); });
            true
        }
    }

    /// Doublons : même titre (sans « (Remaster) », « (Official Audio) », « feat. »… mais « (Live) », « (Arcade Version) »
    /// restent : ce sont d'autres versions), même artiste (ou l'un complète l'autre : « SEGA » / « SEGA 庄司 英徳 »),
    /// durées à 4 s près. Dans chaque groupe, la meilleure copie d'abord : le plus haut débit, puis la plus présente
    /// dans les playlists.
    pub fn duplicates(&self) -> Vec<Vec<LocalTrack>> { find_duplicates(self.display_tracks(), &self.uses()) }

    /// Nombre de playlists par morceau.
    pub fn uses(&self) -> HashMap<String, usize> {
        let mut m = HashMap::new();
        for p in &self.playlists {
            for id in p.entries.iter().map(|e| &e.id).collect::<HashSet<_>>() { *m.entry(id.clone()).or_insert(0) += 1 }
        }
        m
    }

    /// Garde [keep] et supprime les autres copies : leurs places dans les playlists passent à la copie gardée.
    pub fn keep_only(&mut self, keep: &str, others: &[String]) -> usize { self.keep_all(&[(keep.to_string(), others.to_vec())]) }

    /// Pareil pour beaucoup de titres d'un coup : un seul enregistrement à la fin.
    pub fn keep_all(&mut self, choices: &[(String, Vec<String>)]) -> usize {
        if !self.music_dir.is_dir() { return 0 }
        let mut gone = HashSet::new();
        for (keep, others) in choices {
            // La copie à garder a disparu depuis l'affichage de la page (synchronisation) : les autres restent
            if !self.track(keep).is_some_and(|t| self.path_of(t).is_file()) { continue }
            let mut keep = keep.clone();
            let mut others = others.clone();
            // La copie gardée n'a plus de lien YouTube mais une autre l'a : elle le reprend, sinon le titre serait
            // demandé de nouveau, et effacé des autres appareils
            if keep.starts_with(LOCAL_PREFIX) && let Some(o) = others.iter_mut().find(|o| !o.starts_with(LOCAL_PREFIX)) {
                for t in &mut self.tracks {
                    if t.id == keep { t.id = o.clone() } else if t.id == *o { t.id = keep.clone() }
                }
                std::mem::swap(&mut keep, o);
            }
            for o in &others { self.relink_quiet(o, &keep) }
            gone.extend(others);
        }
        self.save_playlists();
        self.save_history();
        self.save_tracks();
        self.delete_tracks(&gone)
    }

    /// Nombre de playlists qui contiennent ce morceau.
    pub fn playlist_count(&self, id: &str) -> usize { self.playlists.iter().filter(|p| p.entries.iter().any(|e| e.id == id)).count() }

    pub fn relink(&mut self, old: &str, new: &str) {
        if old == new { return }
        self.relink_quiet(old, new);
        self.save_playlists();
        self.save_history();
    }

    /// Sans enregistrer : à faire ensuite par l'appelant.
    fn relink_quiet(&mut self, old: &str, new: &str) {
        if old == new { return }
        for p in &mut self.playlists {
            if !p.entries.iter().any(|e| e.id == old) { continue }
            let has_new = p.entries.iter().any(|e| e.id == new);
            // Retiré à la main sous le nouvel identifiant : ajouté maintenant, sinon ce retrait l'emporterait à la fusion
            let again = p.removed.contains(new);
            if has_new { p.entries.retain(|e| e.id != old) } else {
                for e in &mut p.entries { if e.id == old { e.id = new.into(); if again { e.at = now_ms() } } }
            }
            replaced(p, &HashSet::from([old.to_string()]), &HashSet::from([new.to_string()]));
        }
        if let Some(mut s) = self.stats.remove(old) {
            match self.stats.get_mut(new) {
                Some(cur) => { cur.n += s.n; cur.first = merge::first_of(cur.first, s.first); cur.last = cur.last.max(s.last); }
                None => { s.id = new.into(); self.stats.insert(new.into(), s); }
            }
        }
        for l in &mut self.listens { if l.id == old { l.id = new.into() } }
    }

    /// Un morceau téléchargé remplace une copie « locale » du même titre dans les playlists et l'historique.
    pub fn relink_local_copies(&mut self, id: &str) {
        let Some(t) = self.track(id).cloned() else { return };
        let old: Vec<String> = self.tracks.iter().filter(|x| x.id.starts_with(LOCAL_PREFIX) && x.id != t.id
            && same_song((&x.title, &x.artist, x.duration_sec), (&t.title, &t.artist, t.duration_sec), 3)).map(|x| x.id.clone()).collect();
        for o in old { self.relink(&o, id) }
    }

    /// Morceaux d'une playlist intelligente.
    pub fn smart_tracks(&self, r: &SmartRules) -> Vec<LocalTrack> {
        let day = 86_400_000i64;
        let now = now_ms();
        let (artist, album, title) = (norm(&r.artist), norm(&r.album), norm(&r.title));
        let mut out: Vec<LocalTrack> = self.display_tracks().into_iter().filter(|t| {
            let stat = self.stats.get(&t.id);
            (artist.is_empty() || norm(&t.artist).contains(&artist)) && (album.is_empty() || norm(&t.album).contains(&album))
                && (title.is_empty() || norm(&t.title).contains(&title)) && (!r.favorites_only || self.is_favorite(&t.id))
                && (r.format.is_empty() || t.format_label().to_uppercase() == r.format)
                && (r.year_from <= 0 || (t.year > 0 && t.year >= r.year_from)) && (r.year_to <= 0 || (t.year > 0 && t.year <= r.year_to))
                && (r.added_within_days <= 0 || now - t.added_at <= r.added_within_days * day)
                && (r.min_plays <= 0 || stat.map(|s| s.n).unwrap_or(0) >= r.min_plays)
                && (r.not_played_for_days <= 0 || stat.is_none_or(|s| now - s.last >= r.not_played_for_days * day))
        }).collect();
        let st = |t: &LocalTrack| self.stats.get(&t.id).cloned().unwrap_or_default();
        match r.sort.as_str() {
            "MOST_PLAYED" => out.sort_by(|a, b| st(b).n.cmp(&st(a).n).then(st(b).last.cmp(&st(a).last))),
            "RECENTLY_PLAYED" => out.sort_by_key(|t| -st(t).last),
            "TITLE" => out.sort_by_key(|t| t.title.to_lowercase()),
            "ARTIST" => out.sort_by_key(|t| (t.artist.to_lowercase(), t.album.to_lowercase(), t.disc_number, t.track_number)),
            "YEAR" => out.sort_by_key(|t| (if t.year > 0 { t.year } else { i64::MAX }, t.artist.to_lowercase(), t.track_number)),
            _ => out.sort_by_key(|t| -t.added_at),
        }
        if r.limit > 0 { out.truncate(r.limit as usize) }
        out
    }

    /// Titres d'une playlist (intelligente ou non).
    pub fn songs_of(&self, p: &Playlist) -> Vec<Song> {
        match &p.smart {
            Some(r) => self.smart_tracks(r).iter().map(|t| t.song()).collect(),
            None => p.entries.iter().map(|e| e.song()).collect(),
        }
    }

    // ───────────── Historique ─────────────

    pub fn record_listen(&mut self, s: &Song) {
        let now = now_ms();
        let st = self.stats.entry(s.id.clone()).or_insert(PlayStat { id: s.id.clone(), title: s.title.clone(), artist: s.artist.clone(), dur: s.dur, thumb: s.thumb.clone(), n: 0, first: now, last: now });
        st.n += 1;
        st.last = now;
        st.title = s.title.clone();
        st.artist = s.artist.clone();
        if st.thumb.is_empty() { st.thumb = s.thumb.clone() }
        let l = Listen { at: now, id: s.id.clone(), title: s.title.clone(), artist: s.artist.clone(), dur: s.dur };
        if let Ok(mut f) = std::fs::OpenOptions::new().append(true).create(true).open(self.data_dir.join("listens.tsv")) {
            let _ = std::io::Write::write_all(&mut f, tsv_line(&l).as_bytes());
        }
        self.listens.push(l);
        write_json(&self.data_dir.join("history.json"), &self.sorted_stats());
        self.version += 1;
    }

    pub fn recent(&self, n: usize) -> Vec<PlayStat> {
        let mut v: Vec<PlayStat> = self.stats.values().cloned().collect();
        v.sort_by_key(|s| -s.last);
        v.truncate(n);
        v
    }

    pub fn top(&self, n: usize) -> Vec<PlayStat> {
        let mut v: Vec<PlayStat> = self.stats.values().cloned().collect();
        v.sort_by(|a, b| b.n.cmp(&a.n).then(b.last.cmp(&a.last)));
        v.truncate(n);
        v
    }

    pub fn clear_history(&mut self, since: Millis) -> usize {
        let gone = self.listens.iter().filter(|l| l.at >= since).count();
        if since <= 0 { self.stats.clear(); self.listens.clear(); } else {
            let mut removed: HashMap<String, i64> = HashMap::new();
            for l in self.listens.iter().filter(|l| l.at >= since) { *removed.entry(l.id.clone()).or_default() += 1 }
            self.listens.retain(|l| l.at < since);
            for (id, n) in removed {
                let last = self.listens.iter().filter(|l| l.id == id).map(|l| l.at).max();
                if let Some(s) = self.stats.get_mut(&id) { s.n -= n; if s.last >= since { s.last = last.unwrap_or(s.first) } }
                if self.stats.get(&id).is_some_and(|s| s.n <= 0) { self.stats.remove(&id); }
            }
        }
        self.cleared = Cleared::merge(&self.cleared, &[Cleared { from: since.max(0), to: now_ms(), undone: false }]);
        self.save_history();
        gone
    }

    // ───────────── Sauvegarde et fusion ─────────────

    pub fn export(&self, device: Option<DeviceInfo>, prefs: serde_json::Value) -> Backup {
        Backup {
            created: now_ms(), device, prefs,
            playlists: self.playlists.iter().chain(&self.trash).cloned().collect(),
            tombstones: self.tombstones.clone(),
            stats: self.sorted_stats().into_iter().cloned().collect(),
            listens: self.listens.clone(),
            edits: self.edits.clone(),
            downloads: self.tracks.iter().filter(|t| !t.id.starts_with(LOCAL_PREFIX)).map(|t| (t.id.clone(), t.file_name.clone())).collect(),
            deleted_tracks: self.deleted.clone(),
            history_cleared: self.cleared.clone(),
            ..Default::default()
        }
    }

    /// Résultat d'une fusion (synchronisation, import), réuni avec l'état d'ici AU MOMENT de l'enregistrer : l'échange dure
    /// plusieurs secondes, et un titre ajouté, retiré ou écouté pendant ce temps était perdu.
    pub fn apply(&mut self, m: &Backup) {
        let merged = Backup::merged(&self.export(None, serde_json::Value::Null), m);
        self.commit(&merged);
    }

    /// Enregistre une fusion faite à partir de l'état actuel ([`Library::export`]). Rien n'est réécrit si rien ne change.
    pub fn commit(&mut self, m: &Backup) {
        let limit = now_ms() - TRASH_DAYS * 86_400_000;
        let before = (std::mem::take(&mut self.playlists), std::mem::take(&mut self.trash), std::mem::take(&mut self.tombstones));
        self.tombstones = m.tombstones.clone();
        // Restaurée après avoir été effacée : elle reste (même règle que merge::playlists)
        let alive: Vec<Playlist> = m.playlists.iter().filter(|p| self.tombstones.get(&p.id).is_none_or(|t| *t < p.updated)).cloned().collect();
        expire(&alive, limit, &mut self.tombstones);
        self.trash = alive.iter().filter(|p| p.deleted_at > limit).cloned().collect();
        self.trash.sort_by(|a, b| b.deleted_at.cmp(&a.deleted_at).then(a.id.cmp(&b.id)));
        self.playlists = alive.into_iter().filter(|p| p.deleted_at == 0).collect();
        self.ensure_favorites();
        self.sort_playlists();
        if before != (self.playlists.clone(), self.trash.clone(), self.tombstones.clone()) { self.save_playlists() }
        let stats: HashMap<String, PlayStat> = m.stats.iter().map(|s| (s.id.clone(), s.clone())).collect();
        if stats != self.stats || m.listens != self.listens || m.history_cleared != self.cleared {
            self.stats = stats;
            self.listens = m.listens.clone();
            self.cleared = m.history_cleared.clone();
            self.save_history();
        }
        let e = nfc_edits(m.edits.clone()); if e != self.edits { self.edits = e; self.save_edits() }
        // Morceaux supprimés sur un autre appareil : supprimés ici aussi (s'ils étaient là avant)
        let deleted = merge_deleted(&self.deleted, &m.deleted_tracks, now_ms());
        if deleted != self.deleted {
            self.deleted = deleted;
            write_json(&self.data_dir.join("morceaux-supprimes.json"), &self.deleted);
        }
        let gone = self.deleted_here();
        if !gone.is_empty() { self.remove_files(&gone); }
        self.drop_deleted_from_playlists();
        // Fichiers retrouvés par leur nom : leur lien YouTube revient
        if self.tracks.iter().any(|t| t.id.starts_with(LOCAL_PREFIX)) {
            let dead: HashSet<&str> = self.deleted.iter().map(|d| d.id.as_str()).collect();
            let by_name: HashMap<String, &str> = m.downloads.iter().filter(|(id, _)| !id.starts_with(LOCAL_PREFIX) && !dead.contains(id.as_str())).map(|(id, n)| (nfc(n), id.as_str())).collect();
            let found: Vec<(String, String, String)> = self.tracks.iter().filter(|t| t.id.starts_with(LOCAL_PREFIX))
                .filter_map(|t| Some((t.id.clone(), by_name.get(&nfc(&t.file_name))?.to_string(), String::new()))).collect();
            self.reconnect(&found);
        }
    }

    /// Mes morceaux visés par une suppression. Retiré ailleurs comme doublon : seulement si l'autre copie est ici aussi
    /// (avant, un appareil qui n'avait que cet exemplaire perdait le morceau).
    fn deleted_here(&self) -> HashSet<String> {
        let dead = self.deleted_index();
        if dead.is_empty() { return HashSet::new() }
        let (mut gone, mut copies) = (HashSet::new(), vec![]);
        for t in &self.tracks {
            let d = self.display(t);
            if !dead.covers(&t.id, &t.title, &t.artist, t.duration_sec, t.added_at) && !dead.covers(&t.id, &d.title, &d.artist, t.duration_sec, t.added_at) { continue }
            if dead.only_as_copy(&t.id, &t.title, &t.artist, t.duration_sec, t.added_at) { copies.push(t) } else { gone.insert(t.id.clone()); }
        }
        if !copies.is_empty() {
            let mut out = gone.clone();
            out.extend(copies.iter().map(|t| t.id.clone()));
            let mut kept = self.song_index(&out);
            for t in copies { if kept.has_track(t) { gone.insert(t.id.clone()); } else { kept.add_track(t) } }
        }
        gone
    }

    /// Import d'une sauvegarde : fusion (rien n'est perdu) ou restauration (comme sur Android).
    pub fn import(&mut self, b: &Backup, merge_mode: bool, me: Option<DeviceInfo>) {
        // Ses écoutes doivent revenir, même celles effacées depuis
        for c in &mut self.cleared { c.undone = true }
        if merge_mode {
            let merged = Backup::merged(&self.export(me, serde_json::Value::Null), b);
            self.commit(&merged);
        } else {
            let now = now_ms();
            for p in b.playlists.iter().filter(|p| p.deleted_at == 0) {
                let cur = self.playlist(&p.id).cloned();
                let mut m = p.clone();
                if p.is_favorites() {
                    let known: HashSet<String> = m.entries.iter().map(|e| e.id.clone()).collect();
                    m.entries.extend(cur.iter().flat_map(|c| c.entries.clone()).filter(|e| !known.contains(&e.id)));
                }
                // La version de la sauvegarde l'emporte partout, aussi sur les autres appareils : sans date à jour, la
                // synchronisation suivante remettait l'ancienne (ou effaçait de nouveau une playlist restaurée)
                m.updated = now.max(self.tombstones.get(&p.id).copied().unwrap_or(0) + 1).max(cur.as_ref().map(|c| c.updated).unwrap_or(0) + 1);
                let ids: HashSet<String> = m.entries.iter().map(|e| e.id.clone()).collect();
                for e in &mut m.entries {
                    if cur.as_ref().is_none_or(|c| c.removed.contains(&e.id)) || m.removed.contains(&e.id) { e.at = m.updated }
                }
                m.removed.retain(|i| !ids.contains(i));
                m.removed_at.retain(|i, _| !ids.contains(i));
                for e in cur.iter().flat_map(|c| &c.entries).filter(|e| !ids.contains(&e.id)) { m.removed.insert(e.id.clone()); m.removed_at.insert(e.id.clone(), now); }
                self.playlists.retain(|x| x.id != p.id);
                self.trash.retain(|x| x.id != p.id);
                self.tombstones.remove(&p.id);
                self.playlists.push(m);
            }
            let (stats, listens) = merge::history(&self.stats.values().cloned().collect::<Vec<_>>(), &self.listens, &b.stats, &b.listens, &self.ids(), &self.cleared);
            self.stats = stats.into_iter().map(|s| (s.id.clone(), s)).collect();
            self.listens = listens;
            self.edits.extend(b.edits.iter().map(|(k, e)| (nfc(k), TrackEdit { at: now, ..e.clone() })));
            self.save_playlists();
            self.save_history();
            self.save_edits();
        }
    }
}

/// Retire des titres d'une playlist (gardés dans « Titres retirés », retrait daté pour la synchronisation).
fn remove_entries(p: &mut Playlist, ids: &HashSet<String>) {
    let now = now_ms();
    let gone: Vec<Entry> = p.entries.iter().filter(|e| ids.contains(&e.id)).cloned().collect();
    p.entries.retain(|e| !ids.contains(&e.id));
    for i in ids { p.removed.insert(i.clone()); p.removed_at.insert(i.clone(), now); }
    for g in gone { if !p.removed_entries.iter().any(|e| e.id == g.id) { p.removed_entries.push(g) } }
}

const HIDDEN: &str = ".melodyx-";

/// Nom caché dans le dossier de musique, le temps que le fichier soit complet (la vérification du dossier l'ignore).
pub fn hidden_name(music_dir: &Path, ext: &str) -> PathBuf { music_dir.join(format!("{HIDDEN}{}.{ext}", new_id())) }

/// Corrections rangées sous le nom en NFC ; deux formes du même nom : la plus récente.
fn nfc_edits(m: BTreeMap<String, TrackEdit>) -> BTreeMap<String, TrackEdit> {
    let mut out: BTreeMap<String, TrackEdit> = BTreeMap::new();
    for (k, e) in m { let k = nfc(&k); if out.get(&k).is_none_or(|x| x.at < e.at) { out.insert(k, e); } }
    out
}

/// Marque posée dans le dossier de musique (voir [`Library::apply_listing`]).
const FOLDER_MARK: &str = ".dossier-melodyx";

/// Le contenu du dossier de musique : noms présents (comparés en NFC → tels quels), et fichiers inconnus avec leurs infos.
pub struct Listing { present: HashMap<String, String>, fresh: Vec<LocalTrack> }

/// Lit le dossier. None s'il est illisible, même en partie (disque externe débranché, pas encore monté) : rien n'est alors
/// retiré de la bibliothèque. Un fichier modifié il y a moins de [settle] secondes (copie en cours) attend le passage suivant.
pub fn list_folder(dir: &Path, known: &HashSet<String>, settle: u64) -> Option<Listing> {
    use unicode_normalization::UnicodeNormalization;
    let mut l = Listing { present: HashMap::new(), fresh: vec![] };
    for e in std::fs::read_dir(dir).ok()? {
        let p = e.ok()?.path();
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let key = nfc(&name);
        // Sur Mac, les deux formes d'un accent ouvrent le même fichier : une seule est gardée. Mais pas pour quelques signes
        // japonais (U+FA19…), que HFS+ distingue de leur forme habituelle : là, le nom du disque reste tel quel
        let name = if cfg!(target_os = "macos") && key.nfd().collect::<String>() == name { key.clone() } else { name };
        l.present.insert(key.clone(), name.clone());
        let ext = p.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
        if known.contains(&key) || !AUDIO_EXT.contains(&ext.as_str()) || name.starts_with('.') { continue }
        if settle > 0 && std::fs::metadata(&p).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|d| d.as_secs() < settle) { continue }
        let mut t = read_tags(&p);
        t.id = format!("{LOCAL_PREFIX}{}", hex::encode(&<sha2::Sha256 as sha2::Digest>::digest(name.as_bytes())[..10]));
        t.file_name = name;
        t.added_at = now_ms();
        l.fresh.push(t);
    }
    Some(l)
}

/// Fichiers cachés laissés par une coupure (plus d'une heure).
pub fn clean_hidden(music_dir: &Path) {
    for e in std::fs::read_dir(music_dir).into_iter().flatten().flatten() {
        let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|d| d.as_secs() > 3600);
        if old && e.file_name().to_string_lossy().starts_with(HIDDEN) { let _ = std::fs::remove_file(e.path()); }
    }
}

fn clean(s: &str) -> String { s.replace(['\t', '\n', '\r'], " ") }

fn tsv_line(l: &Listen) -> String { format!("{}\t{}\t{}\t{}\t{}\n", l.at, clean(&l.id), l.dur, clean(&l.artist), clean(&l.title)) }

fn parse_tsv(text: &str) -> Vec<Listen> {
    let mut v: Vec<Listen> = text.lines().filter_map(|line| {
        let p: Vec<&str> = line.splitn(5, '\t').collect();
        if p.len() < 5 { return None }
        Some(Listen { at: p[0].parse().ok()?, id: p[1].into(), dur: p[2].parse().unwrap_or(0), artist: p[3].into(), title: p[4].into() })
    }).collect();
    v.sort_by_key(|l| l.at);
    v
}

/// Les groupes de doublons de [tracks] (voir [Library::duplicates]), sans tenir la bibliothèque pendant le calcul.
pub fn find_duplicates(tracks: Vec<LocalTrack>, uses: &HashMap<String, usize>) -> Vec<Vec<LocalTrack>> {
    let noise = regex::Regex::new(r"(?i)\s*[(\[][^)\]]*(remaster|official|lyrics?|audio|video|clip|hd|hq)[^)\]]*[)\]]|\s+(feat\.|ft\.|featuring)\s+.*$").unwrap();
    let mut groups: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, d) in tracks.iter().enumerate() {
        // Les parenthèses restantes comptent : « (Arcade Version) » ≠ « (PlayStation2 Version) »
        let key = norm(&noise.replace_all(&d.title, "").replace(['(', ')', '[', ']'], " "));
        if key.is_empty() { continue }
        groups.entry(key).or_default().push(i);
    }
    // Débit réel : celui du fichier, sinon taille / durée (les Opus n'indiquent pas le leur)
    let kbps = |t: &LocalTrack| if t.bitrate_kbps > 0 { t.bitrate_kbps } else if t.duration_sec > 0 { t.size_bytes * 8 / t.duration_sec / 1000 } else { 0 };
    let count = |id: &str| uses.get(id).copied().unwrap_or(0);
    // La meilleure copie d'abord ; à égalité, celle qui a encore son lien YouTube, puis la plus ancienne
    let better = |a: &LocalTrack, b: &LocalTrack| kbps(b).cmp(&kbps(a)).then(count(&b.id).cmp(&count(&a.id)))
        .then(a.id.starts_with(LOCAL_PREFIX).cmp(&b.id.starts_with(LOCAL_PREFIX))).then(a.added_at.cmp(&b.added_at)).then(a.id.cmp(&b.id));
    // Le même fichier sous deux noms (« しずく - Shizuku » et « Shizuku ») : taille et durée identiques
    let mut parent: Vec<usize> = (0..tracks.len()).collect();
    fn root(p: &mut [usize], mut i: usize) -> usize { while p[i] != i { p[i] = p[p[i]]; i = p[i] } i }
    let mut files: HashMap<(i64, String), Vec<usize>> = HashMap::new();
    for (i, t) in tracks.iter().enumerate() {
        let Some(k) = crate::sync::file_key(t.size_bytes, &t.ext()) else { continue };
        let same = files.entry(k).or_default();
        if let Some(&j) = same.iter().find(|&&j| (tracks[j].duration_sec - t.duration_sec).abs() <= 1) {
            let (a, b) = (root(&mut parent, i), root(&mut parent, j));
            parent[a] = b;
        }
        same.push(i);
    }
    for mut same in groups.into_values().filter(|v| v.len() > 1) {
        // Comparées à la meilleure : selon l'ordre des fichiers, il fallait parfois nettoyer deux fois
        same.sort_by(|&a, &b| better(&tracks[a], &tracks[b]));
        let info: Vec<(String, String)> = same.iter().map(|&i| (norm(&tracks[i].artist), version_of(&tracks[i].title))).collect();
        let mut used = vec![false; same.len()];
        for i in 0..same.len() {
            if used[i] { continue }
            used[i] = true;
            for j in i + 1..same.len() {
                if !used[j] && !info[i].0.is_empty() && !info[j].0.is_empty() && info[i].1 == info[j].1 && related_artists(&info[i].0, &info[j].0)
                    && (tracks[same[i]].duration_sec - tracks[same[j]].duration_sec).abs() <= 4 {
                    used[j] = true;
                    let (a, b) = (root(&mut parent, same[i]), root(&mut parent, same[j]));
                    parent[b] = a;
                }
            }
        }
    }
    let mut by_root: BTreeMap<usize, Vec<LocalTrack>> = BTreeMap::new();
    for (i, t) in tracks.into_iter().enumerate() { by_root.entry(root(&mut parent, i)).or_default().push(t) }
    let mut out: Vec<Vec<LocalTrack>> = by_root.into_values().filter(|g| g.len() > 1).collect();
    for g in &mut out {
        g.sort_by(better);
        for t in g.iter_mut() { t.bitrate_kbps = kbps(t) }
    }
    out.sort_by(|a, b| a[0].title.to_lowercase().cmp(&b[0].title.to_lowercase()).then(a[0].id.cmp(&b[0].id)));
    out
}

/// Infos lues dans un fichier audio (lofty).
pub fn read_tags(path: &Path) -> LocalTrack {
    // Un fichier abîmé qui ferait planter la lecture des infos ne doit pas emporter l'appli
    std::panic::catch_unwind(|| tags_of(path)).unwrap_or_else(|_| LocalTrack {
        title: path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
        size_bytes: std::fs::metadata(path).map(|m| m.len() as i64).unwrap_or(0), ..Default::default() })
}

fn tags_of(path: &Path) -> LocalTrack {
    use lofty::prelude::*;
    let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let size = std::fs::metadata(path).map(|m| m.len() as i64).unwrap_or(0);
    let mut t = LocalTrack { title: name.clone(), size_bytes: size, ..Default::default() };
    if let Ok(f) = lofty::read_from_path(path) {
        let props = f.properties();
        t.duration_sec = props.duration().as_secs() as i64;
        t.bitrate_kbps = props.audio_bitrate().unwrap_or(0) as i64;
        if let Some(tag) = f.primary_tag().or_else(|| f.first_tag()) {
            if let Some(v) = tag.title() { t.title = v.into_owned() }
            if let Some(v) = tag.artist() { t.artist = v.into_owned() }
            if let Some(v) = tag.album() { t.album = v.into_owned() }
            t.year = tag.date().map(|d| d.year as i64).unwrap_or(0);
            t.track_number = tag.track().unwrap_or(0) as i64;
            t.disc_number = tag.disk().unwrap_or(0) as i64;
        }
    }
    if t.artist.is_empty() && let Some((a, b)) = name.split_once(" - ") && t.title == name {
        t.artist = a.trim().into();
        t.title = b.trim().into();
    }
    t
}

/// Pochette intégrée au fichier (JPEG/PNG).
pub fn embedded_cover(path: &Path) -> Option<Vec<u8>> {
    use lofty::prelude::*;
    let f = lofty::read_from_path(path).ok()?;
    let tag = f.primary_tag().or_else(|| f.first_tag())?;
    tag.pictures().first().map(|p| p.data().to_vec())
}
