//! Rendu hors écran de la fenêtre (cargo test --test apercu -- --ignored) : image dans tests/snapshots.
//! Données vides : HOME pointe vers un dossier temporaire avant d'ouvrir le cœur de l'appli.
use egui_kittest::Harness;

#[test]
#[ignore]
fn apercu_fenetre() {
    let home = tempfile::tempdir().unwrap();
    unsafe { std::env::set_var("HOME", home.path()); std::env::set_var("XDG_DATA_HOME", home.path()); std::env::set_var("APPDATA", home.path()) }
    let core = melodyx::core::Core::open();
    let mut h = Harness::builder().with_size(egui::vec2(1240.0, 820.0)).with_pixels_per_point(1.0)
        .build_eframe(|cc| melodyx::ui::App::new(cc, core));
    for _ in 0..6 { h.run_steps(1); }
    let img = h.render().expect("rendu");
    img.save("/private/tmp/claude-501/s/010444537648/scratchpad/apercu.png").unwrap();
    for size in [(900.0, 600.0)] {
        h.set_size(egui::vec2(size.0, size.1));
        for _ in 0..4 { h.run_steps(1); }
        h.render().unwrap().save("/private/tmp/claude-501/s/010444537648/scratchpad/apercu-petit.png").unwrap();
    }
    for (y, file) in [(361.0, "reglages"), (332.0, "appareils"), (26.0, "accueil")] {
        let pos = egui::pos2(70.0, y);
        h.input_mut().events.push(egui::Event::PointerMoved(pos));
        h.run_steps(1);
        for pressed in [true, false] {
            h.input_mut().events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() });
            h.run_steps(1);
        }
        for _ in 0..4 { h.run_steps(1); }
        h.render().unwrap().save(format!("/private/tmp/claude-501/s/010444537648/scratchpad/apercu-{file}.png")).unwrap();
    }
}
