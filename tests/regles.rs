//! Règles communes avec l'iPhone et l'iPad : ni doublon, ni titre perdu, ni retour de ce qui a été effacé.
use melodyx::library::{hidden_name, Library};
use melodyx::merge::Backup;
use melodyx::model::*;
use melodyx::sync::{wanted, SongIndex};
use std::collections::HashSet;

fn lib() -> (tempfile::TempDir, Library) {
    let t = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(t.path().join("musique")).unwrap();
    let l = Library::open(t.path().join("donnees"), t.path().join("musique"));
    (t, l)
}
fn song(id: &str, title: &str, artist: &str, dur: i64) -> Song { Song { id: id.into(), title: title.into(), artist: artist.into(), dur, ..Default::default() } }
fn put(l: &mut Library, id: &str, file: &str, title: &str, artist: &str, dur: i64) {
    std::fs::write(l.music_dir.join(file), b"x").unwrap();
    l.add_track(LocalTrack { id: id.into(), file_name: file.into(), title: title.into(), artist: artist.into(), duration_sec: dur, added_at: 1, ..Default::default() });
}
fn info(id: &str, title: &str, artist: &str, dur: i64, size: i64) -> TrackInfo {
    TrackInfo { id: id.into(), name: format!("{title}.m4a"), title: title.into(), artist: artist.into(), dur, size, ext: "m4a".into(), ..Default::default() }
}
fn set(ids: &[&str]) -> HashSet<String> { ids.iter().map(|s| s.to_string()).collect() }
fn sync(a: &mut Library, b: &mut Library) {
    let m = Backup::merged(&b.export(None, Default::default()), &a.export(None, Default::default()));
    let m = Backup::parse(&serde_json::to_vec(&m.to_json()).unwrap()).unwrap();
    b.apply(&m); a.apply(&m);
}

#[test]
fn versions_et_artistes() {
    let i = SongIndex::new([("Titre (2011 Remaster)", "André Rieu, Johann Strauss Orchestra", 200)]);
    assert!(i.has("Titre", "Andre Rieu", 202));
    assert!(!i.has("Titre (Instrumental)", "André Rieu", 200), "un instrumental est un autre morceau");
    assert!(!i.has("Titre", "André", 230));
    assert_eq!(title_key("Suite (Part 2)"), "suite#partie 2");
    assert_eq!(norm("Ｆｕｌｌ　Été"), "full ete");
    assert_eq!(norm("ガラス"), "ガラス", "les signes japonais restent");
    let long = Song { title: "あ".repeat(120), ..song("x", "", "", 1) }.file_name("m4a");
    assert!(long.len() <= 210 && long.ends_with(".m4a"));
}

#[test]
fn une_seule_copie_demandee() {
    let theirs = [info("local:1", "しずく - Shizuku", "Miwako", 258, 4_000_000), info("abc", "Shizuku", "Miwako", 258, 4_000_000), info("def", "Autre", "Miwako", 100, 2_000_000)];
    let ids: Vec<String> = wanted("all", &HashSet::new(), &SongIndex::default(), &theirs, &[], |_| true).into_iter().map(|t| t.id).collect();
    assert_eq!(ids, ["abc", "def"]);
    let list = TrackInfo::list(br#"[{"id":"a","name":"A.m4a"},{"name":"sans id"},{"id":"b","title":3}]"#).unwrap();
    assert_eq!((list.len(), list[0].ext.as_str()), (1, "m4a"), "une fiche abîmée ne bloque pas les autres");
}

#[test]
fn rangement_sans_doublon() {
    let (_t, mut l) = lib();
    let tmp = |l: &Library| { let p = hidden_name(&l.music_dir, "m4a"); std::fs::write(&p, b"son").unwrap(); p };
    let t = |id: &str, title: &str| LocalTrack { id: id.into(), file_name: "A - T.m4a".into(), title: title.into(), artist: "A".into(), duration_sec: 200, added_at: 5, ..Default::default() };
    let p = tmp(&l);
    assert_eq!(l.scan(), 0, "fichier pas encore complet : ignoré");
    assert!(l.store(t("abc", "T"), &p).unwrap());
    let p = tmp(&l);
    assert!(!l.store(t("xyz", "T"), &p).unwrap(), "le même son est déjà là");
    let p = tmp(&l);
    assert!(l.store(t("live", "T (Live)"), &p).unwrap());
    assert_eq!(l.track("live").unwrap().file_name, "A - T (2).m4a");
    assert_eq!(std::fs::read_dir(&l.music_dir).unwrap().flatten().filter(|e| !e.file_name().to_string_lossy().starts_with('.')).count(), 2);
    assert_eq!((l.scan(), l.tracks.len()), (0, 2));
}

#[test]
fn doublon_retire_ailleurs() {
    let (_a, mut a) = lib();
    let (_b, mut b) = lib();
    let p = a.create("Liste", &[song("x", "T", "A", 200)]);
    put(&mut a, "x", "1.m4a", "T", "A", 200);
    put(&mut a, "y", "2.m4a", "T", "A", 200);
    put(&mut b, "x", "1.m4a", "T", "A", 200);
    sync(&mut a, &mut b);
    assert_eq!(a.delete_tracks(&set(&["x"])), 1);
    assert_eq!(a.playlist(&p).unwrap().entries[0].id, "y", "la playlist passe à la copie gardée");
    sync(&mut a, &mut b);
    assert!(b.has("x"), "seul exemplaire de l'autre appareil : gardé");
    let e = &b.playlist(&p).unwrap().entries;
    assert_eq!(e.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["y"], "ni perdu, ni en double");
    // Vraie suppression : partout
    a.delete_tracks(&set(&["y"]));
    sync(&mut a, &mut b);
    assert!(!b.has("x") && b.playlist(&p).unwrap().entries.is_empty());
}

#[test]
fn lien_change_sans_revenir() {
    let (_a, mut a) = lib();
    let (_b, mut b) = lib();
    let p = a.create("Liste", &[song("local:1", "T", "A", 200), song("z", "Z", "A", 100)]);
    a.record_listen(&song("local:1", "T", "A", 200));
    sync(&mut a, &mut b);
    a.relink("local:1", "yt");
    sync(&mut a, &mut b);
    for l in [&a, &b] {
        assert_eq!(l.playlist(&p).unwrap().entries.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["yt", "z"]);
        assert_eq!((l.stats.len(), l.stats["yt"].n, l.listens.len()), (1, 1, 1), "une écoute, pas deux");
    }
}

#[test]
fn historique_efface_partout() {
    let (_a, mut a) = lib();
    let (_b, mut b) = lib();
    a.record_listen(&song("x", "T", "A", 200));
    sync(&mut a, &mut b);
    std::thread::sleep(std::time::Duration::from_millis(5));
    let copie = b.export(None, Default::default());
    a.clear_history(0);
    std::thread::sleep(std::time::Duration::from_millis(5));
    sync(&mut a, &mut b);
    assert!(a.listens.is_empty() && b.listens.is_empty() && b.stats.is_empty());
    let (d, m) = (b.data_dir.clone(), b.music_dir.clone());
    assert!(!Library::open(d, m).cleared.is_empty(), "retenu au redémarrage");
    // Importer une sauvegarde les fait revenir
    b.import(&copie, true, None);
    assert_eq!(b.listens.len(), 1);
    sync(&mut a, &mut b);
    assert_eq!(a.listens.len(), 1);
}

#[test]
fn correction_annulee_partout() {
    let (_a, mut a) = lib();
    let (_b, mut b) = lib();
    put(&mut a, "x", "1.m4a", "T", "A", 200);
    a.set_edit("1.m4a", TrackEdit { title: Some("Mieux".into()), ..Default::default() });
    sync(&mut a, &mut b);
    std::thread::sleep(std::time::Duration::from_millis(3));
    a.set_edit("1.m4a", TrackEdit { title: Some("  ".into()), ..Default::default() });
    sync(&mut a, &mut b);
    assert!(b.edits["1.m4a"].is_empty());
    assert_eq!(a.display_of("x").unwrap().title, "T");
}

#[test]
fn rien_de_perdu_pendant_un_echange() {
    let (_a, mut a) = lib();
    let p = a.create("Liste", &[song("1", "Un", "A", 100)]);
    let parti = a.export(None, Default::default());
    a.add(&p, &[song("2", "Deux", "A", 100)]);
    a.record_listen(&song("2", "Deux", "A", 100));
    a.apply(&parti);
    assert_eq!((a.playlist(&p).unwrap().entries.len(), a.listens.len()), (2, 1));
    let v = a.version;
    a.apply(&parti);
    assert_eq!(a.version, v, "rien de changé : rien de réécrit");
}

#[test]
fn corbeille_et_restauration() {
    let (_a, mut a) = lib();
    let (_b, mut b) = lib();
    let p = a.create("Liste", &[song("1", "Un", "A", 100)]);
    sync(&mut a, &mut b);
    // Jetée depuis plus de 30 jours : l'appareil resté éteint ne la ramène pas
    a.delete_playlist(&p);
    let vieux = now_ms() - 31 * 86_400_000;
    for l in [&mut a, &mut b] { for x in l.trash.iter_mut().chain(l.playlists.iter_mut()).filter(|x| x.id == p) { x.updated = vieux - 1; } }
    a.trash[0].deleted_at = vieux; a.trash[0].updated = vieux;
    a.save_playlists();
    let (d, m) = (a.data_dir.clone(), a.music_dir.clone());
    let mut a = Library::open(d, m);
    sync(&mut a, &mut b);
    assert!(a.playlist(&p).is_none() && b.playlist(&p).is_none());
    // Une sauvegarde restaurée l'emporte, même sur une playlist effacée
    let mut s = Backup::default();
    s.playlists.push(Playlist { id: p.clone(), name: "Liste".into(), updated: 5, entries: vec![Entry::of(&song("1", "Un", "A", 100), 5)], ..Default::default() });
    a.import(&s, false, None);
    sync(&mut a, &mut b);
    assert_eq!(b.playlist(&p).unwrap().entries.len(), 1);
}

#[test]
fn disque_debranche() {
    let (t, mut l) = lib();
    for i in 0..6 { put(&mut l, &format!("id{i}"), &format!("{i}.m4a"), &format!("T{i}"), "A", 100 + i) }
    let (m, loin) = (l.music_dir.clone(), t.path().join("ailleurs"));
    std::fs::rename(&m, &loin).unwrap();
    assert_eq!(l.delete_tracks(&set(&["id0"])), 0);
    l.scan();
    std::fs::create_dir(&m).unwrap();
    l.scan();
    assert_eq!(l.tracks.len(), 6, "dossier vide à la place du disque : rien n'est oublié");
    std::fs::remove_dir(&m).unwrap();
    std::fs::rename(&loin, &m).unwrap();
    assert_eq!((l.scan(), l.has("id0")), (0, true));
}

#[test]
fn fichier_relie_par_l_autre_appareil() {
    let (_t, mut l) = lib();
    put(&mut l, "local:1", "A - T (2).m4a", "T", "A", 200);
    assert_eq!(l.adopt(&[info("yt", "A - T", "A", 201, 0)]), 1);
    assert!(l.has("yt"));
}

#[test]
fn meme_fichier_sous_deux_noms() {
    let (_t, mut l) = lib();
    for (id, f, titre) in [("yt", "a.m4a", "しずく - Shizuku"), ("local:1", "b.m4a", "Shizuku"), ("inst", "c.m4a", "Shizuku (Instrumental)")] {
        put(&mut l, id, f, titre, "Miwako", 258);
        l.tracks.last_mut().unwrap().size_bytes = if id == "inst" { 4_000_001 } else { 4_000_000 };
    }
    let g = l.duplicates();
    assert_eq!(g.len(), 1);
    assert_eq!(g[0].iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["yt", "local:1"]);
}

#[test]
fn meme_lien_partage_deux_fois() {
    use melodyx::services::source_key as k;
    assert_eq!(k("https://open.spotify.com/intl-fr/playlist/abc?si=1"), k("https://open.spotify.com/playlist/abc?si=2"));
    assert_eq!(k("https://music.apple.com/fr/album/x/12?i=34&uo=4"), "https://music.apple.com/fr/album/x/12?i=34");
}

/// Copies des données de l'iPad ou de l'ordinateur (MELO_COPIES=dossier1:dossier2), jamais les vraies.
#[test]
#[ignore]
fn copies_reelles() {
    let dirs = std::env::var("MELO_COPIES").unwrap();
    let mut libs: Vec<(tempfile::TempDir, Library)> = dirs.split(':').map(|src| {
        let t = tempfile::tempdir().unwrap();
        let (d, m) = (t.path().join("donnees"), t.path().join("musique"));
        std::fs::create_dir_all(&d).unwrap(); std::fs::create_dir_all(&m).unwrap();
        for f in std::fs::read_dir(src).unwrap().flatten().filter(|f| f.path().is_file()) { std::fs::copy(f.path(), d.join(f.file_name())).unwrap(); }
        let l = Library::open(d, m.clone());
        for x in &l.tracks { std::fs::File::create(m.join(&x.file_name)).unwrap().set_len(x.size_bytes as u64).unwrap(); }
        (t, l)
    }).collect();
    let etat = |l: &Library, n: &str| println!("{n}: {} morceaux, {} en trop, {} playlists, {} titres, {} écoutes", l.tracks.len(), l.duplicates().iter().map(|g| g.len() - 1).sum::<usize>(),
        l.playlists.len(), l.playlists.iter().map(|p| p.entries.len()).sum::<usize>(), l.listens.len());
    for (i, (_, l)) in libs.iter_mut().enumerate() { etat(l, &format!("{i} avant")); l.scan(); etat(l, &format!("{i} relu")) }
    let titres = |l: &Library| -> HashSet<(String, String)> { l.playlists.iter().flat_map(|p| p.entries.iter().map(|e| (p.id.clone(), title_key(&e.title)))).collect() };
    let sons = |l: &Library| -> HashSet<String> { l.tracks.iter().map(|t| norm(&main_artist(&t.artist)) + "|" + &t.size_bytes.to_string()).collect() };
    let (mut x, mut y) = { let mut it = libs.into_iter(); (it.next().unwrap(), it.next().unwrap()) };
    let (av, sx, sy) = (titres(&x.1), sons(&x.1), sons(&y.1));
    let t = std::time::Instant::now();
    sync(&mut x.1, &mut y.1);
    println!("fusion et enregistrement des deux : {:?}", t.elapsed());
    for k in 0..2 {
        for l in [&mut x.1, &mut y.1] {
            let c: Vec<_> = l.duplicates().iter().map(|g| (g[0].id.clone(), g[1..].iter().map(|t| t.id.clone()).collect())).collect();
            for g in l.duplicates() { for t in &g[1..] { if t.size_bytes != g[0].size_bytes || title_key(&t.title) != title_key(&g[0].title) || t.artist != g[0].artist {
                println!("  {} | {} | {} s | {} o  =>  {} | {} | {} s | {} o", t.title, t.artist, t.duration_sec, t.size_bytes, g[0].title, g[0].artist, g[0].duration_sec, g[0].size_bytes) } } }
            println!("tour {k} : {} supprimés", if c.is_empty() { 0 } else { l.keep_all(&c) });
        }
        sync(&mut x.1, &mut y.1); sync(&mut x.1, &mut y.1);
        etat(&x.1, "0"); etat(&y.1, "1");
    }
    let perdu: Vec<_> = av.difference(&titres(&x.1)).cloned().collect();
    println!("titres absents des playlists après : {perdu:?}");
    println!("sons disparus : {:?} {:?}", sx.difference(&sons(&x.1)).collect::<Vec<_>>(), sy.difference(&sons(&y.1)).collect::<Vec<_>>());
    let v = x.1.version;
    sync(&mut x.1, &mut y.1);
    assert_eq!(x.1.version, v, "stable");
    assert_eq!(x.1.duplicates().len() + y.1.duplicates().len(), 0);
}
