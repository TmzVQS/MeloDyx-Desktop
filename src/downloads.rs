//! File de téléchargements par yt-dlp, avec les mêmes réglages que MeloDyx Android :
//! son d'origine (Opus ou M4A) ou MP3, titre, artiste, année et pochette carrée intégrés.

use crate::model::*;
use crate::tools::Tools;
use std::collections::VecDeque;
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, PartialEq)]
pub enum JobState { Waiting, Running(f32), Finishing, Failed(String) }

#[derive(Clone, Debug)]
pub struct Job {
    pub song: Song,
    pub state: JobState,
    pub playlist: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Format { M4A, OPUS, MP3 }

impl Format {
    pub fn ext(self) -> &'static str { match self { Format::M4A => "m4a", Format::OPUS => "opus", Format::MP3 => "mp3" } }
    pub fn label(self) -> &'static str { match self { Format::M4A => "M4A (lu partout, iPhone compris)", Format::OPUS => "Opus", Format::MP3 => "MP3" } }
    fn selector(self) -> &'static str {
        match self { Format::M4A => "bestaudio[ext=m4a]/bestaudio", Format::OPUS => "bestaudio[acodec=opus]/bestaudio", Format::MP3 => "bestaudio/best" }
    }
}

pub struct Downloads {
    pub jobs: Mutex<VecDeque<Job>>,
    pub running: Mutex<usize>,
    pub paused: Mutex<bool>,
    pub status: Mutex<String>,
    /// YouTube demande de « confirmer que tu n'es pas un robot » : la file s'arrête au lieu de tout faire échouer.
    pub blocked: Mutex<Option<Blocked>>,
    /// Navigateur dont yt-dlp reprend les cookies YouTube (après la vérification faite dedans), vide = aucun.
    pub cookies_browser: Mutex<String>,
    /// Les cookies du navigateur n'ont pas pu être lus (message de yt-dlp) : ils ne sont plus utilisés.
    pub cookie_error: Mutex<Option<String>>,
    /// Essais ratés de chaque titre : (nombre, date du dernier).
    pub failures: Mutex<std::collections::HashMap<String, (u32, i64)>>,
}

/// Blocage « robot » de YouTube.
#[derive(Clone, Debug, PartialEq)]
pub struct Blocked {
    /// Depuis quand (ms).
    pub since: i64,
    /// Prochain essai automatique (un seul titre) : souvent YouTube relâche l'adresse au bout d'un moment.
    pub next_try: i64,
    /// Vidéo refusée, ouverte dans le navigateur pour la vérification.
    pub video: String,
    /// Message de yt-dlp.
    pub error: String,
}

/// Délai entre deux essais automatiques pendant un blocage.
pub const BLOCK_RETRY_MS: i64 = 30 * 60_000;

impl Downloads {
    pub fn new() -> Arc<Downloads> {
        Arc::new(Downloads { jobs: Mutex::new(VecDeque::new()), running: Mutex::new(0), paused: Mutex::new(false), status: Mutex::new(String::new()),
                         blocked: Mutex::new(None), cookies_browser: Mutex::new(String::new()), cookie_error: Mutex::new(None),
                         failures: Mutex::new(Default::default()) })
    }

    pub fn enqueue(&self, songs: Vec<Song>, playlist: Option<String>, have: &std::collections::HashSet<String>) -> usize {
        let mut q = self.jobs.lock().unwrap();
        let mut n = 0;
        for s in songs {
            if s.youtube_id().is_none() || have.contains(&s.id) || q.iter().any(|j| j.song.id == s.id) { continue }
            q.push_back(Job { song: s, state: JobState::Waiting, playlist: playlist.clone() });
            n += 1;
        }
        n
    }

    /// Redemandé par un téléphone alors qu'il est en échec : nouvel essai, de plus en plus espacé (10 min, 1 h, 6 h).
    /// Avant, la demande était ignorée : le titre restait « Demandé à … » pour toujours sur le téléphone.
    pub fn retry_requested(&self, ids: &[String], now: i64) -> usize {
        let f = self.failures.lock().unwrap();
        let mut n = 0;
        for j in self.jobs.lock().unwrap().iter_mut() {
            if !matches!(j.state, JobState::Failed(_)) || !ids.contains(&j.song.id) { continue }
            let (tries, last) = f.get(&j.song.id).copied().unwrap_or((1, 0));
            let wait = match tries { 0 | 1 => 10, 2 => 60, _ => 360 } * 60_000;
            if now - last >= wait { j.state = JobState::Waiting; n += 1 }
        }
        n
    }

    /// Titres en échec et leur raison (envoyés aux téléphones avec les alertes).
    pub fn failed(&self) -> Vec<(String, String)> {
        self.jobs.lock().unwrap().iter().filter_map(|j| match &j.state { JobState::Failed(e) => Some((j.song.id.clone(), e.chars().take(200).collect())), _ => None }).take(200).collect()
    }

    pub fn is_queued(&self, id: &str) -> bool { self.jobs.lock().unwrap().iter().any(|j| j.song.id == id) }
    pub fn snapshot(&self) -> Vec<Job> { self.jobs.lock().unwrap().iter().cloned().collect() }
    pub fn cancel(&self, id: &str) { self.jobs.lock().unwrap().retain(|j| j.song.id != id || matches!(j.state, JobState::Running(_) | JobState::Finishing)) }
    pub fn retry_failed(&self) { for j in self.jobs.lock().unwrap().iter_mut() { if matches!(j.state, JobState::Failed(_)) { j.state = JobState::Waiting } } }
    pub fn retry(&self, id: &str) { if let Some(j) = self.jobs.lock().unwrap().iter_mut().find(|j| j.song.id == id && matches!(j.state, JobState::Failed(_))) { j.state = JobState::Waiting } }
    /// Les cookies du navigateur ne sont plus utilisés (illisibles) ; le message reste affiché.
    pub fn drop_cookies(&self, err: String) {
        self.cookies_browser.lock().unwrap().clear();
        *self.cookie_error.lock().unwrap() = Some(err);
    }

    /// Arguments yt-dlp des cookies du navigateur (aucun s'il n'y en a pas).
    pub fn cookie_args(&self) -> Vec<String> {
        let b = self.cookies_browser.lock().unwrap().clone();
        if b.is_empty() { vec![] } else { vec!["--cookies-from-browser".into(), b] }
    }

    /// La vérification est faite (ou l'utilisateur veut réessayer tout de suite) : la file repart.
    pub fn unblock(&self) { *self.blocked.lock().unwrap() = None }
    pub fn blocked(&self) -> Option<Blocked> { self.blocked.lock().unwrap().clone() }
    pub fn clear(&self) { self.jobs.lock().unwrap().retain(|j| matches!(j.state, JobState::Running(_) | JobState::Finishing)) }

    fn set(&self, id: &str, st: JobState) {
        if let Some(j) = self.jobs.lock().unwrap().iter_mut().find(|j| j.song.id == id) { j.state = st }
    }

    /// Prend le prochain morceau en attente (None s'il n'y en a pas, ou en pause).
    pub fn take_next(&self, parallel: usize) -> Option<Song> {
        if *self.paused.lock().unwrap() { return None }
        let mut r = self.running.lock().unwrap();
        if *r >= parallel { return None }
        // Bloqué par YouTube : rien jusqu'au prochain essai, qui ne prend qu'un titre
        {
            let mut b = self.blocked.lock().unwrap();
            if let Some(b) = b.as_mut() {
                if now_ms() < b.next_try || *r > 0 { return None }
                b.next_try = now_ms() + BLOCK_RETRY_MS;
            }
        }
        let mut q = self.jobs.lock().unwrap();
        let j = q.iter_mut().find(|j| j.state == JobState::Waiting)?;
        j.state = JobState::Running(0.0);
        *r += 1;
        Some(j.song.clone())
    }

    /// Coupe-circuit : au plus 2 téléchargements réussis du même titre par 24 h sans que personne ne le demande. Si un titre
    /// semble encore absent après ça, le retélécharger ne sert à rien : fin décembre 2026, un disque aux noms écrits autrement
    /// avait donné 40 copies de chaque morceau.
    pub fn runaway(file: &Path, id: &str, now: i64) -> bool {
        read_done(file).get(id).is_some_and(|v| v.iter().filter(|t| now - **t < DAY_MS).count() >= 2)
    }

    /// Titres arrêtés par ce coupe-circuit.
    pub fn runaways(file: &Path, now: i64) -> Vec<String> {
        let mut v: Vec<String> = read_done(file).into_iter().filter(|(_, v)| v.iter().filter(|t| now - **t < DAY_MS).count() >= 2).map(|(id, _)| id).collect();
        v.sort();
        v
    }

    /// Note un téléchargement réussi (gardé sur disque : relancer l'appli ne remet pas le compteur à zéro).
    pub fn note_done(file: &Path, id: &str, now: i64) {
        let mut m = read_done(file);
        m.entry(id.to_string()).or_default().push(now);
        m.retain(|_, v| { v.retain(|t| now - *t < DAY_MS); !v.is_empty() });
        write_file(file, &serde_json::to_vec(&m).unwrap_or_default());
    }

    pub fn finished(&self, id: &str, result: Result<(), String>) {
        *self.running.lock().unwrap() -= 1;
        match result {
            Ok(()) => {
                self.jobs.lock().unwrap().retain(|j| j.song.id != id);
                self.failures.lock().unwrap().remove(id);
                // Un titre est passé : YouTube a relâché le blocage
                *self.blocked.lock().unwrap() = None;
            }
            // Cookies du navigateur illisibles (macOS refuse l'accès au dossier du navigateur, trousseau refusé…) :
            // on continue sans eux, le titre repart tout de suite
            Err(e) if is_cookie_error(&e) => {
                self.cookies_browser.lock().unwrap().clear();
                *self.cookie_error.lock().unwrap() = Some(e);
                self.set(id, JobState::Waiting);
            }
            Err(e) if is_bot_check(&e) => {
                // Pas un échec du titre : il attend la fin du blocage
                self.set(id, JobState::Waiting);
                let mut b = self.blocked.lock().unwrap();
                match b.as_mut() {
                    Some(b) => { b.error = e; b.video = id.to_string() }
                    None => *b = Some(Blocked { since: now_ms(), next_try: now_ms() + BLOCK_RETRY_MS, video: id.to_string(), error: e }),
                }
            }
            Err(e) => {
                { let mut f = self.failures.lock().unwrap(); let x = f.entry(id.to_string()).or_insert((0, 0)); *x = (x.0 + 1, now_ms()); }
                self.set(id, JobState::Failed(e))
            }
        }
    }

    /// Télécharge un morceau dans `music_dir`. Renvoie la fiche du fichier créé.
    pub fn run(&self, tools: &Tools, song: &Song, format: Format, music_dir: &Path, work_root: &Path) -> Result<LocalTrack, String> {
        let (t, tmp) = self.fetch(tools, song, format, music_dir, work_root)?;
        std::fs::rename(&tmp, music_dir.join(&t.file_name)).map_err(|e| e.to_string())?;
        Ok(t)
    }

    /// Télécharge un morceau : sa fiche, et le fichier complet sous un nom caché dans `music_dir`. La bibliothèque le range
    /// ensuite elle-même ([`crate::library::Library::store`]) : avant, il entrait dans le dossier avant d'avoir sa fiche, et la
    /// vérification du dossier (toutes les minutes) pouvait l'ajouter comme un inconnu sans lien YouTube.
    pub fn fetch(&self, tools: &Tools, song: &Song, format: Format, music_dir: &Path, work_root: &Path) -> Result<(LocalTrack, PathBuf), String> {
        let id = song.youtube_id().ok_or("pas de lien YouTube")?.to_string();
        let work = work_root.join(&id);
        let attempt = |source: &str| -> Result<(Option<PathBuf>, i64, String), String> {
            let _ = std::fs::remove_dir_all(&work);
            std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
            let mut cmd = crate::tools::command(tools.ytdlp());
            // Sortie en UTF-8 partout (Windows écrit sinon dans la page de code de la console)
            cmd.env("PYTHONIOENCODING", "utf-8").env("PYTHONUTF8", "1");
            cmd.arg(format!("https://music.youtube.com/watch?v={source}"))
                .args(["--no-playlist", "--newline", "--no-mtime", "-f", format.selector(), "-x", "--audio-format", format.ext()])
                .args(["--ffmpeg-location"]).arg(tools.dir.as_os_str())
                .args(["--js-runtimes"]).arg(format!("deno:{}", tools.deno().display()))
                .args(tools.pot_args())
                .args(["--parse-metadata", "%(track,title)s:%(meta_title)s"])
                .args(["--parse-metadata", "%(artist,creator,uploader)s:%(meta_artist)s"])
                .args(["--replace-in-metadata", "meta_artist", "( - Topic|VEVO)$", ""])
                .args(["--parse-metadata", ":(?P<meta_comment>)", "--parse-metadata", ":(?P<meta_description>)", "--parse-metadata", ":(?P<meta_synopsis>)"])
                .args(["--parse-metadata", ":(?P<meta_date>)", "--parse-metadata", "%(release_year|)s:(?P<meta_date>\\d{4})"])
                .args(["--embed-metadata", "--embed-thumbnail", "--convert-thumbnails", "jpg"])
                .args(["--ppa", "ThumbnailsConvertor+FFmpeg_o:-c:v mjpeg -qmin 1 -qscale:v 1 -vf crop=\"'if(gt(ih,iw),iw,ih)':'if(gt(iw,ih),ih,iw)'\""])
                .args(["--print", "after_move:MELODYX:%(filepath)s|%(release_year|)s|%(album|)s"])
                .arg("-o").arg(work.join("audio.%(ext)s"));
            if format == Format::MP3 { cmd.args(["--audio-quality", "0"]); }
            // Vérification faite dans un navigateur : yt-dlp lit ses cookies YouTube (sur cet ordinateur, rien n'est envoyé ailleurs)
            cmd.args(self.cookie_args());
            // Détail complet du dernier essai (-v), gardé dans journal-yt-dlp.txt pour comprendre un refus
            cmd.arg("-v");
            let journal = work_root.join("journal-yt-dlp.txt");
            let mut child = cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("yt-dlp : {e}"))?;
            let stderr = child.stderr.take();
            let err_thread = std::thread::spawn(move || {
                let mut last = String::new();
                let mut all = String::new();
                if let Some(e) = stderr { for l in lossy_lines(e) { all.push_str(&l); all.push('\n'); if l.contains("ERROR") { last = l } } }
                let _ = std::fs::write(&journal, all);
                last
            });
            let mut out_path: Option<PathBuf> = None;
            let mut year = 0;
            let mut album = String::new();
            if let Some(out) = child.stdout.take() {
                for line in lossy_lines(out) {
                    if let Some(rest) = line.strip_prefix("MELODYX:") {
                        let mut parts = rest.rsplitn(3, '|');
                        album = parts.next().unwrap_or("").to_string();
                        year = parts.next().and_then(|y| y.parse().ok()).unwrap_or(0);
                        out_path = parts.next().map(PathBuf::from);
                    } else if let Some(p) = line.split_whitespace().find(|w| w.ends_with('%')).and_then(|w| w.trim_end_matches('%').parse::<f32>().ok()) {
                        self.set(&id, JobState::Running(p / 100.0));
                    } else if line.contains("[ExtractAudio]") || line.contains("[EmbedThumbnail]") || line.contains("[Metadata]") {
                        self.set(&id, JobState::Finishing);
                    }
                }
            }
            let status = child.wait().map_err(|e| e.to_string())?;
            let err = err_thread.join().unwrap_or_default();
            if !status.success() {
                let _ = std::fs::remove_dir_all(&work);
                return Err(if err.is_empty() { "yt-dlp a échoué".into() } else { err.replace("ERROR: ", "") });
            }
            Ok((out_path, year, album))
        };
        // Limite d'âge (souvent le clip officiel « 18+ ») : la version audio du même titre sur YouTube Music,
        // enregistrée sous l'identifiant demandé pour que les playlists la retrouvent.
        // Erreur typique d'un yt-dlp dépassé (YouTube a changé) : mise à jour immédiate, puis un nouvel essai
        let first = match attempt(&id) {
            // Cookies du navigateur illisibles : abandonnés, nouvel essai tout de suite sans eux
            Err(e) if is_cookie_error(&e) => { self.drop_cookies(e); attempt(&id) }
            r => r,
        };
        let first = match first {
            Err(e) if looks_outdated(&e) && tools.refresh_ytdlp() => attempt(&id),
            r => r,
        };
        let (out_path, year, album) = match first {
            Err(e) if is_age_restricted(&e) => match crate::services::audio_version(song) {
                Some(alt) => attempt(&alt.id).map_err(|e2| format!("{e} (version audio : {e2})"))?,
                None => return Err(format!("Titre soumis à une limite d'âge, sans version audio trouvée ({e})")),
            },
            r => r?,
        };
        let src = out_path.filter(|p| p.exists())
            .or_else(|| std::fs::read_dir(&work).ok()?.flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == format.ext())))
            .ok_or("fichier introuvable après le téléchargement")?;
        let tags = crate::library::read_tags(&src);
        // Coupé en route : refusé, plutôt qu'un morceau qui s'arrête au milieu
        if song.dur > 20 && tags.duration_sec > 0 && tags.duration_sec * 10 < song.dur * 6 {
            let _ = std::fs::remove_dir_all(&work);
            return Err(format!("fichier incomplet ({} s au lieu de {} s)", tags.duration_sec, song.dur));
        }
        let gain = tools.loudness(&src).map(|lufs| (-14.0 - lufs).clamp(-12.0, 9.0));
        let name = song.file_name(format.ext());
        let dest = crate::library::hidden_name(music_dir, format.ext());
        if std::fs::rename(&src, &dest).is_err() && let Err(e) = std::fs::copy(&src, &dest) {
            let _ = std::fs::remove_file(&dest);
            return Err(e.to_string());
        }
        let _ = std::fs::remove_dir_all(&work);
        Ok((LocalTrack {
            id: id.clone(), file_name: name, title: if song.title.is_empty() { tags.title } else { song.title.clone() },
            artist: if song.artist.is_empty() { tags.artist } else { song.artist.clone() },
            album: if !song.album.is_empty() { song.album.clone() } else if !album.is_empty() { album } else { tags.album },
            year: if year > 0 { year } else { tags.year }, duration_sec: if tags.duration_sec > 0 { tags.duration_sec } else { song.dur },
            size_bytes: tags.size_bytes, added_at: now_ms(), bitrate_kbps: tags.bitrate_kbps, thumbnail_url: song.thumb.clone(),
            album_id: song.album_id.clone(), artist_id: song.artist_id.clone(), gain_db: gain, ..Default::default()
        }, dest))
    }
}

/// Lignes d'une sortie de programme, même si un octet n'est pas de l'UTF-8 : la lecture ne s'arrête jamais
/// en route (sinon le programme, plus lu, peut rester bloqué, et son message d'erreur est perdu).
pub fn lossy_lines(r: impl std::io::Read) -> impl Iterator<Item = String> {
    let mut r = std::io::BufReader::new(r);
    std::iter::from_fn(move || {
        let mut buf = Vec::new();
        match r.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => None,
            Ok(_) => Some(String::from_utf8_lossy(&buf).trim_end_matches(['\r', '\n']).to_string()),
        }
    })
}

/// Refus de YouTube pour limite d'âge (et non vérification « robot »).
const DAY_MS: i64 = 86_400_000;

fn read_done(file: &Path) -> std::collections::HashMap<String, Vec<i64>> {
    std::fs::read(file).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
}

/// Échec qui disparaît d'habitude avec la dernière version de yt-dlp.
pub fn looks_outdated(err: &str) -> bool {
    let e = err.to_lowercase();
    ["requested format is not available", "signature", "sig function", "n challenge", "nsig", "unable to extract",
     "older than 90 days", "http error 403", "please report this issue"].iter().any(|p| e.contains(p))
}

/// « Sign in to confirm you're not a bot » : YouTube soupçonne l'adresse de l'ordinateur (trop de téléchargements),
/// pas le titre. Rien à voir avec la limite d'âge (« confirm your age »).
pub fn is_bot_check(err: &str) -> bool {
    let e = err.to_lowercase().replace(['’', '\u{92}'], "'");
    e.contains("not a bot") || (e.contains("sign in to confirm") && !e.contains("your age"))
}

/// yt-dlp n'a pas pu lire les cookies du navigateur (dossier introuvable ou interdit, déchiffrement refusé).
pub fn is_cookie_error(err: &str) -> bool {
    let e = err.to_lowercase();
    !is_bot_check(err) && (e.contains("cookies database") || e.contains("cookie") && (e.contains("decrypt") || e.contains("keyring")
        || e.contains("keychain") || e.contains("permission") || e.contains("not permitted") || e.contains("could not")))
}

pub fn is_age_restricted(err: &str) -> bool {
    let e = err.to_lowercase();
    e.contains("confirm your age") || e.contains("age-restricted") || e.contains("age restricted") || e.contains("inappropriate for some users")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Refus « robot » : le titre attend (pas d'échec), la file s'arrête, un seul essai à l'heure dite,
    /// et un titre réussi lève le blocage. Les cookies illisibles bloquent aussi au lieu de tout faire échouer.
    #[test]
    fn blocage_robot() {
        let d = Downloads::new();
        let song = |id: &str| Song { id: id.into(), title: id.into(), artist: "A".into(), dur: 100, ..Default::default() };
        let have = std::collections::HashSet::new();
        assert_eq!(d.enqueue(vec![song("aaaaaaaaaaa"), song("bbbbbbbbbbb"), song("ccccccccccc")], None, &have), 3);
        let a = d.take_next(2).unwrap();
        let b = d.take_next(2).unwrap();
        assert!(d.take_next(2).is_none(), "2 en parallèle au plus");
        d.finished(&a.id, Err("[youtube] aaaaaaaaaaa: Sign in to confirm you’re not a bot. Use --cookies-from-browser".into()));
        let bl = d.blocked().expect("bloqué");
        assert_eq!(bl.video, "aaaaaaaaaaa");
        assert!(bl.next_try > now_ms() + BLOCK_RETRY_MS - 5_000);
        d.finished(&b.id, Err("[youtube] bbbbbbbbbbb: Sign in to confirm you're not a bot.".into()));
        assert_eq!(d.blocked().unwrap().since, bl.since, "même blocage");
        assert!(d.snapshot().iter().all(|j| j.state == JobState::Waiting), "aucun échec : {:?}", d.snapshot());
        assert!(d.take_next(6).is_none(), "rien avant l'essai");
        // Heure de l'essai : un seul titre part
        d.blocked.lock().unwrap().as_mut().unwrap().next_try = now_ms() - 1;
        let probe = d.take_next(6).expect("essai");
        assert!(d.take_next(6).is_none(), "un seul essai");
        d.finished(&probe.id, Ok(()));
        assert!(d.blocked().is_none(), "levé après une réussite");
        assert!(d.take_next(6).is_some() && d.take_next(6).is_some(), "la file repart");
        // Cookies du navigateur illisibles : sans cookies, le titre repart (pas de blocage)
        let d = Downloads::new();
        *d.cookies_browser.lock().unwrap() = "brave".into();
        d.enqueue(vec![song("ddddddddddd")], None, &have);
        let x = d.take_next(1).unwrap();
        d.finished(&x.id, Err("could not find brave cookies database in \"/Users/moi/Library/Application Support/BraveSoftware/Brave-Browser\"".into()));
        assert!(d.blocked().is_none() && d.snapshot()[0].state == JobState::Waiting);
        assert!(d.cookies_browser.lock().unwrap().is_empty() && d.cookie_error.lock().unwrap().is_some());
        assert!(d.take_next(1).is_some(), "repart sans cookies");
        // Un autre échec reste un échec du titre
        let d = Downloads::new();
        d.enqueue(vec![song("eeeeeeeeeee")], None, &have);
        let x = d.take_next(1).unwrap();
        d.finished(&x.id, Err("Video unavailable".into()));
        assert!(d.blocked().is_none() && matches!(d.snapshot()[0].state, JobState::Failed(_)));
        // Raison donnée au téléphone, et nouvel essai quand il le redemande, mais pas tout de suite
        let id = d.failed()[0].0.clone();
        assert_eq!(d.retry_requested(&[id.clone()], now_ms()), 0);
        assert_eq!(d.retry_requested(&["autre".into()], now_ms() + 11 * 60_000), 0);
        assert_eq!(d.retry_requested(&[id], now_ms() + 11 * 60_000), 1);
        assert!(d.failed().is_empty());
        // « Valider » : unblock relance tout de suite
        let d = Downloads::new();
        d.enqueue(vec![song("fffffffffff")], None, &have);
        let x = d.take_next(1).unwrap();
        d.finished(&x.id, Err("Sign in to confirm you're not a bot".into()));
        assert!(d.take_next(1).is_none());
        d.unblock();
        assert!(d.take_next(1).is_some());
    }

    /// Les outils de l'appli, installés comme au premier lancement s'ils manquent (vrai installeur).
    fn outils() -> Tools {
        let dir = directories::ProjectDirs::from("io.github", "tmzvqs", "MeloDyx").unwrap().data_dir().join("outils");
        let _ = std::fs::create_dir_all(&dir);
        let tools = Tools::new(dir);
        if !tools.ready() { tools.ensure(&|m| println!("{m}")).expect("installation des outils") }
        assert!(tools.ready());
        tools
    }

    /// Mise à jour de yt-dlp comme celle de l'appli (toutes les 6 h) : remplacée, utilisable, ancien fichier unique effacé.
    #[test]
    #[ignore]
    fn mise_a_jour_outils() {
        let tools = outils();
        let stamp = tools.dir.join("yt-dlp.verifie");
        let _ = std::fs::remove_file(&stamp);
        tools.ensure(&|m| println!("{m}")).expect("mise à jour");
        assert!(stamp.exists(), "vérification datée");
        assert!(!cfg!(windows) || !tools.dir.join("yt-dlp.exe").exists(), "ancien yt-dlp.exe effacé");
        let v = tools.version();
        println!("yt-dlp {v}");
        assert!(v.starts_with("20"), "yt-dlp répond");
    }

    /// Ce que fait la synchro vers l'iPhone et le lecteur : Opus → M4A (pochette gardée) et Opus → WAV.
    #[test]
    #[ignore]
    fn conversions_opus() {
        let tools = outils();
        let tmp = std::env::temp_dir().join("melodyx-test-opus");
        let _ = std::fs::remove_dir_all(&tmp);
        let _ = std::fs::create_dir_all(&tmp);
        let d = Downloads::new();
        let song = Song { id: "wU26xVT_vBU".into(), title: "One More Time (Radio Edit)".into(), artist: "Daft Punk".into(), dur: 320, ..Default::default() };
        let t = d.run(&tools, &song, Format::OPUS, &tmp, &tmp.join("travail")).expect("téléchargement Opus");
        let src = tmp.join(&t.file_name);
        assert!(t.file_name.ends_with(".opus"));
        let m4a = tmp.join("sortie.m4a");
        assert!(tools.convert_to_m4a(&src, &m4a), "Opus → M4A");
        let tags = crate::library::read_tags(&m4a);
        println!("M4A {} octets, {} s, « {} »", tags.size_bytes, tags.duration_sec, tags.title);
        assert!(tags.size_bytes > 1_000_000 && (tags.duration_sec - 320).abs() <= 5);
        assert_eq!(tags.title, "One More Time (Radio Edit)", "titre gardé");
        assert_eq!(tags.artist, "Daft Punk", "artiste gardé");
        assert!(crate::library::embedded_cover(&m4a).is_some(), "pochette gardée");
        let wav = tmp.join("ecoute.wav");
        assert!(tools.decode_to_wav(&src, &wav), "Opus → WAV");
        assert!(std::fs::metadata(&wav).unwrap().len() > 10_000_000);
        assert!(tools.loudness(&src).is_some(), "mesure du volume");
        // Lisible par le lecteur de l'appli (rodio) : le WAV décodé s'ouvre
        let f = std::io::BufReader::new(std::fs::File::open(&wav).unwrap());
        assert!(rodio::Decoder::new(f).is_ok(), "WAV lisible par rodio");
    }

    /// Téléchargement réel (MELO_LIVE=1 cargo test telechargement -- --ignored) avec les outils installés par l'appli.
    #[test]
    fn lignes_non_utf8() {
        let data: &[u8] = b"ligne 1\r\nERROR: you\x92re not a bot\nMELODYX:C:\\Musique\\caf\xe9.m4a|2001|\n";
        let l: Vec<String> = lossy_lines(data).collect();
        assert_eq!(l.len(), 3);
        assert_eq!(l[0], "ligne 1");
        assert!(l[1].starts_with("ERROR: you") && l[1].ends_with("re not a bot"));
        assert!(l[2].starts_with("MELODYX:"));
    }

    #[test]
    #[ignore]
    fn telechargement() {
        let tools = outils();
        let tmp = std::env::temp_dir().join("melodyx-test-dl");
        let _ = std::fs::create_dir_all(&tmp);
        let d = Downloads::new();
        let song = Song { id: "wU26xVT_vBU".into(), title: "One More Time (Radio Edit)".into(), artist: "Daft Punk".into(), dur: 320, ..Default::default() };
        let t = d.run(&tools, &song, Format::M4A, &tmp, &tmp.join("travail")).expect("téléchargement");
        println!("FICHIER {} {} octets, année {}, album « {} », gain {:?}", t.file_name, t.size_bytes, t.year, t.album, t.gain_db);
        assert!(t.size_bytes > 4_000_000);
        assert!(crate::library::embedded_cover(&tmp.join(&t.file_name)).is_some(), "pochette intégrée");
    }

    /// Clip soumis à une limite d'âge (MELO_LIVE=1 cargo test limite_d_age -- --ignored) : la version audio
    /// est téléchargée et rangée sous l'identifiant demandé.
    #[test]
    #[ignore]
    fn limite_d_age() {
        assert!(is_age_restricted("ERROR: [youtube] x: Sign in to confirm your age. This video may be inappropriate for some users."));
        assert!(!is_age_restricted("ERROR: [youtube] x: Sign in to confirm you're not a bot"));
        assert!(is_bot_check("[youtube] -6BZCMCpQY0: Sign in to confirm you’re not a bot. This helps protect our community."));
        assert!(!is_bot_check("[youtube] x: Sign in to confirm your age. This video may be inappropriate for some users."));
        let tools = outils();
        let tmp = std::env::temp_dir().join("melodyx-test-age");
        let _ = std::fs::remove_dir_all(&tmp);
        let _ = std::fs::create_dir_all(&tmp);
        let d = Downloads::new();
        let song = Song { id: "6kLq3WMV1nU".into(), title: "Dedication To My Ex (Miss That)".into(), artist: "Lloyd".into(), dur: 236, ..Default::default() };
        let t = d.run(&tools, &song, Format::M4A, &tmp, &tmp.join("travail")).expect("téléchargement par la version audio");
        println!("FICHIER {} ({}) {} octets, {} s", t.file_name, t.id, t.size_bytes, t.duration_sec);
        assert_eq!(t.id, "6kLq3WMV1nU");
        assert!(t.size_bytes > 1_000_000);
    }
}
