#![cfg(unix)]
//! Lecture des fichiers de l'ordinateur (cargo test --test lecture_locale -- --ignored) : un Opus et un M4A doivent
//! se lancer, même quand YouTube bloque les téléchargements (rien ne doit rester sur « Chargement… »).
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use std::path::Path;

fn morceau(dir: &Path, titre: &str, ext: &str, codec: &str) {
    let _ = std::fs::create_dir_all(dir);
    let st = std::process::Command::new("ffmpeg").args(["-loglevel", "error", "-y", "-f", "lavfi", "-i", "sine=frequency=330:duration=60"])
        .args(["-c:a", codec, "-b:a", "64k", "-metadata", &format!("title={titre}"), "-metadata", "artist=Essai"])
        .arg(dir.join(format!("{titre}.{ext}"))).status().unwrap();
    assert!(st.success());
}

fn etapes(h: &mut Harness<'_, melodyx::ui::App>, n: usize) { for _ in 0..n { h.run_steps(1); std::thread::sleep(std::time::Duration::from_millis(16)) } }

#[test]
#[ignore]
fn lecture_locale() {
    let home = tempfile::tempdir().unwrap();
    unsafe {
        std::env::set_var("HOME", home.path()); std::env::set_var("XDG_DATA_HOME", home.path()); std::env::set_var("APPDATA", home.path());
        std::env::set_var("MELO_NO_MEDIA", "1");
    }
    let real = std::env::var("MELO_OUTILS").expect("MELO_OUTILS = dossier outils de l'appli");
    morceau(&melodyx::core::default_music_dir(), "Opus local", "opus", "libopus");
    morceau(&melodyx::core::default_music_dir(), "M4A local", "m4a", "aac");
    let data = directories::ProjectDirs::from("io.github", "tmzvqs", "MeloDyx").unwrap().data_dir().to_path_buf();
    let outils = data.join("outils");
    std::fs::create_dir_all(&outils).unwrap();
    for t in ["ffmpeg", "ffprobe", "deno", "yt-dlp"] { std::os::unix::fs::symlink(Path::new(&real).join(t), outils.join(t)).unwrap(); }
    std::fs::write(outils.join("yt-dlp.verifie"), b"").unwrap();
    let core = melodyx::core::Core::open();
    core.lib.lock().unwrap().scan();
    core.settings.lock().unwrap().volume = 0.0;
    let mut h = Harness::builder().with_size(egui::vec2(1240.0, 820.0)).with_pixels_per_point(1.0)
        .build_eframe(|cc| melodyx::ui::App::new(cc, core.clone()));
    etapes(&mut h, 5);
    h.get_all_by_label("Morceaux").next().unwrap().click();
    etapes(&mut h, 4);
    h.get_by_label("Trier").click();
    etapes(&mut h, 3);
    h.get_by(|n| n.label().is_some_and(|l| l.contains("Tout lire"))).click();
    let mut vu = vec![];
    for i in 0..400 {
        etapes(&mut h, 1);
        let charge = h.query_by(|n| n.label().is_some_and(|l| l.contains("Chargement"))).is_some();
        if i % 50 == 0 { vu.push(charge) }
        if !charge && i > 5 { println!("lancé après {i} images"); break }
        assert!(i < 399, "toujours « Chargement… » : {vu:?}");
    }
    // Morceau suivant (l'autre format)
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::ArrowRight);
    for i in 0..400 {
        etapes(&mut h, 1);
        let charge = h.query_by(|n| n.label().is_some_and(|l| l.contains("Chargement"))).is_some();
        if !charge && i > 5 { println!("2e lancé après {i} images"); break }
        assert!(i < 399, "2e morceau toujours « Chargement… »");
    }
}
