//! Données de MeloDyx, au même format que MeloDyx Android et iPhone (sauvegarde `melodyx-backup`).

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub type Millis = i64;

pub fn now_ms() -> Millis {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

pub const LOCAL_PREFIX: &str = "local:";
pub const FAVORITES_ID: &str = "favorites";

/// Un morceau, en ligne ou sur l'ordinateur.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Song {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub dur: i64,
    #[serde(default)]
    pub thumb: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub album: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub album_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub artist_id: String,
}

impl Song {
    pub fn youtube_id(&self) -> Option<&str> {
        if self.id.starts_with(LOCAL_PREFIX) || self.id.is_empty() { None } else { Some(&self.id) }
    }

    /// « Artiste - Titre.ext », sans caractères interdits (même règle que sur Android).
    pub fn file_name(&self, ext: &str) -> String {
        let base = if self.artist.is_empty() || self.title.to_lowercase().contains(&self.artist.to_lowercase()) {
            self.title.clone()
        } else {
            format!("{} - {}", self.artist, self.title)
        };
        format!("{}.{ext}", safe_stem(&base, &self.id))
    }
}

/// Partie d'un nom de fichier valable sur Mac, Windows et Linux : sans dossier, sans caractères interdits
/// (\\ / : * ? " < > |), sans point ni espace final, sans nom réservé de Windows (CON, NUL, COM1…), 120 caractères au plus.
pub fn safe_stem(raw: &str, fallback: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let mut safe: String = base.chars().map(|c| if "\\/:*?\"<>|".contains(c) || c.is_control() { ' ' } else { c }).collect();
    safe = safe.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut safe: String = safe.chars().take(120).collect();
    while safe.ends_with(['.', ' ']) { safe.pop(); }
    while safe.starts_with('.') { safe.remove(0); }
    let upper = safe.split('.').next().unwrap_or("").trim().to_uppercase();
    let reserved = ["CON", "PRN", "AUX", "NUL"].contains(&upper.as_str())
        || ((upper.starts_with("COM") || upper.starts_with("LPT")) && upper.len() == 4 && upper.as_bytes()[3].is_ascii_digit());
    if reserved { safe.push('_') }
    if safe.trim().is_empty() {
        let f: String = fallback.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').take(60).collect();
        if f.is_empty() { "morceau".into() } else { f }
    } else { safe }
}

/// Extension sûre (lettres et chiffres, 5 au plus), pour un fichier temporaire.
pub fn safe_ext(ext: &str) -> String {
    let e: String = ext.chars().filter(|c| c.is_ascii_alphanumeric()).take(5).collect::<String>().to_lowercase();
    if e.is_empty() { "bin".into() } else { e }
}

/// Nom de fichier sûr pour un morceau reçu d'un autre appareil (le nom vient de lui : jamais de dossier).
pub fn safe_file_name(name: &str, fallback: &str, ext: &str) -> String {
    let p = std::path::Path::new(name.rsplit(['/', '\\']).next().unwrap_or(""));
    let ext: String = p.extension().map(|e| e.to_string_lossy().to_lowercase()).filter(|e| !e.is_empty()).unwrap_or_else(|| ext.to_lowercase())
        .chars().filter(|c| c.is_ascii_alphanumeric()).take(5).collect();
    let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let stem = safe_stem(&stem, fallback);
    if ext.is_empty() { stem } else { format!("{stem}.{ext}") }
}

/// Un titre d'une playlist.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub dur: i64,
    #[serde(default)]
    pub thumb: String,
    /// Date d'ajout (fusion entre appareils ; 0 = inconnue).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub at: Millis,
}

fn is_zero(v: &i64) -> bool {
    *v == 0
}

impl Entry {
    pub fn of(s: &Song, at: Millis) -> Entry {
        Entry { id: s.id.clone(), title: s.title.clone(), artist: s.artist.clone(), dur: s.dur, thumb: s.thumb.clone(), at }
    }
    pub fn song(&self) -> Song {
        Song { id: self.id.clone(), title: self.title.clone(), artist: self.artist.clone(), dur: self.dur, thumb: self.thumb.clone(), ..Default::default() }
    }
    pub fn is_local(&self) -> bool {
        self.id.starts_with(LOCAL_PREFIX)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SmartRules {
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub title: String,
    #[serde(default, rename = "fav")]
    pub favorites_only: bool,
    #[serde(default)]
    pub min_plays: i64,
    #[serde(default, rename = "addedDays")]
    pub added_within_days: i64,
    #[serde(default, rename = "notPlayedDays")]
    pub not_played_for_days: i64,
    #[serde(default)]
    pub year_from: i64,
    #[serde(default)]
    pub year_to: i64,
    /// « OPUS », « M4A », « MP3 » ou vide.
    #[serde(default)]
    pub format: String,
    /// ADDED, MOST_PLAYED, RECENTLY_PLAYED, TITLE, ARTIST, YEAR
    #[serde(default = "default_sort")]
    pub sort: String,
    #[serde(default)]
    pub limit: i64,
}

fn default_sort() -> String {
    "ADDED".into()
}

impl Default for SmartRules {
    fn default() -> Self {
        SmartRules {
            artist: String::new(), album: String::new(), title: String::new(), favorites_only: false, min_plays: 0,
            added_within_days: 0, not_played_for_days: 0, year_from: 0, year_to: 0, format: String::new(), sort: default_sort(), limit: 0,
        }
    }
}

/// Une playlist (format de `playlists.json` d'Android).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Playlist {
    pub id: String,
    pub name: String,
    /// D'où vient la playlist (lien, playlist YouTube…), vide sinon.
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub updated: Millis,
    #[serde(default)]
    pub removed: BTreeSet<String>,
    #[serde(default)]
    pub folder: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smart: Option<SmartRules>,
    #[serde(default)]
    pub auto_sync: bool,
    #[serde(default)]
    pub auto_download: bool,
    #[serde(default)]
    pub last_sync: Millis,
    #[serde(default)]
    pub deleted_at: Millis,
    #[serde(default)]
    pub removed_entries: Vec<Entry>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub removed_at: BTreeMap<String, Millis>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cover_version: Millis,
    #[serde(default)]
    pub entries: Vec<Entry>,
}

impl Playlist {
    pub fn new(name: &str) -> Playlist {
        Playlist { id: new_id(), name: name.to_string(), updated: now_ms(), ..Default::default() }
    }
    pub fn is_favorites(&self) -> bool {
        self.id == FAVORITES_ID
    }
    pub fn is_smart(&self) -> bool {
        self.smart.is_some()
    }
    pub fn can_sync(&self) -> bool {
        !self.source.is_empty() && !self.source.starts_with("text:") && !self.source.starts_with("lb:") && !self.source.starts_with("applelib:")
    }
}

/// Totaux d'écoute d'un titre (`history.json`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayStat {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub dur: i64,
    #[serde(default)]
    pub thumb: String,
    #[serde(default = "one")]
    pub n: i64,
    #[serde(default)]
    pub first: Millis,
    #[serde(default)]
    pub last: Millis,
}

fn one() -> i64 {
    1
}

/// Une écoute datée : `[date, id, titre, artiste, durée]`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Listen {
    pub at: Millis,
    pub id: String,
    pub title: String,
    pub artist: String,
    pub dur: i64,
}

impl Listen {
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!([self.at, self.id, self.title, self.artist, self.dur])
    }
    pub fn from_json(v: &serde_json::Value) -> Option<Listen> {
        let a = v.as_array()?;
        let at = a.first()?.as_i64()?;
        let id = a.get(1)?.as_str()?.to_string();
        if at <= 0 || id.is_empty() {
            return None;
        }
        Some(Listen {
            at,
            id,
            title: a.get(2).and_then(|x| x.as_str()).unwrap_or("").to_string(),
            artist: a.get(3).and_then(|x| x.as_str()).unwrap_or("").to_string(),
            dur: a.get(4).and_then(|x| x.as_i64()).unwrap_or(0),
        })
    }
}

/// Infos corrigées d'un morceau (clé : nom du fichier).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackEdit {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub year: Option<i64>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub at: Millis,
}

/// Un morceau enregistré sur l'ordinateur.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalTrack {
    pub id: String,
    pub file_name: String,
    pub title: String,
    pub artist: String,
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub year: i64,
    #[serde(default)]
    pub track_number: i64,
    #[serde(default)]
    pub disc_number: i64,
    #[serde(default)]
    pub duration_sec: i64,
    #[serde(default)]
    pub size_bytes: i64,
    #[serde(default)]
    pub added_at: Millis,
    #[serde(default)]
    pub bitrate_kbps: i64,
    #[serde(default)]
    pub thumbnail_url: String,
    #[serde(default)]
    pub album_id: String,
    #[serde(default)]
    pub artist_id: String,
    /// dB à ajouter pour ramener le morceau au même niveau sonore.
    #[serde(default)]
    pub gain_db: Option<f64>,
}

impl LocalTrack {
    pub fn ext(&self) -> String {
        std::path::Path::new(&self.file_name).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
    }
    pub fn format_label(&self) -> String {
        match self.ext().as_str() {
            "opus" | "ogg" | "webm" => "Opus".into(),
            "m4a" | "mp4" | "aac" => "M4A".into(),
            e => e.to_uppercase(),
        }
    }
    pub fn song(&self) -> Song {
        Song {
            id: self.id.clone(), title: self.title.clone(), artist: self.artist.clone(), dur: self.duration_sec,
            thumb: self.thumbnail_url.clone(), album: self.album.clone(), album_id: self.album_id.clone(), artist_id: self.artist_id.clone(),
        }
    }
    pub fn is_lossless(&self) -> bool {
        matches!(self.ext().as_str(), "flac" | "wav" | "aif" | "aiff" | "alac" | "ape" | "wv") || self.bitrate_kbps > 400
    }
}

/// Description d'un morceau pour un autre appareil (synchronisation).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TrackInfo {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub size: i64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub year: i64,
    #[serde(default)]
    pub dur: i64,
    #[serde(default)]
    pub ext: String,
    #[serde(default)]
    pub added: Millis,
    #[serde(default)]
    pub thumb: Option<String>,
    #[serde(default)]
    pub track: Option<i64>,
    #[serde(default)]
    pub disc: Option<i64>,
}

impl TrackInfo {
    pub fn of(t: &LocalTrack) -> TrackInfo {
        TrackInfo {
            id: t.id.clone(), name: t.file_name.clone(), size: t.size_bytes, title: t.title.clone(), artist: t.artist.clone(),
            album: t.album.clone(), year: t.year, dur: t.duration_sec, ext: t.ext(), added: t.added_at,
            thumb: if t.thumbnail_url.is_empty() { None } else { Some(t.thumbnail_url.clone()) },
            track: Some(t.track_number), disc: Some(t.disc_number),
        }
    }
    pub fn local_track(&self, file_name: &str, size: i64) -> LocalTrack {
        LocalTrack {
            id: self.id.clone(), file_name: file_name.to_string(), title: self.title.clone(), artist: self.artist.clone(),
            album: self.album.clone(), year: self.year, track_number: self.track.unwrap_or(0), disc_number: self.disc.unwrap_or(0),
            duration_sec: self.dur, size_bytes: size, added_at: if self.added > 0 { self.added } else { now_ms() },
            thumbnail_url: self.thumb.clone().unwrap_or_default(), ..Default::default()
        }
    }
}

/// L'appareil qui fait une sauvegarde ou se synchronise.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    pub platform: String,
}

pub fn new_id() -> String {
    use rand::RngExt;
    let b: [u8; 16] = rand::rng().random();
    let h = hex::encode(b);
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

/// Pour comparer des titres : minuscules, sans accents, sans « (Remastered) » ni ponctuation.
pub fn norm(s: &str) -> String {
    let lower = s.to_lowercase();
    let mut out = String::new();
    let mut depth = 0;
    for c in lower.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = (depth - 1).max(0),
            _ if depth > 0 => {}
            _ => out.push(strip_accent(c)),
        }
    }
    out.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

fn strip_accent(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ä' | 'ã' | 'å' => 'a',
        'ç' => 'c',
        'è' | 'é' | 'ê' | 'ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' => 'i',
        'ñ' => 'n',
        'ò' | 'ó' | 'ô' | 'ö' | 'õ' => 'o',
        'ù' | 'ú' | 'û' | 'ü' => 'u',
        'ý' | 'ÿ' => 'y',
        c => c,
    }
}

/// Premier artiste d'une liste « A, B & C feat. D ».
pub fn main_artist(a: &str) -> String {
    let mut s = a;
    for sep in [",", " & ", " x ", " feat. ", " ft. "] {
        if let Some(i) = s.find(sep) {
            s = &s[..i];
        }
    }
    s.trim().to_string()
}

pub fn format_duration(total: i64) -> String {
    if total <= 0 {
        return String::new();
    }
    let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

pub fn parse_duration(t: &str) -> Option<i64> {
    let parts: Vec<&str> = t.trim().split(':').collect();
    if !(2..=3).contains(&parts.len()) {
        return None;
    }
    parts.iter().try_fold(0i64, |acc, p| p.parse::<i64>().ok().map(|v| acc * 60 + v))
}

pub fn file_size(bytes: i64) -> String {
    let b = bytes as f64;
    if b >= 1e9 { format!("{:.1} Go", b / 1e9) } else if b >= 1e6 { format!("{:.0} Mo", b / 1e6) } else { format!("{:.0} Ko", b / 1e3) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noms_de_fichiers_surs() {
        // Jamais de dossier : un nom venu d'un autre appareil reste dans le dossier de musique
        assert_eq!(safe_file_name("../../.bashrc", "abc", "m4a"), "bashrc.m4a");
        assert_eq!(safe_file_name("..\\..\\Windows\\evil.exe", "abc", "m4a"), "evil.exe");
        assert_eq!(safe_file_name("/etc/passwd", "id-1", "opus"), "passwd.opus");
        // Caractères interdits sous Windows, points et espaces finaux, noms réservés
        assert_eq!(safe_file_name("AC/DC - T.N.T.m4a", "x", "m4a"), "DC - T.N.T.m4a");
        assert_eq!(safe_file_name("Qui ? Moi : « oui ».opus", "x", "opus"), "Qui Moi « oui ».opus");
        assert_eq!(safe_file_name("Titre. .m4a", "x", "m4a"), "Titre.m4a");
        assert_eq!(safe_file_name("CON.m4a", "x", "m4a"), "CON_.m4a");
        assert_eq!(safe_file_name("com1.mp3", "x", "mp3"), "com1_.mp3");
        assert_eq!(safe_file_name("Comète.mp3", "x", "mp3"), "Comète.mp3");
        // Vide ou sans extension
        assert_eq!(safe_file_name("", "yt:Ab_1", "m4a"), "ytAb_1.m4a");
        assert_eq!(safe_file_name("???", "", "opus"), "morceau.opus");
        assert_eq!(safe_file_name("Sans extension", "x", "M4A"), "Sans extension.m4a");
        let long = "a".repeat(300);
        assert!(safe_file_name(&format!("{long}.m4a"), "x", "m4a").len() <= 124);
    }
}

/// Morceau supprimé par l'utilisateur, transmis aux autres appareils pour qu'ils le suppriment aussi.
/// Oublié au bout de DELETED_DAYS jours.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct DeletedTrack {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub dur: i64,
    pub at: Millis,
}

pub const DELETED_DAYS: i64 = 8;

impl DeletedTrack {
    /// Ce morceau (identifiant, ou même titre, artiste et durée à 3 s près), s'il était là avant la suppression.
    pub fn covers(&self, id: &str, title: &str, artist: &str, dur: i64, added: Millis) -> bool {
        if added >= self.at { return false }
        id == self.id || (!self.title.is_empty() && norm(title) == norm(&self.title) && norm(artist) == norm(&self.artist)
            && (dur == 0 || self.dur == 0 || (dur - self.dur).abs() <= 3))
    }
}

/// Les suppressions rangées pour une recherche immédiate : même réponse que `iter().any(|d| d.covers(…))`, sans
/// comparer chaque morceau à chaque suppression (des milliers de morceaux reçus d'un téléphone × 80 suppressions,
/// bibliothèque verrouillée pendant ce temps).
pub struct DeletedIndex {
    by_id: std::collections::HashMap<String, Millis>,
    by_key: std::collections::HashMap<String, Vec<(Millis, i64)>>,
}

impl DeletedIndex {
    pub fn new(list: &[DeletedTrack]) -> Self {
        let mut by_id: std::collections::HashMap<String, Millis> = std::collections::HashMap::new();
        let mut by_key: std::collections::HashMap<String, Vec<(Millis, i64)>> = std::collections::HashMap::new();
        for d in list {
            let at = by_id.entry(d.id.clone()).or_insert(Millis::MIN);
            *at = (*at).max(d.at);
            if !d.title.is_empty() { by_key.entry(Self::key(&d.title, &d.artist)).or_default().push((d.at, d.dur)) }
        }
        DeletedIndex { by_id, by_key }
    }

    fn key(title: &str, artist: &str) -> String { format!("{}\u{1}{}", norm(title), norm(artist)) }

    pub fn covers(&self, id: &str, title: &str, artist: &str, dur: i64, added: Millis) -> bool {
        if self.by_id.get(id).is_some_and(|&at| added < at) { return true }
        if self.by_key.is_empty() { return false }
        self.by_key.get(&Self::key(title, artist))
            .is_some_and(|v| v.iter().any(|&(at, d)| added < at && (dur == 0 || d == 0 || (dur - d).abs() <= 3)))
    }
}

/// Réunit deux listes de suppressions (la plus récente par morceau) et oublie les trop vieilles.
pub fn merge_deleted(a: &[DeletedTrack], b: &[DeletedTrack], now: Millis) -> Vec<DeletedTrack> {
    let limit = now - DELETED_DAYS * 86_400_000;
    let mut out: Vec<DeletedTrack> = Vec::new();
    for d in a.iter().chain(b) {
        if d.at < limit || d.id.is_empty() { continue }
        match out.iter_mut().find(|x| x.id == d.id) {
            Some(x) => if d.at > x.at { *x = d.clone() },
            None => out.push(d.clone()),
        }
    }
    out
}
