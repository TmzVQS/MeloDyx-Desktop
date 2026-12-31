//! Page « Santé » : l'état de la bibliothèque (doublons, fichiers manquants ou abîmés, titres bloqués, boucles, appareils,
//! disque) et le journal des échanges. Rien n'est jamais supprimé ici sans un clic.

use crate::core::{Core, PeerState};
use crate::downloads::JobState;
use crate::model::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const HOUR: i64 = 3_600_000;
/// En dessous, le disque de musique est signalé comme presque plein.
pub const LOW_SPACE: u64 = 5 << 30;

/// Résultat de la vérification d'un fichier, valable tant que sa taille et sa date ne changent pas.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Check {
    pub size: i64,
    pub date: i64,
    /// Lu en entier (et pas seulement son début).
    pub full: bool,
    /// Ce qui ne va pas, vide si le fichier est bon.
    pub fault: String,
    /// « C'est normal » : plus signalé.
    pub accepted: bool,
}

/// Ce qu'un appareil jumelé a, au dernier échange.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Seen {
    pub at: Millis,
    /// Morceaux présents là-bas.
    pub has: BTreeSet<String>,
    /// Morceaux qu'il a demandés et pas encore reçus.
    pub wants: BTreeSet<String>,
}

/// Un échange avec un appareil : ce qui est arrivé, parti, refusé.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Exchange {
    pub at: Millis,
    pub peer: String,
    pub name: String,
    pub received: usize,
    pub sent: usize,
    pub received_titles: Vec<String>,
    pub sent_titles: Vec<String>,
    /// (titre, raison)
    pub refused: Vec<(String, String)>,
    pub error: String,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub checks: BTreeMap<String, Check>,
    pub lost: Vec<Song>,
    /// « Ne plus demander ».
    pub refused: Vec<Song>,
    /// Boucles déjà vues par l'utilisateur (identifiant → date).
    pub loops_seen: BTreeMap<String, Millis>,
    pub devices: BTreeMap<String, Seen>,
    pub journal: Vec<Exchange>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Device { pub id: String, pub name: String, pub platform: String, pub last: Option<Millis>, pub late: usize, pub compared: Option<Millis> }

/// Dernier état calculé (en arrière-plan : l'interface ne fait que l'afficher).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    pub ready: bool,
    pub version: u64,
    pub folder: bool,
    /// (libre, total) en octets.
    pub space: Option<(u64, u64)>,
    pub tracks: usize,
    pub checked: usize,
    pub checked_full: usize,
    pub missing: Vec<Song>,
    /// Une partie des titres manquants attend les autres appareils (réglage « Mes appareils seulement »).
    pub wifi_only: bool,
    pub damaged: Vec<(LocalTrack, String)>,
    pub loops: Vec<Song>,
    pub devices: Vec<Device>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level { Good, Info, Warn }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind { Duplicates, Missing, Damaged, Blocked, Loops, Device(usize), Disk }

#[derive(Clone, Debug, PartialEq)]
pub struct Line { pub kind: Kind, pub level: Level, pub title: String, pub detail: String }

pub struct Health {
    file: PathBuf,
    pub saved: Mutex<Saved>,
    pub summary: Mutex<Arc<Summary>>,
    /// Vérification à fond en cours : (faits, total).
    pub running: Mutex<Option<(usize, usize)>>,
    pub stop: AtomicBool,
    dirty: AtomicBool,
    busy: AtomicBool,
    checking: Mutex<()>,
    /// Fichiers abîmés dont une copie neuve est demandée : l'ancien n'est remplacé qu'une fois la nouvelle arrivée.
    pub replace: Mutex<HashSet<String>>,
}

impl Health {
    pub fn open(data_dir: &Path) -> Health {
        let file = data_dir.join("sante.json");
        let saved = std::fs::read(&file).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default();
        Health { file, saved: Mutex::new(saved), summary: Default::default(), running: Mutex::new(None), stop: AtomicBool::new(false), dirty: AtomicBool::new(false),
                 busy: AtomicBool::new(false), checking: Mutex::new(()), replace: Default::default() }
    }

    fn change<R>(&self, f: impl FnOnce(&mut Saved) -> R) -> R {
        let r = f(&mut self.saved.lock().unwrap());
        self.dirty.store(true, SeqCst);
        r
    }

    /// Écrit sur disque ce qui a changé (regroupé : une longue synchro ne réécrit pas le fichier à chaque morceau).
    pub fn flush(&self) {
        static ONE: Mutex<()> = Mutex::new(());
        let _one = ONE.lock().unwrap();
        if !self.dirty.swap(false, SeqCst) { return }
        let d = serde_json::to_vec(&*self.saved.lock().unwrap());
        if !d.is_ok_and(|d| write_file(&self.file, &d)) { self.dirty.store(true, SeqCst) }
    }

    pub fn is_refused(&self, id: &str) -> bool { self.saved.lock().unwrap().refused.iter().any(|s| s.id == id) }
    pub fn refused(&self) -> Vec<Song> { self.saved.lock().unwrap().refused.clone() }
    pub fn journal(&self) -> Vec<Exchange> { self.saved.lock().unwrap().journal.clone() }

    /// Redemandés à la main : plus dans « Ne plus demander ».
    pub fn allow(&self, ids: &HashSet<String>) {
        if self.saved.lock().unwrap().refused.iter().any(|s| ids.contains(&s.id)) { self.change(|s| s.refused.retain(|x| !ids.contains(&x.id))) }
    }

    // ───────────── Appareils et journal ─────────────

    /// Liste des morceaux d'un appareil, et ce qu'il demande (None : c'est lui qui a lancé l'échange, on ne le sait pas).
    pub fn compared(&self, peer: &str, theirs: &[TrackInfo], wants: Option<&HashSet<String>>, at: Millis) {
        // Son envoi est coupé : sa liste arrive vide, ce n'est pas une bibliothèque vide
        if wants.is_none() && theirs.is_empty() { return }
        self.change(|s| {
            let d = s.devices.entry(peer.to_string()).or_insert_with(|| Seen { at, ..Default::default() });
            if !theirs.is_empty() { d.has = theirs.iter().map(|t| t.id.clone()).collect() }
            if let Some(w) = wants { d.wants = w.iter().cloned().collect(); d.at = at }
        });
    }

    /// Appareil oublié : ce qu'on savait de lui aussi (le journal reste).
    pub fn forget_device(&self, peer: &str) { self.change(|s| s.devices.remove(peer)); }

    fn exchange(&self, peer: &str, name: &str, now: Millis, f: impl FnOnce(&mut Exchange)) {
        self.change(|s| {
            // Les morceaux d'un même échange se suivent : une seule ligne
            let i = s.journal.iter().position(|e| e.peer == peer).filter(|&i| now - s.journal[i].at < 10 * 60_000);
            let mut e = match i { Some(i) => s.journal.remove(i), None => Exchange { peer: peer.into(), ..Default::default() } };
            e.name = name.into();
            e.at = now;
            f(&mut e);
            s.journal.insert(0, e);
            s.journal.truncate(60);
        });
    }

    pub fn received(&self, peer: &str, name: &str, title: &str, now: Millis) {
        self.exchange(peer, name, now, |e| { e.received += 1; if e.received_titles.len() < 100 { e.received_titles.push(title.into()) } });
    }

    pub fn sent(&self, peer: &str, name: &str, id: &str, title: &str, now: Millis) {
        self.exchange(peer, name, now, |e| { e.sent += 1; if e.sent_titles.len() < 100 { e.sent_titles.push(title.into()) } });
        self.change(|s| if let Some(d) = s.devices.get_mut(peer) { d.wants.remove(id); d.has.insert(id.into()); });
    }

    pub fn refuse(&self, peer: &str, name: &str, title: &str, why: &str, now: Millis) {
        // Le même refus revient à chaque synchro : noté une fois par jour
        let known = |e: &Exchange| e.peer == peer && now - e.at < 24 * HOUR && e.refused.iter().any(|(t, w)| t == title && w == why);
        if self.saved.lock().unwrap().journal.iter().any(known) { return }
        self.exchange(peer, name, now, |e| if e.refused.len() < 100 { e.refused.push((title.into(), why.into())) });
    }

    pub fn failed(&self, peer: &str, name: &str, error: &str, now: Millis) {
        let known = |e: &Exchange| e.peer == peer && now - e.at < 24 * HOUR && e.error == error;
        if self.saved.lock().unwrap().journal.iter().any(known) { return }
        self.exchange(peer, name, now, |e| e.error = error.into());
    }

    /// Un échange récent a-t-il fait bouger des morceaux avec cet appareil ? (une coupure en plein milieu est alors notée)
    pub fn moved_since(&self, peer: &str, since: Millis) -> bool { self.saved.lock().unwrap().journal.iter().any(|e| e.peer == peer && e.at >= since) }
}

// ───────────── Vérification d'un fichier ─────────────

/// Le début du fichier et sa structure : un fichier vide, coupé ou illisible se voit sans tout lire. None s'il a l'air bon.
pub fn quick_fault(path: &Path, expected: i64) -> Option<String> {
    let len = match std::fs::metadata(path) { Ok(m) => m.len(), Err(e) => return Some(format!("illisible ({e})")) };
    if len == 0 { return Some("fichier vide".into()) }
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if ["m4a", "mp4"].contains(&ext.as_str()) && let Some(f) = mp4_fault(path, len) { return Some(f) }
    // Formats que la lecture des infos ne connaît pas : seule la vérification à fond peut répondre
    if ["webm", "caf", "alac"].contains(&ext.as_str()) { return None }
    let dur = std::panic::catch_unwind(|| { use lofty::prelude::*; lofty::read_from_path(path).ok().map(|f| f.properties().duration().as_secs() as i64) }).ok().flatten();
    match dur {
        None => Some("illisible".into()),
        Some(d) if expected > 20 && d * 10 < expected * 8 => Some(too_short(d, expected)),
        _ => None,
    }
}

fn clock(s: i64) -> String { format!("{}:{:02}", s / 60, s % 60) }
fn too_short(got: i64, expected: i64) -> String { format!("s'arrête à {} au lieu de {}", clock(got), clock(expected)) }

/// Les blocs d'un M4A doivent tenir dans le fichier : un téléchargement ou une copie interrompus le coupent au milieu.
fn mp4_fault(path: &Path, len: u64) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let (mut at, mut first, mut moov, mut sound) = (0u64, true, false, false);
    while at + 8 <= len {
        f.seek(SeekFrom::Start(at)).ok()?;
        let mut h = [0u8; 16];
        f.read_exact(&mut h[..8]).ok()?;
        let kind = [h[4], h[5], h[6], h[7]];
        let mut size = u32::from_be_bytes([h[0], h[1], h[2], h[3]]) as u64;
        if size == 1 { f.read_exact(&mut h[8..]).ok()?; size = u64::from_be_bytes(h[8..16].try_into().unwrap()) }
        // Pas un M4A malgré son nom (MP3 renommé…) : la lecture des infos dira ce qu'il en est
        if first && &kind != b"ftyp" { return None }
        first = false;
        moov |= &kind == b"moov";
        sound |= &kind == b"mdat" || &kind == b"moof";
        // Taille 0 : jusqu'à la fin du fichier
        if size == 0 { at = len; break }
        if size < 8 { return Some("structure abîmée".into()) }
        at = at.saturating_add(size);
    }
    if at > len { return Some(format!("coupé : {} % du fichier", (len * 100 / at).min(99))) }
    if !moov || !sound { return Some("fichier incomplet".into()) }
    None
}

/// Le MP3 annonce son nombre exact de trames (en-tête Xing, Info ou VBRI, juste après les infos ID3).
fn mp3_knows_length(path: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let read = || -> std::io::Result<bool> {
        let mut f = std::fs::File::open(path)?;
        let mut h = [0u8; 10];
        f.read_exact(&mut h)?;
        let start = if &h[..3] == b"ID3" { 10 + h[6..10].iter().fold(0u64, |n, b| n << 7 | (*b & 0x7f) as u64) } else { 0 };
        f.seek(SeekFrom::Start(start))?;
        let mut d = vec![];
        f.take(2048).read_to_end(&mut d)?;
        Ok(d.windows(4).any(|w| w == b"Xing" || w == b"Info" || w == b"VBRI"))
    };
    read().unwrap_or(false)
}

/// Lit tout le morceau avec FFmpeg, sans rien écrire. Ok(None) : bon. Err : la vérification n'a pas pu se faire.
pub fn full_fault(ffmpeg: &Path, path: &Path, expected: i64) -> Result<Option<String>, String> {
    let mut cmd = quiet_command(ffmpeg);
    let out = cmd.args(["-hide_banner", "-nostdin", "-nostats", "-v", "error", "-threads", "1", "-i"]).arg(path)
        .args(["-map", "0:a:0", "-f", "null", "-progress", "pipe:1", "-"]).stdin(std::process::Stdio::null()).output().map_err(|e| e.to_string())?;
    // Terminé de force (extinction, mémoire) : ça ne dit rien du fichier
    let Some(code) = out.status.code() else { return Err("arrêté".into()) };
    let text = String::from_utf8_lossy(&out.stdout);
    let read = text.lines().rev().find_map(|l| l.strip_prefix("out_time_us=").and_then(|v| v.trim().parse::<i64>().ok())).unwrap_or(0) / 1_000_000;
    let errors = String::from_utf8_lossy(&out.stderr).lines().filter(|l| !l.trim().is_empty()).count();
    if read == 0 && (code != 0 || errors > 0) { return Ok(Some("illisible".into())) }
    // MP3 sans en-tête de durée, et AAC bruts : la durée n'est qu'une estimation, un écart seul ne prouve rien
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let guess = (ext == "aac" || ext == "mp3" && !mp3_knows_length(path)) && errors == 0;
    if !guess && expected - read > 10 && read * 10 < expected * 9 { return Ok(Some(too_short(read, expected))) }
    // Une ou deux trames sautées ne s'entendent pas
    if code != 0 || errors >= 10 { return Ok(Some(format!("abîmé par endroits ({errors} erreurs de lecture)"))) }
    Ok(None)
}

/// FFmpeg en priorité basse : l'ordinateur reste disponible pendant une longue vérification.
fn quiet_command(program: &Path) -> std::process::Command {
    #[cfg(windows)]
    { use std::os::windows::process::CommandExt; let mut c = std::process::Command::new(program); c.creation_flags(0x08000000 | 0x00004000); c }
    #[cfg(not(windows))]
    { let mut c = std::process::Command::new("nice"); c.args(["-n", "15"]).arg(program); c }
}

fn stamp(path: &Path) -> Option<(i64, i64)> {
    let m = std::fs::metadata(path).ok()?;
    let date = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
    Some((m.len() as i64, date))
}

impl Core {
    /// Vérifie les fichiers nouveaux ou modifiés ; [full] les lit en entier. Le disque débranché en route arrête tout, sans
    /// rien conclure.
    pub fn check_files(&self, full: bool) {
        let h = &self.health;
        let ffmpeg = self.tools.ffmpeg();
        let decoder = ffmpeg.is_file();
        if full && !decoder { self.say("La vérification à fond a besoin de FFmpeg, encore en cours d'installation"); return }
        struct End<'a>(&'a Health);
        impl Drop for End<'_> { fn drop(&mut self) { *self.0.running.lock().unwrap() = None } }
        if full {
            let mut r = h.running.lock().unwrap();
            if r.is_some() { return }
            *r = Some((0, self.lib.lock().unwrap().tracks.len()));
            h.stop.store(false, SeqCst);
        }
        let _end = full.then(|| End(h));
        // Une seule vérification à la fois : la rapide (quelques secondes) laisse la place, la complète attend son tour
        let _one = if full { h.checking.lock().unwrap_or_else(|e| e.into_inner()) } else { let Ok(l) = h.checking.try_lock() else { return }; l };
        let (dir, tracks) = { let l = self.lib.lock().unwrap(); (l.music_dir.clone(), l.tracks.clone()) };
        if !dir.is_dir() || tracks.is_empty() { return }
        let names: HashSet<String> = tracks.iter().map(|t| nfc(&t.file_name)).collect();
        if h.saved.lock().unwrap().checks.keys().any(|k| !names.contains(k)) { h.change(|s| s.checks.retain(|k, _| names.contains(k))) }
        let total = tracks.len();
        let (mut last_save, mut found) = (std::time::Instant::now(), 0);
        for (i, t) in tracks.iter().enumerate() {
            if full && h.stop.load(SeqCst) { break }
            if full { *h.running.lock().unwrap() = Some((i, total)); self.repaint() }
            let path = dir.join(&t.file_name);
            let Some((size, date)) = stamp(&path) else { if dir.is_dir() { continue } else { break } };
            let key = nfc(&t.file_name);
            let known = h.saved.lock().unwrap().checks.get(&key).filter(|c| c.size == size && c.date == date && (c.full || !full)).cloned();
            if known.is_some() { continue }
            let quick = quick_fault(&path, t.duration_sec);
            // Un doute se confirme toujours en lisant tout : pas de fausse alerte sur un fichier qui joue très bien
            let (fault, whole) = if (full || quick.is_some()) && decoder {
                match full_fault(&ffmpeg, &path, t.duration_sec) { Ok(f) => (f, true), Err(_) => continue }
            } else { (quick, false) };
            // Disque débranché, fichier remplacé ou retiré pendant la lecture : résultat jeté
            if stamp(&path) != Some((size, date)) { if dir.is_dir() { continue } else { break } }
            if fault.is_some() { found += 1 }
            h.change(|s| s.checks.insert(key, Check { size, date, full: whole, fault: fault.unwrap_or_default(), accepted: false }));
            if last_save.elapsed().as_secs() >= 20 { h.flush(); last_save = std::time::Instant::now() }
            std::thread::sleep(Duration::from_millis(if full { 20 } else { 4 }));
        }
        h.flush();
        let stopped = h.stop.load(SeqCst);
        self.refresh_health();
        if full && !stopped { self.say(if found == 0 { "Vérification finie : aucun nouveau fichier abîmé".to_string() } else { format!("Vérification finie : {found} fichier(s) abîmé(s)") }) }
        else if full { self.say("Vérification arrêtée, la suite reprendra où elle en était") }
    }

    /// Demande une copie neuve de morceaux abîmés. Rien n'est effacé avant qu'elle soit là.
    pub fn repair(&self, ids: &[String]) -> usize {
        let songs: Vec<Song> = { let l = self.lib.lock().unwrap(); ids.iter().filter_map(|id| l.display_of(id)).map(|t| t.song()).filter(|s| s.youtube_id().is_some()).collect() };
        for s in &songs {
            self.downloads.cancel(&s.id);
            self.health.replace.lock().unwrap().insert(s.id.clone());
        }
        self.health.allow(&songs.iter().map(|s| s.id.clone()).collect());
        let n = self.downloads.enqueue(songs, None, &HashSet::new());
        self.repaint();
        n
    }

    /// « C'est normal » : ce fichier n'est plus signalé tant qu'il ne change pas.
    pub fn accept_file(&self, file_name: &str) {
        self.health.change(|s| if let Some(c) = s.checks.get_mut(&nfc(file_name)) { c.accepted = true });
        self.health.flush();
        self.refresh_health();
    }

    /// Titres qui n'arrivent pas : plus jamais redemandés tout seuls (jusqu'à une demande à la main).
    pub fn never_ask(&self, songs: Vec<Song>) {
        for s in songs {
            self.downloads.cancel(&s.id);
            // Copie neuve d'un fichier abîmé : on garde simplement le fichier actuel
            if self.health.replace.lock().unwrap().remove(&s.id) { continue }
            self.health.change(|x| { x.lost.retain(|y| y.id != s.id); if !x.refused.iter().any(|y| y.id == s.id) { x.refused.push(s) } });
        }
        self.health.flush();
        self.refresh_health();
    }

    /// Fichiers disparus dont on ne veut plus entendre parler (les playlists ne changent pas).
    pub fn forget_lost(&self, songs: &[Song]) {
        let auto: HashSet<String> = { let l = self.lib.lock().unwrap(); l.playlists.iter().filter(|p| p.auto_download && !p.is_smart()).flat_map(|p| p.entries.iter().map(|e| e.id.clone())).collect() };
        // Encore dans une playlist qui se télécharge toute seule : il serait redemandé, et signalé de nouveau
        self.never_ask(songs.iter().filter(|s| auto.contains(&s.id)).cloned().collect());
        let ids: HashSet<&str> = songs.iter().map(|s| s.id.as_str()).collect();
        self.health.change(|s| s.lost.retain(|x| !ids.contains(x.id.as_str())));
        self.health.flush();
        self.refresh_health();
    }

    pub fn loops_seen(&self) {
        let ids: Vec<String> = self.health.summary.lock().unwrap().loops.iter().map(|s| s.id.clone()).collect();
        self.health.change(|s| for id in ids { s.loops_seen.insert(id, now_ms()); });
        self.health.flush();
        self.refresh_health();
    }

    /// Recalcul en arrière-plan (un seul à la fois).
    pub fn refresh_health_soon(self: &Arc<Core>) {
        if self.health.busy.swap(true, SeqCst) { return }
        let c = self.clone();
        std::thread::spawn(move || {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| c.refresh_health()));
            c.health.busy.store(false, SeqCst);
        });
    }

    pub fn refresh_health(&self) {
        let h = &self.health;
        let (peers, wifi) = { let s = self.settings.lock().unwrap(); (s.peers.clone(), s.source == "wifi") };
        let queued: HashSet<String> = self.downloads.snapshot().into_iter().map(|j| j.song.id).collect();
        // Ce que la dernière lecture du dossier n'a plus trouvé
        let gone: Vec<Song> = { let mut l = self.lib.lock().unwrap(); let v = std::mem::take(&mut l.vanished); v.iter().map(|t| l.display(t).song()).collect() };
        if !gone.is_empty() { h.change(|s| for x in gone { s.lost.retain(|y| y.id != x.id); s.lost.push(x) }) }

        let now = now_ms();
        let (refused, mut lost, loops_seen) = { let s = h.saved.lock().unwrap(); (s.refused.iter().map(|x| x.id.clone()).collect::<HashSet<_>>(), s.lost.clone(), s.loops_seen.clone()) };
        let loop_ids = crate::downloads::Downloads::runaways(&self.done_file(), now);
        let (dir, tracks, version, mut missing, loops) = {
            let l = self.lib.lock().unwrap();
            let before = lost.len();
            // Revenu (retéléchargé, renvoyé par un appareil, disque rebranché), ou supprimé exprès ailleurs : plus « disparu »
            if !lost.is_empty() {
                let (idx, have, dead) = (l.song_index(&HashSet::new()), l.ids(), l.deleted_index());
                lost.retain(|s| !have.contains(&s.id) && !idx.has(&s.title, &s.artist, s.dur) 
                    && (!dead.covers(&s.id, &s.title, &s.artist, s.dur, 0) || dead.only_as_copy(&s.id, &s.title, &s.artist, s.dur, 0)));
            }
            let pruned = lost.len() != before;
            let mut seen: HashSet<String> = lost.iter().map(|s| s.id.clone()).collect();
            let wanted: Vec<Song> = l.playlists.iter().filter(|p| p.auto_download && !p.is_smart()).flat_map(|p| p.entries.iter())
                .filter(|e| !e.is_local() && seen.insert(e.id.clone())).map(|e| e.song()).collect();
            let mut missing = lost.clone();
            missing.extend(l.missing(&wanted));
            let names: HashMap<&str, Song> = loop_ids.iter().map(|id| (id.as_str(), l.display_of(id).map(|t| t.song())
                .or_else(|| l.playlists.iter().flat_map(|p| &p.entries).find(|e| e.id == *id).map(|e| e.song()))
                .unwrap_or_else(|| Song { id: id.clone(), title: id.clone(), ..Default::default() }))).collect();
            let loops: Vec<Song> = loop_ids.iter().filter(|id| loops_seen.get(*id).is_none_or(|t| now - t > 24 * HOUR)).map(|id| names[id.as_str()].clone()).collect();
            if pruned { let keep: HashSet<String> = lost.iter().map(|s| s.id.clone()).collect(); h.change(|s| s.lost.retain(|x| keep.contains(&x.id))) }
            (l.music_dir.clone(), l.tracks.clone(), l.version, missing, loops)
        };
        // En route, en échec, refusés ou en boucle : chacun a déjà sa ligne
        missing.retain(|s| !queued.contains(&s.id) && !refused.contains(&s.id) && !loop_ids.contains(&s.id));

        let folder = dir.is_dir();
        let space = folder.then(|| Some((fs4::available_space(&dir).ok()?, fs4::total_space(&dir).ok()?))).flatten();
        let mut sum = Summary { ready: true, version, folder, space, tracks: tracks.len(), missing, wifi_only: wifi, loops, ..Default::default() };
        {
            let s = h.saved.lock().unwrap();
            for t in &tracks {
                let Some(c) = s.checks.get(&nfc(&t.file_name)) else { continue };
                sum.checked += 1;
                if c.full { sum.checked_full += 1 }
                if !c.fault.is_empty() && !c.accepted { sum.damaged.push((t.clone(), c.fault.clone())) }
            }
            sum.devices = peers.iter().map(|p| {
                let seen = s.devices.get(&p.id);
                let late = seen.filter(|_| p.send).map_or(0, |d| tracks.iter().filter(|t| (d.wants.contains(&t.id) || t.added_at > d.at) && !d.has.contains(&t.id)).count());
                Device { id: p.id.clone(), name: p.name.clone(), platform: p.platform.clone(), last: p.last_sync, late, compared: seen.map(|d| d.at) }
            }).collect();
        }
        if !sum.damaged.is_empty() {
            let l = self.lib.lock().unwrap();
            for (t, _) in &mut sum.damaged { *t = l.display(t) }
        }
        let changed = { let mut s = h.summary.lock().unwrap(); let c = **s != sum; if c { *s = Arc::new(sum) } c };
        if changed { self.repaint() }
    }

    /// Une minute après l'ouverture puis régulièrement : l'état affiché, et les fichiers nouveaux ou modifiés.
    pub fn start_health(self: &Arc<Core>) {
        let c = self.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(8));
            for n in 0u32.. {
                // Un plantage ici ne doit pas arrêter les vérifications suivantes
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    if n % 60 == 2 { c.check_files(false) }
                    c.refresh_health();
                    c.health.flush();
                }));
                std::thread::sleep(Duration::from_secs(60));
            }
        });
    }

    /// Les lignes de la page Santé ([extra] : copies en trop).
    pub fn health_lines(&self, extra: usize) -> Vec<Line> {
        let s = self.health.summary.lock().unwrap().clone();
        let n = |n: usize, one: &str, many: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {many}") };
        let mut out = vec![];
        let mut add = |kind, level, title: String, detail: String| out.push(Line { kind, level, title, detail });
        if !s.ready { return out }

        if extra == 0 { add(Kind::Duplicates, Level::Good, "Aucun doublon".into(), "Chaque morceau n'est là qu'une fois.".into()) }
        else { add(Kind::Duplicates, Level::Warn, n(extra, "copie en trop", "copies en trop"), "Tu choisis celles à garder, rien ne part tout seul.".into()) }

        if !s.folder { add(Kind::Missing, Level::Info, "Fichiers manquants : pas vérifié".into(), "Le disque de musique n'est pas là.".into()) }
        else if s.missing.is_empty() { add(Kind::Missing, Level::Good, "Aucun fichier manquant".into(), "Tout ce qui doit être sur le disque y est.".into()) }
        else if s.wifi_only { add(Kind::Missing, Level::Info, n(s.missing.len(), "morceau attendu", "morceaux attendus"), "Ils viendront de tes autres appareils (réglage « Mes appareils seulement »).".into()) }
        else { add(Kind::Missing, Level::Warn, n(s.missing.len(), "fichier manquant", "fichiers manquants"), "Dans ta bibliothèque ou tes playlists, mais plus sur le disque.".into()) }

        let running = *self.health.running.lock().unwrap();
        let depth = match running {
            Some((i, t)) => format!("Lecture complète des fichiers : {i} sur {t}…"),
            None if s.tracks == 0 => String::new(),
            None if s.checked_full >= s.tracks => "Tous les fichiers ont été lus en entier.".into(),
            None if s.checked >= s.tracks => format!("Contrôle rapide fait partout, lecture complète sur {} morceaux sur {}.", s.checked_full, s.tracks),
            None => format!("Contrôle rapide fait sur {} morceaux sur {}.", s.checked, s.tracks),
        };
        if !s.damaged.is_empty() { add(Kind::Damaged, Level::Warn, n(s.damaged.len(), "fichier abîmé", "fichiers abîmés"), format!("La liste est plus bas. {depth}")) }
        else if s.checked == 0 && s.tracks > 0 { add(Kind::Damaged, Level::Info, "Fichiers abîmés : pas encore vérifié".into(), depth) }
        else { add(Kind::Damaged, Level::Good, "Aucun fichier abîmé".into(), depth) }

        let failed = self.downloads.snapshot().iter().filter(|j| matches!(j.state, JobState::Failed(_))).count();
        let refused = self.health.saved.lock().unwrap().refused.len();
        let never = if refused == 0 { String::new() } else { format!("{} mis de côté (« Ne plus demander »).", n(refused, "titre", "titres")) };
        if self.downloads.blocked().is_some() { add(Kind::Blocked, Level::Warn, "YouTube demande une vérification".into(), "Les téléchargements attendent, rien n'est perdu.".into()) }
        else if failed > 0 { add(Kind::Blocked, Level::Warn, n(failed, "titre bloqué", "titres bloqués"), format!("Refusé par YouTube, ou téléchargement raté. {never}").trim().into()) }
        else { add(Kind::Blocked, Level::Good, "Aucun titre bloqué".into(), if never.is_empty() { "Tous les téléchargements demandés passent.".into() } else { never }) }

        if s.loops.is_empty() { add(Kind::Loops, Level::Good, "Aucun téléchargement en boucle".into(), "Au bout de 2 fois en 24 h, un titre n'est plus redemandé tout seul.".into()) }
        else { add(Kind::Loops, Level::Warn, format!("{} en boucle", n(s.loops.len(), "téléchargement", "téléchargements")), format!("Déjà arrêté : {}.", names(&s.loops))) }

        let states = self.peer_states.lock().unwrap().clone();
        for (i, d) in s.devices.iter().enumerate() {
            let when = d.last.map(|t| format!("Dernier échange {}.", ago(t))).unwrap_or("Jamais synchronisé.".into());
            let old = d.compared.is_none_or(|t| now_ms() - t > 24 * HOUR);
            let (level, title, detail) = match states.get(&d.id) {
                Some(PeerState::Syncing(m)) => (Level::Info, format!("{} : échange en cours", d.name), m.clone()),
                Some(PeerState::Failed(e)) if e.contains("ne reconnaît plus") => (Level::Warn, format!("{} : jumelage à refaire", d.name), e.clone()),
                _ if d.compared.is_none() => (Level::Info, format!("{} : pas encore comparé", d.name), format!("{when} La comparaison se fait au prochain échange lancé d'ici.")),
                _ if d.late == 0 => (Level::Good, format!("{} : à jour", d.name), when),
                _ => (if old { Level::Warn } else { Level::Info }, format!("{} : en retard de {}", d.name, n(d.late, "morceau", "morceaux")), when),
            };
            add(Kind::Device(i), level, title, detail);
        }

        match (s.folder, s.space) {
            (false, _) => add(Kind::Disk, Level::Warn, "Disque de musique débranché".into(), "Rebranche-le : rien n'est oublié, et les téléchargements attendent.".into()),
            (_, Some((free, _))) if free < LOW_SPACE => add(Kind::Disk, Level::Warn, "Disque de musique presque plein".into(), format!("Il reste {}.", size(free))),
            (_, Some((free, total))) => add(Kind::Disk, Level::Good, "Disque de musique branché".into(), format!("{} libres sur {}.", size(free), size(total))),
            _ => add(Kind::Disk, Level::Good, "Dossier de musique présent".into(), String::new()),
        }
        out
    }
}

fn names(songs: &[Song]) -> String {
    let mut v: Vec<String> = songs.iter().take(3).map(|s| format!("« {} »", s.title)).collect();
    if songs.len() > 3 { v.push(format!("et {} de plus", songs.len() - 3)) }
    v.join(", ")
}

fn size(b: u64) -> String {
    let g = b as f64 / 1e9;
    if g >= 1000.0 { format!("{:.1} To", g / 1000.0).replace('.', ",") } else if g >= 10.0 { format!("{g:.0} Go") } else { format!("{g:.1} Go").replace('.', ",") }
}

pub fn ago(ms: i64) -> String {
    let s = (now_ms() - ms) / 1000;
    if s < 90 { "à l'instant".into() } else if s < 3600 { format!("il y a {} min", s / 60) } else if s < 86_400 { format!("il y a {} h", s / 3600) } else { format!("il y a {} j", s / 86_400) }
}
