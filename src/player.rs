//! Lecteur : file d'attente, aléatoire, répétition, fondu enchaîné, volume ramené au même niveau,
//! égaliseur, vitesse, minuterie, reprise là où on s'était arrêté.

use crate::model::*;
use rodio::Source;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::BufReader;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct QueueItem {
    pub key: u64,
    pub song: Song,
    #[serde(default)]
    pub suggested: bool,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Default)]
pub enum Repeat { #[default] Off, All, One }

/// Réglages audio partagés avec le fil de lecture (égaliseur appliqué en direct).
#[derive(Clone, Debug)]
pub struct Effects {
    pub eq_on: bool,
    pub gains: [f32; 10],
    pub bass: f32,
    /// Pré-amplification (dB), appliquée avant l'égaliseur : un gain négatif évite la saturation.
    pub preamp: f32,
    /// Balance gauche (-1) / droite (+1).
    pub balance: f32,
    /// Les deux canaux mélangés (une seule oreillette, enceinte unique).
    pub mono: bool,
    pub version: u64,
}

impl Default for Effects {
    fn default() -> Self { Effects { eq_on: false, gains: [0.0; 10], bass: 0.0, preamp: 0.0, balance: 0.0, mono: false, version: 0 } }
}

/// Sorties audio disponibles (noms affichés par le système).
pub fn outputs() -> Vec<String> {
    use rodio::cpal::traits::HostTrait;
    let mut v: Vec<String> = rodio::cpal::default_host().output_devices().map(|d| d.map(|d| d.to_string()).collect()).unwrap_or_default();
    v.dedup();
    v
}

fn open_sink(output: &str) -> Option<rodio::MixerDeviceSink> {
    use rodio::cpal::traits::HostTrait;
    if !output.is_empty()
        && let Some(d) = rodio::cpal::default_host().output_devices().ok().and_then(|mut it| it.find(|d| d.to_string() == output))
        && let Ok(s) = rodio::DeviceSinkBuilder::from_device(d).and_then(|b| b.open_sink_or_fallback()) {
        return Some(s)
    }
    // La taille de bloc demandée d'office (2048) est refusée par certaines sorties (AirPods : 960 au plus) : une autre est
    // alors essayée sur la même sortie, au lieu d'afficher « Aucune sortie audio »
    rodio::cpal::default_host().default_output_device()
        .and_then(|d| rodio::DeviceSinkBuilder::from_device(d).and_then(|b| b.open_sink_or_fallback()).ok())
        .or_else(|| rodio::DeviceSinkBuilder::open_default_sink().ok())
}

pub const EQ_FREQS: [f32; 10] = [32.0, 64.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0];

pub struct Player {
    _sink: Option<rodio::MixerDeviceSink>,
    voices: Vec<rodio::Player>,
    /// Sortie audio fermée après une longue pause (voir [`Player::rest`]), rouverte à la lecture.
    asleep: bool,
    idle_since: Option<Instant>,
    active: usize,
    pub queue: Vec<QueueItem>,
    pub index: usize,
    pub playing: bool,
    pub loading: bool,
    pub duration: f64,
    pub error: Option<String>,
    pub shuffle: bool,
    pub repeat: Repeat,
    pub speed: f32,
    pub crossfade: f32,
    pub sleep_at: Option<Instant>,
    pub sleep_end_of_track: bool,
    pub effects: Arc<Mutex<Effects>>,
    original: Option<Vec<QueueItem>>,
    /// Élément de la file dont le son est dans la voix active (0 = aucun).
    loaded: u64,
    fading: Option<(usize, Instant)>,
    gain: f32,
    /// Volume choisi (0 à 1) et coupure du son.
    pub volume: f32,
    pub muted: bool,
    /// Sortie audio choisie ("" = celle du système).
    pub output: String,
    listened: f64,
    last_pos: f64,
    counted: bool,
    /// Morceau repris là où il en était, son écoute étant déjà comptée.
    resumed: bool,
    next_key: u64,
    saved_pos: f64,
    save_path: PathBuf,
    last_save: Instant,
    /// Le morceau courant a été lu assez longtemps pour compter (lu par l'appli).
    pub listen_to_record: Option<Song>,
    pub ended: bool,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    queue: Vec<QueueItem>, index: usize, position: f64, shuffle: bool, repeat: Repeat,
    /// Ordre d'avant « Aléatoire » (clés), pour le retrouver après un redémarrage.
    #[serde(default)]
    original: Option<Vec<u64>>,
    /// Écoute déjà comptée : pas une seconde fois à la reprise.
    #[serde(default)]
    counted: bool,
}

impl Player {
    pub fn new(save_path: PathBuf) -> Player { Player::with_output(save_path, "") }

    pub fn with_output(save_path: PathBuf, output: &str) -> Player {
        let sink = open_sink(output);
        let voices = match &sink {
            Some(s) => vec![rodio::Player::connect_new(s.mixer()), rodio::Player::connect_new(s.mixer())],
            None => vec![],
        };
        let mut p = Player {
            _sink: sink, voices, asleep: false, idle_since: None, active: 0, queue: vec![], index: 0, playing: false, loading: false, duration: 0.0, error: None,
            shuffle: false, repeat: Repeat::Off, speed: 1.0, crossfade: 0.0, sleep_at: None, sleep_end_of_track: false,
            effects: Arc::new(Mutex::new(Effects::default())), original: None, loaded: 0, fading: None, gain: 1.0, volume: 1.0, muted: false, output: output.to_string(), listened: 0.0, last_pos: 0.0,
            counted: false, resumed: false, next_key: 1, saved_pos: 0.0, save_path, last_save: Instant::now(), listen_to_record: None, ended: false,
        };
        if p.voices.is_empty() { p.error = Some("Aucune sortie audio".into()) }
        if let Some(s) = std::fs::read(&p.save_path).ok().and_then(|d| serde_json::from_slice::<Saved>(&d).ok()) {
            p.next_key = s.queue.iter().map(|q| q.key).max().unwrap_or(0) + 1;
            p.original = s.original.map(|o| o.iter().filter_map(|k| s.queue.iter().find(|q| q.key == *k).cloned()).collect());
            p.queue = s.queue;
            p.resumed = s.counted && s.position > 0.0;
            p.index = s.index.min(p.queue.len().saturating_sub(1));
            p.saved_pos = s.position;
            p.shuffle = s.shuffle;
            p.repeat = s.repeat;
            p.duration = p.current().map(|c| c.song.dur as f64).unwrap_or(0.0);
        }
        p
    }

    pub fn current(&self) -> Option<&QueueItem> { self.queue.get(self.index) }
    pub fn up_next(&self) -> &[QueueItem] { if self.index + 1 < self.queue.len() { &self.queue[self.index + 1..] } else { &[] } }

    fn item(&mut self, s: Song, suggested: bool) -> QueueItem {
        self.next_key += 1;
        QueueItem { key: self.next_key, song: s, suggested }
    }

    pub fn position(&self) -> f64 {
        // Morceau en préparation : sa position de départ, pas celle du morceau d'avant
        if self.loading || self.voices.is_empty() || (!self.playing && self.voices[self.active].empty()) { return self.saved_pos }
        self.voices[self.active].get_pos().as_secs_f64()
    }

    /// Remplace la file. L'appli appelle ensuite `load` avec le fichier du morceau.
    pub fn set_queue(&mut self, songs: Vec<Song>, start: usize, shuffled: bool) {
        let mut items: Vec<QueueItem> = songs.into_iter().map(|s| self.item(s, false)).collect();
        let mut start = start.min(items.len().saturating_sub(1));
        self.original = None;
        if shuffled && !items.is_empty() {
            self.original = Some(items.clone());
            let first = items.remove(start);
            use rand::seq::SliceRandom;
            items.shuffle(&mut rand::rng());
            items.insert(0, first);
            start = 0;
        }
        self.shuffle = shuffled;
        self.queue = items;
        self.index = start;
        self.saved_pos = 0.0;
        // Une suite automatique demandée pour la file d'avant ne doit pas s'ajouter à celle-ci
        self.ended = false;
        self.resumed = false;
        self.save();
    }

    pub fn play_next(&mut self, songs: Vec<Song>) {
        let items: Vec<QueueItem> = songs.into_iter().map(|s| self.item(s, false)).collect();
        let at = (self.index + 1).min(self.queue.len());
        self.queue.splice(at..at, items);
        self.save();
    }

    pub fn add_to_queue(&mut self, songs: Vec<Song>, suggested: bool) {
        let items: Vec<QueueItem> = songs.into_iter().map(|s| self.item(s, suggested)).collect();
        self.queue.extend(items);
        self.save();
    }

    pub fn remove(&mut self, key: u64) {
        if let Some(i) = self.queue.iter().position(|q| q.key == key) && i != self.index {
            self.queue.remove(i);
            if i < self.index { self.index -= 1 }
            self.save();
        }
    }

    pub fn move_item(&mut self, from: usize, to: usize) {
        if from >= self.queue.len() || to >= self.queue.len() || from == self.index { return }
        let cur = self.current().map(|c| c.key);
        let it = self.queue.remove(from);
        self.queue.insert(to, it);
        if let Some(k) = cur { self.index = self.queue.iter().position(|q| q.key == k).unwrap_or(0) }
        self.save();
    }

    pub fn clear_up_next(&mut self) { self.queue.truncate(self.index + 1); self.save(); }

    pub fn toggle_shuffle(&mut self) {
        let Some(cur) = self.current().cloned() else { return };
        self.shuffle = !self.shuffle;
        if self.shuffle {
            self.original = Some(self.queue.clone());
            let mut rest: Vec<QueueItem> = self.queue.iter().filter(|q| q.key != cur.key).cloned().collect();
            use rand::seq::SliceRandom;
            rest.shuffle(&mut rand::rng());
            self.queue = std::iter::once(cur).chain(rest).collect();
            self.index = 0;
        } else if let Some(o) = self.original.take() {
            let keys: std::collections::HashSet<u64> = self.queue.iter().map(|q| q.key).collect();
            let extra: Vec<QueueItem> = self.queue.iter().filter(|q| !o.iter().any(|x| x.key == q.key)).cloned().collect();
            self.queue = o.into_iter().filter(|q| keys.contains(&q.key)).chain(extra).collect();
            self.index = self.queue.iter().position(|q| q.key == cur.key).unwrap_or(0);
        }
        self.save();
    }

    /// Ouvre le fichier du morceau `index` et le lit (avec fondu si demandé).
    pub fn load(&mut self, index: usize, path: &std::path::Path, gain_db: f64, start_at: f64, autoplay: bool) {
        // Sortie audio absente (pas prête au lancement de l'appli, enceinte débranchée…) : on la rouvre maintenant.
        // Avant, le morceau restait sur « Chargement… » pour toujours.
        if self.voices.is_empty() {
            let out = self.output.clone();
            self.set_output(&out);
        }
        if self.voices.is_empty() {
            self.loading = false;
            self.error = Some("Aucune sortie audio : vérifie le son du Mac (Réglages › Son › Sortie audio)".into());
            return
        }
        // Fondu seulement vers le titre qui suit celui qu'on entend. (L'index est déjà passé au nouveau quand on arrive ici : le
        // comparer donnait toujours « non », et la fin de chaque morceau était coupée net au lieu d'être fondue.)
        let v = &self.voices[self.active];
        let crossfading = self.playing && self.crossfade > 0.0 && self.fading.is_none() && !v.empty() && !v.is_paused() && v.get_pos().as_secs_f64() > 5.0
            && index > 0 && self.queue.get(index - 1).is_some_and(|q| q.key == self.loaded);
        self.index = index;
        self.error = None;
        self.loading = false;
        self.counted = std::mem::take(&mut self.resumed) && start_at > 0.0;
        self.listened = 0.0;
        self.last_pos = start_at;
        self.ended = false;
        self.loaded = 0;
        let file = match File::open(path) { Ok(f) => f, Err(e) => { self.error = Some(e.to_string()); return } };
        let len = file.metadata().map(|m| m.len()).unwrap_or(0);
        let decoder = rodio::Decoder::builder().with_data(BufReader::new(file)).with_byte_len(len).with_seekable(true)
            .with_hint(&path.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_default()).with_gapless(true).build();
        let decoder = match decoder { Ok(d) => d, Err(e) => { self.error = Some(format!("Fichier illisible ({e})")); return } };
        self.duration = decoder.total_duration().map(|d| d.as_secs_f64()).unwrap_or(self.current().map(|c| c.song.dur as f64).unwrap_or(0.0));
        let source = Equalizer::new(decoder, self.effects.clone());
        if crossfading {
            let old = self.active;
            self.active = 1 - old;
            self.fading = Some((old, Instant::now() + Duration::from_secs_f32(self.crossfade)));
        } else {
            for v in &self.voices { v.stop() }
            self.fading = None;
        }
        let v = &self.voices[self.active];
        v.stop();
        v.clear();
        v.append(source);
        self.loaded = self.queue.get(index).map(|q| q.key).unwrap_or(0);
        self.gain = 10f32.powf(gain_db.clamp(-12.0, 9.0) as f32 / 20.0);
        v.set_volume(if crossfading { 0.0 } else { self.level() });
        v.set_speed(self.speed);
        if start_at > 0.5 { let _ = v.try_seek(Duration::from_secs_f64(start_at)); }
        if autoplay { v.play(); self.playing = true } else { v.pause(); self.playing = false; self.saved_pos = start_at }
        self.save();
    }

    pub fn play(&mut self) {
        if let Some(v) = self.voices.get(self.active) && !v.empty() { v.play(); self.playing = true }
    }

    pub fn pause(&mut self) {
        self.saved_pos = self.position();
        for v in &self.voices { v.pause() }
        // Pause pendant un fondu : le titre qui arrivait reprendra à son vrai volume, pas à celui du fondu
        if let Some((old, _)) = self.fading.take() { self.voices[old].stop(); self.apply_volume() }
        self.playing = false;
        self.save();
    }

    /// En pause depuis deux minutes : la sortie audio est fermée. Laissée ouverte, elle joue du silence sans fin, ce qui
    /// occupe un peu le processeur et empêche l'ordinateur de se mettre en veille. Renvoie le temps restant avant ce moment
    /// (None : rien à fermer).
    pub fn rest(&mut self) -> Option<Duration> {
        const AFTER: Duration = Duration::from_secs(120);
        if self.playing || self.loading || self._sink.is_none() { self.idle_since = None; return None }
        let left = AFTER.saturating_sub(self.idle_since.get_or_insert_with(Instant::now).elapsed());
        if !left.is_zero() { return Some(left) }
        self.close_output();
        None
    }

    fn close_output(&mut self) {
        // Fini : la reprise repart du début ; en pause : de là où on en était, sans recompter l'écoute
        if !self.needs_load() { self.saved_pos = self.position(); self.resumed = self.counted }
        for v in &self.voices { v.stop() }
        self.voices.clear();
        self._sink = None;
        self.active = 0;
        self.fading = None;
        self.asleep = true;
        self.idle_since = None;
    }

    pub fn no_output(&self) -> bool { self.voices.is_empty() }

    pub fn needs_load(&self) -> bool { self.voices.get(self.active).is_none_or(|v| v.empty()) }

    pub fn seek(&mut self, t: f64) {
        if self.asleep { self.saved_pos = t.clamp(0.0, (self.duration - 0.3).max(0.0)); return }
        if let Some(v) = self.voices.get(self.active) {
            let _ = v.try_seek(Duration::from_secs_f64(t.clamp(0.0, (self.duration - 0.3).max(0.0))));
            let t = t.clamp(0.0, (self.duration - 0.3).max(0.0));
            self.last_pos = t;
            self.saved_pos = t;
        }
    }

    /// Niveau de sortie : gain de l'égaliseur de volume × volume choisi (courbe perceptive).
    fn level(&self) -> f32 { if self.muted { 0.0 } else { self.gain * self.volume.clamp(0.0, 1.0).powi(2) } }

    pub fn set_volume(&mut self, v: f32) {
        self.volume = v.clamp(0.0, 1.0);
        if self.volume > 0.0 { self.muted = false }
        self.apply_volume();
    }

    pub fn toggle_mute(&mut self) { self.muted = !self.muted; self.apply_volume(); }

    fn apply_volume(&mut self) {
        if self.fading.is_some() { return }
        let l = self.level();
        if let Some(v) = self.voices.get(self.active) { v.set_volume(l) }
    }

    /// Avance ou recule de `delta` secondes.
    pub fn seek_by(&mut self, delta: f64) {
        if self.needs_load() && !self.asleep { return }
        let t = (self.position() + delta).max(0.0);
        if t >= self.duration - 0.5 && delta > 0.0 { return }
        self.seek(t)
    }

    /// Change de sortie audio. Renvoie (position, en lecture) pour que l'appli recharge le morceau.
    pub fn set_output(&mut self, output: &str) -> (f64, bool) {
        let state = (self.position(), self.playing);
        for v in &self.voices { v.stop() }
        self.voices.clear();
        self._sink = None;
        self._sink = open_sink(output);
        self.output = output.to_string();
        self.voices = match &self._sink {
            Some(s) => vec![rodio::Player::connect_new(s.mixer()), rodio::Player::connect_new(s.mixer())],
            None => vec![],
        };
        self.asleep = false;
        self.idle_since = None;
        self.active = 0;
        self.fading = None;
        self.playing = false;
        self.saved_pos = state.0;
        self.error = if self.voices.is_empty() { Some("Aucune sortie audio".into()) } else { None };
        state
    }

    pub fn set_speed(&mut self, s: f32) {
        self.speed = s.clamp(0.5, 2.0);
        for v in &self.voices { v.set_speed(self.speed) }
    }

    /// Le morceau demandé n'est pas encore prêt : l'ancien se tait, la file et la position affichée passent au nouveau.
    pub fn wait_for(&mut self, start_at: f64, autoplay: bool, hush: bool) {
        if hush { for v in &self.voices { v.stop() } self.fading = None }
        self.loading = true;
        self.ended = false;
        self.playing = autoplay;
        self.error = None;
        self.saved_pos = start_at;
        self.duration = self.current().map(|c| c.song.dur as f64).unwrap_or(0.0);
    }

    pub fn stop(&mut self) {
        for v in &self.voices { v.stop() }
        self.playing = false;
    }

    /// À appeler régulièrement : écoute comptée, fondu, fin de morceau, minuterie.
    /// Renvoie `Some(index)` quand il faut charger un autre morceau.
    pub fn tick(&mut self) -> Option<usize> {
        // Morceau suivant pas encore arrivé : on l'attend (avant, le silence passait pour une fin de morceau et il était sauté)
        if self.loading || !self.playing || self.voices.is_empty() { return None }
        let pos = self.position();
        let d = pos - self.last_pos;
        if d > 0.0 && d < 2.0 { self.listened += d }
        self.last_pos = pos;
        if !self.counted && self.listened >= 30f64.min((self.duration / 2.0).max(5.0)) {
            self.counted = true;
            self.listen_to_record = self.current().map(|c| c.song.clone());
        }
        if let Some((old, until)) = self.fading {
            let left = until.saturating_duration_since(Instant::now()).as_secs_f32();
            if left <= 0.0 { self.voices[old].stop(); self.fading = None; self.voices[self.active].set_volume(self.level()) } else {
                let k = left / self.crossfade.max(0.1);
                self.voices[old].set_volume(k * self.level());
                self.voices[self.active].set_volume((1.0 - k) * self.level());
            }
        }
        if let Some(t) = self.sleep_at && Instant::now() >= t { self.sleep_at = None; self.pause(); return None }
        if self.last_save.elapsed() > Duration::from_secs(10) { self.saved_pos = pos; self.save() }
        // Fondu : on lance le suivant un peu avant la fin
        if self.crossfade > 0.0 && self.fading.is_none() && self.duration > (self.crossfade * 2.0) as f64 && (self.duration - pos) / self.speed.max(0.1) as f64 <= self.crossfade as f64
            && self.repeat != Repeat::One && self.index + 1 < self.queue.len() && !self.sleep_end_of_track && pos > 5.0 {
            return Some(self.index + 1);
        }
        if self.voices[self.active].empty() {
            // Fini : la prochaine lecture repart du début, pas des dernières secondes
            self.saved_pos = 0.0;
            if self.sleep_end_of_track { self.sleep_end_of_track = false; self.playing = false; self.save(); return None }
            if self.repeat == Repeat::One { return Some(self.index) }
            if self.index + 1 < self.queue.len() { return Some(self.index + 1) }
            if self.repeat == Repeat::All && !self.queue.is_empty() { return Some(0) }
            self.playing = false;
            self.ended = true;
            self.save();
        }
        None
    }

    pub fn save(&mut self) {
        self.last_save = Instant::now();
        // 500 titres au plus, autour de celui en cours (avant : les 500 derniers, mais avec l'index de la file entière)
        let from = self.index.saturating_sub(100).min(self.queue.len().saturating_sub(500));
        let queue: Vec<QueueItem> = self.queue.iter().skip(from).take(500).cloned().collect();
        let s = Saved { index: (self.index - from.min(self.index)).min(queue.len().saturating_sub(1)), queue, position: self.saved_pos, shuffle: self.shuffle, repeat: self.repeat,
                        original: self.original.as_ref().map(|o| o.iter().map(|q| q.key).collect()), counted: self.counted };
        if let Ok(d) = serde_json::to_vec(&s) { crate::model::write_file(&self.save_path, &d); }
    }

    pub fn relink(&mut self, old: &str, new: &str) {
        for q in self.queue.iter_mut().chain(self.original.iter_mut().flatten()) { if q.song.id == old { q.song.id = new.into() } }
    }

    pub fn restore_position(&self) -> f64 { self.saved_pos }
}

// ───────────── Égaliseur (filtres biquad) ─────────────

#[derive(Clone, Copy, Default)]
struct Biquad { b0: f32, b1: f32, b2: f32, a1: f32, a2: f32 }

impl Biquad {
    fn peaking(f: f32, gain_db: f32, q: f32, sr: f32) -> Biquad {
        let a = 10f32.powf(gain_db / 40.0);
        let w = 2.0 * std::f32::consts::PI * f / sr;
        let alpha = w.sin() / (2.0 * q);
        let a0 = 1.0 + alpha / a;
        Biquad { b0: (1.0 + alpha * a) / a0, b1: -2.0 * w.cos() / a0, b2: (1.0 - alpha * a) / a0, a1: -2.0 * w.cos() / a0, a2: (1.0 - alpha / a) / a0 }
    }
    fn low_shelf(f: f32, gain_db: f32, sr: f32) -> Biquad {
        let a = 10f32.powf(gain_db / 40.0);
        let w = 2.0 * std::f32::consts::PI * f / sr;
        let (c, s) = (w.cos(), w.sin());
        let alpha = s / 2.0 * std::f32::consts::SQRT_2;
        let sa = 2.0 * a.sqrt() * alpha;
        let a0 = (a + 1.0) + (a - 1.0) * c + sa;
        Biquad {
            b0: a * ((a + 1.0) - (a - 1.0) * c + sa) / a0, b1: 2.0 * a * ((a - 1.0) - (a + 1.0) * c) / a0,
            b2: a * ((a + 1.0) - (a - 1.0) * c - sa) / a0, a1: -2.0 * ((a - 1.0) + (a + 1.0) * c) / a0, a2: ((a + 1.0) + (a - 1.0) * c - sa) / a0,
        }
    }
}

pub struct Equalizer<S: Source> {
    inner: S,
    effects: Arc<Mutex<Effects>>,
    version: u64,
    filters: Vec<Biquad>,
    /// État par filtre et par canal : x1, x2, y1, y2.
    state: Vec<[[f32; 4]; 8]>,
    channel: usize,
    count: u32,
    on: bool,
    pre: f32,
    balance: f32,
    mono: bool,
    /// Échantillon déjà calculé du canal droit (mode mono).
    pending: Option<f32>,
}

impl<S: Source> Equalizer<S> {
    pub fn new(inner: S, effects: Arc<Mutex<Effects>>) -> Self {
        let mut e = Equalizer { inner, effects, version: u64::MAX, filters: vec![], state: vec![], channel: 0, count: 0, on: false, pre: 1.0, balance: 0.0, mono: false, pending: None };
        e.refresh();
        e
    }

    fn refresh(&mut self) {
        let fx = self.effects.lock().unwrap().clone();
        if fx.version == self.version { return }
        self.version = fx.version;
        let sr = self.inner.sample_rate().get() as f32;
        let mut f: Vec<Biquad> = vec![];
        if fx.eq_on {
            for (i, g) in fx.gains.iter().enumerate() {
                if g.abs() > 0.05 && EQ_FREQS[i] < sr / 2.0 { f.push(Biquad::peaking(EQ_FREQS[i], *g, 1.0, sr)) }
            }
        }
        if fx.bass > 0.05 { f.push(Biquad::low_shelf(90.0, fx.bass, sr)) }
        self.pre = 10f32.powf(fx.preamp.clamp(-12.0, 12.0) / 20.0);
        self.balance = fx.balance.clamp(-1.0, 1.0);
        self.mono = fx.mono;
        self.on = !f.is_empty() || (self.pre - 1.0).abs() > 0.001 || self.balance.abs() > 0.01 || self.mono;
        if self.state.len() != f.len() { self.state = vec![[[0.0; 4]; 8]; f.len()] }
        self.filters = f;
    }
}

impl<S: Source> Equalizer<S> {
    fn process(&mut self, x: f32, ch: usize) -> f32 {
        let mut v = x * self.pre;
        for (i, f) in self.filters.iter().enumerate() {
            let s = &mut self.state[i][ch];
            let y = f.b0 * v + f.b1 * s[0] + f.b2 * s[1] - f.a1 * s[2] - f.a2 * s[3];
            s[1] = s[0]; s[0] = v; s[3] = s[2]; s[2] = y;
            v = y;
        }
        if self.balance < 0.0 && ch == 1 { v *= 1.0 + self.balance }
        if self.balance > 0.0 && ch == 0 { v *= 1.0 - self.balance }
        v.clamp(-1.0, 1.0)
    }
}

impl<S: Source> Iterator for Equalizer<S> {
    type Item = rodio::Sample;
    fn next(&mut self) -> Option<rodio::Sample> {
        if let Some(p) = self.pending.take() { return Some(p) }
        let x = self.inner.next()?;
        self.count = self.count.wrapping_add(1);
        if self.count % 4096 == 0 { self.refresh() }
        let channels = self.inner.channels().get() as usize;
        let ch = self.channel.min(7);
        self.channel = (self.channel + 1) % channels.max(1);
        if !self.on { return Some(x) }
        // Mono : gauche et droite lus ensemble puis mélangés
        if self.mono && channels == 2 && ch == 0 && let Some(r) = self.inner.next() {
            self.count = self.count.wrapping_add(1);
            self.channel = 0;
            let m = (x + r) * 0.5;
            let l = self.process(m, 0);
            self.pending = Some(self.process(m, 1));
            return Some(l)
        }
        Some(self.process(x, ch))
    }
}

impl<S: Source> Source for Equalizer<S> {
    fn current_span_len(&self) -> Option<usize> { self.inner.current_span_len() }
    fn channels(&self) -> rodio::ChannelCount { self.inner.channels() }
    fn sample_rate(&self) -> rodio::SampleRate { self.inner.sample_rate() }
    fn total_duration(&self) -> Option<Duration> { self.inner.total_duration() }
    fn try_seek(&mut self, pos: Duration) -> Result<(), rodio::source::SeekError> {
        self.channel = 0;
        self.pending = None;
        for s in &mut self.state { *s = [[0.0; 4]; 8] }
        self.inner.try_seek(pos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::NonZero;

    fn run(fx: Effects, data: Vec<f32>) -> Vec<f32> {
        let src = rodio::buffer::SamplesBuffer::new(NonZero::new(2).unwrap(), NonZero::new(44100).unwrap(), data);
        let eff = Arc::new(Mutex::new(Effects { version: 1, ..fx }));
        Equalizer::new(src, eff).collect()
    }

    #[test]
    fn mono_melange_les_canaux() {
        let out = run(Effects { mono: true, ..Default::default() }, vec![1.0, 0.0, 0.0, 0.5]);
        assert_eq!(out, vec![0.5, 0.5, 0.25, 0.25]);
    }

    #[test]
    fn balance_baisse_un_cote() {
        let out = run(Effects { balance: 1.0, ..Default::default() }, vec![0.8, 0.8]);
        assert_eq!(out, vec![0.0, 0.8]);
        let out = run(Effects { balance: -0.5, ..Default::default() }, vec![0.8, 0.8]);
        assert_eq!(out, vec![0.8, 0.4]);
    }

    #[test]
    fn preampli_negative_reduit_le_niveau() {
        let out = run(Effects { preamp: -6.0, ..Default::default() }, vec![1.0, -1.0]);
        assert!((out[0] - 0.501).abs() < 0.01 && (out[1] + 0.501).abs() < 0.01);
    }

    #[test]
    fn sans_effet_le_son_est_intact() {
        let data = vec![0.3, -0.2, 0.9, -0.9];
        assert_eq!(run(Effects::default(), data.clone()), data);
    }

    #[test]
    fn volume_et_sourdine() {
        let mut p = Player::new(std::env::temp_dir().join("melodyx-test-file.json"));
        p.set_volume(0.5);
        assert!((p.level() - 0.25).abs() < 1e-6);
        p.toggle_mute();
        assert_eq!(p.level(), 0.0);
        p.set_volume(0.8);
        assert!(!p.muted && p.level() > 0.6);
        p.set_volume(3.0);
        assert_eq!(p.volume, 1.0);
    }

    fn chanson(i: usize) -> Song { Song { id: format!("id{i}"), title: format!("T{i}"), artist: "A".into(), dur: 12, ..Default::default() } }

    #[test]
    fn longue_file_gardee_au_bon_titre() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("file.json");
        let mut p = Player::new(f.clone());
        p.set_queue((0..900).map(chanson).collect(), 50, false);
        assert_eq!(Player::new(f.clone()).current().unwrap().song.id, "id50", "avant : id550");
        p.index = 880; p.save();
        assert_eq!(Player::new(f.clone()).current().unwrap().song.id, "id880");
        // « Aléatoire » coupé après un redémarrage : l'ordre d'origine revient
        p.set_queue((0..30).map(chanson).collect(), 3, true);
        let mut q = Player::new(f);
        q.toggle_shuffle();
        assert_eq!(q.queue.iter().map(|x| x.song.id.clone()).collect::<Vec<_>>(), (0..30).map(|i| format!("id{i}")).collect::<Vec<_>>());
        assert_eq!(q.current().unwrap().song.id, "id3");
    }

    /// Vraie sortie audio, volume à zéro (cargo test --release fondu -- --ignored).
    #[test]
    #[ignore]
    fn fondu_enchaine_et_fin_de_file() {
        let d = tempfile::tempdir().unwrap();
        let son = d.path().join("s.wav");
        let mut w = Vec::new();
        let n: u32 = 44100 * 2 * 12;
        w.extend(b"RIFF"); w.extend((36 + n).to_le_bytes()); w.extend(b"WAVEfmt "); w.extend(16u32.to_le_bytes()); w.extend(1u16.to_le_bytes()); w.extend(1u16.to_le_bytes());
        w.extend(44100u32.to_le_bytes()); w.extend(88200u32.to_le_bytes()); w.extend(2u16.to_le_bytes()); w.extend(16u16.to_le_bytes()); w.extend(b"data"); w.extend(n.to_le_bytes());
        w.extend(vec![0u8; n as usize]);
        std::fs::write(&son, w).unwrap();
        let mut p = Player::new(d.path().join("file.json"));
        assert!(!p.no_output());
        p.set_volume(0.0);
        p.crossfade = 3.0;
        p.set_queue(vec![chanson(0), chanson(1)], 0, false);
        p.load(0, &son, 0.0, 6.0, true);
        std::thread::sleep(Duration::from_millis(300));
        let t0 = Instant::now();
        let (mut fondu, mut debut) = (false, 0.0);
        while !p.ended && t0.elapsed().as_secs() < 25 {
            if let Some(i) = p.tick() {
                debut = t0.elapsed().as_secs_f64();
                p.index = i; // comme l'appli, avant de charger
                p.load(i, &son, 0.0, 0.0, true);
                fondu = p.fading.is_some() && !p.voices[0].empty();
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(debut < 3.6, "lancé avant la fin : {debut}");
        assert!(fondu, "l'ancien titre continue pendant le fondu");
        assert!(p.ended && p.listen_to_record.is_some());
        assert_eq!(p.restore_position(), 0.0, "relancer repart du début");
        // Pause pendant un fondu : la reprise se fait au volume normal
        p.set_volume(0.01);
        p.set_queue(vec![chanson(0), chanson(1)], 0, false);
        p.load(0, &son, 0.0, 6.0, true);
        p.index = 1;
        std::thread::sleep(Duration::from_millis(300));
        p.fading = Some((1 - p.active, Instant::now() + Duration::from_secs(3)));
        p.voices[p.active].set_volume(0.0);
        p.pause();
        assert_eq!(p.voices[p.active].volume(), p.level());
    }

    /// Vraie sortie audio (cargo test --lib longue_pause -- --ignored).
    #[test]
    #[ignore]
    fn longue_pause_ferme_la_sortie() {
        let d = tempfile::tempdir().unwrap();
        let son = d.path().join("s.wav");
        let n: u32 = 44100 * 2 * 60;
        let mut w: Vec<u8> = vec![];
        w.extend(b"RIFF"); w.extend((36 + n).to_le_bytes()); w.extend(b"WAVEfmt "); w.extend(16u32.to_le_bytes()); w.extend(1u16.to_le_bytes()); w.extend(1u16.to_le_bytes());
        w.extend(44100u32.to_le_bytes()); w.extend(88200u32.to_le_bytes()); w.extend(2u16.to_le_bytes()); w.extend(16u16.to_le_bytes()); w.extend(b"data"); w.extend(n.to_le_bytes());
        w.extend(vec![0u8; n as usize]);
        std::fs::write(&son, w).unwrap();
        let mut p = Player::new(d.path().join("file.json"));
        p.set_volume(0.0);
        p.set_queue(vec![Song { dur: 60, ..chanson(0) }], 0, false);
        p.load(0, &son, 0.0, 20.0, true);
        p.idle_since = Instant::now().checked_sub(Duration::from_secs(500));
        assert!(p.rest().is_none() && p._sink.is_some(), "jamais pendant la lecture");
        std::thread::sleep(Duration::from_millis(500));
        p.counted = true;
        p.pause();
        assert!(p.rest().is_some_and(|t| t.as_secs() >= 118) && p._sink.is_some(), "pas tout de suite");
        p.idle_since = Instant::now().checked_sub(Duration::from_secs(121));
        assert!(p.rest().is_none() && p._sink.is_none() && p.asleep);
        assert!(p.position() >= 20.0 && p.needs_load() && !p.playing);
        assert!(p.tick().is_none() && p.rest().is_none());
        // Avancer pendant ce temps, puis reprendre comme l'appli : même endroit, une seule écoute comptée
        p.seek_by(10.0);
        let at = p.restore_position();
        assert!((30.0..32.0).contains(&at), "{at}");
        p.load(0, &son, 0.0, at, true);
        assert!(p.playing && !p.asleep && p.error.is_none() && p.counted && !p.voices[p.active].is_paused());
        std::thread::sleep(Duration::from_millis(500));
        assert!(p.position() > at && p.volume == 0.0);
        // Changer de sortie pendant le repos
        p.pause();
        p.close_output();
        let (pos, playing) = p.set_output("");
        assert!(pos > at && !playing && !p.asleep && p._sink.is_some());
    }
}
