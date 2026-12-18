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
    /// Morceaux supprimés ces 8 derniers jours (transmis aux autres appareils).
    pub deleted: Vec<DeletedTrack>,
    /// Incrémenté à chaque modification (l'interface et la synchronisation s'en servent).
    pub version: u64,
}

fn write_json<T: Serialize>(path: &Path, v: &T) {
    if let Ok(text) = serde_json::to_vec(v) {
        let tmp = path.with_extension("tmp");
        if std::fs::write(&tmp, text).is_ok() { let _ = std::fs::rename(&tmp, path); }
    }
}

fn read_json<T: for<'a> Deserialize<'a>>(path: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

impl Library {
    pub fn open(data_dir: PathBuf, music_dir: PathBuf) -> Library {
        let _ = std::fs::create_dir_all(&data_dir);
        let _ = std::fs::create_dir_all(&music_dir);
        let all: Vec<Playlist> = read_json(&data_dir.join("playlists.json")).unwrap_or_default();
        let limit = now_ms() - TRASH_DAYS * 86_400_000;
        let mut lib = Library {
            tracks: read_json(&data_dir.join("library.json")).unwrap_or_default(),
            playlists: all.iter().filter(|p| p.deleted_at == 0).cloned().collect(),
            trash: all.iter().filter(|p| p.deleted_at > limit).cloned().collect(),
            tombstones: read_json(&data_dir.join("playlists-effacees.json")).unwrap_or_default(),
            stats: read_json::<Vec<PlayStat>>(&data_dir.join("history.json")).unwrap_or_default().into_iter().map(|s| (s.id.clone(), s)).collect(),
            listens: std::fs::read_to_string(data_dir.join("listens.tsv")).map(|t| parse_tsv(&t)).unwrap_or_default(),
            edits: read_json(&data_dir.join("track_edits.json")).unwrap_or_default(),
            deleted: merge_deleted(&read_json::<Vec<DeletedTrack>>(&data_dir.join("morceaux-supprimes.json")).unwrap_or_default(), &[], now_ms()),
            data_dir, music_dir, version: 1,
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
        self.playlists.sort_by(|a, b| b.is_favorites().cmp(&a.is_favorites()).then(b.updated.cmp(&a.updated)));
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
        let mut stats: Vec<&PlayStat> = self.stats.values().collect();
        stats.sort_by_key(|s| -s.last);
        write_json(&self.data_dir.join("history.json"), &stats);
        let text: String = self.listens.iter().map(tsv_line).collect();
        let _ = std::fs::write(self.data_dir.join("listens.tsv"), text);
        self.version += 1;
    }

    pub fn save_edits(&mut self) {
        write_json(&self.data_dir.join("track_edits.json"), &self.edits);
        self.version += 1;
    }

    // ───────────── Morceaux ─────────────

    pub fn path_of(&self, t: &LocalTrack) -> PathBuf { self.music_dir.join(&t.file_name) }
    pub fn track(&self, id: &str) -> Option<&LocalTrack> { self.tracks.iter().find(|t| t.id == id) }
    /// Le fichier d'un titre : par son identifiant, sinon par son contenu (même titre, artiste et durée à 3 s
    /// près) : un même son n'a pas toujours le même identifiant d'un appareil à l'autre.
    pub fn find_song(&self, s: &Song) -> Option<&LocalTrack> {
        self.track(&s.id).or_else(|| {
            if s.title.trim().is_empty() { return None }
            let (t, a) = (crate::sync::norm(&s.title), crate::sync::norm(&s.artist));
            self.tracks.iter().find(|x| crate::sync::norm(&x.title) == t && crate::sync::norm(&x.artist) == a
                && ((x.duration_sec - s.dur).abs() <= 3 || x.duration_sec == 0 || s.dur == 0))
        })
    }
    /// Les titres de la liste qui ne sont pas sur l'ordinateur (ni par identifiant, ni par contenu).
    pub fn missing(&self, songs: &[Song]) -> Vec<Song> {
        let idx = crate::sync::SongIndex::new(self.tracks.iter().map(|t| (t.title.as_str(), t.artist.as_str(), t.duration_sec)));
        let have = self.ids();
        let dead = self.deleted_index();
        // Un titre supprimé ces derniers jours n'est pas retéléchargé automatiquement, sauf si on l'a remis
        // soi-même dans une playlist depuis
        songs.iter().filter(|s| !have.contains(&s.id) && !idx.has(&s.title, &s.artist, s.dur)
            && (!dead.covers(&s.id, &s.title, &s.artist, s.dur, 0) || self.readded(&s.id))).cloned().collect()
    }
    /// Demande explicite (un téléphone qui veut ces titres) : seulement ceux qui ne sont pas déjà là.
    pub fn missing_any(&self, songs: &[Song]) -> Vec<Song> {
        let idx = crate::sync::SongIndex::new(self.tracks.iter().map(|t| (t.title.as_str(), t.artist.as_str(), t.duration_sec)));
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
        if let Some(e) = self.edits.get(&t.file_name) {
            if let Some(v) = &e.title { x.title = v.clone() }
            if let Some(v) = &e.artist { x.artist = v.clone() }
            if let Some(v) = &e.album { x.album = v.clone() }
            if let Some(v) = e.year { x.year = v }
        }
        x
    }

    pub fn display_tracks(&self) -> Vec<LocalTrack> { self.tracks.iter().map(|t| self.display(t)).collect() }

    pub fn add_track(&mut self, t: LocalTrack) {
        self.tracks.retain(|x| x.id != t.id && x.file_name != t.file_name);
        self.tracks.push(t);
        self.save_tracks();
    }

    pub fn delete_tracks(&mut self, ids: &HashSet<String>) {
        let now = now_ms();
        let gone: Vec<DeletedTrack> = self.tracks.iter().filter(|t| ids.contains(&t.id) && !t.id.starts_with(LOCAL_PREFIX))
            .map(|t| {
                let d = self.display(t);
                let mut g = DeletedTrack { id: t.id.clone(), title: d.title, artist: d.artist, dur: t.duration_sec, at: now };
                // Doublon retiré (le même son reste) : la suppression ne vaut que pour cet identifiant, sinon elle
                // effacerait aussi la copie gardée, ici et sur les autres appareils
                if self.tracks.iter().any(|r| !ids.contains(&r.id) && { let rd = self.display(r); g.covers("", &rd.title, &rd.artist, r.duration_sec, 0) }) {
                    g.title.clear(); g.artist.clear();
                }
                g
            }).collect();
        self.deleted = merge_deleted(&self.deleted, &gone, now);
        write_json(&self.data_dir.join("morceaux-supprimes.json"), &self.deleted);
        self.remove_files(ids);
        self.drop_deleted_from_playlists();
        self.save_playlists();
    }

    /// Titres supprimés (ici ou ailleurs) qui traînent dans des playlists : retirés (retrait synchronisé). Sinon ils
    /// restent « à télécharger » et reviennent en double au bout de 8 jours.
    pub fn drop_deleted_from_playlists(&mut self) {
        let have: HashSet<String> = self.tracks.iter().map(|t| t.id.clone()).collect();
        let mut dead: std::collections::HashMap<String, Millis> = std::collections::HashMap::new();
        for d in self.deleted.iter().filter(|d| !have.contains(&d.id)) {
            let at = dead.entry(d.id.clone()).or_insert(0);
            *at = (*at).max(d.at);
        }
        if dead.is_empty() { return }
        // Un titre remis à la main après sa suppression (ajouté plus tard) reste : c'est un choix
        let todo: Vec<(String, HashSet<String>)> = self.playlists.iter()
            .map(|p| (p.id.clone(), p.entries.iter().filter(|e| dead.get(&e.id).is_some_and(|&gone| e.at <= gone)).map(|e| e.id.clone()).collect::<HashSet<String>>()))
            .filter(|(_, ids)| !ids.is_empty()).collect();
        for (id, ids) in todo { self.remove(&id, &ids) }
    }

    /// Ce morceau a-t-il été supprimé (ici ou sur un autre appareil) ces derniers jours ?
    pub fn was_deleted(&self, id: &str, title: &str, artist: &str, dur: i64, added: Millis) -> bool {
        self.deleted.iter().any(|d| d.covers(id, title, artist, dur, added))
    }

    /// Pour vérifier beaucoup de morceaux d'un coup (même réponse que `was_deleted`).
    pub fn deleted_index(&self) -> DeletedIndex { DeletedIndex::new(&self.deleted) }

    fn remove_files(&mut self, ids: &HashSet<String>) {
        for t in self.tracks.iter().filter(|t| ids.contains(&t.id)) { let _ = std::fs::remove_file(self.music_dir.join(&t.file_name)); }
        self.tracks.retain(|t| !ids.contains(&t.id));
        self.save_tracks();
    }

    pub fn total_bytes(&self) -> i64 { self.tracks.iter().map(|t| t.size_bytes).sum() }

    /// Fichiers ajoutés à la main dans le dossier, et fiches dont le fichier a disparu.
    pub fn scan(&mut self) -> usize {
        // Dossier illisible (disque externe débranché, pas encore monté) : rien n'est retiré de la bibliothèque,
        // sinon tous les morceaux disparaîtraient et reviendraient comme de nouveaux fichiers sans leur lien YouTube
        let Ok(rd) = std::fs::read_dir(&self.music_dir) else { return 0 };
        let known: HashSet<String> = self.tracks.iter().map(|t| t.file_name.clone()).collect();
        // Les noms lus une fois dans le dossier : pas d'accès disque par morceau pour savoir s'il est encore là
        let mut present: HashSet<String> = HashSet::new();
        let mut added = 0;
        for e in rd.flatten() {
            let p = e.path();
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            present.insert(name.clone());
            let ext = p.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
            if known.contains(&name) || !AUDIO_EXT.contains(&ext.as_str()) || name.starts_with('.') { continue }
            let mut t = read_tags(&p);
            t.id = format!("{LOCAL_PREFIX}{}", hex::encode(&<sha2::Sha256 as sha2::Digest>::digest(name.as_bytes())[..10]));
            t.file_name = name;
            t.added_at = now_ms();
            self.tracks.push(t);
            added += 1;
        }
        let before = self.tracks.len();
        self.tracks.retain(|t| present.contains(&t.file_name));
        if added > 0 || before != self.tracks.len() { self.save_tracks() }
        added
    }

    pub fn set_edit(&mut self, file_name: &str, mut e: TrackEdit) {
        e.at = now_ms();
        if e.title.is_none() && e.artist.is_none() && e.album.is_none() && e.year.is_none() { self.edits.remove(file_name); } else { self.edits.insert(file_name.into(), e); }
        self.save_edits();
    }

    // ───────────── Playlists ─────────────

    pub fn playlist(&self, id: &str) -> Option<&Playlist> { self.playlists.iter().find(|p| p.id == id).or_else(|| self.trash.iter().find(|p| p.id == id)) }

    fn update(&mut self, id: &str, f: impl FnOnce(&mut Playlist)) {
        if let Some(p) = self.playlists.iter_mut().find(|p| p.id == id) {
            f(p);
            p.updated = now_ms();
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
    pub fn save_imported(&mut self, name: &str, source: &str, songs: &[Song], auto_download: Option<bool>) -> (String, usize) {
        let now = now_ms();
        if !source.is_empty() && let Some(p) = self.playlists.iter_mut().find(|p| p.source == source) {
            let known: HashSet<String> = p.entries.iter().map(|e| e.id.clone()).collect();
            let fresh: Vec<Entry> = songs.iter().filter(|s| !known.contains(&s.id) && !p.removed.contains(&s.id)).map(|s| Entry::of(s, now)).collect();
            let n = fresh.len();
            p.entries.extend(fresh);
            if n > 0 { p.updated = now }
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
            let now = now_ms();
            let gone: Vec<Entry> = p.entries.iter().filter(|e| ids.contains(&e.id)).cloned().collect();
            p.entries.retain(|e| !ids.contains(&e.id));
            for i in ids { p.removed.insert(i.clone()); p.removed_at.insert(i.clone(), now); }
            for g in gone { if !p.removed_entries.iter().any(|e| e.id == g.id) { p.removed_entries.push(g) } }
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
            p.deleted_at = now_ms();
            p.updated = p.deleted_at;
            self.trash.insert(0, p);
            self.save_playlists();
        }
    }

    pub fn restore_deleted(&mut self, id: &str) {
        if let Some(i) = self.trash.iter().position(|p| p.id == id) {
            let mut p = self.trash.remove(i);
            p.deleted_at = 0;
            p.updated = now_ms();
            self.playlists.push(p);
            self.save_playlists();
        }
    }

    pub fn empty_trash(&mut self) -> Vec<Playlist> {
        let gone = std::mem::take(&mut self.trash);
        for p in &gone { self.tombstones.insert(p.id.clone(), now_ms()); }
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
            self.update(FAVORITES_ID, |p| { p.entries.insert(0, e); p.removed.remove(&s.id); p.removed_at.remove(&s.id); });
            true
        }
    }

    /// Doublons : même titre (sans « (Remaster) », « (Official Audio) », « feat. »… mais « (Live) », « (Arcade Version) »
    /// restent : ce sont d'autres versions), même artiste (ou l'un complète l'autre : « SEGA » / « SEGA 庄司 英徳 »),
    /// durées à 4 s près. Dans chaque groupe, la meilleure copie d'abord : le plus haut débit, puis la plus présente
    /// dans les playlists.
    pub fn duplicates(&self) -> Vec<Vec<LocalTrack>> {
        let noise = regex::Regex::new(r"(?i)\s*[(\[][^)\]]*(remaster|official|lyrics?|audio|video|clip|hd|hq)[^)\]]*[)\]]|\s+(feat\.|ft\.|featuring)\s+.*$").unwrap();
        let mut groups: HashMap<String, Vec<LocalTrack>> = HashMap::new();
        for t in &self.tracks {
            let d = self.display(t);
            // Les parenthèses restantes comptent : « (Arcade Version) » ≠ « (PlayStation2 Version) »
            let key = norm(&noise.replace_all(&d.title, "").replace(['(', ')', '[', ']'], " "));
            if key.is_empty() { continue }
            groups.entry(key).or_default().push(d);
        }
        let artist = |a: &str| a.to_lowercase().trim().to_string();
        let same_artist = |a: &str, b: &str| {
            let (x, y) = (artist(a), artist(b));
            let (s, l) = if x.len() <= y.len() { (x, y) } else { (y, x) };
            !s.is_empty() && (s == l || l.starts_with(&format!("{s} ")) || l.starts_with(&format!("{s},")) || l.starts_with(&format!("{s} &")) || l.starts_with(&format!("{s}/")))
        };
        // Débit réel : celui du fichier, sinon taille / durée (les Opus n'indiquent pas le leur)
        let kbps = |t: &LocalTrack| if t.bitrate_kbps > 0 { t.bitrate_kbps } else if t.duration_sec > 0 { t.size_bytes * 8 / t.duration_sec / 1000 } else { 0 };
        let mut out: Vec<Vec<LocalTrack>> = vec![];
        for (_, same) in groups.into_iter().filter(|(_, v)| v.len() > 1) {
            let mut used = vec![false; same.len()];
            for i in 0..same.len() {
                if used[i] { continue }
                let mut g = vec![same[i].clone()];
                used[i] = true;
                for j in i + 1..same.len() {
                    if !used[j] && same_artist(&same[i].artist, &same[j].artist) && (same[i].duration_sec - same[j].duration_sec).abs() <= 4 {
                        used[j] = true;
                        g.push(same[j].clone());
                    }
                }
                if g.len() > 1 { out.push(g) }
            }
        }
        let uses = |id: &str| self.playlists.iter().filter(|p| p.entries.iter().any(|e| e.id == id)).count();
        for g in &mut out {
            for t in g.iter_mut() { t.bitrate_kbps = kbps(t) }
            g.sort_by(|a, b| b.bitrate_kbps.cmp(&a.bitrate_kbps).then(uses(&b.id).cmp(&uses(&a.id))).then(a.added_at.cmp(&b.added_at)));
        }
        out.sort_by(|a, b| a[0].title.to_lowercase().cmp(&b[0].title.to_lowercase()));
        out
    }

    /// Garde [keep] et supprime les autres copies : leurs places dans les playlists passent à la copie gardée.
    pub fn keep_only(&mut self, keep: &str, others: &[String]) {
        for o in others { self.relink(o, keep) }
        self.save_playlists();
        self.delete_tracks(&others.iter().cloned().collect());
    }

    /// Nombre de playlists qui contiennent ce morceau.
    pub fn playlist_count(&self, id: &str) -> usize { self.playlists.iter().filter(|p| p.entries.iter().any(|e| e.id == id)).count() }

    pub fn relink(&mut self, old: &str, new: &str) {
        if old == new { return }
        for p in &mut self.playlists {
            let has_new = p.entries.iter().any(|e| e.id == new);
            if has_new { p.entries.retain(|e| e.id != old) } else { for e in &mut p.entries { if e.id == old { e.id = new.into() } } }
        }
        if let Some(mut s) = self.stats.remove(old) {
            match self.stats.get_mut(new) {
                Some(cur) => { cur.n += s.n; cur.first = cur.first.min(s.first); cur.last = cur.last.max(s.last); }
                None => { s.id = new.into(); self.stats.insert(new.into(), s); }
            }
        }
        for l in &mut self.listens { if l.id == old { l.id = new.into() } }
        self.save_playlists();
        self.save_history();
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
        let mut stats: Vec<&PlayStat> = self.stats.values().collect();
        stats.sort_by_key(|s| -s.last);
        write_json(&self.data_dir.join("history.json"), &stats);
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
                if let Some(s) = self.stats.get_mut(&id) { s.n -= n; }
                if self.stats.get(&id).is_some_and(|s| s.n <= 0) { self.stats.remove(&id); }
            }
        }
        self.save_history();
        gone
    }

    // ───────────── Sauvegarde et fusion ─────────────

    pub fn export(&self, device: Option<DeviceInfo>, prefs: serde_json::Value) -> Backup {
        Backup {
            created: now_ms(), device, prefs,
            playlists: self.playlists.iter().chain(&self.trash).cloned().collect(),
            tombstones: self.tombstones.clone(),
            stats: self.stats.values().cloned().collect(),
            listens: self.listens.clone(),
            edits: self.edits.clone(),
            downloads: self.tracks.iter().filter(|t| !t.id.starts_with(LOCAL_PREFIX)).map(|t| (t.id.clone(), t.file_name.clone())).collect(),
            deleted_tracks: self.deleted.clone(),
            ..Default::default()
        }
    }

    /// Résultat d'une fusion (synchronisation, import fusionné).
    pub fn apply(&mut self, m: &Backup) {
        let limit = now_ms() - TRASH_DAYS * 86_400_000;
        self.tombstones = m.tombstones.clone();
        let alive: Vec<Playlist> = m.playlists.iter().filter(|p| !self.tombstones.contains_key(&p.id)).cloned().collect();
        self.trash = alive.iter().filter(|p| p.deleted_at > limit).cloned().collect();
        self.playlists = alive.into_iter().filter(|p| p.deleted_at == 0).collect();
        self.ensure_favorites();
        self.stats = m.stats.iter().map(|s| (s.id.clone(), s.clone())).collect();
        self.listens = m.listens.clone();
        self.edits = m.edits.clone();
        // Morceaux supprimés sur un autre appareil : supprimés ici aussi (s'ils étaient là avant)
        self.deleted = merge_deleted(&self.deleted, &m.deleted_tracks, now_ms());
        write_json(&self.data_dir.join("morceaux-supprimes.json"), &self.deleted);
        let dead = self.deleted_index();
        let gone: HashSet<String> = self.tracks.iter()
            .filter(|t| dead.covers(&t.id, &t.title, &t.artist, t.duration_sec, t.added_at))
            .map(|t| t.id.clone()).collect();
        if !gone.is_empty() { self.remove_files(&gone) }
        self.drop_deleted_from_playlists();
        // Fichiers retrouvés par leur nom : leur lien YouTube revient
        for (id, name) in &m.downloads {
            if let Some(t) = self.tracks.iter_mut().find(|t| &t.file_name == name && t.id.starts_with(LOCAL_PREFIX)) { t.id = id.clone() }
        }
        self.save_playlists();
        self.save_history();
        self.save_edits();
        self.save_tracks();
    }

    /// Import d'une sauvegarde : fusion (rien n'est perdu) ou restauration (comme sur Android).
    pub fn import(&mut self, b: &Backup, merge_mode: bool, me: Option<DeviceInfo>) {
        if merge_mode {
            let merged = Backup::merged(&self.export(me, serde_json::Value::Null), b);
            self.apply(&merged);
        } else {
            for p in &b.playlists {
                if p.deleted_at > 0 { continue }
                if p.is_favorites() {
                    let cur = self.playlists.iter().find(|x| x.is_favorites()).cloned().unwrap_or_default();
                    let mut m = p.clone();
                    let known: HashSet<String> = m.entries.iter().map(|e| e.id.clone()).collect();
                    m.entries.extend(cur.entries.into_iter().filter(|e| !known.contains(&e.id)));
                    self.playlists.retain(|x| !x.is_favorites());
                    self.playlists.push(m);
                } else {
                    self.playlists.retain(|x| x.id != p.id);
                    self.playlists.push(p.clone());
                }
            }
            let (stats, listens) = merge::history(&self.stats.values().cloned().collect::<Vec<_>>(), &self.listens, &b.stats, &b.listens);
            self.stats = stats.into_iter().map(|s| (s.id.clone(), s)).collect();
            self.listens = listens;
            self.edits.extend(b.edits.clone());
            self.save_playlists();
            self.save_history();
            self.save_edits();
        }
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

/// Infos lues dans un fichier audio (lofty).
pub fn read_tags(path: &Path) -> LocalTrack {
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
