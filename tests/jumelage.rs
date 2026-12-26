//! Jumelage : la confirmation reste affichée dans « Mes appareils » jusqu'à « OK »
//! (cargo test --test jumelage -- --ignored). Image dans MELO_APERCU si la variable est donnée.
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use melodyx::core::HostRef;
use melodyx::sync::{Peer, SyncHost};

fn etapes(h: &mut Harness<'_, melodyx::ui::App>, n: usize) { for _ in 0..n { h.run_steps(1); std::thread::sleep(std::time::Duration::from_millis(16)) } }

#[test]
#[ignore]
fn confirmation_de_jumelage() {
    let home = tempfile::tempdir().unwrap();
    unsafe {
        std::env::set_var("HOME", home.path()); std::env::set_var("XDG_DATA_HOME", home.path()); std::env::set_var("APPDATA", home.path());
        std::env::set_var("MELO_NO_MEDIA", "1");
    }
    let core = melodyx::core::Core::open();
    core.settings.lock().unwrap().volume = 0.0;
    let mut h = Harness::builder().with_size(egui::vec2(1240.0, 900.0)).with_pixels_per_point(1.0)
        .build_eframe(|cc| melodyx::ui::App::new(cc, core.clone()));
    etapes(&mut h, 5);
    h.get_by_label("Mes appareils").click();
    etapes(&mut h, 5);
    HostRef(core.clone()).did_pair(Peer { id: "ipad-test".into(), name: "iPad du salon".into(), platform: "iPadOS".into(), ..Default::default() });
    // Au-delà des 4 s du message bref : la confirmation doit être encore là
    std::thread::sleep(std::time::Duration::from_millis(4300));
    etapes(&mut h, 5);
    assert!(h.query_by_label("Jumelé avec iPad du salon").is_some(), "confirmation affichée");
    if let Ok(d) = std::env::var("MELO_APERCU") { h.render().unwrap().save(std::path::Path::new(&d).join("jumelage.png")).unwrap() }
    h.get_by_label("OK").click();
    etapes(&mut h, 5);
    assert!(h.query_by_label("Jumelé avec iPad du salon").is_none(), "« OK » la ferme");
}
