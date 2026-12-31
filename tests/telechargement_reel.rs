//! Vrai téléchargement et mise à jour d'une playlist depuis sa source, dans un dossier temporaire
//! (MELO_OUTILS=dossier outils de l'appli, cargo test --test telechargement_reel -- --ignored --nocapture).
use melodyx::core::Core;
use melodyx::model::*;

#[test]
#[ignore]
fn telechargement_reel() {
    let home = tempfile::tempdir().unwrap();
    unsafe { for v in ["HOME", "XDG_DATA_HOME", "APPDATA"] { std::env::set_var(v, home.path()) } std::env::set_var("MELO_NO_MEDIA", "1") }
    let data = directories::ProjectDirs::from("io.github", "tmzvqs", "MeloDyx").unwrap().data_dir().to_path_buf();
    assert!(data.starts_with(home.path()));
    std::fs::create_dir_all(&data).unwrap();
    let ok = std::process::Command::new("cp").arg("-R").arg(std::env::var("MELO_OUTILS").expect("MELO_OUTILS")).arg(data.join("outils")).status().unwrap();
    assert!(ok.success());
    let core = Core::open();
    let music = core.lib.lock().unwrap().music_dir.clone();
    assert!(music.starts_with(home.path()), "jamais dans la vraie musique : {}", music.display());

    // Playlist en ligne : les nouveaux titres arrivent, un titre retiré ne revient pas
    let page = melodyx::youtube::playlist("PLFgquLnL59alCl_2TQvOiD5Vgm1hCaGSI").unwrap();
    println!("source : {} titres", page.songs.len());
    let pid = {
        let mut l = core.lib.lock().unwrap();
        let (pid, _) = l.save_imported("Essai", "yt:PLFgquLnL59alCl_2TQvOiD5Vgm1hCaGSI", &page.songs[..3], Some(false));
        l.remove(&pid, &[page.songs[0].id.clone()].into_iter().collect());
        let p = l.playlists.iter_mut().find(|p| p.id == pid).unwrap();
        p.auto_sync = true; p.last_sync = 0;
        pid
    };
    core.refresh_sources();
    {
        let l = core.lib.lock().unwrap();
        let p = l.playlist(&pid).unwrap();
        println!("après mise à jour : {} titres", p.entries.len());
        assert!(p.entries.len() > 3 && !p.entries.iter().any(|e| e.id == page.songs[0].id));
    }

    core.start();
    let s = Song { id: "FGBhQbmPwH8".into(), title: "One More Time".into(), artist: "Daft Punk".into(), dur: 0, ..Default::default() };
    assert_eq!(core.enqueue(vec![s.clone()]), 1);
    let t = std::time::Instant::now();
    while !core.lib.lock().unwrap().has(&s.id) && t.elapsed().as_secs() < 90 { std::thread::sleep(std::time::Duration::from_millis(200)) }
    let mut l = core.lib.lock().unwrap();
    println!("{:?} {:?}", t.elapsed(), l.tracks);
    assert_eq!(l.tracks.len(), 1);
    assert!(l.path_of(&l.tracks[0]).is_file() && l.tracks[0].duration_sec > 60);
    assert_eq!((l.scan(), l.tracks.len(), std::fs::read_dir(&music).unwrap().flatten().filter(|e| !e.file_name().to_string_lossy().starts_with('.')).count()), (0, 1, 1), "un seul fichier, pas de reste");
    let dur = l.tracks[0].duration_sec;
    drop(l);
    assert_eq!(core.enqueue(vec![s.clone(), Song { id: "autre".into(), dur, ..s }]), 0, "déjà là, aussi sous un autre lien");

    // Page Santé : le fichier est coupé en deux, signalé, et une copie neuve prend sa place
    let (path, fiche) = { let l = core.lib.lock().unwrap(); (l.path_of(&l.tracks[0]), l.tracks[0].clone()) };
    let bon = std::fs::read(&path).unwrap();
    std::fs::write(&path, &bon[..bon.len() / 3]).unwrap();
    core.check_files(false);
    let vu = core.health.summary.lock().unwrap().damaged.clone();
    println!("abîmé : {}", vu[0].1);
    assert_eq!(core.repair(std::slice::from_ref(&fiche.id)), 1);
    let t = std::time::Instant::now();
    while core.downloads.is_queued(&fiche.id) && t.elapsed().as_secs() < 90 {
        assert!(path.is_file(), "l'ancien reste jusqu'au bout");
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    println!("réparé en {:?}, {:?}", t.elapsed(), core.downloads.failed());
    core.check_files(true);
    core.refresh_health();
    assert!(core.health.summary.lock().unwrap().damaged.is_empty());
    let l = core.lib.lock().unwrap();
    assert_eq!((l.tracks.len(), &l.tracks[0].title, l.tracks[0].added_at), (1, &fiche.title, fiche.added_at));
    assert!(std::fs::metadata(l.path_of(&l.tracks[0])).unwrap().len() as usize > bon.len() * 9 / 10);
    assert_eq!(std::fs::read_dir(&music).unwrap().flatten().filter(|e| !e.file_name().to_string_lossy().starts_with('.')).count(), 1);
}
