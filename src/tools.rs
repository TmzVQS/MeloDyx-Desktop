//! Outils de téléchargement, installés une fois dans le dossier de l'appli et tenus à jour :
//! yt-dlp (comme MeloDyx Android), FFmpeg/FFprobe (extraction, pochettes, conversions) et Deno
//! (yt-dlp s'en sert pour exécuter le JavaScript du lecteur de YouTube).

use std::path::{Path, PathBuf};
use std::process::Command;

pub struct Tools {
    pub dir: PathBuf,
}

const UA: &str = "MeloDyx";

/// Commande pour un outil (sous Windows : sans fenêtre de console qui s'ouvre à chaque appel).
pub fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(program);
    #[cfg(windows)]
    { use std::os::windows::process::CommandExt; c.creation_flags(0x08000000); }
    c
}

fn exe(name: &str) -> String {
    if cfg!(windows) { format!("{name}.exe") } else { name.to_string() }
}

fn platform() -> (&'static str, &'static str, &'static str) {
    // (yt-dlp, ffmpeg-static, deno)
    if cfg!(target_os = "macos") {
        if cfg!(target_arch = "aarch64") { ("yt-dlp_macos", "darwin-arm64", "aarch64-apple-darwin") } else { ("yt-dlp_macos", "darwin-x64", "x86_64-apple-darwin") }
    } else if cfg!(windows) {
        // Version « dossier » : pas d'extraction temporaire à chaque lancement (plus rapide, moins de blocages
        // par les antivirus, et fonctionne aussi sous Wine/CrossOver)
        ("yt-dlp_win.zip", "win32-x64", "x86_64-pc-windows-msvc")
    } else if cfg!(target_arch = "aarch64") {
        ("yt-dlp_linux_aarch64", "linux-arm64", "aarch64-unknown-linux-gnu")
    } else {
        ("yt-dlp_linux", "linux-x64", "x86_64-unknown-linux-gnu")
    }
}

/// Version de bgutil-ytdlp-pot-provider (greffon et script doivent aller ensemble).
pub const POT_VERSION: &str = "2.0.2";
const POT_PLUGIN_ZIP: &str = "bgutil-ytdlp-pot-provider.zip";

impl Tools {
    pub fn new(dir: PathBuf) -> Tools {
        let _ = std::fs::create_dir_all(&dir);
        Tools { dir }
    }

    pub fn ytdlp(&self) -> PathBuf {
        if cfg!(windows) { return self.dir.join("yt-dlp").join("yt-dlp.exe") }
        // Version « dossier » ; à défaut, l'ancien fichier unique (avant 1.0.44)
        self.ytdlp_folders().pop().unwrap_or_else(|| self.dir.join("yt-dlp"))
    }
    /// Mac et Linux : yt-dlp en dossier, un par mise à jour. Le fichier unique se redécompressait à chaque lancement
    /// (3,7 s contre 0,24 s sur un Mac mini), avant même de contacter YouTube.
    fn ytdlp_root(&self) -> PathBuf { self.dir.join("yt-dlp-dossier") }
    /// Programmes installés, du plus ancien au plus récent (les dossiers portent leur date d'installation).
    fn ytdlp_folders(&self) -> Vec<PathBuf> {
        let name = platform().0;
        let mut v: Vec<PathBuf> = std::fs::read_dir(self.ytdlp_root()).into_iter().flatten().flatten().map(|e| e.path())
            .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().chars().all(|c| c.is_ascii_digit())))
            .map(|p| p.join(name)).filter(|p| p.exists()).collect();
        v.sort();
        v
    }
    pub fn ffmpeg(&self) -> PathBuf { self.dir.join(exe("ffmpeg")) }
    pub fn ffprobe(&self) -> PathBuf { self.dir.join(exe("ffprobe")) }
    pub fn deno(&self) -> PathBuf { self.dir.join(exe("deno")) }

    /// Générateur de « preuve anti-robot » (PO token) pour yt-dlp : le même travail que le navigateur (BotGuard de
    /// YouTube), fait par Deno. Module bgutil-ytdlp-pot-provider : greffon yt-dlp + script.
    pub fn pot_server(&self) -> PathBuf { self.dir.join(format!("bgutil-{POT_VERSION}")).join("server") }
    pub fn pot_plugins(&self) -> PathBuf { self.dir.join("greffons") }
    fn pot_ready_mark(&self) -> PathBuf { self.dir.join(format!("bgutil-{POT_VERSION}.pret")) }
    pub fn pot_ready(&self) -> bool {
        self.pot_ready_mark().exists() && self.pot_plugins().join(POT_PLUGIN_ZIP).exists() && pot_modules_ok(&self.pot_server())
    }

    /// Arguments yt-dlp qui branchent le générateur (rien s'il n'est pas installé : yt-dlp marche comme avant).
    pub fn pot_args(&self) -> Vec<std::ffi::OsString> {
        if !self.pot_ready() { return vec![] }
        let mut home = std::ffi::OsString::from("youtubepot-bgutilscript:server_home=");
        home.push(self.pot_server().as_os_str());
        // Clients « web » en plus de ceux par défaut (télé, Vision Pro) : ce sont eux qui présentent la preuve, comme le
        // navigateur ; quand YouTube refuse l'adresse aux clients par défaut, ils passent encore
        vec!["--plugin-dirs".into(), self.pot_plugins().into_os_string(), "--extractor-args".into(), home,
             "--extractor-args".into(), "youtube:player_client=default,web_music,mweb,web_safari".into()]
    }

    /// Installe le générateur une fois (version fixée) : greffon dans « greffons », script dans « bgutil-x.y.z »,
    /// puis ses modules par `deno install` (sans scripts d'installation : « canvas » n'est pas utilisé).
    pub fn ensure_pot(&self, progress: &dyn Fn(String)) -> anyhow::Result<()> {
        if self.pot_ready() { return Ok(()) }
        anyhow::ensure!(self.deno().exists(), "Deno manquant");
        progress("Installation de la vérification anti-robot…".into());
        let plugins = self.pot_plugins();
        std::fs::create_dir_all(&plugins)?;
        let plugin = plugins.join(POT_PLUGIN_ZIP);
        if !plugin.exists() {
            download(&format!("https://github.com/Brainicism/bgutil-ytdlp-pot-provider/releases/download/{POT_VERSION}/{POT_PLUGIN_ZIP}"), &plugin)?;
        }
        let root = self.dir.join(format!("bgutil-{POT_VERSION}"));
        if !self.pot_server().join("src").join("generate_once.ts").exists() {
            let zip = self.dir.join("bgutil-source.zip");
            let tmp = self.dir.join("bgutil-extraction");
            let _ = std::fs::remove_dir_all(&tmp);
            download(&format!("https://github.com/Brainicism/bgutil-ytdlp-pot-provider/archive/refs/tags/{POT_VERSION}.zip"), &zip)?;
            let r = unzip_all(&zip, &tmp);
            let _ = std::fs::remove_file(&zip);
            r?;
            // L'archive contient un seul dossier « bgutil-ytdlp-pot-provider-x.y.z »
            let inner = std::fs::read_dir(&tmp)?.flatten().map(|e| e.path()).find(|p| p.join("server").is_dir())
                .ok_or_else(|| anyhow::anyhow!("archive bgutil inattendue"))?;
            let _ = std::fs::remove_dir_all(&root);
            std::fs::rename(&inner, &root)?;
            let _ = std::fs::remove_dir_all(&tmp);
        }
        // Pas de scripts d'installation : « canvas » (dessin, inutile ici) voudrait se compiler et ferait tout échouer
        let _ = std::fs::write(self.pot_server().join("deno.json"), b"{}\n");
        let log = self.dir.join("bgutil-installation.log");
        let _ = std::fs::write(&log, b"");
        let mut last = String::new();
        for frozen in [true, false] {
            let mut cmd = command(self.deno());
            cmd.arg("install");
            if frozen { cmd.arg("--frozen"); }
            match run_logged(cmd.current_dir(self.pot_server()).env("DENO_NO_PROMPT", "1").env("DENO_NO_UPDATE_CHECK", "1"), &log, 600) {
                Ok(()) if pot_modules_ok(&self.pot_server()) => {
                    std::fs::write(self.pot_ready_mark(), b"")?;
                    return Ok(())
                }
                Ok(()) => last = "modules incomplets".into(),
                Err(e) => last = e.to_string(),
            }
        }
        anyhow::bail!("deno install : {last} (détails : {})", log.display())
    }

    pub fn ready(&self) -> bool {
        self.ytdlp().exists() && self.ffmpeg().exists() && self.ffprobe().exists() && self.deno().exists()
    }

    /// Installe ce qui manque, et met yt-dlp à jour une fois par jour (YouTube change souvent).
    pub fn ensure(&self, progress: &dyn Fn(String)) -> anyhow::Result<()> {
        let (ytdlp, ff, deno) = platform();
        if !self.ffmpeg().exists() {
            progress("Installation de FFmpeg…".into());
            download(&format!("https://github.com/eugeneware/ffmpeg-static/releases/latest/download/ffmpeg-{ff}"), &self.ffmpeg())?;
        }
        if !self.ffprobe().exists() {
            progress("Installation de FFprobe…".into());
            download(&format!("https://github.com/eugeneware/ffmpeg-static/releases/latest/download/ffprobe-{ff}"), &self.ffprobe())?;
        }
        if !self.deno().exists() {
            progress("Installation de Deno…".into());
            let zip = self.dir.join("deno.zip");
            download(&format!("https://github.com/denoland/deno/releases/latest/download/deno-{deno}.zip"), &zip)?;
            unzip_one(&zip, &exe("deno"), &self.deno())?;
            let _ = std::fs::remove_file(zip);
        }
        // Sans lui, YouTube peut demander « confirme que tu n'es pas un robot » : utile mais pas indispensable,
        // un échec n'empêche pas les téléchargements (nouvel essai au prochain passage)
        if let Err(e) = self.ensure_pot(progress) { eprintln!("Vérification anti-robot non installée : {e}") }
        let stamp = self.dir.join("yt-dlp.verifie");
        let fresh = std::fs::metadata(&stamp).and_then(|m| m.modified()).ok()
            .and_then(|t| t.elapsed().ok()).is_some_and(|e| e.as_secs() < 86_400);
        if !self.ytdlp().exists() || !fresh || (!cfg!(windows) && self.ytdlp_folders().is_empty()) {
            progress("Mise à jour de yt-dlp…".into());
            if cfg!(windows) {
                self.update_ytdlp_folder(ytdlp)?;
                let _ = std::fs::write(&stamp, b"");
                // Ancienne version en un seul fichier (avant 1.0.10) : plus utilisée
                let _ = std::fs::remove_file(self.dir.join("yt-dlp.exe"));
                return Ok(());
            }
            match self.update_ytdlp_dated(ytdlp) {
                Ok(()) => { let _ = std::fs::write(&stamp, b""); }
                Err(e) if !self.ytdlp().exists() => return Err(e.context("yt-dlp n'a pas pu être installé")),
                Err(e) => eprintln!("yt-dlp non mis à jour : {e}"), // la version en place reste utilisable
            }
        }
        #[cfg(target_os = "macos")]
        for p in [self.ytdlp(), self.ffmpeg(), self.ffprobe(), self.deno()] {
            // Fichiers téléchargés par l'appli elle-même : pas de quarantaine à lever, mais par sécurité
            let _ = Command::new("xattr").args(["-d", "com.apple.quarantine"]).arg(&p).output();
        }
        Ok(())
    }

    /// Windows : yt-dlp en dossier (yt-dlp.exe + _internal), extrait à côté puis mis à la place d'un coup.
    /// Mise à jour forcée de yt-dlp après un échec typique d'une version dépassée. Une seule à la fois, et pas
    /// plus d'une par quart d'heure : les téléchargements en échec en même temps réessaient avec la nouvelle.
    pub fn refresh_ytdlp(&self) -> bool {
        static LAST: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if last.is_some_and(|t| t.elapsed().as_secs() < 900) { return true }
        let _ = std::fs::remove_file(self.dir.join("yt-dlp.verifie"));
        let ok = self.ensure(&|_| {}).is_ok();
        *last = Some(std::time::Instant::now());
        ok
    }

    /// Mac et Linux : dernière version extraite à côté, vérifiée (empreinte, puis un lancement), et seulement ensuite
    /// mise en service. La précédente reste sur le disque : un téléchargement en cours s'en sert encore.
    fn update_ytdlp_dated(&self, name: &str) -> anyhow::Result<()> {
        use sha2::Digest;
        let base = "https://github.com/yt-dlp/yt-dlp/releases/latest/download";
        let sums = AGENT.get(format!("{base}/SHA2-256SUMS")).header("User-Agent", UA).call()?.body_mut().read_to_string()?;
        let root = self.ytdlp_root();
        // Déjà la dernière version : rien à télécharger
        if self.ytdlp_folders().last().and_then(|p| std::fs::read_to_string(p.with_file_name("SHA2-256SUMS")).ok()).is_some_and(|s| s == sums) { return Ok(()) }
        let asset = format!("{name}.zip");
        let wanted = sums.lines().find_map(|l| { let mut w = l.split_whitespace(); let h = w.next()?; (w.next()? == asset).then(|| h.to_lowercase()) })
            .ok_or_else(|| anyhow::anyhow!("{asset} absent de la dernière version"))?;
        std::fs::create_dir_all(&root)?;
        let (zip, fresh) = (root.join("archive.zip"), root.join("extraction"));
        let _ = std::fs::remove_dir_all(&fresh);
        let r = (|| -> anyhow::Result<()> {
            download(&format!("{base}/{asset}"), &zip)?;
            anyhow::ensure!(hex::encode(sha2::Sha256::digest(std::fs::read(&zip)?)) == wanted, "archive abîmée");
            // `extract` garde les droits d'exécution et les liens symboliques
            zip::ZipArchive::new(std::fs::File::open(&zip)?)?.extract(&fresh)?;
            // Premier lancement ici : macOS vérifie le programme (plusieurs secondes), autant ne pas le faire subir à l'écoute
            let out = command(fresh.join(name)).arg("--version").output()?;
            anyhow::ensure!(out.status.success() && out.stdout.starts_with(b"20"), "yt-dlp ne démarre pas");
            std::fs::write(fresh.join("SHA2-256SUMS"), &sums)?;
            std::fs::rename(&fresh, root.join(crate::model::now_ms().to_string()))?;
            Ok(())
        })();
        let _ = std::fs::remove_file(&zip);
        let _ = std::fs::remove_dir_all(&fresh);
        r?;
        let mut all = self.ytdlp_folders();
        all.truncate(all.len().saturating_sub(2));
        for p in all { if let Some(d) = p.parent() { let _ = std::fs::remove_dir_all(d); } }
        let _ = std::fs::remove_file(self.dir.join("yt-dlp"));
        Ok(())
    }

    fn update_ytdlp_folder(&self, asset: &str) -> anyhow::Result<()> {
        let zip = self.dir.join("yt-dlp.zip");
        let fresh = self.dir.join("yt-dlp.nouveau");
        let target = self.dir.join("yt-dlp");
        let old = self.dir.join("yt-dlp.ancien");
        let _ = std::fs::remove_dir_all(&fresh);
        let _ = std::fs::remove_dir_all(&old);
        let got = download(&format!("https://github.com/yt-dlp/yt-dlp/releases/latest/download/{asset}"), &zip)
            .and_then(|_| unzip_all(&zip, &fresh));
        let _ = std::fs::remove_file(&zip);
        if let Err(e) = got {
            let _ = std::fs::remove_dir_all(&fresh);
            if self.ytdlp().exists() { return Ok(()) } // l'ancienne version reste utilisable
            return Err(e.context("yt-dlp n'a pas pu être téléchargé"));
        }
        if !fresh.join("yt-dlp.exe").exists() { let _ = std::fs::remove_dir_all(&fresh); anyhow::bail!("yt-dlp : archive incomplète") }
        // En cours d'utilisation, l'ancien dossier ne peut pas être déplacé : nouvel essai plus tard
        if target.exists() && std::fs::rename(&target, &old).is_err() { let _ = std::fs::remove_dir_all(&fresh); return Ok(()) }
        if let Err(e) = std::fs::rename(&fresh, &target) {
            let _ = std::fs::rename(&old, &target);
            let _ = std::fs::remove_dir_all(&fresh);
            if self.ytdlp().exists() { return Ok(()) }
            return Err(anyhow::anyhow!("yt-dlp n'a pas pu être installé : {e}"));
        }
        let _ = std::fs::remove_dir_all(&old);
        Ok(())
    }

    pub fn version(&self) -> String {
        command(self.ytdlp()).arg("--version").output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
    }

    /// Convertit un fichier (pour l'iPhone, qui ne lit pas l'Opus) : AAC 192 kbit/s, infos et pochette gardées.
    pub fn convert_to_m4a(&self, src: &Path, dest: &Path) -> bool {
        // Fichier provisoire propre à cet appel : deux demandes du même morceau ne se mélangent pas, et une
        // conversion interrompue ne laisse jamais un M4A tronqué qui passerait pour prêt
        let tmp = dest.with_extension(format!("{}.part", crate::model::new_id()));
        let ok = command(self.ffmpeg()).args(["-v", "error", "-y", "-i"]).arg(src)
            // Les tags d'un Opus sont rangés sur le flux audio : on les recopie dans le M4A (sinon titre et artiste perdus)
            .args(["-map", "0:a", "-map", "0:v?", "-map_metadata", "0", "-map_metadata", "0:s:a:0", "-c:a", "aac", "-b:a", "192k", "-c:v", "copy", "-disposition:v", "attached_pic", "-movflags", "+faststart", "-f", "ipod"])
            .arg(&tmp).status().is_ok_and(|s| s.success()) && std::fs::rename(&tmp, dest).is_ok();
        if !ok { let _ = std::fs::remove_file(&tmp); }
        ok
    }

    /// Décode en WAV (lecture des formats que le lecteur ne sait pas ouvrir, comme l'Opus).
    pub fn decode_to_wav(&self, src: &Path, dest: &Path) -> bool {
        // Dans un fichier provisoire : un WAV à moitié écrit ne doit jamais passer pour prêt
        let tmp = dest.with_extension("part");
        let ok = command(self.ffmpeg()).args(["-v", "error", "-y", "-i"]).arg(src).args(["-vn", "-ac", "2", "-ar", "48000", "-f", "wav"]).arg(&tmp)
            .status().is_ok_and(|s| s.success()) && std::fs::rename(&tmp, dest).is_ok();
        if !ok { let _ = std::fs::remove_file(&tmp); }
        ok
    }

    /// Volume intégré (EBU R128, en LUFS) d'un fichier.
    pub fn loudness(&self, src: &Path) -> Option<f64> {
        let out = command(self.ffmpeg()).args(["-hide_banner", "-nostats", "-i"]).arg(src)
            .args(["-af", "ebur128=framelog=quiet", "-f", "null", "-"]).output().ok()?;
        let text = String::from_utf8_lossy(&out.stderr);
        let i = text.rfind("I:")?;
        text[i + 2..].split_whitespace().next()?.parse().ok()
    }
}

/// Avec des délais : sans eux, une connexion perdue en route bloquait les téléchargements jusqu'au redémarrage.
pub static AGENT: std::sync::LazyLock<ureq::Agent> = std::sync::LazyLock::new(|| {
    let s = std::time::Duration::from_secs;
    ureq::Agent::config_builder().timeout_connect(Some(s(15))).timeout_recv_response(Some(s(60))).timeout_recv_body(Some(s(30 * 60))).build().into()
});

pub fn download(url: &str, dest: &Path) -> anyhow::Result<()> {
    let mut res = AGENT.get(url).header("User-Agent", UA).call()?;
    let mut reader = res.body_mut().with_config().limit(1 << 31).reader();
    let tmp = dest.with_extension("part");
    {
        let mut f = std::fs::File::create(&tmp)?;
        std::io::copy(&mut reader, &mut f)?;
    }
    std::fs::rename(&tmp, dest)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dest, std::fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

/// Les modules dont le script a besoin sont là (pas seulement le cache .deno d'une installation interrompue).
fn pot_modules_ok(server: &Path) -> bool {
    ["bgutils-js", "jsdom", "youtubei.js", "commander"].iter().all(|m| server.join("node_modules").join(m).exists())
}

/// Lance la commande, sortie ajoutée au journal, arrêtée au bout de `secs` secondes.
fn run_logged(cmd: &mut Command, log: &Path, secs: u64) -> anyhow::Result<()> {
    use std::io::Write;
    let f = std::fs::OpenOptions::new().create(true).append(true).open(log)?;
    let _ = writeln!(&f, "$ {cmd:?}");
    let mut child = cmd.stdin(std::process::Stdio::null()).stdout(f.try_clone()?).stderr(f.try_clone()?).spawn()?;
    let start = std::time::Instant::now();
    loop {
        if let Some(st) = child.try_wait()? {
            let _ = writeln!(&f, "→ {st}");
            anyhow::ensure!(st.success(), "code {st}");
            return Ok(())
        }
        if start.elapsed().as_secs() > secs {
            let _ = child.kill();
            let _ = child.wait();
            let _ = writeln!(&f, "→ arrêté (trop long)");
            anyhow::bail!("trop long");
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
}

/// Extrait toute l'archive dans `dest` (chemins hors du dossier refusés).
fn unzip_all(zip: &Path, dest: &Path) -> anyhow::Result<()> {
    let mut a = zip::ZipArchive::new(std::fs::File::open(zip)?)?;
    std::fs::create_dir_all(dest)?;
    for i in 0..a.len() {
        let mut f = a.by_index(i)?;
        let Some(rel) = f.enclosed_name() else { continue };
        let out = dest.join(rel);
        if f.is_dir() { std::fs::create_dir_all(&out)?; continue }
        if let Some(parent) = out.parent() { std::fs::create_dir_all(parent)?; }
        let mut w = std::fs::File::create(&out)?;
        std::io::copy(&mut f, &mut w)?;
    }
    Ok(())
}

fn unzip_one(zip: &Path, name: &str, dest: &Path) -> anyhow::Result<()> {
    let mut a = zip::ZipArchive::new(std::fs::File::open(zip)?)?;
    let mut f = a.by_name(name)?;
    // Dans un fichier provisoire : une extraction interrompue ne laisse pas un outil abîmé qui passerait pour installé
    let tmp = dest.with_extension("part");
    {
        let mut out = std::fs::File::create(&tmp)?;
        std::io::copy(&mut f, &mut out)?;
    }
    std::fs::rename(&tmp, dest)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dest, std::fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// yt-dlp en dossier : installé, utilisé à la place de l'ancien fichier unique, pas retéléchargé s'il est à jour,
    /// et une version précédente gardée (cargo test --lib ytdlp_en_dossier -- --ignored --nocapture).
    #[test]
    #[ignore]
    fn ytdlp_en_dossier() {
        let d = tempfile::tempdir().unwrap();
        let t = Tools::new(d.path().to_path_buf());
        std::fs::write(d.path().join("yt-dlp"), b"ancien").unwrap();
        assert_eq!(t.ytdlp(), d.path().join("yt-dlp"), "ancien fichier utilisable en attendant");
        t.update_ytdlp_dated(platform().0).unwrap();
        let first = t.ytdlp();
        assert!(first.starts_with(t.ytdlp_root()) && !d.path().join("yt-dlp").exists());
        let s = std::time::Instant::now();
        assert!(t.version().starts_with("20"));
        println!("lancement : {:?}", s.elapsed());
        t.update_ytdlp_dated(platform().0).unwrap();
        assert_eq!(t.ytdlp(), first, "déjà à jour");
        for _ in 0..2 {
            std::fs::write(t.ytdlp().with_file_name("SHA2-256SUMS"), b"vieux").unwrap();
            t.update_ytdlp_dated(platform().0).unwrap();
        }
        assert_eq!(t.ytdlp_folders().len(), 2);
        assert!(!first.exists() && t.version().starts_with("20"));
    }
}
