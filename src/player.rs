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
    pub version: u64,
}

impl Default for Effects {
    fn default() -> Self { Effects { eq_on: false, gains: [0.0; 10], bass: 0.0, version: 0 } }
}

pub const EQ_FREQS: [f32; 10] = [32.0, 64.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0];

pub struct Player {
    _sink: Option<rodio::MixerDeviceSink>,
    voices: Vec<rodio::Player>,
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
    fading: Option<(usize, Instant)>,
    gain: f32,
    listened: f64,
    last_pos: f64,
    counted: bool,
    next_key: u64,
    saved_pos: f64,
    save_path: PathBuf,
    last_save: Instant,
    /// Le morceau courant a été lu assez longtemps pour compter (lu par l'appli).
    pub listen_to_record: Option<Song>,
    pub ended: bool,
}

#[derive(Serialize, Deserialize)]
struct Saved { queue: Vec<QueueItem>, index: usize, position: f64, shuffle: bool, repeat: Repeat }

impl Player {
    pub fn new(save_path: PathBuf) -> Player {
        let sink = rodio::DeviceSinkBuilder::open_default_sink().ok();
        let voices = match &sink {
            Some(s) => vec![rodio::Player::connect_new(s.mixer()), rodio::Player::connect_new(s.mixer())],
            None => vec![],
        };
        let mut p = Player {
            _sink: sink, voices, active: 0, queue: vec![], index: 0, playing: false, loading: false, duration: 0.0, error: None,
            shuffle: false, repeat: Repeat::Off, speed: 1.0, crossfade: 0.0, sleep_at: None, sleep_end_of_track: false,
            effects: Arc::new(Mutex::new(Effects::default())), original: None, fading: None, gain: 1.0, listened: 0.0, last_pos: 0.0,
            counted: false, next_key: 1, saved_pos: 0.0, save_path, last_save: Instant::now(), listen_to_record: None, ended: false,
        };
        if p.voices.is_empty() { p.error = Some("Aucune sortie audio".into()) }
        if let Some(s) = std::fs::read(&p.save_path).ok().and_then(|d| serde_json::from_slice::<Saved>(&d).ok()) {
            p.next_key = s.queue.iter().map(|q| q.key).max().unwrap_or(0) + 1;
            p.queue = s.queue;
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
        if self.voices.is_empty() || (!self.playing && self.voices[self.active].empty()) { return self.saved_pos }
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
        if self.voices.is_empty() { return }
        let crossfading = self.playing && self.crossfade > 0.0 && index == self.index + 1 && self.position() > 5.0;
        self.index = index;
        self.error = None;
        self.loading = false;
        self.counted = false;
        self.listened = 0.0;
        self.last_pos = start_at;
        self.ended = false;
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
        self.gain = 10f32.powf(gain_db.clamp(-12.0, 9.0) as f32 / 20.0);
        v.set_volume(if crossfading { 0.0 } else { self.gain });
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
        if let Some((old, _)) = self.fading.take() { self.voices[old].stop() }
        self.playing = false;
        self.save();
    }

    pub fn needs_load(&self) -> bool { self.voices.get(self.active).is_none_or(|v| v.empty()) }

    pub fn seek(&mut self, t: f64) {
        if let Some(v) = self.voices.get(self.active) {
            let _ = v.try_seek(Duration::from_secs_f64(t.clamp(0.0, (self.duration - 0.3).max(0.0))));
            self.last_pos = t;
            self.saved_pos = t;
        }
    }

    pub fn set_speed(&mut self, s: f32) {
        self.speed = s.clamp(0.5, 2.0);
        for v in &self.voices { v.set_speed(self.speed) }
    }

    pub fn stop(&mut self) {
        for v in &self.voices { v.stop() }
        self.playing = false;
    }

    /// À appeler régulièrement : écoute comptée, fondu, fin de morceau, minuterie.
    /// Renvoie `Some(index)` quand il faut charger un autre morceau.
    pub fn tick(&mut self) -> Option<usize> {
        if !self.playing || self.voices.is_empty() { return None }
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
            if left <= 0.0 { self.voices[old].stop(); self.fading = None; self.voices[self.active].set_volume(self.gain) } else {
                let k = left / self.crossfade.max(0.1);
                self.voices[old].set_volume(k * self.gain);
                self.voices[self.active].set_volume((1.0 - k) * self.gain);
            }
        }
        if let Some(t) = self.sleep_at && Instant::now() >= t { self.sleep_at = None; self.pause(); return None }
        if self.last_save.elapsed() > Duration::from_secs(10) { self.saved_pos = pos; self.save() }
        // Fondu : on lance le suivant un peu avant la fin
        if self.crossfade > 0.0 && self.fading.is_none() && self.duration > (self.crossfade * 2.0) as f64 && self.duration - pos <= self.crossfade as f64
            && self.repeat != Repeat::One && self.index + 1 < self.queue.len() && !self.sleep_end_of_track {
            return Some(self.index + 1);
        }
        if self.voices[self.active].empty() {
            if self.sleep_end_of_track { self.sleep_end_of_track = false; self.playing = false; return None }
            if self.repeat == Repeat::One { return Some(self.index) }
            if self.index + 1 < self.queue.len() { return Some(self.index + 1) }
            if self.repeat == Repeat::All && !self.queue.is_empty() { return Some(0) }
            self.playing = false;
            self.ended = true;
        }
        None
    }

    pub fn save(&mut self) {
        self.last_save = Instant::now();
        let s = Saved { queue: self.queue.iter().rev().take(500).rev().cloned().collect(), index: self.index.min(self.queue.len().saturating_sub(1)),
                        position: self.saved_pos, shuffle: self.shuffle, repeat: self.repeat };
        if let Ok(d) = serde_json::to_vec(&s) { let _ = std::fs::write(&self.save_path, d); }
    }

    pub fn relink(&mut self, old: &str, new: &str) {
        for q in &mut self.queue { if q.song.id == old { q.song.id = new.into() } }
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
}

impl<S: Source> Equalizer<S> {
    pub fn new(inner: S, effects: Arc<Mutex<Effects>>) -> Self {
        let mut e = Equalizer { inner, effects, version: u64::MAX, filters: vec![], state: vec![], channel: 0, count: 0, on: false };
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
        self.on = !f.is_empty();
        if self.state.len() != f.len() { self.state = vec![[[0.0; 4]; 8]; f.len()] }
        self.filters = f;
    }
}

impl<S: Source> Iterator for Equalizer<S> {
    type Item = rodio::Sample;
    fn next(&mut self) -> Option<rodio::Sample> {
        let x = self.inner.next()?;
        self.count = self.count.wrapping_add(1);
        if self.count % 4096 == 0 { self.refresh() }
        let channels = self.inner.channels().get() as usize;
        let ch = self.channel.min(7);
        self.channel = (self.channel + 1) % channels.max(1);
        if !self.on { return Some(x) }
        let mut v = x;
        for (i, f) in self.filters.iter().enumerate() {
            let s = &mut self.state[i][ch];
            let y = f.b0 * v + f.b1 * s[0] + f.b2 * s[1] - f.a1 * s[2] - f.a2 * s[3];
            s[1] = s[0]; s[0] = v; s[3] = s[2]; s[2] = y;
            v = y;
        }
        Some(v.clamp(-1.0, 1.0))
    }
}

impl<S: Source> Source for Equalizer<S> {
    fn current_span_len(&self) -> Option<usize> { self.inner.current_span_len() }
    fn channels(&self) -> rodio::ChannelCount { self.inner.channels() }
    fn sample_rate(&self) -> rodio::SampleRate { self.inner.sample_rate() }
    fn total_duration(&self) -> Option<Duration> { self.inner.total_duration() }
    fn try_seek(&mut self, pos: Duration) -> Result<(), rodio::source::SeekError> {
        self.channel = 0;
        for s in &mut self.state { *s = [[0.0; 4]; 8] }
        self.inner.try_seek(pos)
    }
}
