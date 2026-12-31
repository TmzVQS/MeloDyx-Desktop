//! Titres accentués sur un disque qui décompose les accents, et suppression des copies en double.
use melodyx::library::Library;
use melodyx::model::*;
use std::path::PathBuf;

const NFC: &str = "C\u{e9}line - \u{c9}t\u{e9}.m4a";
const NFD: &str = "Ce\u{301}line - E\u{301}te\u{301}.m4a";

/// MELO_DISQUE : dossier d'essai sur un vrai disque HFS+ (sinon, dossier temporaire du système).
fn dossiers() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let t = match std::env::var("MELO_DISQUE") { Ok(d) => tempfile::tempdir_in(d).unwrap(), _ => tempfile::tempdir().unwrap() };
    let (d, m) = (t.path().join("donnees"), t.path().join("musique"));
    std::fs::create_dir_all(&m).unwrap();
    (t, d, m)
}

fn titre(id: &str, fichier: &str, ajout: i64) -> LocalTrack {
    LocalTrack { id: id.into(), file_name: fichier.into(), title: "\u{c9}t\u{e9}".into(), artist: "C\u{e9}line".into(), duration_sec: 200, added_at: ajout, bitrate_kbps: 128, ..Default::default() }
}

fn chanson(id: &str) -> Song { Song { id: id.into(), title: "\u{c9}t\u{e9}".into(), artist: "C\u{e9}line".into(), dur: 200, ..Default::default() } }

#[test]
fn accents_decomposes_restent_connus() {
    let (_t, d, m) = dossiers();
    std::fs::write(m.join(NFD), b"x").unwrap();
    let mut l = Library::open(d, m);
    l.add_track(titre("abc", NFC, 1));
    for _ in 0..3 { assert_eq!(l.scan(), 0) }
    assert_eq!(l.tracks.len(), 1);
    assert_eq!(l.tracks[0].id, "abc");
    assert!(l.path_of(&l.tracks[0]).exists());
}

#[test]
fn identite_perdue_retrouvee() {
    let (_t, d, m) = dossiers();
    let copie = NFC.replace(".m4a", " (2).m4a");
    for n in [NFC, &copie] { std::fs::write(m.join(n), b"x").unwrap() }
    let mut l = Library::open(d, m);
    let p = l.create("Liste", &[chanson("abc")]);
    l.add_track(titre("local:2", &copie, 1));
    l.add_track(titre("local:1", NFC, 2));
    l.scan();
    assert_eq!(l.track("abc").unwrap().file_name, NFC, "le fichier d'origine, pas la copie");
    assert!(l.missing_any(&[chanson("abc")]).is_empty(), "plus rien à retélécharger");
    assert_eq!(l.playlist(&p).unwrap().entries.len(), 1);
}

#[test]
fn garder_une_copie_garde_le_lien_et_les_playlists() {
    let (_t, d, m) = dossiers();
    let noms: Vec<String> = std::iter::once(NFC.to_string()).chain((2..=40).map(|k| NFC.replace(".m4a", &format!(" ({k}).m4a")))).collect();
    let live = "Celine - Ete (Live).m4a";
    for n in noms.iter().map(String::as_str).chain([live]) { std::fs::write(m.join(n), b"x").unwrap() }
    let mut l = Library::open(d, m.clone());
    let p = l.create("Liste", &[chanson("abc")]);
    // La meilleure copie a perdu son lien ; une autre l'a
    for (i, n) in noms.iter().enumerate() {
        let mut t = titre(&if i == 7 { "abc".into() } else { format!("local:{i}") }, n, i as i64);
        if i == 0 { t.bitrate_kbps = 256 }
        l.add_track(t);
    }
    let mut autre = titre("live", live, 1);
    autre.title = "\u{c9}t\u{e9} (Live)".into();
    l.add_track(autre);
    let g = l.duplicates();
    assert_eq!((g.len(), g[0].len()), (1, 40));
    l.keep_all(&[(g[0][0].id.clone(), g[0][1..].iter().map(|t| t.id.clone()).collect())]);
    assert_eq!(l.track("abc").unwrap().file_name, NFC);
    assert_eq!(l.tracks.len(), 2, "la copie gardée et la version live");
    assert_eq!(std::fs::read_dir(&m).unwrap().count(), 2);
    assert_eq!(l.playlist(&p).unwrap().entries[0].id, "abc");
    assert!(l.deleted.is_empty(), "rien à effacer sur les autres appareils");
    assert!(l.duplicates().is_empty());
}

/// Sur une copie des données réelles : MELO_COPIE (données) et MELO_NOMS (dossier de fichiers factices).
#[test]
#[ignore]
fn donnees_reelles() {
    let mut l = Library::open(std::env::var("MELO_COPIE").unwrap().into(), std::env::var("MELO_NOMS").unwrap().into());
    let etat = |l: &Library, quand: &str| {
        let ids = l.ids();
        let manque: std::collections::HashSet<_> = l.playlists.iter().flat_map(|p| &p.entries).filter(|e| !ids.contains(&e.id)).map(|e| &e.id).collect();
        let g = l.duplicates();
        println!("{quand}: {} titres, {} sans lien, {} absents des playlists, {} groupes, {} copies, {} suppressions", l.tracks.len(),
            l.tracks.iter().filter(|t| t.id.starts_with("local:")).count(), manque.len(), g.len(), g.iter().map(|g| g.len() - 1).sum::<usize>(), l.deleted.len());
    };
    etat(&l, "avant");
    let t = std::time::Instant::now(); println!("ajoutés {} en {:?}", l.scan(), t.elapsed()); etat(&l, "analyse");
    println!("ajoutés {}", l.scan()); etat(&l, "analyse 2");
    let c: Vec<_> = l.duplicates().iter().map(|g| (g[0].id.clone(), g[1..].iter().map(|t| t.id.clone()).collect())).collect();
    let t = std::time::Instant::now(); l.keep_all(&c); println!("nettoyage en {:?}", t.elapsed()); etat(&l, "nettoyé");
    for g in l.duplicates() { println!("reste :"); for t in g { println!("  {} | {} | {} | {} s | {} o | {}", t.id, t.title, t.artist, t.duration_sec, t.size_bytes, t.file_name) } }
}

/// Rendu de la page (images dans MELO_APERCU).
#[test]
#[ignore]
fn page_doublons() {
    use egui_kittest::kittest::Queryable;
    let (t, _, m) = dossiers();
    unsafe { for v in ["HOME", "XDG_DATA_HOME", "APPDATA"] { std::env::set_var(v, t.path()) } std::env::set_var("MELO_NO_MEDIA", "1"); }
    let core = melodyx::core::Core::open();
    {
        let mut l = core.lib.lock().unwrap();
        l.music_dir = m.clone();
        for k in 1..=9 {
            let n = NFC.replace(".m4a", &format!(" ({k}).m4a"));
            std::fs::write(m.join(&n), b"x").unwrap();
            l.add_track(titre(&format!("id{k}"), &n, k));
        }
    }
    let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1240.0, 820.0)).build_eframe(|cc| melodyx::ui::App::new(cc, core.clone()));
    let attendre = |h: &mut egui_kittest::Harness<'_, melodyx::ui::App>| for _ in 0..30 { h.run_steps(1); std::thread::sleep(std::time::Duration::from_millis(16)) };
    attendre(&mut h);
    h.get_by(|n| n.label().is_some_and(|l| l.starts_with("Doublons"))).click();
    attendre(&mut h);
    let out = std::env::var("MELO_APERCU").map(PathBuf::from).unwrap_or(std::env::temp_dir());
    h.render().unwrap().save(out.join("doublons.png")).unwrap();
    h.get_by(|n| n.label().is_some_and(|l| l.contains("Garder la meilleure copie partout"))).click();
    attendre(&mut h);
    h.render().unwrap().save(out.join("doublons-confirmer.png")).unwrap();
    h.get_by_label("Supprimer").click();
    attendre(&mut h);
    assert_eq!(core.lib.lock().unwrap().tracks.len(), 1);
}

/// La boucle de fin décembre 2026 : téléchargé, relu sur le disque, redemandé… Lancer aussi sur un disque HFS+
/// (MELO_DISQUE=/Volumes/…), qui rend les accents décomposés.
#[test]
fn telecharger_et_relire_en_boucle() {
    use unicode_normalization::UnicodeNormalization;
    let t = match std::env::var("MELO_DISQUE") { Ok(d) => tempfile::tempdir_in(d).unwrap(), _ => tempfile::tempdir().unwrap() };
    let m = t.path().join("musique");
    std::fs::create_dir_all(&m).unwrap();
    let mut l = Library::open(t.path().join("donnees"), m.clone());
    let titres = ["J'irai où tu iras", "Óró Sé Do Bheatha Bhaile", "Álomkeringő", "ガラスのベッド", "四川省（PSバージョン）", "Sarà perché ti amo"];
    let songs: Vec<Song> = titres.iter().enumerate().map(|(i, x)| Song { id: format!("yt{i}"), title: x.to_string(), artist: "Céline".into(), dur: 200 + 20 * i as i64, ..Default::default() }).collect();
    l.create("Liste", &songs);
    let mut telecharges = 0;
    for tour in 0..20 {
        for s in l.missing(&songs) {
            telecharges += 1;
            let tmp = melodyx::library::hidden_name(&m, "m4a");
            std::fs::write(&tmp, s.id.as_bytes()).unwrap();
            l.store(LocalTrack { id: s.id.clone(), file_name: s.file_name("m4a"), title: s.title.clone(), artist: s.artist.clone(), duration_sec: s.dur, added_at: 1, ..Default::default() }, &tmp).unwrap();
        }
        // Un tour sur deux, le disque rend les noms décomposés (ce que fait HFS+)
        if tour % 2 == 0 {
            for e in std::fs::read_dir(&m).unwrap().flatten() {
                let n: String = e.file_name().to_string_lossy().nfd().collect();
                if e.file_name().to_string_lossy() != n { std::fs::rename(e.path(), m.join(".x")).unwrap(); std::fs::rename(m.join(".x"), m.join(n)).unwrap(); }
            }
        }
        l.scan();
        if tour == 10 { l = Library::open(t.path().join("donnees"), m.clone()); }
    }
    assert_eq!(telecharges, titres.len(), "chaque titre une seule fois");
    assert_eq!((l.tracks.len(), std::fs::read_dir(&m).unwrap().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "m4a")).count()), (titres.len(), titres.len()));
    assert!(l.tracks.iter().all(|t| t.id.starts_with("yt")), "liens YouTube gardés");
}

#[test]
fn coupe_circuit() {
    use melodyx::downloads::Downloads;
    let t = tempfile::tempdir().unwrap();
    let f = t.path().join("telecharges-24h.json");
    assert!(!Downloads::runaway(&f, "a", 1000));
    Downloads::note_done(&f, "a", 1000);
    assert!(!Downloads::runaway(&f, "a", 2000));
    Downloads::note_done(&f, "a", 2000);
    assert!(Downloads::runaway(&f, "a", 3000) && !Downloads::runaway(&f, "b", 3000));
    assert!(!Downloads::runaway(&f, "a", 86_400_000 + 2500), "le lendemain, de nouveau possible");
}
