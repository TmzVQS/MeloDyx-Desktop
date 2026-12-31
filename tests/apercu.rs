//! Rendu hors écran de la fenêtre (cargo test --test apercu -- --ignored) : images dans le dossier MELO_APERCU
//! (par défaut le dossier temporaire). Données fictives : HOME pointe vers un dossier temporaire où quelques
//! morceaux inventés sont créés avec FFmpeg (s'il est installé).
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use std::path::Path;

fn morceaux(dir: &Path) {
    let _ = std::fs::create_dir_all(dir);
    let albums = [("Lueurs", "Nova Kamil", "2023", "0x3d5afe"), ("Marée basse", "Les Pas Perdus", "2021", "0x26a69a"),
                  ("Néons", "Iris Vale", "2024", "0xef6c00"), ("Hiver doux", "Sami Roux", "2019", "0x8e24aa")];
    let titres = ["Premier jour", "Ville lente", "Rivages", "Après minuit", "Sel", "Lumière d'août", "Sans bruit", "Tard", "Écho", "Le long du quai", "Brume", "Retour"];
    for (i, t) in titres.iter().enumerate() {
        let (album, artiste, annee, couleur) = albums[i % 4];
        let out = dir.join(format!("{i:02} {t}.m4a"));
        let cover = dir.join(format!(".pochette{i}.png"));
        let _ = std::process::Command::new("ffmpeg").args(["-loglevel", "error", "-y", "-f", "lavfi", "-i", &format!("gradients=s=300x300:c0={couleur}:c1=0x101018:n=2:seed={i}"), "-frames:v", "1"]).arg(&cover).status();
        let _ = std::process::Command::new("ffmpeg").args(["-loglevel", "error", "-y", "-f", "lavfi", "-i", &format!("sine=frequency={}:duration={}", 220 + i * 40, 150 + i * 13)])
            .arg("-i").arg(&cover).args(["-map", "0:a", "-map", "1:v", "-c:a", "aac", "-b:a", "32k", "-c:v", "mjpeg", "-disposition:v", "attached_pic"])
            .args(["-metadata", &format!("title={t}"), "-metadata", &format!("artist={artiste}"), "-metadata", &format!("album={album}"), "-metadata", &format!("date={annee}"), "-metadata", &format!("track={}", i / 4 + 1)])
            .arg(&out).status();
        let _ = std::fs::remove_file(cover);
    }
}

#[test]
#[ignore]
fn apercu_fenetre() {
    let home = tempfile::tempdir().unwrap();
    let out = std::env::var("MELO_APERCU").map(std::path::PathBuf::from).unwrap_or(std::env::temp_dir());
    unsafe {
        std::env::set_var("HOME", home.path()); std::env::set_var("XDG_DATA_HOME", home.path()); std::env::set_var("APPDATA", home.path());
        std::env::set_var("MELO_NO_MEDIA", "1");
    }
    morceaux(&melodyx::core::default_music_dir());
    let core = melodyx::core::Core::open();
    core.lib.lock().unwrap().scan();
    core.settings.lock().unwrap().volume = 0.0;
    let clair = std::env::var("MELO_CLAIR").is_ok();
    let mut h = Harness::builder().with_size(egui::vec2(1240.0, 820.0)).with_pixels_per_point(1.0).with_theme(if clair { egui::Theme::Light } else { egui::Theme::Dark })
        .build_eframe(|cc| melodyx::ui::App::new(cc, core));
    for _ in 0..30 { h.run_steps(1); std::thread::sleep(std::time::Duration::from_millis(16)) }
    h.render().expect("rendu").save(out.join("apercu.png")).unwrap();
    for (label, file) in [("Albums", "albums"), ("Artistes", "artistes"), ("Toutes les playlists", "playlists"), ("Réglages", "reglages"), ("Mes appareils", "appareils"), ("Accueil", "accueil"), ("Récap", "recap"), ("Rechercher", "explorer")] {
        h.get_by_label(label).click();
        for _ in 0..30 { h.run_steps(1); std::thread::sleep(std::time::Duration::from_millis(16)) }
        h.render().unwrap().save(out.join(format!("apercu-{file}.png"))).unwrap();
    }
    h.get_by_label("Réglages").click();
    for _ in 0..3 { h.run_steps(1); }
    for (tab, file) in [("Son", "son"), ("À propos", "apropos")] {
        h.get_by_label(tab).click();
        for _ in 0..30 { h.run_steps(1); std::thread::sleep(std::time::Duration::from_millis(16)) }
        h.render().unwrap().save(out.join(format!("apercu-{file}.png"))).unwrap();
    }
    // Page « En lecture » : ouverte depuis la pochette du mini-lecteur
    h.get_all_by_label("Morceaux").next().unwrap().click();
    for _ in 0..4 { h.run_steps(1); }
    h.get_by_label("Trier").click();
    for _ in 0..4 { h.run_steps(1); }
    h.get_by(|n| n.label().is_some_and(|l| l.contains("Tout lire"))).click();
    let attendre = |h: &mut Harness<'_, melodyx::ui::App>| for _ in 0..50 { h.run_steps(1); std::thread::sleep(std::time::Duration::from_millis(16)) };
    attendre(&mut h);
    h.get_by_label("Ouvrir « En lecture »").click();
    attendre(&mut h);
    h.render().unwrap().save(out.join("apercu-lecture.png")).unwrap();
    h.set_size(egui::vec2(900.0, 600.0));
    attendre(&mut h);
    h.render().unwrap().save(out.join("apercu-lecture-petit.png")).unwrap();
    h.key_press(egui::Key::Escape);
    attendre(&mut h);
    h.get_all_by_label("Morceaux").next().unwrap().click();
    for _ in 0..6 { h.run_steps(1); }
    h.render().unwrap().save(out.join("apercu-petit.png")).unwrap();
}
