//! Mise à jour de l'appli elle-même (Mac, Windows, Linux) depuis les versions publiées sur GitHub.
//!
//! Vérifiée au démarrage puis toutes les 6 heures. Quand une version plus récente a son fichier pour ce système,
//! un bandeau la propose ; « Mettre à jour » télécharge le fichier, ferme l'appli, remplace l'ancienne version
//! au même endroit et relance la nouvelle. Réglages, bibliothèque et musique ne bougent pas (ils sont ailleurs).
#[cfg(unix)]
use std::path::Path;
use std::path::PathBuf;

pub const DEPOT: &str = "TmzVQS/MeloDyx-Desktop";

#[derive(Clone, Debug)]
pub struct Offre {
    pub version: String,
    pub notes: String,
    pub url: String,
}

#[derive(Clone, Debug, Default)]
pub enum Etat {
    #[default]
    Rien,
    Dispo(Offre),
    EnCours(String),
    Erreur(String),
}

/// Fichier publié pour ce système.
fn fichier() -> &'static str {
    if cfg!(target_os = "macos") { "MeloDyx-Mac.zip" } else if cfg!(windows) { "MeloDyx.exe" } else { "MeloDyx-x86_64.AppImage" }
}

/// « 1.0.20 » → (1, 0, 20).
pub fn version(v: &str) -> (u64, u64, u64) {
    let mut p = v.trim().trim_start_matches('v').split('.').map(|x| x.chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().unwrap_or(0));
    (p.next().unwrap_or(0), p.next().unwrap_or(0), p.next().unwrap_or(0))
}

/// Ce qui sera remplacé : le paquet .app (Mac), l'AppImage (Linux) ou le .exe (Windows).
/// None quand l'appli ne tourne pas depuis une version installée (compilée à la main, par exemple).
pub fn emplacement() -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        let exe = std::env::current_exe().ok()?;
        let app = exe.parent()?.parent()?.parent()?.to_path_buf();
        (app.extension().is_some_and(|e| e == "app")).then_some(app)
    } else if cfg!(windows) {
        std::env::current_exe().ok()
    } else {
        std::env::var_os("APPIMAGE").map(PathBuf::from).filter(|p| p.is_file())
    }
}

/// Dernière version publiée, si elle est plus récente que celle-ci et que son fichier pour ce système est en ligne.
pub fn verifier() -> anyhow::Result<Option<Offre>> {
    if emplacement().is_none() { return Ok(None) }
    let mut res = crate::tools::AGENT.get(&format!("https://api.github.com/repos/{DEPOT}/releases/latest"))
        .header("User-Agent", "MeloDyx").header("Accept", "application/vnd.github+json").call()?;
    let v: serde_json::Value = serde_json::from_reader(res.body_mut().as_reader())?;
    let tag = v["tag_name"].as_str().unwrap_or_default();
    if version(tag) <= version(env!("CARGO_PKG_VERSION")) { return Ok(None) }
    let url = v["assets"].as_array().into_iter().flatten()
        .find(|a| a["name"].as_str() == Some(fichier()))
        .and_then(|a| a["browser_download_url"].as_str()).map(String::from);
    Ok(url.map(|url| Offre { version: tag.trim_start_matches('v').to_string(), notes: v["body"].as_str().unwrap_or_default().trim().to_string(), url }))
}

/// Télécharge la nouvelle version et prépare son remplacement, fait une fois l'appli fermée.
/// Au retour, il ne reste qu'à fermer l'appli : la nouvelle se lance toute seule.
pub fn installer(o: &Offre, etape: &dyn Fn(String)) -> anyhow::Result<()> {
    let cible = emplacement().ok_or_else(|| anyhow::anyhow!("version non installée : mise à jour impossible ici"))?;
    installer_vers(o, &cible, std::process::id(), etape)
}

/// Remplace `cible` par la version `o` dès que le processus `pid` est fermé, puis la lance.
pub fn installer_vers(o: &Offre, cible: &std::path::Path, pid: u32, etape: &dyn Fn(String)) -> anyhow::Result<()> {
    let cible = cible.to_path_buf();
    let dossier = std::env::temp_dir().join(format!("melodyx-maj-{}", o.version));
    let _ = std::fs::remove_dir_all(&dossier);
    std::fs::create_dir_all(&dossier)?;
    etape(format!("Téléchargement de MéloDyx {}…", o.version));
    let recu = dossier.join(fichier());
    crate::tools::download(&o.url, &recu)?;
    etape("Installation…".into());
    #[cfg(target_os = "macos")]
    {
        let ok = std::process::Command::new("/usr/bin/ditto").args(["-x", "-k"]).arg(&recu).arg(&dossier).status()?.success();
        anyhow::ensure!(ok, "archive illisible");
        let nouvelle = std::fs::read_dir(&dossier)?.flatten().map(|e| e.path())
            .find(|p| p.extension().is_some_and(|e| e == "app") && p.join("Contents/Info.plist").is_file())
            .ok_or_else(|| anyhow::anyhow!("aucune appli dans l'archive"))?;
        // Après la fermeture : l'ancienne version est mise de côté, la nouvelle prend sa place, puis s'ouvre
        let script = format!(
            "while kill -0 {pid} 2>/dev/null; do sleep 0.3; done; rm -rf {a}; mv {c} {a} && mv {n} {c} && rm -rf {a} || mv {a} {c}; xattr -dr com.apple.quarantine {c} 2>/dev/null; open {c}; rm -rf {d}",
            a = sh(&cible.with_extension("app-ancienne")), c = sh(&cible), n = sh(&nouvelle), d = sh(&dossier));
        detacher("/bin/sh", &["-c", &script])?;
    }
    #[cfg(target_os = "linux")]
    {
        let script = format!(
            "while kill -0 {pid} 2>/dev/null; do sleep 0.3; done; mv -f {n} {c} && chmod +x {c}; nohup {c} >/dev/null 2>&1 & rm -rf {d}",
            n = sh(&recu), c = sh(&cible), d = sh(&dossier));
        detacher("/bin/sh", &["-c", &script])?;
    }
    #[cfg(windows)]
    {
        // Windows permet de renommer un programme en cours : l'ancien est mis de côté (effacé au prochain
        // démarrage), le nouveau prend sa place et se lance une fois celui-ci fermé
        let ancienne = cible.with_extension("exe.ancienne");
        let _ = std::fs::remove_file(&ancienne);
        std::fs::rename(&cible, &ancienne)?;
        if let Err(e) = std::fs::copy(&recu, &cible) { let _ = std::fs::rename(&ancienne, &cible); return Err(e.into()) }
        let script = format!(
            "$p = Get-Process -Id {pid} -ErrorAction SilentlyContinue; if ($p) {{ $p.WaitForExit() }}; Start-Process -FilePath '{c}'; Remove-Item -Recurse -Force '{d}'",
            c = cible.display().to_string().replace('\'', "''"), d = dossier.display().to_string().replace('\'', "''"));
        detacher("powershell", &["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script])?;
    }
    Ok(())
}

/// Ménage après une mise à jour Windows : l'ancien programme mis de côté.
pub fn menage() {
    #[cfg(windows)]
    if let Some(c) = emplacement() { let _ = std::fs::remove_file(c.with_extension("exe.ancienne")); }
}

#[cfg(unix)]
fn sh(p: &Path) -> String { format!("'{}'", p.display().to_string().replace('\'', "'\\''")) }

fn detacher(prog: &str, args: &[&str]) -> anyhow::Result<()> {
    let mut c = std::process::Command::new(prog);
    c.args(args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000 | 0x0000_0008); // sans fenêtre, détaché
    }
    c.spawn()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn versions() {
        assert!(version("v1.0.20") > version("1.0.19"));
        assert!(version("1.1.0") > version("1.0.99"));
        assert_eq!(version("v2.3.4"), (2, 3, 4));
        assert!(version("1.0.20") <= version("1.0.20"));
    }
}
