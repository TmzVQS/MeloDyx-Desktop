//! Page « Santé » : fichiers abîmés, manquants, titres mis de côté, boucles, appareils, journal. Tout se passe dans des
//! dossiers temporaires, avec des morceaux fabriqués par FFmpeg (sans lui, les parties sonores sont passées).
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use melodyx::core::{Core, HostRef};
use melodyx::model::*;
use melodyx::sante::{Kind, Level, full_fault, quick_fault};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// HOME est commun à tout le programme : un seul test à la fois.
static ONE: Mutex<()> = Mutex::new(());

fn ffmpeg() -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" })).find(|p| p.is_file())
}
fn son(out: &Path, secs: u32, extra: &[&str]) {
    let ok = std::process::Command::new(ffmpeg().unwrap()).args(["-loglevel", "error", "-y", "-f", "lavfi", "-i", &format!("sine=frequency=330:duration={secs}")]).args(extra).arg(out).status().unwrap().success();
    assert!(ok, "{out:?}");
}
fn core(home: &Path) -> Arc<Core> {
    unsafe { for k in ["HOME", "XDG_DATA_HOME", "APPDATA", "LOCALAPPDATA", "USERPROFILE"] { std::env::set_var(k, home) } std::env::set_var("MELO_NO_MEDIA", "1") }
    let c = Core::open();
    assert!(c.data_dir.starts_with(home), "jamais les vraies données : {:?}", c.data_dir);
    let music = home.join("musique");
    std::fs::create_dir_all(&music).unwrap();
    c.settings.lock().unwrap().music_dir = Some(music.clone());
    c.settings.lock().unwrap().volume = 0.0;
    c.lib.lock().unwrap().music_dir = music;
    if let Some(f) = ffmpeg() {
        let d = c.tools.ffmpeg();
        std::fs::create_dir_all(d.parent().unwrap()).unwrap();
        #[cfg(unix)] std::os::unix::fs::symlink(f, d).unwrap();
        #[cfg(windows)] std::fs::copy(f, d).map(|_| ()).unwrap();
    }
    c
}
fn fiche(c: &Core, id: &str, name: &str, titre: &str, dur: i64) {
    let mut l = c.lib.lock().unwrap();
    let size = std::fs::metadata(l.music_dir.join(name)).map(|m| m.len() as i64).unwrap_or(0);
    l.add_track(LocalTrack { id: id.into(), file_name: name.into(), title: titre.into(), artist: format!("Artiste {titre}"), duration_sec: dur, size_bytes: size, added_at: now_ms() - 1000, ..Default::default() });
}
fn niveau(c: &Core, k: Kind) -> Level { c.health_lines(0).into_iter().find(|l| l.kind == k).unwrap().level }
fn titre(c: &Core, k: Kind) -> String { c.health_lines(0).into_iter().find(|l| l.kind == k).unwrap().title }

#[test]
fn fichiers_abimes() {
    if ffmpeg().is_none() { eprintln!("FFmpeg absent"); return }
    let d = tempfile::tempdir().unwrap();
    let ff = ffmpeg().unwrap();
    let p = |n: &str| d.path().join(n);
    let bons: [(&str, &[&str]); 6] = [("a.m4a", &["-c:a", "aac"]), ("b.m4a", &["-c:a", "aac", "-movflags", "+faststart"]), ("c.mp3", &["-b:a", "128k"]), ("d.opus", &["-c:a", "libopus"]), ("e.flac", &[]), ("f.wav", &[])];
    for (n, x) in bons {
        son(&p(n), 60, x);
        assert_eq!(quick_fault(&p(n), 60), None, "{n}");
        assert_eq!(full_fault(&ff, &p(n), 60), Ok(None), "{n}");
        // Même coupé, chacun est reconnu, au plus tard à la lecture complète
        let data = std::fs::read(p(n)).unwrap();
        let c = p(&format!("coupe-{n}"));
        std::fs::write(&c, &data[..data.len() / 2]).unwrap();
        let (q, f) = (quick_fault(&c, 60), full_fault(&ff, &c, 60).unwrap());
        eprintln!("{n} coupé : {q:?} / {f:?}");
        assert!(f.is_some(), "{n} coupé");
    }
    std::fs::write(p("vide.m4a"), b"").unwrap();
    assert_eq!(quick_fault(&p("vide.m4a"), 60).as_deref(), Some("fichier vide"));
    std::fs::write(p("page.m4a"), "<html>erreur</html>".repeat(500)).unwrap();
    assert_eq!(quick_fault(&p("page.m4a"), 60).as_deref(), Some("illisible"));
    assert_eq!(full_fault(&ff, &p("page.m4a"), 60).unwrap().as_deref(), Some("illisible"));
    // Milieu écrasé (secteurs perdus) : seule la lecture complète le voit
    let mut data = std::fs::read(p("b.m4a")).unwrap();
    let (a, b) = (data.len() / 3, data.len() * 2 / 3);
    for (i, x) in data[a..b].iter_mut().enumerate() { *x = (i * 7919 % 251) as u8 }
    std::fs::write(p("troue.m4a"), &data).unwrap();
    let f = full_fault(&ff, &p("troue.m4a"), 60).unwrap();
    eprintln!("troué : {f:?}");
    assert!(f.is_some());
}

#[test]
fn verification_et_reparation() {
    // Windows range les données sans regarder HOME : ce test toucherait les vraies
    if cfg!(windows) { return }
    if ffmpeg().is_none() { return }
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let home = tempfile::tempdir().unwrap();
    let c = core(home.path());
    let m = home.path().join("musique");
    son(&m.join("Bon.m4a"), 40, &["-c:a", "aac"]);
    son(&m.join("Été.m4a"), 40, &["-c:a", "aac", "-movflags", "+faststart"]);
    let entier = std::fs::read(m.join("Été.m4a")).unwrap();
    std::fs::write(m.join("Été.m4a"), &entier[..entier.len() / 2]).unwrap();
    fiche(&c, "aaaaaaaaaaa", "Bon.m4a", "Bon", 40);
    fiche(&c, "bbbbbbbbbbb", "Été.m4a", "Été", 40);
    c.lib.lock().unwrap().set_edit("Été.m4a", TrackEdit { title: Some("Été corrigé".into()), at: now_ms(), ..Default::default() });
    c.refresh_health();
    assert_eq!(niveau(&c, Kind::Damaged), Level::Info, "pas encore vérifié");
    c.check_files(false);
    let s = c.health.summary.lock().unwrap().clone();
    assert_eq!(s.damaged.iter().map(|d| d.0.title.as_str()).collect::<Vec<_>>(), ["Été corrigé"]);
    assert_eq!(niveau(&c, Kind::Damaged), Level::Warn);
    assert_eq!(std::fs::read_dir(&m).unwrap().count(), 2, "rien d'écrit ni d'effacé dans la musique");

    // Gardé d'un lancement à l'autre, et pas relu
    c.health.flush();
    assert!(std::fs::read_to_string(c.data_dir.join("sante.json")).unwrap().contains("au lieu de"));
    c.check_files(true);
    assert_eq!(c.health.summary.lock().unwrap().checked_full, 2);
    assert_eq!(*c.health.running.lock().unwrap(), None);

    // Copie neuve demandée : l'ancien fichier reste là en attendant
    assert_eq!(c.repair(&["bbbbbbbbbbb".into()]), 1);
    assert_eq!(c.repair(&["bbbbbbbbbbb".into()]), 1, "redemander ne la perd pas");
    assert_eq!(c.downloads.snapshot().len(), 1);
    assert!(m.join("Été.m4a").exists());
    c.downloads.clear();
    // Elle arrive dans un autre format : même fiche, correction gardée, un seul fichier
    let tmp = melodyx::library::hidden_name(&m, "opus");
    son(&tmp, 40, &["-c:a", "libopus"]);
    let neuf = LocalTrack { id: "bbbbbbbbbbb".into(), file_name: "x.opus".into(), size_bytes: std::fs::metadata(&tmp).unwrap().len() as i64, duration_sec: 40, ..Default::default() };
    let avant = c.lib.lock().unwrap().track("bbbbbbbbbbb").unwrap().added_at;
    c.lib.lock().unwrap().replace_file("bbbbbbbbbbb", &neuf, &tmp).unwrap();
    { let l = c.lib.lock().unwrap(); let t = l.display_of("bbbbbbbbbbb").unwrap(); assert_eq!((t.file_name.as_str(), t.title.as_str(), t.added_at), ("Été.opus", "Été corrigé", avant)); assert_eq!(l.tracks.len(), 2); }
    assert!(m.join("Été.opus").exists() && !m.join("Été.m4a").exists());
    c.check_files(false);
    assert_eq!(niveau(&c, Kind::Damaged), Level::Good);

    // « C'est normal »
    std::fs::write(m.join("Bon.m4a"), b"").unwrap();
    c.check_files(false);
    assert_eq!(niveau(&c, Kind::Damaged), Level::Warn);
    c.accept_file("Bon.m4a");
    assert_eq!(niveau(&c, Kind::Damaged), Level::Good);

    // Disque débranché pendant la vérification : rien n'est conclu
    std::fs::rename(&m, home.path().join("ailleurs")).unwrap();
    c.check_files(true);
    c.lib.lock().unwrap().scan();
    c.refresh_health();
    assert_eq!((niveau(&c, Kind::Disk), niveau(&c, Kind::Missing), niveau(&c, Kind::Damaged)), (Level::Warn, Level::Info, Level::Good));
    assert_eq!(c.lib.lock().unwrap().tracks.len(), 2, "rien n'est oublié");
}

#[test]
fn manquants_mis_de_cote_et_boucles() {
    // Windows range les données sans regarder HOME : ce test toucherait les vraies
    if cfg!(windows) { return }
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let home = tempfile::tempdir().unwrap();
    let c = core(home.path());
    let m = home.path().join("musique");
    for i in 0..8 { std::fs::write(m.join(format!("{i}.m4a")), format!("son {i}")).unwrap(); fiche(&c, &format!("id{i:09}"), &format!("{i}.m4a"), &format!("Titre {i}"), 100 + i * 10) }
    c.lib.lock().unwrap().scan();
    c.refresh_health();
    assert_eq!(niveau(&c, Kind::Missing), Level::Good);
    // Un fichier effacé dans le Finder
    let f3 = std::fs::read(m.join("3.m4a")).unwrap();
    std::fs::remove_file(m.join("3.m4a")).unwrap();
    c.lib.lock().unwrap().scan();
    c.refresh_health();
    assert_eq!(titre(&c, Kind::Missing), "1 fichier manquant");
    // Remis à sa place : plus manquant
    std::fs::write(m.join("3.m4a"), f3).unwrap();
    fiche(&c, "id000000003", "3.m4a", "Titre 3", 130);
    c.refresh_health();
    assert_eq!(niveau(&c, Kind::Missing), Level::Good);
    // Supprimé dans l'appli : c'est voulu, pas « manquant »
    c.lib.lock().unwrap().delete_tracks(&["id000000004".to_string()].into());
    c.lib.lock().unwrap().scan();
    c.refresh_health();
    assert_eq!(niveau(&c, Kind::Missing), Level::Good);
    // Effacé puis oublié
    std::fs::remove_file(m.join("5.m4a")).unwrap();
    c.lib.lock().unwrap().scan();
    c.refresh_health();
    let s = c.health.summary.lock().unwrap().missing.clone();
    assert_eq!(s.len(), 1);
    c.forget_lost(&s);
    assert_eq!(niveau(&c, Kind::Missing), Level::Good);

    // Titre d'une playlist automatique que YouTube refuse
    let x = Song { id: "refuse00001".into(), title: "Introuvable".into(), artist: "Z".into(), dur: 200, ..Default::default() };
    { let mut l = c.lib.lock().unwrap(); let p = l.create("Auto", std::slice::from_ref(&x)); l.playlists.iter_mut().find(|q| q.id == p).unwrap().auto_download = true; l.save_playlists(); }
    c.refresh_health();
    assert_eq!(niveau(&c, Kind::Missing), Level::Warn);
    assert_eq!(c.download_missing_from_playlists(), 1);
    c.downloads.take_next(1).unwrap();
    c.downloads.finished(&x.id, Err("Video unavailable".into()));
    c.refresh_health();
    assert_eq!((niveau(&c, Kind::Blocked), niveau(&c, Kind::Missing)), (Level::Warn, Level::Good), "compté une seule fois");
    c.never_ask(vec![x.clone()]);
    assert_eq!((niveau(&c, Kind::Blocked), niveau(&c, Kind::Missing)), (Level::Good, Level::Good));
    assert_eq!(c.download_missing_from_playlists(), 0, "plus redemandé tout seul");
    assert_eq!(c.alert()["echecs"][0]["id"], "refuse00001", "le téléphone sait qu'il ne viendra pas");
    c.lib.lock().unwrap().scan();
    assert_eq!(c.lib.lock().unwrap().playlists.iter().filter(|p| p.name == "Auto").map(|p| p.entries.len()).sum::<usize>(), 1, "la playlist n'a pas changé");
    let rouvert = Core::open();
    assert!(rouvert.health.is_refused(&x.id), "gardé après un redémarrage");
    assert_eq!(c.enqueue(vec![x.clone()]), 1, "à la main, oui");
    assert!(!c.health.is_refused(&x.id));

    // Boucle arrêtée
    let f = c.data_dir.join("telecharges-24h.json");
    for _ in 0..2 { melodyx::downloads::Downloads::note_done(&f, "id000000001", now_ms()) }
    c.refresh_health();
    assert_eq!(titre(&c, Kind::Loops), "1 téléchargement en boucle");
    c.loops_seen();
    assert_eq!(niveau(&c, Kind::Loops), Level::Good);
}

fn jumelle(a: &Arc<Core>, b: &Arc<Core>, port_b: u16) {
    let key = melodyx::sync::new_key();
    let k = melodyx::sync::b64url(&key);
    let (ma, mb) = (a.me(), b.me());
    a.settings.lock().unwrap().peers = vec![melodyx::sync::Peer { id: mb.id, name: "Bureau".into(), platform: "Linux".into(), key: k.clone(), ip: Some("127.0.0.1".into()), port: Some(port_b), ..Default::default() }];
    b.settings.lock().unwrap().peers = vec![melodyx::sync::Peer { id: ma.id, name: "Portable".into(), platform: "macOS".into(), key: k, ..Default::default() }];
}

#[test]
fn appareils_et_journal() {
    // Windows range les données sans regarder HOME : ce test toucherait les vraies
    if cfg!(windows) { return }
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let (ha, hb) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (a, b) = (core(ha.path()), core(hb.path()));
    for c in [&a, &b] { c.settings.lock().unwrap().scope = "all".into(); c.settings.lock().unwrap().source = "wifi".into() }
    let (ma, mb) = (ha.path().join("musique"), hb.path().join("musique"));
    for i in 0..3 { std::fs::write(ma.join(format!("a{i}.m4a")), format!("son a{i}")).unwrap(); fiche(&a, &format!("aa{i:09}"), &format!("a{i}.m4a"), &format!("De A {i}"), 100 + i * 20) }
    std::fs::write(mb.join("b.m4a"), b"son b").unwrap();
    fiche(&b, "bb000000000", "b.m4a", "De B", 300);
    let srv = melodyx::sync::start_server(Arc::new(HostRef(b.clone())), 0).unwrap();
    jumelle(&a, &b, srv.port);
    let peer = a.settings.lock().unwrap().peers[0].clone();
    a.refresh_health();
    assert_eq!(niveau(&a, Kind::Device(0)), Level::Info, "pas encore comparé");

    a.sync_with(&peer);
    a.refresh_health(); b.refresh_health();
    assert_eq!((a.lib.lock().unwrap().tracks.len(), b.lib.lock().unwrap().tracks.len()), (4, 4));
    assert_eq!(titre(&a, Kind::Device(0)), "Bureau : à jour");
    let (ja, jb) = (a.health.journal(), b.health.journal());
    assert_eq!((ja.len(), ja[0].received, ja[0].sent, ja[0].refused.len()), (1, 1, 3, 0));
    assert_eq!((jb.len(), jb[0].received, jb[0].sent, jb[0].name.as_str()), (1, 3, 1, "Portable"));
    assert_eq!(ja[0].received_titles, ["De B"]);

    // Rien de neuf : pas de ligne en plus
    a.sync_with(&peer);
    assert_eq!(a.health.journal(), ja);

    // Nouveau morceau ici : l'appareil est en retard, puis à jour après l'échange
    std::thread::sleep(std::time::Duration::from_millis(1100));
    std::fs::write(ma.join("n.m4a"), b"son neuf").unwrap();
    fiche(&a, "nn000000000", "n.m4a", "Neuf", 400);
    a.lib.lock().unwrap().tracks.last_mut().unwrap().added_at = now_ms();
    a.refresh_health();
    assert_eq!(titre(&a, Kind::Device(0)), "Bureau : en retard de 1 morceau");
    // Disque de B débranché : refusé, avec la raison, une seule fois même si ça se répète
    std::fs::rename(&mb, hb.path().join("parti")).unwrap();
    for _ in 0..3 { a.sync_with(&peer) }
    a.refresh_health();
    let j = a.health.journal();
    assert_eq!((j.len(), j[0].refused.len(), j[0].refused[0].0.as_str()), (1, 1, "Neuf"), "{j:?}");
    assert_eq!(titre(&a, Kind::Device(0)), "Bureau : en retard de 1 morceau");
    std::fs::rename(hb.path().join("parti"), &mb).unwrap();
    a.sync_with(&peer);
    a.refresh_health();
    assert_eq!(titre(&a, Kind::Device(0)), "Bureau : à jour");
    assert_eq!(a.health.journal()[0].sent, 4);

    // Lancé par l'autre côté : il se met à jour aussi ici
    let sa = melodyx::sync::start_server(Arc::new(HostRef(a.clone())), 0).unwrap();
    { let mut s = b.settings.lock().unwrap(); s.peers[0].ip = Some("127.0.0.1".into()); s.peers[0].port = Some(sa.port) }
    std::fs::write(mb.join("z.m4a"), b"son z").unwrap();
    fiche(&b, "zz000000000", "z.m4a", "Zed", 500);
    let pb = b.settings.lock().unwrap().peers[0].clone();
    b.sync_with(&pb);
    a.refresh_health();
    assert!(a.lib.lock().unwrap().has("zz000000000"));
    assert_eq!(titre(&a, Kind::Device(0)), "Bureau : à jour");
    // Jumelage oublié de l'autre côté
    b.settings.lock().unwrap().peers.clear();
    a.sync_with(&peer);
    assert_eq!(niveau(&a, Kind::Device(0)), Level::Warn);
    assert!(a.health.journal()[0].error.contains("ne reconnaît plus"));
}

fn etapes(h: &mut Harness<'_, melodyx::ui::App>, n: usize) { for _ in 0..n { h.run_steps(1); std::thread::sleep(std::time::Duration::from_millis(16)) } }

#[test]
fn page_a_l_ecran() {
    // Windows range les données sans regarder HOME : ce test toucherait les vraies
    if cfg!(windows) { return }
    if ffmpeg().is_none() { return }
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let home = tempfile::tempdir().unwrap();
    let c = core(home.path());
    c.settings.lock().unwrap().theme = if std::env::var("MELO_CLAIR").is_ok() { "light".into() } else { "dark".into() };
    let m = home.path().join("musique");
    for i in 0..6 { son(&m.join(format!("{i}.m4a")), 30 + i, &["-c:a", "aac"]); fiche(&c, &format!("id{i:09}"), &format!("{i}.m4a"), &format!("Chanson {i}"), 30 + i as i64) }
    c.lib.lock().unwrap().scan();
    c.check_files(true);
    let out = std::env::var("MELO_APERCU").map(PathBuf::from).ok();
    let photo = |h: &mut Harness<'_, melodyx::ui::App>, n: &str| if let Some(o) = &out { h.render().unwrap().save(o.join(format!("sante-{n}.png"))).unwrap() };
    let mut h = Harness::builder().with_size(egui::vec2(1240.0, 900.0)).with_theme(if std::env::var("MELO_CLAIR").is_ok() { egui::Theme::Light } else { egui::Theme::Dark }).with_pixels_per_point(1.0).build_eframe(|cc| melodyx::ui::App::new(cc, c.clone()));
    etapes(&mut h, 10);
    h.get_by_label("Santé").click();
    etapes(&mut h, 20);
    h.get_by_label("Tout est en ordre");
    photo(&mut h, "bien");

    // Tout ce qui peut clocher, d'un coup
    let d = std::fs::read(m.join("1.m4a")).unwrap();
    std::fs::write(m.join("1.m4a"), &d[..d.len() / 2]).unwrap();
    std::fs::remove_file(m.join("2.m4a")).unwrap();
    c.lib.lock().unwrap().scan();
    c.check_files(false);
    let x = Song { id: "refuse00001".into(), title: "Un titre au nom particulièrement long pour voir s'il glisse sous les boutons de la page".into(), artist: "Quelqu'un avec un nom long".into(), dur: 200, ..Default::default() };
    c.downloads.enqueue(vec![x.clone()], None, &Default::default());
    c.downloads.take_next(1).unwrap();
    c.downloads.finished(&x.id, Err("ERROR: Video unavailable".into()));
    c.settings.lock().unwrap().peers = vec![melodyx::sync::Peer { id: "t".into(), name: "iPad".into(), platform: "iPadOS".into(), last_sync: Some(now_ms() - 3 * 86_400_000), ..Default::default() }];
    c.health.compared("t", &[], Some(&["id000000001".to_string(), "id000000004".to_string()].into()), now_ms() - 3 * 86_400_000);
    c.health.received("t", "iPad", "Morceau venu de l'iPad", now_ms());
    c.health.refuse("t", "iPad", "Morceau refusé", "connexion coupée en route", now_ms());
    c.refresh_health();
    etapes(&mut h, 20);
    h.get_by_label("4 points à regarder");
    photo(&mut h, "mal");
    h.set_size(egui::vec2(820.0, 1500.0));
    etapes(&mut h, 20);
    photo(&mut h, "etroit");
    h.set_size(egui::vec2(1240.0, 1700.0));
    etapes(&mut h, 10);

    h.get_by_label("1 morceau reçu, 1 morceau refusé").click();
    etapes(&mut h, 20);
    h.get_by_label("Refusé : « Morceau refusé », connexion coupée en route");
    photo(&mut h, "journal");
    h.get_by_label("Ne plus demander").click();
    etapes(&mut h, 20);
    assert!(c.health.is_refused("refuse00001") && c.downloads.snapshot().is_empty());
    h.get_by_label("Oublier").click();
    etapes(&mut h, 20);
    assert!(c.health.summary.lock().unwrap().missing.is_empty());
    let b = h.get_by_label_contains("Retélécharger");
    b.click();
    etapes(&mut h, 20);
    assert!(c.downloads.is_queued("id000000001"));
    h.get_by_label("Copie neuve demandée");
    assert!(m.join("1.m4a").exists(), "l'ancien reste en attendant");
    photo(&mut h, "apres");
}

/// Sur la COPIE d'une vraie bibliothèque (MELO_COPIE contient « musique » et « donnees ») : durées, et fausses alertes.
#[test]
#[ignore]
fn copie_reelle() {
    let src = PathBuf::from(std::env::var("MELO_COPIE").expect("MELO_COPIE"));
    let home = tempfile::tempdir().unwrap();
    let c = core(home.path());
    *c.lib.lock().unwrap() = melodyx::library::Library::open(src.join("donnees"), src.join("musique"));
    let t = |n: &str, f: &dyn Fn()| { let i = std::time::Instant::now(); f(); eprintln!("{n} : {:?}", i.elapsed()) };
    let etat = |c: &Core| { let s = c.health.summary.lock().unwrap().clone(); eprintln!("{} morceaux, {} vérifiés, {} à fond, {} manquants", s.tracks, s.checked, s.checked_full, s.missing.len()); for (t, w) in &s.damaged { eprintln!("  ABÎMÉ {} ({} s) : {w}", t.file_name, t.duration_sec) } };
    t("calcul", &|| c.refresh_health());
    t("rapide", &|| c.check_files(false));
    etat(&c);
    t("rapide, deuxième fois", &|| c.check_files(false));
    t("calcul", &|| c.refresh_health());
    t("lignes", &|| { c.health_lines(0); });
    if std::env::var("MELO_FOND").is_ok() { t("à fond", &|| c.check_files(true)); etat(&c) }
    eprintln!("sante.json : {} Ko", std::fs::metadata(c.data_dir.join("sante.json")).unwrap().len() / 1024);
}
