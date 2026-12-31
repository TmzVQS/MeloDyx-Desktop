//! Page « En lecture », choix de plusieurs morceaux et suppression confirmée, pilotés comme par quelqu'un
//! (cargo test --test lecture_page -- --ignored). Morceaux fictifs (FFmpeg), rien n'est demandé à YouTube.
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

type H<'a> = Harness<'a, melodyx::ui::App>;
fn etapes(h: &mut H, n: usize) { for _ in 0..n { h.run_steps(1); std::thread::sleep(std::time::Duration::from_millis(16)) } }
fn visible(h: &H, t: &str) -> bool { h.query_all_by_label_contains(t).next().is_some() }
fn clic(h: &mut H, p: egui::Pos2, b: egui::PointerButton, m: egui::Modifiers) {
    h.hover_at(p);
    etapes(h, 2);
    for pressed in [true, false] { h.event_modifiers(egui::Event::PointerButton { pos: p, button: b, pressed, modifiers: m }, m); etapes(h, 1); }
    etapes(h, 40); // au-delà du double-clic
}

#[test]
#[ignore]
fn page_en_lecture() {
    let home = tempfile::tempdir().unwrap();
    unsafe {
        std::env::set_var("HOME", home.path()); std::env::set_var("XDG_DATA_HOME", home.path()); std::env::set_var("APPDATA", home.path());
        std::env::set_var("MELO_NO_MEDIA", "1");
    }
    let dir = melodyx::core::default_music_dir();
    std::fs::create_dir_all(&dir).unwrap();
    for i in 0..5 {
        assert!(std::process::Command::new("ffmpeg").args(["-loglevel", "error", "-y", "-f", "lavfi", "-i", "sine=duration=60", "-c:a", "aac", "-metadata", &format!("title=Titre {i}"), "-metadata", "artist=Essai"])
            .arg(dir.join(format!("{i}.m4a"))).status().unwrap().success());
    }
    let core = melodyx::core::Core::open();
    core.lib.lock().unwrap().scan();
    core.settings.lock().unwrap().volume = 0.0;
    let mut h = Harness::builder().with_size(egui::vec2(1240.0, 820.0)).with_pixels_per_point(1.0).build_eframe(|cc| melodyx::ui::App::new(cc, core.clone()));
    etapes(&mut h, 5);

    // Rien en lecture : N n'ouvre pas une page vide
    h.key_press(egui::Key::N);
    etapes(&mut h, 3);
    assert!(!visible(&h, "Similaires"));

    h.get_all_by_label("Morceaux").next().unwrap().click();
    etapes(&mut h, 3);
    h.get_by_label("Trier").click();
    etapes(&mut h, 3);
    h.get_by(|n| n.label().is_some_and(|l| l.contains("Tout lire"))).click();
    etapes(&mut h, 20);

    // Pochette → page ; onglets ; la touche L y choisit les paroles ; Échap revient sur Morceaux
    h.get_by_label("Ouvrir « En lecture »").click();
    etapes(&mut h, 6);
    assert!(visible(&h, "Similaires") && visible(&h, "Progression"));
    h.get_by_label("Similaires").click();
    etapes(&mut h, 4);
    if let Ok(d) = std::env::var("MELO_APERCU") { h.render().unwrap().save(std::path::Path::new(&d).join("similaires.png")).unwrap(); }
    assert!(visible(&h, "pas relié à YouTube"), "fichier local : pas de titres similaires");
    h.get_by_label("Lecture / pause").click();
    etapes(&mut h, 3);
    h.key_press(egui::Key::Escape);
    etapes(&mut h, 4);
    assert!(!visible(&h, "Similaires") && h.query_by_label("Trier").is_some(), "retour sur Morceaux");

    // ⇧ clic : trois lignes ; clic droit : menu des trois ; suppression demandée, annulée, puis confirmée
    let ligne = |i: f32| egui::pos2(420.0, 52.0 + 24.0 + 4.0 + 24.0 * i + 12.0);
    clic(&mut h, ligne(0.0), egui::PointerButton::Primary, Default::default());
    clic(&mut h, ligne(2.0), egui::PointerButton::Primary, egui::Modifiers::SHIFT);
    let ouvrir = |h: &mut H| {
        clic(h, ligne(1.0), egui::PointerButton::Secondary, Default::default());
        assert!(visible(h, "3 morceaux choisis"), "menu des morceaux choisis");
        h.get_by(|n| n.label().is_some_and(|l| l.contains("Supprimer de l'ordinateur"))).click();
        etapes(h, 6);
        assert!(visible(h, "Supprimer 3 morceaux ?"));
    };
    ouvrir(&mut h);
    h.get_by_label_contains("Annuler").click();
    etapes(&mut h, 4);
    assert_eq!(core.lib.lock().unwrap().tracks.len(), 5, "annuler ne supprime rien");
    ouvrir(&mut h);
    h.get_all_by(|n| n.label().is_some_and(|l| l.trim() == "Supprimer")).next().unwrap().click();
    etapes(&mut h, 6);
    assert_eq!(core.lib.lock().unwrap().tracks.len(), 2);
    assert_eq!(std::fs::read_dir(&dir).unwrap().flatten().filter(|e| !e.file_name().to_string_lossy().starts_with('.')).count(), 2, "fichiers effacés");
}

#[test]
fn messages_simples() {
    use melodyx::ui::friendly;
    assert_eq!(friendly("[youtube] vxWeTLwb_eY: Video unavailable. This video is not available"), "Titre indisponible sur YouTube");
    assert!(friendly("[youtube] x: Sign in to confirm you're not a bot").contains("vérification"));
    assert!(friendly("Unable to download API page: [Errno 8] nodename nor servname provided").contains("connexion"));
}
