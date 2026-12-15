//! Revue visuelle avec une copie des données réelles (cargo test --test revue -- --ignored --nocapture) : chaque page
//! et les interactions courantes, captures dans MELO_REVUE. La copie n'a ni appareil jumelé ni synchro, et rien n'est
//! téléchargé (pas de démarrage des services).
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use std::path::{Path, PathBuf};

fn copie(src: &Path, dst: &Path) {
    let _ = std::fs::create_dir_all(dst.join("donnees"));
    for f in ["library.json", "playlists.json", "history.json", "listens.tsv", "track_edits.json", "morceaux-supprimes.json", "playlists-effacees.json"] {
        let _ = std::fs::copy(src.join("donnees").join(f), dst.join("donnees").join(f));
    }
    if let Ok(d) = std::fs::read(src.join("reglages.json")) && let Ok(mut v) = serde_json::from_slice::<serde_json::Value>(&d) {
        v["peers"] = serde_json::json!([]);
        v["sync_enabled"] = serde_json::json!(false);
        v["auto_backup"] = serde_json::json!(false);
        let _ = std::fs::write(dst.join("reglages.json"), serde_json::to_vec(&v).unwrap());
    }
    // Paroles déjà en cache : pas de réseau
    let _ = std::fs::create_dir_all(dst.join("paroles"));
    if let Ok(rd) = std::fs::read_dir(src.join("paroles")) { for e in rd.flatten() { let _ = std::fs::copy(e.path(), dst.join("paroles").join(e.file_name())); } }
}

type H<'a> = Harness<'a, melodyx::ui::App>;

fn pas(h: &mut H<'_>, n: usize) { for _ in 0..n { h.step(); std::thread::sleep(std::time::Duration::from_millis(20)) } }

fn photo(h: &mut H<'_>, out: &Path, nom: &str) {
    pas(h, 3);
    if let Ok(img) = h.render() { let _ = img.save(out.join(format!("{nom}.png"))); }
}

fn clic(h: &mut H<'_>, label: &str) -> bool {
    match h.query_all_by_label(label).next() { Some(n) => { n.click(); true } None => { println!("introuvable : {label}"); false } }
}

#[test]
#[ignore]
fn revue() {
    let out: PathBuf = std::env::var("MELO_REVUE").map(PathBuf::from).unwrap_or(std::env::temp_dir().join("revue"));
    let _ = std::fs::create_dir_all(&out);
    let home = tempfile::tempdir().unwrap();
    let src = directories::ProjectDirs::from("io.github", "tmzvqs", "MeloDyx").map(|d| d.data_dir().to_path_buf()).unwrap();
    unsafe {
        std::env::set_var("HOME", home.path()); std::env::set_var("XDG_DATA_HOME", home.path()); std::env::set_var("APPDATA", home.path());
        std::env::set_var("MELO_NO_MEDIA", "1");
    }
    let dst = directories::ProjectDirs::from("io.github", "tmzvqs", "MeloDyx").map(|d| d.data_dir().to_path_buf()).unwrap();
    // Garde-fou : la copie ne doit jamais écraser les vraies données (appareils jumelés, réglages)
    assert!(dst.starts_with(home.path()) && dst != src, "dossier de copie inattendu : {}", dst.display());
    copie(&src, &dst);
    let core = melodyx::core::Core::open();
    { let lib = core.lib.lock().unwrap(); println!("{} morceaux, {} playlists", lib.tracks.len(), lib.playlists.len()); }
    core.settings.lock().unwrap().volume = 0.0;
    let clair = std::env::var("MELO_CLAIR").is_ok();
    let mut h = Harness::builder().with_size(egui::vec2(1240.0, 820.0)).with_pixels_per_point(1.0).allow_missing_glyphs()
        .with_theme(if clair { egui::Theme::Light } else { egui::Theme::Dark })
        .build_eframe(|cc| melodyx::ui::App::new(cc, core.clone()));
    pas(&mut h, 10);
    for (label, nom) in [("Morceaux", "01-morceaux"), ("Albums", "02-albums"), ("Artistes", "03-artistes"), ("Toutes les playlists", "04-playlists"),
                         ("Accueil", "05-accueil"), ("Récap", "06-recap"), ("Téléchargements", "07-telechargements"), ("Mes appareils", "08-appareils"),
                         ("Rechercher", "09-rechercher")] {
        if clic(&mut h, label) { pas(&mut h, 8); photo(&mut h, &out, nom); }
    }
    // Morceaux, après avoir fait défiler : l'en-tête des colonnes reste en haut
    clic(&mut h, "Morceaux");
    pas(&mut h, 5);
    h.hover_at(egui::pos2(700.0, 400.0));
    for _ in 0..10 {
        h.event(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, -300.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel, modifiers: Default::default() });
        pas(&mut h, 2);
    }
    pas(&mut h, 20);
    photo(&mut h, &out, "01b-morceaux-defile");
    // Réglages, onglet par onglet
    clic(&mut h, "Réglages");
    pas(&mut h, 5);
    for (i, tab) in ["Général", "Lecture", "Son", "Téléchargements", "Données", "À propos"].iter().enumerate() {
        if let Some(n) = h.query_all_by_label(tab).last() { n.click(); pas(&mut h, 6); photo(&mut h, &out, &format!("10-reglages-{i}")); }
    }
    // Morceaux : menu de tri, sélection, menu contextuel
    clic(&mut h, "Morceaux");
    pas(&mut h, 5);
    clic(&mut h, "Trier");
    photo(&mut h, &out, "11-tri");
    h.key_press(egui::Key::Escape);
    pas(&mut h, 3);
    // Filtre
    if let Some(n) = h.query_all_by_label("Rechercher dans Morceaux").next() { n.click(); }
    pas(&mut h, 2);
    if let Some(n) = h.query_all_by_label("Rechercher dans Morceaux").next() { n.type_text("a"); }
    pas(&mut h, 5);
    photo(&mut h, &out, "12-filtre");
    // Première playlist de la barre latérale
    let names: Vec<String> = core.lib.lock().unwrap().playlists.iter().map(|p| p.name.clone()).take(3).collect();
    if let Some(n) = names.get(1) && clic(&mut h, n) { pas(&mut h, 10); photo(&mut h, &out, "13-playlist"); }
    // Un album
    clic(&mut h, "Albums");
    pas(&mut h, 5);
    // Lecture puis paroles et file
    clic(&mut h, "Morceaux");
    pas(&mut h, 5);
    clic(&mut h, "Trier");
    pas(&mut h, 2);
    if let Some(n) = h.query_by(|n| n.label().is_some_and(|l| l.contains("Tout lire"))) { n.click() }
    pas(&mut h, 40);
    photo(&mut h, &out, "14-lecture");
    h.key_press(egui::Key::L);
    pas(&mut h, 30);
    photo(&mut h, &out, "15-paroles");
    h.key_press(egui::Key::Q);
    pas(&mut h, 10);
    photo(&mut h, &out, "16-file");
    h.key_press(egui::Key::Escape);
    // Petite fenêtre
    h.set_size(egui::vec2(900.0, 600.0));
    for (label, nom) in [("Morceaux", "17-petit-morceaux"), ("Albums", "18-petit-albums"), ("Accueil", "19-petit-accueil"), ("Artistes", "20-petit-artistes")] {
        if clic(&mut h, label) { pas(&mut h, 8); photo(&mut h, &out, nom); }
    }
}
