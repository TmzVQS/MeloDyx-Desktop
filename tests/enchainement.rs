#![cfg(unix)]
//! Titres en ligne (cargo test --test enchainement -- --ignored) : pendant qu'un titre joue, le suivant est préparé ;
//! une préparation ratée est refaite sans erreur affichée. Faux yt-dlp : rien n'est demandé à YouTube.
use egui_kittest::Harness;
use melodyx::model::Song;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

#[test]
#[ignore]
fn titre_suivant_prepare() {
    let home = tempfile::tempdir().unwrap();
    unsafe {
        std::env::set_var("HOME", home.path()); std::env::set_var("XDG_DATA_HOME", home.path());
        std::env::set_var("MELO_NO_MEDIA", "1");
    }
    let real = std::env::var("MELO_OUTILS").expect("MELO_OUTILS = dossier outils de l'appli");
    let data = directories::ProjectDirs::from("io.github", "tmzvqs", "MeloDyx").unwrap().data_dir().to_path_buf();
    let outils = data.join("outils");
    std::fs::create_dir_all(&outils).unwrap();
    for t in ["ffmpeg", "ffprobe", "deno"] { std::os::unix::fs::symlink(Path::new(&real).join(t), outils.join(t)).unwrap(); }
    let son = home.path().join("son.m4a");
    assert!(std::process::Command::new("ffmpeg").args(["-loglevel", "error", "-y", "-f", "lavfi", "-i", "sine=frequency=330:duration=6", "-c:a", "aac"]).arg(&son).status().unwrap().success());
    // Trois secondes de « téléchargement » ; le 2e titre échoue la première fois
    let journal = home.path().join("appels.txt");
    let script = format!("#!/bin/sh\nid=$(echo \"$1\" | sed 's/.*v=//')\necho $id >> '{j}'\nsleep 3\nif [ $id = BBBBBBBBBBB ] && [ $(grep -c $id '{j}') = 1 ]; then echo 'ERROR: rate' >&2; exit 1; fi\ncp '{s}' '{d}/ecoute/'$id.partiel.m4a\n",
        j = journal.display(), s = son.display(), d = data.display());
    std::fs::write(outils.join("yt-dlp"), script).unwrap();
    std::fs::set_permissions(outils.join("yt-dlp"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let core = melodyx::core::Core::open();
    core.settings.lock().unwrap().volume = 0.0;
    let song = |id: &str| Song { id: id.into(), title: id.into(), artist: "Essai".into(), dur: 6, ..Default::default() };
    // File enregistrée, lecture au lancement
    let mut p = melodyx::player::Player::new(data.join("file.json"));
    p.set_queue(vec![song("AAAAAAAAAAA"), song("BBBBBBBBBBB"), song("CCCCCCCCCCC")], 0, false);
    drop(p);
    core.settings.lock().unwrap().play_on_start = true;
    let mut h = Harness::builder().with_size(egui::vec2(1240.0, 820.0)).with_pixels_per_point(1.0)
        .build_eframe(|cc| melodyx::ui::App::new(cc, core.clone()));
    let t0 = std::time::Instant::now();
    let appels = || std::fs::read_to_string(&journal).unwrap_or_default().lines().map(String::from).collect::<Vec<_>>();
    let mut vus: Vec<(String, f32)> = vec![];
    while t0.elapsed().as_secs() < 16 {
        h.run_steps(1);
        std::thread::sleep(std::time::Duration::from_millis(16));
        for a in appels().iter().skip(vus.len()) { vus.push((a.clone(), t0.elapsed().as_secs_f32())); }
    }
    println!("{vus:?}");
    let ids: Vec<&str> = vus.iter().map(|v| &v.0[..1]).collect();
    assert_eq!(ids, ["A", "B", "B", "C"], "B préparé (raté), refait à son tour, puis C préparé");
    assert!(vus[2].1 - vus[1].1 > 4.0, "B préparé dès le début de A");
    // Avant : pendant que B arrivait, la fin de A était prise pour celle de B, et C se lançait tout de suite
    assert!(vus[3].1 - vus[2].1 > 2.5, "C lancé alors que B n'a pas encore joué");
}
