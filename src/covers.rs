//! Pochettes affichées : lues ou téléchargées en arrière-plan, réduites à la taille voulue, et oubliées quand elles ne
//! servent plus. Avant, chacune restait en mémoire en pleine taille : 400 albums parcourus = plus de 800 Mo.

use egui::{Color32, ColorImage, TextureHandle, TextureId};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Côtés possibles (pixels) : liste, petite vignette, vignette, page « En lecture ».
const SIDES: [u32; 4] = [96, 256, 512, 1000];
/// Mémoire gardée pour les pochettes (celles à l'écran ne sont jamais retirées).
const BUDGET: usize = 128 << 20;
/// Demandes en attente au plus : pendant un défilement rapide, les plus anciennes (déjà passées) sont abandonnées.
const PENDING: usize = 80;

#[derive(Clone)]
pub enum Source { File(PathBuf), Url(String) }

pub enum Cover { Ready(TextureId, Color32), Loading, Missing }

struct Job { key: (String, u32), src: Source }
type Image = Option<(ColorImage, Color32)>;

#[derive(Default)]
struct Shared {
    jobs: Mutex<Vec<Job>>,
    wake: Condvar,
    done: Mutex<Vec<((String, u32), Image)>>,
    closed: std::sync::atomic::AtomicBool,
}

enum State { Waiting, Ready { tex: TextureHandle, color: Color32, bytes: usize, used: u64 }, Missing(Instant) }

pub struct Covers { shared: Arc<Shared>, map: HashMap<(String, u32), State>, total: usize, frame: u64 }

impl Covers {
    pub fn new(ctx: &egui::Context) -> Covers {
        let shared: Arc<Shared> = Default::default();
        for _ in 0..4 {
            let (s, ctx) = (shared.clone(), ctx.clone());
            std::thread::spawn(move || loop {
                let job = {
                    let mut q = s.jobs.lock().unwrap();
                    loop {
                        if s.closed.load(std::sync::atomic::Ordering::Relaxed) { return }
                        // La dernière demandée d'abord : c'est celle qu'on regarde
                        if let Some(j) = q.pop() { break j }
                        q = s.wake.wait(q).unwrap();
                    }
                };
                // Une image abîmée ne doit pas arrêter le chargement des autres
                let img = std::panic::catch_unwind(|| load(&job.src, job.key.1)).unwrap_or(None);
                s.done.lock().unwrap().push((job.key, img));
                ctx.request_repaint();
            });
        }
        Covers { shared, map: HashMap::new(), total: 0, frame: 0 }
    }

    /// Au début de chaque image : range ce qui est arrivé, libère ce qui n'est plus affiché.
    pub fn begin(&mut self, ctx: &egui::Context) {
        self.frame += 1;
        for (key, img) in std::mem::take(&mut *self.shared.done.lock().unwrap()) {
            let st = match img {
                Some((img, color)) => {
                    let bytes = img.pixels().len() * 4;
                    self.total += bytes;
                    State::Ready { tex: ctx.load_texture("pochette", img, egui::TextureOptions::LINEAR), color, bytes, used: self.frame }
                }
                None => State::Missing(Instant::now()),
            };
            self.map.insert(key, st);
        }
        if self.total <= BUDGET { return }
        let mut old: Vec<((String, u32), u64, usize)> = self.map.iter()
            .filter_map(|(k, s)| match s { State::Ready { bytes, used, .. } if used + 2 < self.frame => Some((k.clone(), *used, *bytes)), _ => None }).collect();
        old.sort_by_key(|o| o.1);
        for (k, _, bytes) in old {
            if self.total <= BUDGET * 3 / 4 { break }
            self.map.remove(&k);
            self.total -= bytes;
        }
    }

    /// Pochette `name` pour un affichage de `px` pixels de côté (demandée si elle n'est pas là).
    pub fn get(&mut self, name: &str, src: impl FnOnce() -> Source, px: f32) -> Cover {
        let side = SIDES.into_iter().find(|s| *s as f32 >= px * 0.8).unwrap_or(SIDES[3]);
        let key = (name.to_string(), side);
        match self.map.get_mut(&key) {
            Some(State::Ready { tex, color, used, .. }) => { *used = self.frame; return Cover::Ready(tex.id(), *color) }
            // Pas de réseau, serveur muet : nouvel essai au bout de 30 s
            Some(State::Missing(at)) if at.elapsed() < Duration::from_secs(30) => return Cover::Missing,
            Some(State::Waiting) => {}
            _ => {
                let mut q = self.shared.jobs.lock().unwrap();
                q.push(Job { key: key.clone(), src: src() });
                if q.len() > PENDING { let n = q.len() - PENDING; for j in q.drain(..n) { self.map.remove(&j.key); } }
                drop(q);
                self.shared.wake.notify_one();
                self.map.insert(key, State::Waiting);
            }
        }
        // En attendant, la même dans une autre taille
        for s in SIDES.into_iter().rev() {
            if let Some(State::Ready { tex, color, used, .. }) = self.map.get_mut(&(name.to_string(), s)) { *used = self.frame; return Cover::Ready(tex.id(), *color) }
        }
        Cover::Loading
    }
}

impl Drop for Covers {
    fn drop(&mut self) {
        // Sous le verrou : un fil qui s'apprête à attendre ne peut pas manquer le réveil
        let _q = self.shared.jobs.lock().unwrap();
        self.shared.closed.store(true, std::sync::atomic::Ordering::Relaxed);
        self.shared.wake.notify_all();
    }
}

/// Adresse de la vignette à la taille voulue (les images de YouTube Music portent leur taille dans l'adresse).
fn sized(url: &str, side: u32) -> String {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"=w\d+-h\d+").unwrap());
    let url = if url.starts_with("//") { format!("https:{url}") } else { url.to_string() };
    RE.replace(&url, format!("=w{side}-h{side}")).into_owned()
}

fn load(src: &Source, side: u32) -> Image {
    let data = match src {
        Source::File(p) => crate::library::embedded_cover(p)?,
        Source::Url(u) => crate::youtube::AGENT.get(sized(u, side)).call().ok()?.body_mut().with_config().limit(16 << 20).read_to_vec().ok()?,
    };
    square(&data, side)
}

/// Carré pris au centre (les vidéos sont en 16:9), jamais agrandi, et sa couleur moyenne.
fn square(data: &[u8], side: u32) -> Image {
    let img = image::load_from_memory(data).ok()?;
    let s = img.width().min(img.height());
    if s == 0 { return None }
    let img = img.crop_imm((img.width() - s) / 2, (img.height() - s) / 2, s, s);
    let img = if s > side { img.thumbnail_exact(side, side) } else { img }.to_rgba8();
    let n = (img.width() * img.height()) as u64;
    let sum = img.pixels().fold([0u64; 3], |a, p| [a[0] + p[0] as u64, a[1] + p[1] as u64, a[2] + p[2] as u64]);
    let color = Color32::from_rgb((sum[0] / n) as u8, (sum[1] / n) as u8, (sum[2] / n) as u8);
    Some((ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw()), color))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn taille_dans_l_adresse() {
        assert_eq!(sized("https://lh3.x/a=w544-h544-l90-rj", 96), "https://lh3.x/a=w96-h96-l90-rj");
        assert_eq!(sized("//i.ytimg.com/vi/x/hqdefault.jpg", 96), "https://i.ytimg.com/vi/x/hqdefault.jpg");
    }

    #[test]
    fn carre_au_centre() {
        // 16:9 : bords rouges, centre bleu → tout bleu, et réduit
        let img = image::RgbImage::from_fn(1600, 900, |x, _| if (350..1250).contains(&x) { image::Rgb([0, 0, 200]) } else { image::Rgb([200, 0, 0]) });
        let mut png = vec![];
        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let (c, color) = square(&png, 96).unwrap();
        assert_eq!(c.resolution(), [96, 96]);
        assert_eq!(color, Color32::from_rgb(0, 0, 200));
        assert!(square(b"pas une image", 96).is_none());
    }
}
