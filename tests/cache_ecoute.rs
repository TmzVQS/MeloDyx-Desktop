//! Le cache d'écoute (titres écoutés hors bibliothèque) est vidé : trop vieux ou au-delà de la taille permise.
use std::time::{Duration, SystemTime};

#[test]
fn cache_ecoute_nettoye() {
    let d = tempfile::tempdir().unwrap();
    let mk = |name: &str, age_h: u64| {
        let p = d.path().join(name);
        std::fs::write(&p, vec![0u8; 100]).unwrap();
        std::fs::File::options().write(true).open(&p).unwrap().set_modified(SystemTime::now() - Duration::from_secs(age_h * 3600)).unwrap();
    };
    mk("recent.m4a", 1);
    mk("hier.m4a", 24);
    mk("avant-hier.m4a", 48);
    mk("vieux.m4a", 24 * 10);
    // Une semaine, 250 octets : le vieux part (âge), puis le plus ancien des restants (taille)
    melodyx::core::clean_listen_cache(d.path(), 7 * 24 * 3600, 250);
    let mut left: Vec<String> = std::fs::read_dir(d.path()).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into()).collect();
    left.sort();
    assert_eq!(left, vec!["hier.m4a", "recent.m4a"]);
}
