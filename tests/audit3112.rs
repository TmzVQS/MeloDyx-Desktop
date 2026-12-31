//! Bugs trouvés à l'audit du 31/12/2026.
use melodyx::library::Library;
use melodyx::model::*;
use std::collections::HashSet;
use std::path::Path;

fn tr(id: &str, f: &str, titre: &str, dur: i64) -> LocalTrack {
    LocalTrack { id: id.into(), file_name: f.into(), title: titre.into(), artist: "X".into(), duration_sec: dur, size_bytes: dur * 1000 + id.len() as i64, added_at: 1000, ..Default::default() }
}
fn disque() -> tempfile::TempDir { match std::env::var("MELO_DISQUE") { Ok(d) => tempfile::tempdir_in(d).unwrap(), _ => tempfile::tempdir().unwrap() } }
fn lib(t: &Path, n: usize) -> Library {
    let m = t.join("m");
    std::fs::create_dir_all(&m).unwrap();
    let mut l = Library::open(t.join("d"), m.clone());
    for i in 0..n { let f = format!("T{i}.m4a"); std::fs::write(m.join(&f), b"x").unwrap(); l.tracks.push(tr(&format!("id{i}"), &f, &format!("Titre {i}"), 200)); }
    l.save_tracks();
    l
}
fn ranger(l: &mut Library, t: LocalTrack) -> bool {
    let tmp = melodyx::library::hidden_name(&l.music_dir, "m4a");
    std::fs::write(&tmp, b"y").unwrap();
    l.store(t, &tmp).unwrap()
}

#[test]
fn un_fichier_dans_un_dossier_vide_ne_vide_pas_la_bibliotheque() {
    let t = disque();
    let mut l = lib(t.path(), 100);
    l.scan();
    let vide = t.path().join("vide");
    std::fs::create_dir_all(&vide).unwrap();
    let vrai = std::mem::replace(&mut l.music_dir, vide);
    assert!(ranger(&mut l, tr("neuf", "Neuf.m4a", "Neuf", 99)));
    for _ in 0..3 { l.scan(); }
    assert_eq!(l.tracks.len(), 101);
    l.music_dir = vrai;
    l.scan();
    assert_eq!(l.tracks.len(), 100, "seul le fichier resté dans l'autre dossier part");
    assert!(l.tracks.iter().all(|t| t.id.starts_with("id")), "liens gardés");
    // Vraiment effacés à la main dans le bon dossier : retirés
    for i in 0..60 { std::fs::remove_file(l.music_dir.join(format!("T{i}.m4a"))).unwrap(); }
    l.scan();
    assert_eq!(l.tracks.len(), 40);
}

#[test]
fn signes_japonais_de_compatibilite() {
    let t = disque();
    let mut l = lib(t.path(), 0);
    let f = "\u{fa19}\u{fa1b} \u{212b}ngstr\u{f6}m.m4a";
    std::fs::write(l.music_dir.join(f), b"x").unwrap();
    l.tracks.push(tr("a", f, "Dieu", 200));
    l.set_edit(f, TrackEdit { title: Some("Corrigé".into()), ..Default::default() });
    for _ in 0..3 { assert_eq!(l.scan(), 0); }
    assert!(l.path_of(&l.tracks[0]).is_file());
    assert_eq!(l.display(&l.tracks[0]).title, "Corrigé");
    assert_eq!(l.delete_tracks(&HashSet::from(["a".to_string()])), 1);
    assert_eq!(l.scan(), 0);
    assert!(l.tracks.is_empty());
}

#[test]
fn correction_recue_avant_le_fichier() {
    let t = disque();
    let mut l = lib(t.path(), 1);
    l.set_edit("A - T.m4a", TrackEdit { title: Some("Bon titre".into()), ..Default::default() });
    assert!(ranger(&mut l, tr("b", "A - T.m4a", "Mauvais", 150)));
    assert_eq!(l.display_of("b").unwrap().title, "Bon titre");
    // Supprimé : un autre morceau au même nom n'hérite pas de la correction
    l.delete_tracks(&HashSet::from(["b".to_string()]));
    assert!(ranger(&mut l, tr("c", "A - T.m4a", "Autre", 90)));
    assert_eq!(l.display_of("c").unwrap().title, "Autre");
}

#[test]
fn anciennes_corrections_aux_accents_decomposes() {
    let t = disque();
    let d = t.path().join("d");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("track_edits.json"), "{\"E\u{301}te\u{301}.m4a\":{\"title\":\"Corrigé\",\"at\":5}}").unwrap();
    let mut l = Library::open(d, t.path().join("m"));
    l.tracks.push(tr("a", "\u{c9}t\u{e9}.m4a", "x", 100));
    assert_eq!(l.display(&l.tracks[0]).title, "Corrigé");
}

#[test]
fn copie_gardee_disparue() {
    let t = disque();
    let mut l = lib(t.path(), 5);
    l.delete_tracks(&HashSet::from(["id0".to_string()]));
    assert_eq!(l.keep_all(&[("id0".into(), vec!["id1".into(), "id2".into()])]), 0);
    assert_eq!(l.tracks.len(), 4);
}

#[test]
fn deja_la_sous_un_autre_lien() {
    let t = disque();
    let mut l = lib(t.path(), 0);
    ranger(&mut l, tr("audio", "a.m4a", "Titre", 230));
    let s = Song { id: "clip".into(), title: "Titre".into(), artist: "X".into(), dur: 236, ..Default::default() };
    l.create("P", &[s.clone()]);
    let recu = tr("clip", "b.m4a", "Titre", 231);
    assert!(!ranger(&mut l, recu.clone()));
    let id = l.same_as(&recu).unwrap();
    l.relink("clip", &id);
    let p = l.playlists.iter().find(|p| p.name == "P").unwrap();
    assert_eq!(p.entries.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["audio"]);
}

#[test]
fn playlist_supprimee_ailleurs_ne_revient_pas() {
    let t = disque();
    let mut l = lib(t.path(), 0);
    let s = |i: &str| Song { id: i.into(), title: i.into(), artist: "X".into(), dur: 100, ..Default::default() };
    let (id, _) = l.save_imported("S", "yt:PL1", &[s("a")], None);
    let avant = l.playlist(&id).unwrap().updated;
    l.save_source("S", "yt:PL1", &[s("a"), s("b")], None, true);
    let p = l.playlist(&id).unwrap();
    assert_eq!((p.entries.len(), p.updated), (2, avant + 1));
}

#[test]
fn numeros_d_opus() {
    assert!(!same_song(("Prélude (Op. 28 No. 4)", "Chopin", 120), ("Prélude (Op. 28 No. 7)", "Chopin", 121), 3));
    assert!(same_song(("Prélude (Op. 28 No. 4)", "Chopin", 120), ("Prélude (op 28, no 4)", "Chopin", 121), 3));
}

