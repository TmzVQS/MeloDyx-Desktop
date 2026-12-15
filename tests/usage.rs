//! Bugs d'utilisation (cargo test --test usage -- --ignored) : la fenêtre est pilotée comme le ferait quelqu'un
//! (molette, touches, clics) et on vérifie que rien ne « se bat » contre l'utilisateur. Données fictives (FFmpeg).
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use std::path::Path;

fn morceau(dir: &Path, titre: &str, artiste: &str, secondes: u32) {
    let _ = std::fs::create_dir_all(dir);
    let _ = std::process::Command::new("ffmpeg").args(["-loglevel", "error", "-y", "-f", "lavfi", "-i", &format!("sine=frequency=330:duration={secondes}")])
        .args(["-c:a", "aac", "-b:a", "32k", "-metadata", &format!("title={titre}"), "-metadata", &format!("artist={artiste}"), "-metadata", "album=Essai"])
        .arg(dir.join(format!("{titre}.m4a"))).status();
}

/// Paroles synchronisées mises d'avance dans le cache (pas de réseau) : une ligne toutes les 2 s.
fn paroles(data: &Path, titre: &str, artiste: &str) {
    use melodyx::model::{main_artist, norm};
    let key = hex::encode(&<sha2::Sha256 as sha2::Digest>::digest(format!("{}|{}", norm(&melodyx::services::clean_title(titre)), norm(&main_artist(artiste))).as_bytes())[..12]);
    let lrc: String = (0..90).map(|i| format!("[{:02}:{:02}.00]Ligne {}\n", i * 2 / 60, i * 2 % 60, i + 1)).collect();
    let dir = data.join("paroles");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(format!("{key}.json")), serde_json::json!({"synced": lrc, "plain": ""}).to_string()).unwrap();
}

fn molette(h: &mut Harness<'_, melodyx::ui::App>, pos: egui::Pos2, dy: f32) {
    h.hover_at(pos);
    h.event(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, dy), phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel, modifiers: Default::default() });
}

fn etapes(h: &mut Harness<'_, melodyx::ui::App>, n: usize) { for _ in 0..n { h.run_steps(1); std::thread::sleep(std::time::Duration::from_millis(16)) } }

fn rect_de(h: &Harness<'_, melodyx::ui::App>, label: &str) -> Option<egui::Rect> {
    h.query_by_label(label).map(|n| n.rect())
}

#[test]
#[ignore]
fn usage() {
    let home = tempfile::tempdir().unwrap();
    unsafe {
        std::env::set_var("HOME", home.path()); std::env::set_var("XDG_DATA_HOME", home.path()); std::env::set_var("APPDATA", home.path());
        std::env::set_var("MELO_NO_MEDIA", "1");
    }
    morceau(&melodyx::core::default_music_dir(), "Premier jour", "Nova Kamil", 180);
    let core = melodyx::core::Core::open();
    paroles(&core.data_dir, "Premier jour", "Nova Kamil");
    core.lib.lock().unwrap().scan();
    core.settings.lock().unwrap().volume = 0.0;
    core.settings.lock().unwrap().lyrics = true;
    let mut h = Harness::builder().with_size(egui::vec2(1240.0, 820.0)).with_pixels_per_point(1.0)
        .build_eframe(|cc| melodyx::ui::App::new(cc, core.clone()));
    etapes(&mut h, 5);

    // ── Volume des réglages : faire défiler la page au-dessus du curseur ne doit pas changer le volume ──
    h.get_by_label("Réglages").click();
    etapes(&mut h, 4);
    h.get_by_label("Son").click();
    etapes(&mut h, 6);
    let v0 = core.settings.lock().unwrap().volume;
    let curseur = h.query_all_by_label("Volume").map(|n| n.rect()).find(|r| r.width() > 100.0).expect("curseur de volume");
    for _ in 0..5 { molette(&mut h, curseur.center(), 60.0); etapes(&mut h, 2); }
    let v1 = core.settings.lock().unwrap().volume;
    assert!((v1 - v0).abs() < 0.001, "la molette sur la page Réglages a changé le volume ({v0} → {v1})");

    // ── Échap ferme le menu de tri (avant : l'appli gardait la touche pour elle) ──
    h.get_by_label("Morceaux").click();
    etapes(&mut h, 4);
    h.get_by_label("Trier").click();
    etapes(&mut h, 3);
    assert!(h.query_by(|n| n.label().is_some_and(|l| l.contains("Tout lire"))).is_some(), "menu de tri ouvert");
    h.key_press(egui::Key::Escape);
    etapes(&mut h, 3);
    assert!(h.query_by(|n| n.label().is_some_and(|l| l.contains("Tout lire"))).is_none(), "Échap ne ferme pas le menu de tri");

    // ── Total en haut de la page Morceaux, toujours visible ──
    let total = h.query_all_by_label("1 morceau · 3 min").map(|n| n.rect()).min_by(|a, b| a.top().total_cmp(&b.top())).expect("nombre de morceaux en haut");
    assert!(total.top() < 60.0, "le nombre de morceaux n'est pas en haut ({total:?})");

    // ── Filtre : taper dans « Rechercher dans Morceaux » ──
    h.get_by_label("Rechercher dans Morceaux").click();
    etapes(&mut h, 2);
    h.get_by_label("Rechercher dans Morceaux").type_text("zzz");
    etapes(&mut h, 4);
    assert!(h.query_by_label("0 sur 1 morceau").is_some(), "le filtre ne reçoit pas la saisie ou le compte n'est pas mis à jour");
    h.get_by_label("Rechercher dans Morceaux").focus();
    for _ in 0..3 { h.key_press(egui::Key::Backspace); }
    etapes(&mut h, 4);
    assert!(h.query_all_by_label("1 morceau · 3 min").next().is_some(), "le total ne revient pas après avoir vidé le filtre");
    h.key_press(egui::Key::Escape);
    etapes(&mut h, 2);

    // ── Paroles : lancer la lecture, aller à 1 min, ouvrir les paroles (on est déjà sur Morceaux) ──
    h.get_by_label("Trier").click();
    etapes(&mut h, 3);
    h.get_by(|n| n.label().is_some_and(|l| l.contains("Tout lire"))).click();
    etapes(&mut h, 30);
    for _ in 0..6 { h.key_press(egui::Key::ArrowRight); etapes(&mut h, 3); }
    h.key_press(egui::Key::L);
    etapes(&mut h, 40);
    let cur = (0..90).map(|i| format!("Ligne {}", i + 1)).find(|l| rect_de(&h, l).is_some_and(|r| r.center().y > 250.0 && r.center().y < 560.0))
        .expect("paroles affichées");
    let avant = rect_de(&h, &cur).unwrap();
    // Molette vers le haut sur le panneau des paroles
    let pos = egui::pos2(avant.center().x, 400.0);
    for _ in 0..6 { molette(&mut h, pos, 80.0); etapes(&mut h, 2); }
    etapes(&mut h, 10);
    let apres = rect_de(&h, &cur).map(|r| r.center().y).unwrap_or(f32::MAX);
    assert!(apres > avant.center().y + 150.0, "les paroles n'ont pas défilé ({} → {apres})", avant.center().y);
    // Pendant quelques secondes, l'appli ne doit pas reprendre la main
    etapes(&mut h, 60);
    let ensuite = rect_de(&h, &cur).map(|r| r.center().y).unwrap_or(f32::MAX);
    assert!((ensuite - apres).abs() < 30.0, "les paroles reviennent toutes seules pendant qu'on fait défiler ({apres} → {ensuite})");
}
