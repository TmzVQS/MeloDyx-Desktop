//! Recherche dans la bibliothèque : ce qui est entre parenthèses se trouve aussi.
use melodyx::model::Search;

const HARVEST: [&str; 3] = ["Harvest Dawn (From \"The Elder Scrolls IV: Oblivion\")", "Jeremy Soule", "Oblivion [OST]"];

#[test]
fn parentheses_et_mots_suivants() {
    for q in ["harvest", "Dawn", "Oblivion", "(from", "elder scrolls", "dawn oblivion", "oblivion soule", "ost", "obliv", ""] {
        assert!(Search::new(q).matches(&HARVEST), "« {q} » aurait dû trouver");
    }
    assert!(Search::new("oblivion").matches(&["Harvest Dawn (Oblivion)", "", ""]));
    for q in ["skyrim", "harvest skyrim"] { assert!(!Search::new(q).matches(&HARVEST), "« {q} » n'aurait rien dû trouver"); }
}

#[test]
fn accents_majuscules_et_ecritures() {
    assert!(Search::new("beyonce").matches(&["Déjà Vu (feat. JAY‐Z)", "BEYONCÉ", ""]));
    assert!(Search::new("DÉJÀ jay").matches(&["Deja Vu (feat. JAY-Z)", "", ""]));
    assert!(Search::new("しずく").matches(&["Shizuku（しずく）", "", ""]));
}
