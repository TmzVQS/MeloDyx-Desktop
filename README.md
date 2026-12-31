# 🎵 MéloDyx Desktop

MéloDyx pour **Mac, Windows et Linux** (Rust + egui), avec les mêmes fonctions et le même format de données que
[MéloDyx Android](https://github.com/TmzVQS/MeloDyx).

![MéloDyx Desktop : la bibliothèque (morceaux fictifs)](docs/capture.png)

| | |
|---|---|
| 🎧 **Lecteur complet** | Volume (molette, sourdine), choix de la sortie audio, égaliseur 10 bandes à glisser avec préréglages, pré-amplification, renfort des basses, balance, mono, égaliseur de volume, fondu enchaîné, vitesse, minuterie de sommeil, paroles synchronisées. |
| ⌨️ **Clavier et touches multimédia** | Espace, flèches, ⌘↑/⌘↓ pour le volume… (`?` affiche la liste). Les touches lecture/suivant du clavier, le centre de contrôle de macOS, le volet multimédia de Windows et MPRIS sous Linux pilotent MéloDyx. |
| 🎨 **Apparence** | Clair, sombre ou automatique, 8 couleurs d'accent, 4 tailles de texte ; bibliothèque en tableau triable (titre, artiste, album, durée, écoutes), grilles d'albums et d'artistes. |
| 🔍 **Recherche et téléchargement** | YouTube Music via yt-dlp, en M4A, Opus ou MP3, avec titre, artiste, année et pochette intégrés. |
| 🔄 **Mes appareils** | Jumelage une fois par QR code, puis tout se synchronise par le Wi-Fi de la maison : playlists, favoris, historique, corrections **fusionnés** (rien n'est remplacé) et morceaux téléchargés échangés. Détails : [SYNCHRO.md](https://github.com/TmzVQS/MeloDyx/blob/main/docs/SYNCHRO.md). |
| 🩺 **Santé** | Une page qui dit d'un coup d'œil si la bibliothèque va bien : doublons, fichiers manquants ou abîmés, titres bloqués, téléchargements en boucle, appareils en retard, disque de musique ; un bouton pour chaque problème, et le journal des morceaux reçus, envoyés ou refusés. Rien n'est supprimé sans un clic. |
| 📶 **Internet ou Wi-Fi** | Télécharger les titres manquants par internet, seulement depuis mes appareils par le Wi-Fi, ou les deux. |
| 🔁 **Conversion automatique** | Un appareil qui ne lit pas l'Opus (iPhone) reçoit les morceaux convertis en M4A (AAC 192 kbit/s, infos et pochette gardées). |
| 💼 **Sauvegardes** | Une sauvegarde d'un appareil se restaure sur un autre ; « Fusionner » réunit les deux. |

## 📥 Installer

Télécharge la [dernière version](../../releases/latest) :

- **Mac** (Apple Silicon) : `MeloDyx-Mac.zip`
- **Windows** : `MeloDyx.exe`
- **Linux** : `MeloDyx-x86_64.AppImage`

yt-dlp, FFmpeg et Deno s'installent tout seuls au premier lancement (yt-dlp est mis à jour chaque jour).
Les nouvelles versions de MéloDyx sont proposées au lancement ; Réglages › À propos permet aussi de les chercher à la demande.

## 🛠️ Construire

```sh
cargo test
packaging/macos.sh   # Mac → dist/MeloDyx-Mac.zip
packaging/linux.sh   # Linux → dist/MeloDyx-x86_64.AppImage
cargo build --release   # Windows → target/release/melodyx.exe
```

L'action GitHub « Release » construit les trois fichiers et les joint à la release à chaque tag `vX.Y.Z`.
