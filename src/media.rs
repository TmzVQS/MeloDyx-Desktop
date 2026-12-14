//! Touches multimédia du clavier et commandes du système : centre de contrôle de macOS, volet multimédia de
//! Windows, MPRIS sur Linux (applets, casques Bluetooth). Le morceau en cours y est affiché avec sa pochette.

use souvlaki::{MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Default)]
pub struct Media {
    controls: Option<MediaControls>,
    events: Arc<Mutex<Vec<MediaControlEvent>>>,
    shown: String,
    state: Option<(bool, i64)>,
    tried: bool,
}

impl Media {
    /// Branche les commandes (une seule tentative ; sans effet si le système ne les propose pas).
    pub fn start(&mut self, ctx: &egui::Context, hwnd: Option<*mut std::ffi::c_void>) {
        if self.tried { return }
        self.tried = true;
        if cfg!(windows) && hwnd.is_none() { return }
        let config = PlatformConfig { display_name: "MéloDyx", dbus_name: "melodyx", hwnd };
        let Ok(mut c) = MediaControls::new(config) else { return };
        let (events, ctx) = (self.events.clone(), ctx.clone());
        if c.attach(move |e| { events.lock().unwrap().push(e); ctx.request_repaint(); }).is_ok() { self.controls = Some(c) }
    }

    pub fn stop(&mut self) {
        self.controls = None;
        self.tried = false;
        self.shown.clear();
        self.state = None;
    }

    pub fn active(&self) -> bool { self.controls.is_some() }

    pub fn take_events(&self) -> Vec<MediaControlEvent> { std::mem::take(&mut *self.events.lock().unwrap()) }

    /// Morceau en cours (n'envoie que les changements).
    pub fn now_playing(&mut self, title: &str, artist: &str, album: &str, cover: &str, duration: f64) {
        let Some(c) = &mut self.controls else { return };
        let key = format!("{title}|{artist}|{album}|{cover}|{}", duration as i64);
        if key == self.shown { return }
        self.shown = key;
        let _ = c.set_metadata(MediaMetadata {
            title: Some(title), artist: Some(artist), album: (!album.is_empty()).then_some(album),
            cover_url: (!cover.is_empty()).then_some(cover), duration: (duration > 0.0).then(|| Duration::from_secs_f64(duration)),
        });
        self.state = None;
    }

    /// Lecture ou pause, et position (renvoyée quand elle saute, sinon le système la fait avancer seul).
    pub fn playback(&mut self, playing: bool, position: f64) {
        let Some(c) = &mut self.controls else { return };
        let progress = Some(MediaPosition(Duration::from_secs_f64(position.max(0.0))));
        let expected = self.state.map(|(p, at)| if p { at + 1 } else { at });
        let now = position as i64;
        if self.state.is_some_and(|(p, _)| p == playing) && expected.is_some_and(|e| (now - e).abs() <= 2) {
            self.state = Some((playing, now));
            return;
        }
        self.state = Some((playing, now));
        let _ = c.set_playback(if playing { MediaPlayback::Playing { progress } } else { MediaPlayback::Paused { progress } });
    }
}
