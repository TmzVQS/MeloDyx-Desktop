//! Fusion des données de deux appareils, sans rien perdre (mêmes règles que MeloKit/Library/Merge.swift,
//! décrites dans docs/SYNCHRO.md), et sauvegarde `melodyx-backup`.

use crate::model::*;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

pub fn playlists(local: &[Playlist], local_tombs: &BTreeMap<String, Millis>, remote: &[Playlist], remote_tombs: &BTreeMap<String, Millis>)
    -> (Vec<Playlist>, BTreeMap<String, Millis>) {
    let mut tombs = local_tombs.clone();
    for (id, at) in remote_tombs {
        let e = tombs.entry(id.clone()).or_insert(0);
        *e = (*e).max(*at);
    }
    let mut by_id: HashMap<String, Playlist> = HashMap::new();
    let mut order = Vec::new();
    for p in local.iter().chain(remote) {
        match by_id.get(&p.id) {
            None => {
                order.push(p.id.clone());
                by_id.insert(p.id.clone(), p.clone());
            }
            Some(cur) => {
                let m = playlist(cur, p);
                by_id.insert(p.id.clone(), m);
            }
        }
    }
    let out = order.into_iter().filter_map(|id| {
        let p = by_id.remove(&id)?;
        match tombs.get(&id) {
            Some(t) if *t >= p.updated => None,
            _ => Some(p),
        }
    }).collect();
    (out, tombs)
}

/// Deux versions de la même playlist.
pub fn playlist(a: &Playlist, b: &Playlist) -> Playlist {
    let (newer, older) = if a.updated >= b.updated { (a, b) } else { (b, a) };
    let mut out = newer.clone();
    let mut removed_at: BTreeMap<String, Millis> = BTreeMap::new();
    for p in [a, b] {
        for id in &p.removed {
            let at = p.removed_at.get(id).copied().unwrap_or(p.updated);
            let e = removed_at.entry(id.clone()).or_insert(0);
            *e = (*e).max(at);
        }
    }
    let mut entries: HashMap<String, Entry> = HashMap::new();
    let mut added_at: HashMap<String, Millis> = HashMap::new();
    for e in older.entries.iter().chain(&newer.entries) {
        let merged = match entries.get(&e.id) { Some(x) => richer(x, e), None => e.clone() };
        entries.insert(e.id.clone(), merged);
        let a = added_at.entry(e.id.clone()).or_insert(0);
        *a = (*a).max(e.at);
    }
    let keep = |id: &str| -> bool {
        let Some(r) = removed_at.get(id) else { return true };
        let added = added_at.get(id).copied().unwrap_or(0);
        if added > *r { return true }
        if added == 0 { return newer.entries.iter().any(|e| e.id == id) && !newer.removed.contains(id) }
        false
    };
    let mut seen = HashSet::new();
    let mut merged = Vec::new();
    for e in newer.entries.iter().chain(&older.entries) {
        if seen.insert(e.id.clone()) && keep(&e.id) {
            let mut x = entries.get(&e.id).cloned().unwrap_or_else(|| e.clone());
            x.at = added_at.get(&e.id).copied().unwrap_or(x.at);
            merged.push(x);
        }
    }
    let kept: HashSet<String> = merged.iter().map(|e| e.id.clone()).collect();
    out.entries = merged;
    out.removed = removed_at.keys().filter(|k| !kept.contains(*k)).cloned().collect();
    out.removed_at = removed_at.into_iter().filter(|(k, _)| !kept.contains(k)).collect();
    let mut seen_removed = HashSet::new();
    out.removed_entries = newer.removed_entries.iter().chain(&older.removed_entries)
        .filter(|e| out.removed.contains(&e.id) && seen_removed.insert(e.id.clone())).cloned().collect();
    out.last_sync = a.last_sync.max(b.last_sync);
    out.cover_version = a.cover_version.max(b.cover_version);
    out.updated = a.updated.max(b.updated);
    out.deleted_at = newer.deleted_at;
    out
}

fn richer(a: &Entry, b: &Entry) -> Entry {
    let mut x = a.clone();
    if x.title.is_empty() { x.title = b.title.clone() }
    if x.artist.is_empty() { x.artist = b.artist.clone() }
    if x.dur == 0 { x.dur = b.dur }
    if x.thumb.is_empty() { x.thumb = b.thumb.clone() }
    x
}

/// Retire ce qui a été effacé de l'historique, et corrige les totaux.
fn apply_cleared(cleared: &[Cleared], stats: Vec<PlayStat>, listens: Vec<Listen>) -> (Vec<PlayStat>, Vec<Listen>) {
    if !cleared.iter().any(|c| !c.undone) { return (stats, listens) }
    let gone = |at: Millis| cleared.iter().any(|c| c.has(at));
    let mut removed: HashMap<String, i64> = HashMap::new();
    let mut last: HashMap<String, Millis> = HashMap::new();
    let mut kept = Vec::with_capacity(listens.len());
    for l in listens {
        if gone(l.at) { *removed.entry(l.id).or_default() += 1 } else {
            let e = last.entry(l.id.clone()).or_insert(0);
            *e = (*e).max(l.at);
            kept.push(l);
        }
    }
    let out = stats.into_iter().filter_map(|mut s| {
        // Tout l'historique effacé après sa dernière écoute : plus rien, même les écoutes sans date
        if cleared.iter().any(|c| !c.undone && c.from <= 0 && c.to >= s.last) { return None }
        let Some(n) = removed.get(&s.id) else { return Some(s) };
        s.n -= n;
        if s.n <= 0 { return None }
        if gone(s.last) { s.last = last.get(&s.id).copied().unwrap_or(s.first) }
        Some(s)
    }).collect();
    (out, kept)
}

/// La même écoute (même instant, même titre) sous deux identifiants, parce qu'un appareil a relié le fichier à son morceau
/// YouTube et pas l'autre : ancien identifiant → celui à garder (le même choix sur tous les appareils).
fn aliases<'a>(listens: impl Iterator<Item = &'a Listen>, known: &HashSet<String>) -> HashMap<String, String> {
    let mut first: HashMap<Millis, &Listen> = HashMap::new();
    let mut out: HashMap<String, String> = HashMap::new();
    fn last(out: &HashMap<String, String>, id: &str) -> String {
        let mut i = id;
        for _ in 0..20 { match out.get(i) { Some(x) => i = x, None => break } }
        i.to_string()
    }
    let rank = |id: &str| (id.starts_with(LOCAL_PREFIX), !known.contains(id), id.to_string());
    for l in listens {
        let Some(f) = first.get(&l.at) else { first.insert(l.at, l); continue };
        if f.id == l.id || norm(&f.title) != norm(&l.title) { continue }
        let (x, y) = (last(&out, &f.id), last(&out, &l.id));
        if x != y { if rank(&x) < rank(&y) { out.insert(y, x); } else { out.insert(x, y); } }
    }
    let keys: Vec<String> = out.keys().cloned().collect();
    keys.into_iter().map(|k| { let v = last(&out, &k); (k, v) }).collect()
}

fn canonical(alias: &HashMap<String, String>, stats: &[PlayStat], listens: &[Listen]) -> (Vec<PlayStat>, Vec<Listen>) {
    if alias.is_empty() { return (stats.to_vec(), listens.to_vec()) }
    let mut seen = HashSet::new();
    let mut twice: HashMap<String, i64> = HashMap::new();
    let l: Vec<Listen> = listens.iter().filter_map(|l| {
        let mut x = l.clone();
        if let Some(n) = alias.get(&l.id) { x.id = n.clone() }
        if seen.insert((x.at, x.id.clone())) { return Some(x) }
        *twice.entry(x.id).or_default() += 1;
        None
    }).collect();
    let mut by_id: BTreeMap<String, PlayStat> = BTreeMap::new();
    // Les fiches déjà au bon identifiant d'abord : ce sont leurs infos qui restent
    for s in stats.iter().filter(|s| !alias.contains_key(&s.id)).chain(stats.iter().filter(|s| alias.contains_key(&s.id))) {
        let mut x = s.clone();
        if let Some(n) = alias.get(&s.id) { x.id = n.clone() }
        match by_id.get_mut(&x.id) {
            Some(cur) => { cur.n += x.n; cur.first = first_of(cur.first, x.first); cur.last = cur.last.max(x.last) }
            None => { by_id.insert(x.id.clone(), x); }
        }
    }
    for (id, n) in twice { if let Some(s) = by_id.get_mut(&id) { s.n = (s.n - n).max(1) } }
    (by_id.into_values().collect(), l)
}

/// La plus ancienne des deux dates connues (0 = inconnue).
pub fn first_of(a: Millis, b: Millis) -> Millis { [a, b].into_iter().filter(|x| *x > 0).min().unwrap_or(0) }

pub fn listens(a: &[Listen], b: &[Listen]) -> Vec<Listen> {
    let mut seen = HashSet::new();
    let mut out: Vec<Listen> = a.iter().chain(b).filter(|l| l.at > 0 && !l.id.is_empty() && seen.insert((l.at, l.id.clone()))).cloned().collect();
    out.sort_by(|a, b| (a.at, &a.id).cmp(&(b.at, &b.id)));
    out
}

/// `known` : identifiants des fichiers présents d'un côté ou de l'autre ; `cleared` : effacements de l'historique.
pub fn history(local: &[PlayStat], local_listens: &[Listen], remote: &[PlayStat], remote_listens: &[Listen], known: &HashSet<String>, cleared: &[Cleared])
    -> (Vec<PlayStat>, Vec<Listen>) {
    let alias = aliases(local_listens.iter().chain(remote_listens), known);
    let (s, l) = canonical(&alias, local, local_listens);
    let (local, local_listens) = apply_cleared(cleared, s, l);
    let (s, l) = canonical(&alias, remote, remote_listens);
    let (remote, remote_listens) = apply_cleared(cleared, s, l);
    let (local, local_listens, remote, remote_listens) = (&local[..], &local_listens[..], &remote[..], &remote_listens[..]);
    let all = listens(local_listens, remote_listens);
    let local_keys: HashSet<(Millis, &str)> = local_listens.iter().map(|l| (l.at, l.id.as_str())).collect();
    let mut remote_only: HashMap<&str, i64> = HashMap::new();
    for l in remote_listens {
        if !local_keys.contains(&(l.at, l.id.as_str())) { *remote_only.entry(&l.id).or_default() += 1 }
    }
    let mut by_id: HashMap<String, PlayStat> = local.iter().map(|s| (s.id.clone(), s.clone())).collect();
    for s in remote {
        match by_id.get_mut(&s.id) {
            Some(cur) => {
                cur.n = (cur.n + remote_only.get(s.id.as_str()).copied().unwrap_or(0)).max(s.n);
                cur.first = first_of(cur.first, s.first);
                cur.last = cur.last.max(s.last);
                if cur.thumb.is_empty() { cur.thumb = s.thumb.clone() }
            }
            None => { by_id.insert(s.id.clone(), s.clone()); }
        }
    }
    let mut counted: HashMap<&str, (i64, Millis, Millis, &Listen)> = HashMap::new();
    for l in &all {
        let e = counted.entry(&l.id).or_insert((0, l.at, l.at, l));
        e.0 += 1;
        e.1 = e.1.min(l.at);
        e.2 = e.2.max(l.at);
        e.3 = l;
    }
    for (id, (n, first, last, l)) in counted {
        match by_id.get_mut(id) {
            Some(s) => {
                s.n = s.n.max(n);
                s.first = if s.first > 0 { s.first.min(first) } else { first };
                s.last = s.last.max(last);
            }
            None => {
                by_id.insert(id.to_string(), PlayStat { id: id.to_string(), title: l.title.clone(), artist: l.artist.clone(), dur: l.dur, thumb: String::new(), n, first, last });
            }
        }
    }
    let mut stats: Vec<PlayStat> = by_id.into_values().collect();
    stats.sort_by(|a, b| b.last.cmp(&a.last).then(a.id.cmp(&b.id)));
    (stats, all)
}

pub fn edits(a: &BTreeMap<String, TrackEdit>, b: &BTreeMap<String, TrackEdit>) -> BTreeMap<String, TrackEdit> {
    let mut out = a.clone();
    for (k, e) in b {
        if out.get(k).is_some_and(|cur| cur.at >= e.at) { continue }
        out.insert(k.clone(), e.clone());
    }
    out
}

/// Contenu d'une sauvegarde `melodyx-backup` (version 1).
#[derive(Clone, Debug, Default)]
pub struct Backup {
    pub created: Millis,
    pub device: Option<DeviceInfo>,
    pub prefs: Value,
    pub playlists: Vec<Playlist>,
    pub tombstones: BTreeMap<String, Millis>,
    pub stats: Vec<PlayStat>,
    pub listens: Vec<Listen>,
    pub edits: BTreeMap<String, TrackEdit>,
    pub downloads: Vec<(String, String)>,
    pub playlist_covers: BTreeMap<String, String>,
    pub track_covers: BTreeMap<String, String>,
    /// Morceaux supprimés (un an), pour les supprimer aussi sur les autres appareils.
    pub deleted_tracks: Vec<DeletedTrack>,
    /// Effacements de l'historique, à refaire sur les autres appareils.
    pub history_cleared: Vec<Cleared>,
}

impl Backup {
    pub fn to_json(&self) -> Value {
        let mut o = json!({
            "format": "melodyx-backup", "version": 1, "created": self.created,
            "prefs": if self.prefs.is_null() { json!({}) } else { self.prefs.clone() },
            "playlists": self.playlists, "history": self.stats,
            "listens": self.listens.iter().map(Listen::to_json).collect::<Vec<_>>(),
            "edits": self.edits,
            "downloads": self.downloads.iter().map(|(id, name)| json!({"id": id, "name": name})).collect::<Vec<_>>(),
            "playlistCovers": self.playlist_covers, "trackCovers": self.track_covers,
        });
        if let Some(d) = &self.device { o["device"] = json!(d) }
        if !self.tombstones.is_empty() { o["tombstones"] = json!(self.tombstones) }
        if !self.deleted_tracks.is_empty() { o["deletedTracks"] = json!(self.deleted_tracks) }
        if !self.history_cleared.is_empty() { o["historyCleared"] = Cleared::encode(&self.history_cleared) }
        o
    }

    pub fn parse(text: &[u8]) -> anyhow::Result<Backup> {
        let v: Value = serde_json::from_slice(text)?;
        anyhow::ensure!(v["format"].as_str() == Some("melodyx-backup"), "Ce fichier n'est pas une sauvegarde MeloDyx.");
        let list = |k: &str| v[k].as_array().cloned().unwrap_or_default();
        let map = |k: &str| v[k].as_object().cloned().unwrap_or_default();
        Ok(Backup {
            created: v["created"].as_i64().unwrap_or(0),
            device: serde_json::from_value(v["device"].clone()).ok(),
            prefs: v["prefs"].clone(),
            playlists: list("playlists").into_iter().filter_map(|p| serde_json::from_value(p).ok()).collect(),
            tombstones: map("tombstones").into_iter().filter_map(|(k, t)| Some((k, t.as_i64()?))).collect(),
            stats: list("history").into_iter().filter_map(|p| serde_json::from_value::<PlayStat>(p).ok()).filter(|s| !s.id.is_empty()).collect(),
            listens: list("listens").iter().filter_map(Listen::from_json).collect(),
            // Une entrée illisible n'efface pas toutes les autres
            edits: map("edits").into_iter().filter_map(|(k, e)| Some((k, serde_json::from_value(e).ok()?))).collect(),
            downloads: list("downloads").iter().filter_map(|d| Some((d["id"].as_str()?.to_string(), d["name"].as_str()?.to_string()))).filter(|d| !d.0.is_empty()).collect(),
            playlist_covers: serde_json::from_value(v["playlistCovers"].clone()).unwrap_or_default(),
            track_covers: serde_json::from_value(v["trackCovers"].clone()).unwrap_or_default(),
            deleted_tracks: list("deletedTracks").into_iter().filter_map(|d| serde_json::from_value(d).ok()).collect(),
            history_cleared: Cleared::decode(&v["historyCleared"]),
        })
    }

    /// Deux sauvegardes réunies (iPhone + Android, ordinateur + téléphone…).
    pub fn merged(a: &Backup, b: &Backup) -> Backup {
        let (pl, tombs) = playlists(&a.playlists, &a.tombstones, &b.playlists, &b.tombstones);
        let cleared = Cleared::merge(&a.history_cleared, &b.history_cleared);
        let known = a.downloads.iter().chain(&b.downloads).map(|d| d.0.clone()).collect();
        let (stats, listens) = history(&a.stats, &a.listens, &b.stats, &b.listens, &known, &cleared);
        let mut names: HashSet<String> = a.downloads.iter().map(|d| d.1.clone()).collect();
        let mut downloads = a.downloads.clone();
        downloads.extend(b.downloads.iter().filter(|d| names.insert(d.1.clone())).cloned());
        let mut pc = b.playlist_covers.clone();
        pc.extend(a.playlist_covers.clone());
        let mut tc = b.track_covers.clone();
        tc.extend(a.track_covers.clone());
        Backup {
            created: a.created.max(b.created), device: a.device.clone(), prefs: a.prefs.clone(), playlists: pl, tombstones: tombs,
            stats, listens, edits: edits(&a.edits, &b.edits), downloads, playlist_covers: pc, track_covers: tc,
            deleted_tracks: merge_deleted(&a.deleted_tracks, &b.deleted_tracks, now_ms()), history_cleared: cleared,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(id: &str, at: Millis) -> Entry { Entry { id: id.into(), title: id.into(), artist: "A".into(), at, ..Default::default() } }

    #[test]
    fn same_rules_as_swift() {
        let mut a = Playlist { id: "p".into(), name: "Rock".into(), entries: vec![e("1", 10), e("2", 20)], updated: 20, ..Default::default() };
        let mut b = a.clone();
        a.entries.push(e("3", 30)); a.updated = 30;
        b.entries.push(e("4", 40)); b.updated = 40;
        assert_eq!(playlist(&a, &b).entries.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), ["1", "2", "4", "3"]);

        let base = Playlist { id: "p".into(), name: "R".into(), entries: vec![e("1", 10)], updated: 10, ..Default::default() };
        let mut rm = base.clone();
        rm.entries.clear(); rm.removed.insert("1".into()); rm.removed_at.insert("1".into(), 50); rm.updated = 50;
        let mut re = base.clone();
        re.entries = vec![e("1", 60)]; re.updated = 60;
        assert_eq!(playlist(&rm, &re).entries.len(), 1);
        assert_eq!(playlist(&rm, &base).entries.len(), 0);
    }

    #[test]
    fn deleted_index_same_answers() {
        // Une vraie bibliothèque copiée du téléphone si MELO_DATA est donné, sinon des titres fabriqués
        let lib: Vec<(String, String, String, i64, Millis)> = std::env::var("MELO_DATA").ok()
            .and_then(|d| std::fs::read_to_string(format!("{d}/library.json")).ok())
            .and_then(|t| serde_json::from_str::<Vec<serde_json::Value>>(&t).ok())
            .map(|v| v.iter().map(|x| (x["id"].as_str().unwrap_or("").to_string(), x["title"].as_str().unwrap_or("").to_string(),
                                       x["artist"].as_str().unwrap_or("").to_string(), x["durationSec"].as_i64().unwrap_or(0), x["addedAt"].as_i64().unwrap_or(0))).collect())
            .unwrap_or_else(|| (0..2500).map(|i| (format!("id{i}"), format!("Titre {} (Live)", i % 900), format!("Artiste {}", i % 300), 120 + (i % 7) as i64, 1000 + i as i64)).collect());
        let dead: Vec<DeletedTrack> = std::env::var("MELO_DATA").ok()
            .and_then(|d| std::fs::read_to_string(format!("{d}/morceaux-supprimes.json")).ok())
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_else(|| (0..80).map(|i| DeletedTrack { id: format!("id{}", i * 7), title: if i % 5 == 0 { String::new() } else { format!("titre {}", i * 11 % 900) },
                                                               artist: format!("ARTISTE {}", i * 11 % 300), dur: 121 + (i % 3) as i64, at: 1500 + i as i64 * 10 }).collect());
        let t0 = std::time::Instant::now();
        let slow: Vec<bool> = lib.iter().flat_map(|(id, t, a, d, added)| [*added, 0].map(|ad| dead.iter().any(|x| x.covers(id, t, a, *d, ad)))).collect();
        let t1 = std::time::Instant::now();
        let idx = DeletedIndex::new(&dead);
        let fast: Vec<bool> = lib.iter().flat_map(|(id, t, a, d, added)| [*added, 0].map(|ad| idx.covers(id, t, a, *d, ad))).collect();
        println!("PERF {} morceaux × {} supprimés : avant {:?}, index {:?}", lib.len(), dead.len(), t1 - t0, t1.elapsed());
        assert_eq!(slow, fast);
        assert!(slow.iter().any(|&b| b));
    }

    #[test]
    fn deleted_tracks() {
        let now = now_ms();
        let d = |id: &str, at| DeletedTrack { id: id.into(), title: "Sh-Boom".into(), artist: "The Chords".into(), dur: 147, at };
        let old = now - (DELETED_DAYS + 1) * 86_400_000;
        let m = merge_deleted(&[d("a", now - 10), d("b", old)], &[d("a", now)], now);
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].at, now);
        // Même son sous un autre identifiant, là avant la suppression : supprimé ; retéléchargé après : gardé
        assert!(m[0].covers("x", "Sh-Boom (Remastered)", "the chords", 149, now - 1000));
        assert!(!m[0].covers("x", "Sh-Boom", "The Chords", 147, now + 1000));
        assert!(!m[0].covers("y", "Autre", "The Chords", 147, 0));
        // Aller-retour JSON
        let b = Backup { deleted_tracks: m.clone(), ..Default::default() };
        let back = Backup::parse(&serde_json::to_vec(&b.to_json()).unwrap()).unwrap();
        assert_eq!(back.deleted_tracks, m);
    }

    #[test]
    fn listens_counted_once() {
        let l = |at| Listen { at, id: "x".into(), title: "T".into(), artist: "A".into(), dur: 200 };
        let s = |n, last| PlayStat { id: "x".into(), n, first: 100, last, ..Default::default() };
        let (stats, all) = history(&[s(2, 200)], &[l(100), l(200)], &[s(2, 300)], &[l(100), l(300)], &HashSet::new(), &[]);
        assert_eq!(all.len(), 3);
        assert_eq!(stats[0].n, 3);
    }

    #[test]
    fn reads_android_backup() {
        let android = r#"{"format":"melodyx-backup","version":1,"created":1765000000000,"prefs":{"format":"OPUS"},
         "playlists":[{"id":"favorites","name":"Favoris","source":"","updated":5,"removed":[],"folder":"","autoSync":false,
           "autoDownload":false,"lastSync":0,"deletedAt":0,"removedEntries":[],"entries":[{"id":"abc","title":"T","artist":"A","dur":200,"thumb":""}]},
          {"id":"u1","name":"Rock","source":"","updated":6,"removed":["zzz"],"folder":"Dossier","smart":{"artist":"","album":"","title":"",
           "fav":true,"minPlays":2,"addedDays":0,"notPlayedDays":0,"yearFrom":0,"yearTo":0,"format":"","sort":"MOST_PLAYED","limit":10},
           "autoSync":false,"autoDownload":false,"lastSync":0,"deletedAt":0,"removedEntries":[],"entries":[]}],
         "history":[{"id":"abc","title":"T","artist":"A","dur":200,"thumb":"","n":3,"first":1,"last":9}],
         "listens":[[1765000000000,"abc","T","A",200]],
         "edits":{"A - T.opus":{"title":"Titre corrigé","year":1999}},
         "downloads":[{"id":"abc","name":"A - T.opus"}],"playlistCovers":{},"trackCovers":{}}"#;
        let b = Backup::parse(android.as_bytes()).unwrap();
        assert_eq!(b.playlists.len(), 2);
        assert_eq!(b.playlists[1].smart.as_ref().unwrap().sort, "MOST_PLAYED");
        assert!(b.playlists[1].smart.as_ref().unwrap().favorites_only);
        assert_eq!(b.stats[0].n, 3);
        assert_eq!(b.edits["A - T.opus"].year, Some(1999));
        let again = Backup::parse(serde_json::to_string(&b.to_json()).unwrap().as_bytes()).unwrap();
        assert_eq!(again.playlists, b.playlists);
        assert_eq!(again.listens, b.listens);
    }
}
