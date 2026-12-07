//! Outils de téléchargement, installés une fois dans le dossier de l'appli et tenus à jour :
//! yt-dlp (comme MeloDyx Android), FFmpeg/FFprobe (extraction, pochettes, conversions) et Deno
//! (yt-dlp s'en sert pour exécuter le JavaScript du lecteur de YouTube).

use std::path::{Path, PathBuf};
use std::process::Command;

pub struct Tools {
    pub dir: PathBuf,
}

const UA: &str = "MeloDyx";

fn exe(name: &str) -> String {
    if cfg!(windows) { format!("{name}.exe") } else { name.to_string() }
}

fn platform() -> (&'static str, &'static str, &'static str) {
    // (yt-dlp, ffmpeg-static, deno)
    if cfg!(target_os = "macos") {
        if cfg!(target_arch = "aarch64") { ("yt-dlp_macos", "darwin-arm64", "aarch64-apple-darwin") } else { ("yt-dlp_macos", "darwin-x64", "x86_64-apple-darwin") }
    } else if cfg!(windows) {
        ("yt-dlp.exe", "win32-x64", "x86_64-pc-windows-msvc")
    } else if cfg!(target_arch = "aarch64") {
        ("yt-dlp_linux_aarch64", "linux-arm64", "aarch64-unknown-linux-gnu")
    } else {
        ("yt-dlp_linux", "linux-x64", "x86_64-unknown-linux-gnu")
    }
}

impl Tools {
    pub fn new(dir: PathBuf) -> Tools {
        let _ = std::fs::create_dir_all(&dir);
        Tools { dir }
    }

    pub fn ytdlp(&self) -> PathBuf { self.dir.join(exe("yt-dlp")) }
    pub fn ffmpeg(&self) -> PathBuf { self.dir.join(exe("ffmpeg")) }
    pub fn ffprobe(&self) -> PathBuf { self.dir.join(exe("ffprobe")) }
    pub fn deno(&self) -> PathBuf { self.dir.join(exe("deno")) }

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
        let stamp = self.dir.join("yt-dlp.verifie");
        let fresh = std::fs::metadata(&stamp).and_then(|m| m.modified()).ok()
            .and_then(|t| t.elapsed().ok()).is_some_and(|e| e.as_secs() < 86_400);
        if !self.ytdlp().exists() || !fresh {
            progress("Mise à jour de yt-dlp…".into());
            let tmp = self.dir.join(exe("yt-dlp.nouveau"));
            if download(&format!("https://github.com/yt-dlp/yt-dlp/releases/latest/download/{ytdlp}"), &tmp).is_ok() {
                std::fs::rename(&tmp, self.ytdlp())?;
                let _ = std::fs::write(&stamp, b"");
            } else if !self.ytdlp().exists() {
                anyhow::bail!("yt-dlp n'a pas pu être téléchargé");
            }
        }
        #[cfg(target_os = "macos")]
        for p in [self.ytdlp(), self.ffmpeg(), self.ffprobe(), self.deno()] {
            // Fichiers téléchargés par l'appli elle-même : pas de quarantaine à lever, mais par sécurité
            let _ = Command::new("xattr").args(["-d", "com.apple.quarantine"]).arg(&p).output();
        }
        Ok(())
    }

    pub fn version(&self) -> String {
        Command::new(self.ytdlp()).arg("--version").output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
    }

    /// Convertit un fichier (pour l'iPhone, qui ne lit pas l'Opus) : AAC 192 kbit/s, infos et pochette gardées.
    pub fn convert_to_m4a(&self, src: &Path, dest: &Path) -> bool {
        Command::new(self.ffmpeg()).args(["-v", "error", "-y", "-i"]).arg(src)
            .args(["-map", "0:a", "-map", "0:v?", "-c:a", "aac", "-b:a", "192k", "-c:v", "copy", "-disposition:v", "attached_pic", "-movflags", "+faststart"])
            .arg(dest).status().is_ok_and(|s| s.success())
    }

    /// Décode en WAV (lecture des formats que le lecteur ne sait pas ouvrir, comme l'Opus).
    pub fn decode_to_wav(&self, src: &Path, dest: &Path) -> bool {
        Command::new(self.ffmpeg()).args(["-v", "error", "-y", "-i"]).arg(src).args(["-vn", "-ac", "2", "-ar", "48000", "-f", "wav"]).arg(dest)
            .status().is_ok_and(|s| s.success())
    }

    /// Volume intégré (EBU R128, en LUFS) d'un fichier.
    pub fn loudness(&self, src: &Path) -> Option<f64> {
        let out = Command::new(self.ffmpeg()).args(["-hide_banner", "-nostats", "-i"]).arg(src)
            .args(["-af", "ebur128=framelog=quiet", "-f", "null", "-"]).output().ok()?;
        let text = String::from_utf8_lossy(&out.stderr);
        let i = text.rfind("I:")?;
        text[i + 2..].split_whitespace().next()?.parse().ok()
    }
}

pub fn download(url: &str, dest: &Path) -> anyhow::Result<()> {
    let mut res = ureq::get(url).header("User-Agent", UA).call()?;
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

fn unzip_one(zip: &Path, name: &str, dest: &Path) -> anyhow::Result<()> {
    let mut a = zip::ZipArchive::new(std::fs::File::open(zip)?)?;
    let mut f = a.by_name(name)?;
    let mut out = std::fs::File::create(dest)?;
    std::io::copy(&mut f, &mut out)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dest, std::fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}
