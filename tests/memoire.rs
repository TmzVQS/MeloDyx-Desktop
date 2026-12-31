#![cfg(unix)]
//! Mémoire des pochettes (cargo test --release --test memoire -- --ignored --nocapture) : 400 albums aux pochettes de
//! 1000 px, la page Albums parcourue de haut en bas. Données fictives (FFmpeg).
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

fn rss() -> u64 {
    let o = std::process::Command::new("ps").args(["-o", "rss=", "-p", &std::process::id().to_string()]).output().unwrap();
    String::from_utf8_lossy(&o.stdout).trim().parse::<u64>().unwrap() / 1024
}

#[test]
#[ignore]
fn memoire_pochettes() {
    let home = tempfile::tempdir().unwrap();
    unsafe { std::env::set_var("HOME", home.path()); std::env::set_var("XDG_DATA_HOME", home.path()); std::env::set_var("MELO_NO_MEDIA", "1"); }
    let dir = melodyx::core::default_music_dir();
    std::fs::create_dir_all(&dir).unwrap();
    let (img, base) = (home.path().join("p.jpg"), home.path().join("base.m4a"));
    let ff = |a: &[&str]| assert!(std::process::Command::new("ffmpeg").args(["-loglevel", "error", "-y"]).args(a).status().unwrap().success());
    ff(&["-f", "lavfi", "-i", "testsrc2=s=1000x1000", "-frames:v", "1", img.to_str().unwrap()]);
    ff(&["-f", "lavfi", "-i", "sine=duration=2", "-i", img.to_str().unwrap(), "-map", "0:a", "-map", "1:v", "-c:a", "aac", "-c:v", "copy", "-disposition:v", "attached_pic", base.to_str().unwrap()]);
    let tracks: Vec<melodyx::model::LocalTrack> = (0..400).map(|i| {
        std::fs::copy(&base, dir.join(format!("{i}.m4a"))).unwrap();
        melodyx::model::LocalTrack { id: format!("yt:{i:09}"), file_name: format!("{i}.m4a"), title: format!("T{i}"), artist: format!("A{i}"), album: format!("Album {i:03}"), duration_sec: 2, ..Default::default() }
    }).collect();
    let core = melodyx::core::Core::open();
    core.lib.lock().unwrap().tracks = tracks;
    let mut h = Harness::builder().with_size(egui::vec2(1240.0, 820.0)).with_pixels_per_point(1.0).build_eframe(|cc| melodyx::ui::App::new(cc, core.clone()));
    h.run_steps(4);
    let avant = rss();
    h.get_by_label("Albums").click();
    let mut pic = 0;
    for i in 0..900 {
        h.hover_at(egui::pos2(700.0, 400.0));
        h.event(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, -30.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel, modifiers: Default::default() });
        h.run_steps(1);
        std::thread::sleep(std::time::Duration::from_millis(10));
        if i % 50 == 0 { pic = pic.max(rss()) }
    }
    println!("mémoire : {avant} Mo au départ, {} Mo après 400 pochettes (pic {pic})", rss());
}
