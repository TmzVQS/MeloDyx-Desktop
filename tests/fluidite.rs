//! Mesure de fluidité (cargo test --release --test fluidite -- --ignored --nocapture) : temps de calcul de chaque image
//! pendant que la souris passe sur la barre latérale, page par page. Données : une copie de celles de l'utilisateur
//! (MELO_DONNEES, par défaut le dossier de données de MeloDyx), jamais modifiées ; sinon une bibliothèque fictive de 3 000 morceaux.
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use std::path::Path;
use std::time::{Duration, Instant};

fn copie(src: &Path, dst: &Path) {
    let _ = std::fs::create_dir_all(dst.join("donnees"));
    for f in ["library.json", "playlists.json", "history.json", "listens.tsv", "track_edits.json", "morceaux-supprimes.json", "playlists-effacees.json"] {
        let _ = std::fs::copy(src.join("donnees").join(f), dst.join("donnees").join(f));
    }
    // Réglages sans appareils jumelés ni synchro : la copie ne parle à personne
    if let Ok(d) = std::fs::read(src.join("reglages.json")) && let Ok(mut v) = serde_json::from_slice::<serde_json::Value>(&d) {
        v["peers"] = serde_json::json!([]);
        v["sync_enabled"] = serde_json::json!(false);
        let _ = std::fs::write(dst.join("reglages.json"), serde_json::to_vec(&v).unwrap());
    }
    #[cfg(unix)]
    let _ = std::os::unix::fs::symlink(src.join("outils"), dst.join("outils"));
}

fn fictive(dst: &Path) {
    use melodyx::model::{Entry, LocalTrack, Playlist};
    let _ = std::fs::create_dir_all(dst.join("donnees"));
    // Les fichiers n'existent pas : la bibliothèque n'est pas relue (pas de scan), seules les listes comptent ici
    let tracks: Vec<LocalTrack> = (0..3000).map(|i| LocalTrack {
        id: format!("yt:fake{i:05}"), file_name: format!("f{i}.m4a"), title: format!("Morceau {i}"), artist: format!("Artiste {}", i % 300),
        album: format!("Album {}", i % 500), duration_sec: 180 + i % 120, added_at: i, ..Default::default()
    }).collect();
    std::fs::write(dst.join("donnees/library.json"), serde_json::to_vec(&tracks).unwrap()).unwrap();
    let lists: Vec<Playlist> = (0..40).map(|p| Playlist {
        id: format!("pl{p}"), name: format!("Playlist {p}"), updated: p,
        entries: (0..300).map(|i| Entry { id: format!("yt:fake{:05}", (p * 71 + i) % 3000), title: format!("Morceau {i}"), artist: "A".into(), at: i, ..Default::default() }).collect(),
        ..Default::default()
    }).collect();
    std::fs::write(dst.join("donnees/playlists.json"), serde_json::to_vec(&lists).unwrap()).unwrap();
}

struct Mesure { moyenne: f64, pire: f64 }

/// La souris passe d'une entrée de la barre latérale à l'autre, une image par position.
fn survol(h: &mut Harness<'_, melodyx::ui::App>, images: usize) -> Mesure {
    let entrees = ["Accueil", "Rechercher", "Récap", "Morceaux", "Albums", "Artistes", "Toutes les playlists", "Téléchargements", "Mes appareils", "Réglages"];
    let mut t = vec![];
    for i in 0..images {
        h.get_all_by_label(entrees[i % entrees.len()]).next().unwrap().hover();
        let d = Instant::now();
        h.step();
        t.push(d.elapsed());
    }
    let ms = |d: &Duration| d.as_secs_f64() * 1000.0;
    Mesure { moyenne: t.iter().map(ms).sum::<f64>() / t.len() as f64, pire: t.iter().map(ms).fold(0.0, f64::max) }
}

#[test]
#[ignore]
fn fluidite_barre_laterale() {
    let home = tempfile::tempdir().unwrap();
    // Avant de changer HOME : le dossier de données réel de MeloDyx (Linux, Mac ou Windows)
    let src = std::env::var("MELO_DONNEES").map(std::path::PathBuf::from).ok()
        .or_else(|| directories::ProjectDirs::from("io.github", "tmzvqs", "MeloDyx").map(|d| d.data_dir().to_path_buf()))
        .unwrap_or_default();
    let vraies = src.join("donnees/library.json").exists() && std::env::var("MELO_FICTIF").is_err();
    unsafe {
        std::env::set_var("HOME", home.path()); std::env::set_var("XDG_DATA_HOME", home.path()); std::env::set_var("APPDATA", home.path());
        std::env::set_var("MELO_NO_MEDIA", "1");
    }
    // Après avoir changé HOME : c'est là que l'appli lit ses données (avant, la copie allait ailleurs sur Mac : 0 morceau mesuré)
    let data = directories::ProjectDirs::from("io.github", "tmzvqs", "MeloDyx").unwrap().data_dir().to_path_buf();
    if vraies { copie(&src, &data) } else { fictive(&data) }
    let core = melodyx::core::Core::open();
    { let lib = core.lib.lock().unwrap(); println!("{} morceaux, {} playlists", lib.tracks.len(), lib.playlists.len()); }
    core.settings.lock().unwrap().volume = 0.0;
    let mut h = Harness::builder().with_size(egui::vec2(1240.0, 820.0)).with_pixels_per_point(1.0).allow_missing_glyphs().build_eframe(|cc| melodyx::ui::App::new(cc, core));
    for _ in 0..8 { h.step(); }
    let mut pages: Vec<(String, Mesure)> = vec![];
    for page in ["Accueil", "Morceaux", "Albums", "Artistes", "Toutes les playlists", "Récap", "Téléchargements", "Mes appareils"] {
        h.get_all_by_label(page).next().unwrap().click();
        for _ in 0..4 { h.step(); }
        pages.push((page.into(), survol(&mut h, 40)));
    }
    for tab in ["Général", "Lecture", "Son", "Téléchargements", "Données", "À propos"] {
        h.get_all_by_label("Réglages").next().unwrap().click();
        for _ in 0..4 { h.step(); }
        // « Téléchargements » est aussi dans la barre latérale : l'onglet des réglages est le dernier
        h.get_all_by_label(tab).last().unwrap().click();
        for _ in 0..4 { h.step(); }
        pages.push((format!("Réglages › {tab}"), survol(&mut h, 40)));
    }
    println!("\n{:<28} {:>10} {:>10}", "page", "moy. (ms)", "pire (ms)");
    for (p, m) in &pages { println!("{p:<28} {:>10.2} {:>10.2}", m.moyenne, m.pire) }
}
