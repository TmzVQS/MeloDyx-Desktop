//! Vérification « robot » de YouTube (cargo test --test verification -- --ignored) : la page Téléchargements pilotée
//! comme un utilisateur — coller un lien, ouvrir un titre de la liste, changer de navigateur, « C'est fait ».
//! Les navigateurs ne s'ouvrent pas : les adresses sont notées dans MELO_OUVERTURES.
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use melodyx::downloads::{Blocked, BLOCK_RETRY_MS};
use melodyx::model::{now_ms, Song};

fn etapes(h: &mut Harness<'_, melodyx::ui::App>, n: usize) { for _ in 0..n { h.run_steps(1); std::thread::sleep(std::time::Duration::from_millis(16)) } }

fn ouvertures(f: &std::path::Path) -> Vec<String> {
    std::fs::read_to_string(f).unwrap_or_default().lines().map(String::from).collect()
}

#[test]
#[ignore]
fn verification_robot() {
    let home = tempfile::tempdir().unwrap();
    let journal = home.path().join("ouvertures.txt");
    unsafe {
        std::env::set_var("HOME", home.path()); std::env::set_var("XDG_DATA_HOME", home.path()); std::env::set_var("APPDATA", home.path());
        std::env::set_var("MELO_NO_MEDIA", "1");
        std::env::set_var("MELO_OUVERTURES", &journal);
    }
    let core = melodyx::core::Core::open();
    core.settings.lock().unwrap().volume = 0.0;
    let song = |id: &str, t: &str| Song { id: id.into(), title: t.into(), artist: "Yann Tiersen".into(), dur: 120, ..Default::default() };
    core.downloads.enqueue(vec![song("AAAAAAAAAAA", "Comptine"), song("BBBBBBBBBBB", "La Valse")], None, &Default::default());
    *core.downloads.blocked.lock().unwrap() = Some(Blocked { since: now_ms(), next_try: now_ms() + BLOCK_RETRY_MS, video: "AAAAAAAAAAA".into(),
        error: "Sign in to confirm you're not a bot".into() });
    let mut h = Harness::builder().with_size(egui::vec2(1240.0, 900.0)).with_pixels_per_point(1.0)
        .build_eframe(|cc| melodyx::ui::App::new(cc, core.clone()));
    etapes(&mut h, 5);
    h.get_by_label("Téléchargements").click();
    etapes(&mut h, 5);
    assert!(h.query_by_label_contains("YouTube demande une vérification").is_some(), "encadré affiché");

    // 1. Lien collé (⌘V) dans « Vidéo à ouvrir », puis « Ouvrir la vidéo »
    h.get_by_label("Vidéo à ouvrir").click();
    etapes(&mut h, 2);
    h.event(egui::Event::Paste("youtu.be/HcXNPI-IPPM\n".into()));
    etapes(&mut h, 2);
    h.get_by_label_contains("Ouvrir la vidéo").click();
    etapes(&mut h, 2);
    let o = ouvertures(&journal);
    assert!(o.last().is_some_and(|l| l.ends_with(" https://youtu.be/HcXNPI-IPPM")), "lien collé ouvert : {o:?}");

    // 2. Bouton 🌐 d'un titre de la liste : ce titre-là
    let globes: Vec<_> = h.query_all_by_label("Ouvrir pour la vérification").map(|n| n.rect()).collect();
    assert_eq!(globes.len(), 2, "un bouton par titre");
    h.get_all_by_label("Ouvrir pour la vérification").nth(1).unwrap().click();
    etapes(&mut h, 2);
    let o = ouvertures(&journal);
    assert!(o.last().is_some_and(|l| l.ends_with(" https://www.youtube.com/watch?v=BBBBBBBBBBB")), "titre de la liste ouvert : {o:?}");

    // 3. Autre navigateur : le choix tient d'une image à l'autre
    let avant = o.last().unwrap().split(' ').next().unwrap().to_string();
    let autre = if avant == "safari" { "Firefox" } else { "Safari" };
    h.get_by_label("Navigateur").click();
    etapes(&mut h, 3);
    if let Some(n) = h.query_all_by_label(autre).last() { n.click() } else { panic!("{autre} absent de la liste") }
    etapes(&mut h, 6);
    h.get_by_label("Ouvrir YouTube").click();
    etapes(&mut h, 2);
    let o = ouvertures(&journal);
    assert_eq!(o.last().unwrap(), &format!("{} https://www.youtube.com/", autre.to_lowercase()), "navigateur choisi gardé : {o:?}");

    // 4. « C'est fait » : navigateur retenu, file relancée
    h.get_by_label_contains("C'est fait, reprendre").click();
    etapes(&mut h, 3);
    assert!(core.downloads.blocked().is_none(), "blocage levé");
    assert_eq!(core.settings.lock().unwrap().cookies_browser, autre.to_lowercase());
    assert_eq!(*core.downloads.cookies_browser.lock().unwrap(), autre.to_lowercase());
    assert!(h.query_by_label_contains("YouTube demande une vérification").is_none(), "encadré parti");
    println!("ouvertures : {:?}", ouvertures(&journal));
}
