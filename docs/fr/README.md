# Lecteur Audiophile — lecteur de musique Android en Rust

[English](../../README.md) · **Français** · [Español](../es/README.md)

Lecteur de musique local pour Android, interface en anglais, français et
espagnol (selon la langue du système), dont toute la logique (décodage, traitement du signal, sortie audio, bibliothèque,
paroles, pochettes) est écrite en **Rust**. La partie lecture est un
**portage en Rust de la partie fonctionnelle de [mpv](https://github.com/mpv-player/mpv)**
(sans son interface) ; Kotlin ne sert que de fine couche pour les API Android
imposées (interface Compose, service de premier plan, MediaSession, permissions).

## 1. Architecture

```
┌──────────────────────────── Android (Kotlin, fine couche) ─────────────────────────────┐
│ Jetpack Compose (écrans)   PlaybackService + MediaSession (Media3)   Capacités audio     │
│        │  appels uniffi (JNA)          │ état / commandes             │ (MediaCodecList,  │
│        ▼                               ▼                              │  Spatializer,     │
│ ┌──────────────────────────── MusicEngine (api.rs) ──────────────────────┐  USB, HDMI)    │
└─┼──────────────────────────────────────────────────────────────────────────────────────┼─┘
  │ Cœur Rust (liblecteur_core.so)                                                        │
  │                                                                                        │
  │  Bibliothèque          Lecteur (portage mpv)                           Paroles          │
  │  ─────────────         ─────────────────────────────────────────────    ────────        │
  │  scanner multi-thread  Thread « moteur » (player/playloop + audio.c)     .lrc / LRC     │
  │  lofty + FFmpeg        File, aléatoire, répétition                       enrichi mot à  │
  │  SQLite WAL + FTS5     ┌───────────── TrackPipeline ──────────────┐      mot, SYLT,     │
  │  feuilles CUE          │ demux_lavf → décodeur → swresample →     │      USLT, ©lyr    │
  │  playlists M3U/M3U8    │ binaural → ReplayGain                    │                   │
  │  pochettes : LRU +     └──────────────────────────────────────────┘                   │
  │  cache disque +        Fondu enchaîné → ordre des canaux → tampon SPSC (flottant)       │
  │  palette (k-moyennes)  → rappel AAudio : ReplayGain, égaliseur, crossfeed, volume,      │
  │                          limiteur, fondu de pause, conversion exacte → horloge          │
  └────────────────────────────────────────────────────────────────────────────────────────┘
```

### Correspondance avec mpv

| mpv (C) | Ce projet (Rust) |
|---|---|
| `demux/demux_lavf.c` | `core/src/demux/mod.rs` |
| `demux/cue.c` | `core/src/demux/cue.rs` |
| `audio/decode/ad_lavc.c` | `core/src/audio/decode/ad_lavc.rs` |
| `audio/decode/ad_spdif.c` | `core/src/audio/decode/ad_spdif.rs` (passthrough AC-3/E-AC-3/DTS/DTS-HD/TrueHD) |
| `audio/decode/ad_dsd.c` | `core/src/audio/decode/ad_dsd.rs` (DSD natif DoP) |
| `filters/f_decoder_wrapper.c` | `core/src/audio/decode/mod.rs` (liste de décodeurs, repli) |
| `filters/f_swresample.c` | `core/src/audio/filter/resample.rs` |
| `audio/chmap.c`, `chmap_sel.c` | `core/src/audio/chmap.rs`, `chmap_sel.rs` |
| `audio/out/ao.c`, `buffer.c` | `core/src/audio/out/mod.rs` + `audio/ring.rs` (+ `out/clock.rs`, `out/render.rs`) |
| `audio/out/ao_aaudio.c` | `core/src/audio/out/aaudio.rs` |
| `audio/out/ao_null.c` | `core/src/audio/out/null.rs` |
| `player/audio.c` (gapless, ReplayGain) | `core/src/player/engine.rs` |
| `player/playloop.c`, `loadfile.c` | `core/src/player/engine.rs`, `pipeline.rs` |
| `common/playlist.c` | `core/src/player/queue.rs` |

Ajouts absents de mpv : décodeur matériel **MediaCodec** (NDK) pour Dolby Atmos
E-AC-3 JOC et AC-4, sortie **multicanal spatialisée** (Spatializer Android),
virtualisation **binaurale** maison, égaliseur paramétrique, crossfeed,
bibliothèque, paroles et pochettes.

### Lecture Dolby / spatiale (Path A) et universelle (Path B)

Le décodeur est choisi pour chaque morceau, dans cet ordre, avec repli
automatique en cas d'échec (même en cours de lecture) :

1. **Passthrough IEC 61937** (Android 14+, HDMI/USB) si activé et accepté par la
   sortie : le flux Dolby/DTS est transmis tel quel à l'amplificateur.
2. **DoP** pour le DSD si activé et qu'un DAC USB est branché.
3. **MediaCodec matériel** pour E-AC-3 JOC (Atmos), AC-4, AC-3, E-AC-3,
   TrueHD, DTS si le constructeur fournit le décodeur (détecté via
   `MediaCodecList`). Les échantillons AC-4 issus du MP4 sont convertis en
   trames de synchro comme le fait `MPEG4Extractor`.
4. **FFmpeg** (libavcodec) pour tout le reste : FLAC jusqu'à 32 bits/384 kHz,
   ALAC, WAV, AIFF, WavPack, APE, TTA, TAK, DSD (DSF/DFF, converti en PCM
   352,8 kHz puis réduit si nécessaire), Opus, Vorbis, MP3, AAC/HE-AAC,
   Musepack, WMA, et le cœur des flux Dolby/DTS.

**Le multicanal est confié au téléphone avec tous ses canaux**, comme le fait
ExoPlayer (Media3). Le décodeur Dolby matériel est sollicité pour tous
les canaux qu'il sait rendre (`KEY_MAX_OUTPUT_CHANNEL_COUNT`, Android 12L+) :
sans cette clé, il mélange lui-même le Dolby Atmos en stéréo et le
spatialiseur d'Android ne reçoit plus que ces deux voies. La sortie
**AAudio** est ensuite ouverte avec le masque de canaux d'Android (5.1, 7.1,
5.1.2, 5.1.4, 7.1.2, 7.1.4… jusqu'au 9.1.6 ; le « 5.1(side) » de FFmpeg
devient le 5.1 d'Android par simple renommage, sans mélange) et la
spatialisation autorisée : le **Spatializer d'Android** le restitue (avec le
suivi de la tête s'il est disponible) ou, si l'audio spatial est désactivé
ou non pris en charge sur cette sortie, le mixeur d'Android le mélange
lui-même. L'application ne transforme le multicanal que dans deux cas : la
virtualisation **binaurale** (modèle de tête sphérique de Brown & Duda) au
casque lorsqu'Android ne peut pas spatialiser le morceau et que le réglage
est actif, et sous Android 12 et antérieur (pas de masque de canaux dans
AAudio). Une sortie HDMI ou USB multicanal reçoit la disposition la plus
proche qu'elle accepte.

### Lecture native, sans rééchantillonnage

Chaque morceau est envoyé à **sa fréquence et sa résolution d'origine** : la
sortie AAudio est rouverte à la fréquence native (44,1, 96, 192 kHz…) et
l'application ne rééchantillonne **que si le système refuse cette
fréquence** (repli par divisions entières, puis 48 kHz). Les capacités
annoncées par Android (souvent 48 kHz seulement sur le haut-parleur ou en
Bluetooth) ne déclenchent plus de rééchantillonnage par l'application.

Le mixeur partagé d'Android peut encore convertir le signal vers sa propre
fréquence : l'inspecteur du trajet du signal l'indique honnêtement
(« Rééchantillonnage par l'application », « Rééchantillonnage par le mixeur
Android » ou « Aucun rééchantillonnage », avec la fréquence et le format du
matériel lus via AAudio sur Android 14+). En **Bluetooth**, cette fréquence
matérielle est celle du flux qu'Android remet à la pile Bluetooth (souvent
48 kHz, y compris avec l'audio spatial) ; le codec (LDAC, aptX, AAC…) le
réencode ensuite à sa propre fréquence (96 kHz en LDAC 96 kHz, par exemple),
qu'Android ne communique pas aux applications : l'inspecteur affiche
« Remis au Bluetooth » avec cette précision au lieu de la présenter comme la
fréquence des écouteurs. Les chemins directs sont utilisés dès qu'ils
existent :

- **mixeur USB bit-perfect** (Android 14+, `setPreferredMixerAttributes`) à la
  fréquence exacte du morceau, avec un format entier qui transporte les
  échantillons sans arrondi (16, 24 ou 32 bits ; flottant pour un décodage
  avec perte) ;
- **mode exclusif MMAP** (AAudio) lorsque le pilote le permet ;
- **DSD natif (DoP)** uniquement vers le mixeur bit-perfect (sinon le DSD est
  converti en PCM) ; pendant une sous-alimentation, le silence DoP garde le
  DAC verrouillé en mode DSD.

Le badge « Bit-perfect » n'est affiché que si la source est sans perte, que
rien ne la modifie (ni gain, ni égaliseur, ni volume logiciel, ni
rééchantillonnage, y compris par le mixeur, ni audio spatial, ni conversion
DSD → PCM) et que la sortie est directe. Sinon : « Sans traitement »
(l'application ne modifie rien, Android peut encore mixer) ou « Signal
traité ».

### Traitements en temps réel

Les traitements globaux (ReplayGain, égaliseur, crossfeed, volume,
atténuation, minuterie, limiteur) sont appliqués **dans le rappel AAudio,
après le tampon logiciel** de 1,5 s : un réglage est entendu après la seule
latence du périphérique (environ 50 ms) au lieu de plusieurs secondes. Les
paramètres sont transmis sans verrou bloquant ; un changement de filtre est
fondu sur 20 ms (aucun clic). L'écran de l'égaliseur applique le réglage en
direct pendant le glissement et ne l'enregistre qu'au relâchement.

### Horloge de lecture

La position (barre de progression, paroles, notification Media3) provient
d'une seule horloge, calculée dans Rust à partir des horodatages du
périphérique (`AAudioStream_getTimestamp`) : figée jusqu'au premier
horodatage valide après un démarrage, une reprise ou une recherche (le son
n'est pas encore audible), estimée à partir des trames lues si les
horodatages restent indisponibles, puis lissée (jamais de retour en arrière,
corrections progressives, sans dérive). Les silences insérés lors d'une
sous-alimentation et les enchaînements sans blanc ou en fondu sont pris en
compte.

Le flux AAudio n'est **jamais vidé** (`AAudioStream_requestFlush`) : sur le
chemin AudioTrack d'Android (mode partagé), un vidage remet à zéro le
compteur des horodatages sans le recaler sur les trames écrites, et toute la
suite de la lecture retardait alors de la latence de sortie (paroles et barre
décalées d'une valeur constante, cumulée à chaque recherche). Une recherche
ou un changement de morceau applique un fondu de 12 ms puis met le flux en
pause : la fin de son tampon, rejouée à la reprise, n'est que du silence, et
l'horloge attend la première trame du nouveau contenu. Si la fin du tampon
n'est pas silencieuse (pause sans fondu, passthrough, DoP), le flux est
rouvert.

**Réglages › Lecture › Compensation de latence** (−200 à +500 ms, « Aucune »
par défaut) décale la barre, les paroles et Media3 lorsque la sortie ajoute
un retard que le système ne signale pas (certains casques Bluetooth, effets
du constructeur). Les **mesures en direct** de l'inspecteur affichent la
position affichée, la position mesurée au dernier horodatage (et l'écart
entre les deux), la latence de sortie mesurée, la compensation et l'origine
de l'horloge.

**Limites techniques réelles** : aucune bibliothèque libre ne décode l'AC-4 ni
les objets Atmos (JOC). Sans décodeur Dolby du constructeur, l'E-AC-3 Atmos est
lu en logiciel sur son lit 5.1/7.1, et l'AC-4 n'est lisible qu'avec le décodeur
matériel ou en passthrough. TrueHD et DTS-HD MA sont décodés sans perte par
FFmpeg (le contenu objet Atmos / DTS:X n'est restitué que par un amplificateur
en passthrough).

### Langues

L'interface est disponible en **anglais**, **français** et **espagnol**. La
langue suit celle du système (ou la langue choisie pour l'application dans
les réglages d'Android 13 et plus) ; pour toute autre langue, l'application
s'affiche en **anglais**. Chaque langue a son propre dossier :

| Langue | Interface Android | Textes du cœur Rust | README |
|---|---|---|---|
| Anglais (par défaut) | `android/app/src/main/res/values/strings.xml` | `core/i18n/en/core.txt` | `README.md` |
| Français | `android/app/src/main/res/values-fr/strings.xml` | `core/i18n/fr/core.txt` | `docs/fr/README.md` |
| Espagnol | `android/app/src/main/res/values-es/strings.xml` | `core/i18n/es/core.txt` | `docs/es/README.md` |

Côté Kotlin, `Langue` (`App.kt`) choisit la langue au démarrage et les textes
sont lus par `tr(R.string.…)` / `trn(R.plurals.…)`. La même langue est
transmise au cœur (`set_core_language`), qui traduit ses messages
(erreurs, inspecteur du trajet du signal, playlists intelligentes,
préréglages de l'égaliseur) avec `crate::i18n::t` / `tf` ; une clé absente
retombe sur l'anglais. Les séparateurs décimaux suivent la langue
(« 44,1 kHz » en français et en espagnol, « 44.1 kHz » en anglais).
Ajouter une langue : copier `values/strings.xml` dans `values-xx/`,
`core/i18n/en/` dans `core/i18n/xx/`, puis ajouter `xx` dans `Langue.disponibles`,
`resourceConfigurations` (Gradle), `locales_config.xml` et `crate::i18n`.

## 2. Arborescence

```
Cargo.toml                      espace de travail
ffsys/                          liaisons FFmpeg brutes (bindgen)
core/                           cœur Rust (cdylib liblecteur_core.so)
  uniffi.toml                   paquet Kotlin des liaisons
  i18n/en/  i18n/fr/  i18n/es/  textes du cœur par langue (core.txt)
  src/
    lib.rs  api.rs  error.rs  i18n.rs  platform.rs  util.rs
    ff/mod.rs                   enveloppes RAII FFmpeg
    demux/mod.rs  cue.rs  fd.rs
    audio/chmap.rs  chmap_sel.rs  format.rs  quality.rs  ring.rs
    audio/decode/mod.rs  ad_lavc.rs  ad_spdif.rs  ad_dsd.rs  ad_mediacodec.rs
    audio/filter/mod.rs  resample.rs  biquad.rs  eq.rs  crossfeed.rs  binaural.rs  dynamics.rs
    audio/out/mod.rs  aaudio.rs  null.rs  clock.rs  render.rs
    player/mod.rs  engine.rs  pipeline.rs  output.rs  queue.rs  listen.rs  tests.rs
    library/mod.rs  db.rs  models.rs  labels.rs  scanner.rs  scan_gate.rs  metadata.rs
            artwork.rs  compilations.rs  genres.rs  greek.rs  m3u.rs  tests.rs
    lyrics/mod.rs  lrc.rs  id3.rs
uniffi-bindgen/                 générateur des liaisons Kotlin (hôte)
essais/                         banc d'essai sur l'ordinateur (non livré)
android/                        projet Gradle
  app/src/main/
    AndroidManifest.xml
    java/fr/audiophile/lecteur/
      App.kt
      engine/   Moteur.kt  CacheFile.kt  Capacites.kt  PontPlateforme.kt
      playback/ PlaybackService.kt  RustPlayer.kt  Catalogue.kt  BoutonCasque.kt
                FournisseurPochettes.kt
      ui/       MainActivity.kt  Racine.kt  Bienvenue.kt  ArrierePlan.kt
                Affichage.kt  Documents.kt  Donnees.kt
      ui/theme/ Theme.kt
      ui/components/ Artwork.kt  Communs.kt  Menus.kt  Format.kt  Navigation.kt
                 Disposition.kt  Reorganisation.kt  Visibilite.kt
      ui/ecrans/ Bibliotheque.kt  Listes.kt  Details.kt  Playlists.kt
                 Recherche.kt  Reglages.kt  Egaliseur.kt
      ui/lecture/ MiniLecteur.kt  EcranLecture.kt  EcranOled.kt  Paroles.kt  Feuilles.kt
      core/     (généré par uniffi : lecteur_core.kt)
    res/        thème, icônes, langues :
      values/strings.xml        anglais (par défaut)
      values-fr/strings.xml     français
      values-es/strings.xml     espagnol
docs/fr/README.md  docs/es/README.md   README traduits
scripts/
  build-ffmpeg-android.sh       FFmpeg LGPL pour arm64-v8a / armeabi-v7a
  build-rust.ps1                cargo-ndk + liaisons Kotlin
  build-apk.ps1                 APK installables (64 et 32 bits)
  essais.ps1                    tous les essais du cœur, sur l'ordinateur
```

## 3. Fonctionnalités ajoutées

- **Lecture sans blanc** (comme le « gapless » de mpv) et **fondu enchaîné**
  à courbe de puissance constante, désactivé automatiquement entre pistes
  consécutives d'un même album.
- **ReplayGain** piste / album / automatique, préamplification, prévention de
  l'écrêtage, gain par défaut, prise en charge du R128 d'Opus.
- **Égaliseur paramétrique** 10 bandes en double précision, 13 préréglages,
  courbe de réponse affichée en temps réel ; **limiteur** qui n'agit que si
  le signal dépasse 0 dBFS.
- **Crossfeed** (algorithme bs2b) et **virtualisation binaurale** du
  multicanal au casque.
- **Inspecteur du trajet du signal** : source → décodeur → traitements →
  rééchantillonnage → sortie, lu de haut en bas, avec indicateur
  *Bit-perfect / Sans traitement / Signal traité / Bitstream*, fréquence,
  format et voies du matériel, latence mesurée, origine de l'horloge et
  interruptions du tampon. Chaque information n'apparaît qu'une fois :
  « Traitement » ne liste que ce qui modifie les échantillons (ReplayGain,
  égaliseur, volume, conversion DSD → PCM, audio spatial d'Android lorsque la
  sortie le spatialise réellement, mélange descendant par le mixeur
  d'Android…) ou affiche « Aucun traitement » ; le
  rééchantillonnage, par l'application ou par le mixeur d'Android, n'est
  décrit que dans son propre bloc ; le mixeur partagé figure dans le mode de
  sortie.
- **Badges** Hi-Res Lossless, Lossless, Dolby Atmos, Dolby Audio, DTS, DTS:X,
  DSD, Multicanal (voir « Badges de qualité » ci-dessous).
- **En touchant un morceau** (Réglages › Lecture) : dans les titres, les
  favoris, la recherche et l'accueil, « Lire uniquement ce morceau » (par
  défaut) ou « Lire ce morceau puis la suite de la liste ». Dans un album, une
  playlist, un dossier, un genre ou chez un artiste, la lecture se poursuit
  avec la suite de la liste. Les boutons « Lecture » et « Aléatoire » lisent
  toute la liste ; « Lire ensuite » et « Ajouter à la file d'attente » sont
  inchangés.
- **Files de lecture de grande taille** : la file n'est jamais copiée en
  entier vers l'interface ; la feuille de la file, les pochettes du lecteur et
  la file Media3 (notification, Bluetooth) n'en lisent que des tranches.
- **Mode bit-perfect USB** (Android 14, `setPreferredMixerAttributes`) à la
  fréquence exacte de chaque morceau, **DSD natif (DoP)**, **mode exclusif
  MMAP**.
- **Feuilles CUE** : chaque piste d'un album en un seul fichier apparaît
  séparément (paroles décalées en conséquence).
- **Playlists intelligentes** : les plus écoutés, ajouts récents, jamais
  écoutés, haute résolution, son immersif, sans perte, à redécouvrir.
- **Reprise rapide** : file, morceau, position, lecture aléatoire (avec
  l'ordre d'origine) et répétition restaurés au lancement ; la position est
  enregistrée régulièrement pendant la lecture. Le bouton du casque (ou les
  réglages rapides d'Android) la reprend même quand l'application a été fermée.
- **Android Auto** : playlists, favoris, albums, artistes, titres écoutés
  récemment, recherche et demandes vocales. L'application ne vient pas du Play
  Store : dans les réglages d'Android Auto, touchez plusieurs fois le numéro de
  version pour activer le mode développeur, puis cochez « Sources inconnues »
  dans les paramètres pour les développeurs.
- **Lecture en arrière-plan** : HyperOS et d'autres surcouches arrêtent les
  applications en arrière-plan. L'accueil et les réglages guident vers
  l'exemption de l'optimisation de la batterie (et, sur Xiaomi, vers
  « Économiseur de batterie : Aucune restriction » et le démarrage
  automatique). La carte d'accueil disparaît dès que l'exemption est
  accordée (l'état est relu plusieurs secondes après le retour des réglages,
  HyperOS l'enregistrant avec un léger retard) et ne revient plus.
- **Analyse rapide** : les étiquettes et les caractéristiques techniques des
  formats courants sont lues par lofty ; FFmpeg n'est ouvert que pour les
  autres (Dolby, DTS, DSD, Matroska…). Deux lectures parallèles seulement sur
  carte SD. Les morceaux apparaissent à mesure qu'ils sont trouvés, et les
  nouveautés sont cherchées à l'ouverture de l'application.
- **Compilations** : un album dont les morceaux ont des artistes différents et
  aucun « artiste de l'album », rangé dans un seul dossier, apparaît comme un
  seul album.
- **Économie de batterie écran éteint** (option) : grand tampon et mixeur basse
  consommation d'Android, hors bit-perfect, mode exclusif et audio spatial.
- **Minuterie de mise en veille** avec fondu de 20 s, ou arrêt en fin de
  morceau.
- **Ouvrir avec** : lecture directe d'un fichier audio depuis une autre
  application.
- Fondu anti-claquement à la pause, atténuation (ducking) lors d'une
  notification, pause au débranchement du casque, reconnexion automatique de la
  sortie (changement de casque, Bluetooth, DAC).
- Arrière-plan dynamique de l'écran de lecture calculé à partir de la
  pochette, barre alphabétique de défilement rapide.
- **Paysage** : écran de lecture sur deux volets (pochette ou paroles à
  gauche, titre, barre et commandes à droite) ; dans la bibliothèque, le
  titre, les onglets et les actions tiennent sur une seule ligne, les barres
  de titre et le mini-lecteur sont plus bas, les en-têtes d'album et
  d'artiste passent à l'horizontale, et le contenu évite l'encoche de la
  caméra. La feuille de la file d'attente s'adapte à la hauteur de l'écran.
- **Plein écran** (Réglages › Affichage, désactivé par défaut) : barres
  d'état et de navigation masquées dans toute l'application, feuilles du bas
  comprises ; balayer depuis un bord les fait réapparaître un instant.
- **Mode OLED** (bouton de l'écran de lecture, ou menu « ⋮ ») : écran noir
  minimal avec le titre, l'artiste, la ligne de paroles en cours, une barre
  fine, le temps écoulé et restant, l'heure et les commandes, en gris
  atténués, au centre exact de l'écran (l'encoche de la caméra est compensée
  des deux côtés, et la place des paroles est réservée pour que rien ne
  saute d'un morceau à l'autre). L'écran reste allumé pendant la lecture (et
  5 minutes après une pause, pour ne pas vider la batterie si la musique
  s'arrête) et les barres système sont masquées. Réglages › Mode OLED :
  - **Limiter la fréquence d'image** (activé par défaut) : de 1 à 60 images
    par seconde (1 par défaut). L'interface ne se redessine qu'à ce rythme,
    à chaque minute pour l'heure et au changement de ligne des paroles ; la
    fenêtre demande le mode d'affichage le plus lent qui suffit (60 Hz au
    lieu de 120 Hz sur la plupart des téléphones) et, sous Android 15, la
    fréquence choisie, sans accélération au toucher. Ce ne sont que des
    demandes : une dalle LTPO descend seule jusqu'à 1 Hz entre deux images,
    et une surcouche comme HyperOS peut la relever brièvement (jusqu'à
    120 Hz) à chaque nouvelle image ; les réglages affichent les fréquences
    annoncées par l'écran. Désactivé, rien n'est imposé : le téléphone garde
    sa fréquence par défaut et la barre défile de façon fluide, image par
    image.
  - **Se déplacer dans la barre de progression** (activé par défaut) :
    toucher ou glisser le long de la barre ; un repère suit le doigt avec le
    temps visé, et l'affichage suit le geste sans limite le temps du
    glissement. TalkBack peut aussi régler la position.
  - **Protection contre le marquage** (usure inégale des pixels qui
    affichent la même chose pendant des heures) :
    - *Désactivée* : contenu immobile ;
    - *Légère* (par défaut) : décalage de 2 dp au plus, à chaque morceau et
      toutes les deux minutes ; invisible, le contenu reste centré ;
    - *Renforcée* : le contenu dérive lentement et sans cesse (courbe de
      Lissajous de 16 dp au plus, parcourue en 7 et 11 minutes, moins d'un
      pixel par seconde) en profitant des images déjà produites, donc sans
      image supplémentaire ; les commandes disparaissent après 10 s sans
      toucher et un toucher les rappelle sans rien déclencher (jamais avec
      TalkBack) ; les gris sont environ 25 % plus sombres et la pochette plus
      atténuée.
  - Pochette (masquée par défaut : une image allume beaucoup de pixels et,
    fixe pendant des heures, peut marquer l'écran), paroles, heure.
- **Menus d'appui long** sur les morceaux (listes, accueil, recherche, file
  d'attente), les albums, les artistes, les genres, les dossiers et les
  playlists : lire, lecture aléatoire, lire ensuite, ajouter à la file
  d'attente ou à une playlist, et selon le cas aller à l'album ou à
  l'artiste, renommer, exporter ou supprimer une playlist. Les mêmes menus
  s'ouvrent par « ⋮ » dans les écrans d'album, d'artiste, de genre, de
  dossier et de playlist. Une collection est lue, ajoutée à la file ou à une
  playlist en un seul appel au cœur (`TrackSet`), dans son ordre ; une
  confirmation brève s'affiche.
- **Glisser-déposer** dans la file d'attente et dans le mode « Réorganiser »
  des playlists : chaque ligne a une poignée ; la liste défile d'elle-même
  près des bords, et le déplacement n'est envoyé au cœur qu'au dépôt, en un
  seul appel (aucun retour en arrière à l'écran, même dans une file de
  milliers de morceaux lue par tranches). TalkBack propose « Monter » et
  « Descendre » sur chaque ligne.
- **Trois langues** : anglais, français et espagnol, selon la langue du
  système (anglais sinon).

### Badges de qualité

Règle unique (celle d'Apple Music), appliquée partout à partir d'une seule
fonction Rust (`core/src/audio/quality.rs`) : badges des morceaux et des
albums, playlist intelligente « Haute résolution », statistiques de la
bibliothèque, résumé du format et inspecteur.

- **Hi-Res Lossless** : codec sans perte, **au moins 24 bits** (entiers 32 bits
  et flottants 32/64 bits compris) **et au moins 88,2 kHz** (88,2, 96, 176,4,
  192, 352,8, 384 kHz…). Le DSD (DSD64 et au-delà) est toujours Hi-Res.
- **Lossless** : tout autre fichier sans perte (16 bits/44,1 kHz, 24 bits à
  44,1 ou 48 kHz, 16 bits à 96 kHz…).
- Rien pour les formats avec perte, quelle que soit leur fréquence.

La résolution prise en compte est celle du fichier (en-tête FLAC, cookie
ALAC, en-tête WAVE…), jamais le format de sortie du décodeur : un FLAC
16 bits décodé en 32 bits reste un fichier 16 bits. Les bibliothèques déjà
analysées sont corrigées au démarrage par une migration de la base, sans
nouvelle analyse.

| Source | Badge |
|---|---|
| FLAC 24 bits / 48 kHz | Lossless |
| ALAC 24 bits / 88,2 kHz | Hi-Res Lossless |
| FLAC 24 bits / 96 kHz | Hi-Res Lossless |
| WAV 16 bits / 96 kHz | Lossless |
| FLAC 16 bits / 44,1 kHz | Lossless |
| DSD64 | Hi-Res Lossless + DSD |
| AAC 256 kb/s à 96 kHz | — |

## 4. Compilation

Prérequis : Rust (stable récent), `cargo-ndk`, Android Studio avec le SDK 35 et
le **NDK 27**, et un environnement Linux (WSL sous Windows) pour compiler
FFmpeg une seule fois.

```bash
# 1. FFmpeg pour Android (sous WSL / Linux / macOS, NDK Linux ou macOS)
export ANDROID_NDK_HOME=$HOME/Android/Sdk/ndk/27.2.12479018
./scripts/build-ffmpeg-android.sh
```

```powershell
# 2. Cœur Rust + liaisons Kotlin (Windows, NDK Windows)
.\scripts\build-rust.ps1
```

```powershell
# 3. APK installables
.\scripts\build-apk.ps1
```

```powershell
# 4. Installation sur le téléphone
adb install -r .\LecteurAudiophile.apk
```

Deux APK sont produits : `LecteurAudiophile.apk` pour les téléphones 64 bits
(presque tous depuis 2017) et `LecteurAudiophile-32bits.apk` pour les plus
anciens. Si Android refuse le premier (« application non compatible »), prenez
le second.

Le build Gradle doit utiliser un JDK 17 à 23 (`JAVA_HOME`, par exemple un
JDK 21). Les bibliothèques natives embarquées dans l'APK sont réduites
(`llvm-strip --strip-unneeded`) après la génération des liaisons, qui a
besoin de la table des symboles.

```powershell
# Commande complète (Rust pour les deux ABI + liaisons Kotlin + APK)
$env:LIBCLANG_PATH="D:\outils\llvm"; $env:JAVA_HOME="D:\outils\jdk21"; .\scripts\build-apk.ps1
```

Les modules du cœur sans FFmpeg (horloge de lecture, rendu temps réel,
tampon circulaire, filtres, file, paroles, CUE, règle Hi-Res, migration de la
base, choix de la sortie, réglages) ont des tests unitaires ; le cœur étant
lié à FFmpeg pour Android, ils s'exécutent sur l'ordinateur dans la crate
`essais/`, qui inclut les vrais modules par `#[path]` et ne remplace que FFmpeg
et les décodeurs par des doublures. Le moteur complet (`player/tests.rs`) et la
bibliothèque (`library/tests.rs`) sont testés de la même façon.

```powershell
# Tous les essais (une quinzaine de secondes une fois compilés)
.\scripts\essais.ps1
```

Les APK « release » sont signés avec la clé de débogage pour pouvoir être
installés directement ; utilisez votre propre clé pour une diffusion publique.

Le numéro de version figure dans `android/app/build.gradle.kts`
(`versionCode`, `versionName`) et dans le `Cargo.toml` racine
(`[workspace.package] version`) ; les deux restent identiques et la version
est affichée dans Réglages › À propos.

## 5. Historique des versions

### 3.7.6 (code de version 16) — inspecteur du signal, paroles, recherche en grec

- **Trajet du signal** : dans les dernières secondes d'un morceau, l'inspecteur
  continue de décrire celui que vous entendez au lieu du suivant, et il n'est plus
  vide à la fin de la file.
- **Paroles et feuilles .cue** enregistrées dans l'ancien format de Windows : les
  guillemets courbes, les points de suspension et les autres caractères spéciaux
  s'affichent correctement.
- **Recherche** : les titres grecs sont trouvés avec ou sans accents, y compris
  quand ils sont écrits en capitales.
- **Premier lancement** : les dossiers choisis sont gardés quand le téléphone
  tourne.

### 3.7.5 (code de version 15) — genres réunis, textes coupés ou peu lisibles

- Un genre n'apparaît qu'une fois, même écrit différemment dans les étiquettes
  (« J-Pop » et « J-pop », « Hip Hop » et « Hip-Hop »), sous son écriture la plus
  courante. Les fichiers ne sont pas modifiés.
- Le texte du bouton « Lecture aléatoire » n'est plus coupé et tient sur une
  ligne, y compris à côté de la barre alphabétique. Avec une grande police, les
  deux boutons grandissent ensemble.
- Les étiquettes de qualité sous les pochettes d'album (« Dolby Atmos », « Hi-Res
  Lossless ») ne sont plus coupées : la seconde passe à la ligne. De même pour les
  deux boutons de batterie des réglages.
- Les textes restent lisibles sur une pochette claire : noms des genres, haut du
  lecteur, icône du morceau en cours.
- Sans playlist, le texte d'aide n'est plus caché derrière le bouton « Nouvelle
  playlist ».

### 3.7.0 (code de version 10) — Android Auto, bouton du casque, batterie ménagée

- **Bouton du casque** : « lecture » reprend la dernière file où elle s'était
  arrêtée, même quand l'application a été fermée. De même pour le lecteur des
  réglages rapides d'Android.
- **Android Auto** : playlists, favoris, albums, artistes, titres écoutés
  récemment, recherche et demandes vocales (voir « Fonctionnalités ajoutées »
  pour l'activer).
- **Les compilations** sont réunies en un seul album, « Artistes multiples », au
  lieu d'un album par artiste.
- **Première analyse** : les morceaux apparaissent à mesure qu'ils sont trouvés.
  Une analyse interrompue par Android garde ce qu'elle a déjà lu.
- **Les nouveautés** sont cherchées à l'ouverture de l'application, au plus
  toutes les demi-heures et sans message si rien n'a changé (Réglages ›
  Bibliothèque).
- **Dossier masqué** : quand un dossier choisi contient un fichier `.nomedia`,
  l'application le dit et propose de le lire quand même, au lieu d'afficher une
  bibliothèque vide.
- **Batterie** : pendant la lecture, le moteur se réveille au plus huit fois par
  seconde au lieu de cent, deux ou trois écran éteint ; la barre de progression
  et les paroles ne sont redessinées que lorsqu'elles changent, et rien ne l'est
  téléphone verrouillé. Option « Économiser la batterie écran éteint ».
- **Rapidité** : les listes reviennent immédiatement au retour sur un écran, les
  vignettes sont fabriquées environ deux fois plus vite et avec moins de
  mémoire, et l'application rend ses images et ses listes quand Android manque
  de mémoire.
- **Les messages** en bas de l'écran se remplacent au lieu de s'empiler.
- **APK plus légers** : un pour les téléphones 64 bits, un pour les 32 bits.
- Les essais du cœur font désormais partie du projet (`essais/`).

### 3.6.0 (code de version 9) — playlists, recherche et appels, 30 corrections

- **L'import de playlist** (.m3u/.m3u8) reconnaît les fichiers par la fin de
  leur chemin, puis par le titre et la durée : deux « 01 - Intro » ne sont plus
  confondus, les adresses avec `%20` (VLC) sont lues, et le résultat est
  annoncé (« 38 sur 40 morceaux »).
- **La recherche** trouve les titres coréens, japonais, russes et grecs
  accentués.
- **Appels** : le lecteur reste protégé contre l'arrêt par Android pendant un
  long appel, reprend après deux interruptions de suite, et une pause demandée
  au casque pendant l'appel est respectée. Ouvrir l'application ne coupe plus
  le son d'une autre.
- **« Ouvrir avec »** : le vrai nom du fichier et sa propre pochette
  s'affichent, les pièces jointes privées peuvent être lues, et l'ancienne file
  ne prend plus la place du fichier demandé.
- **Fichiers illisibles** : une carte SD retirée donne un seul message et la
  file est gardée, au lieu de milliers d'erreurs. Un fichier abîmé ne désactive
  plus le fondu enchaîné, et le morceau qui suit un fichier disparu commence au
  début. Un échantillon invalide ne rend plus l'égaliseur muet. Un fichier
  32 bits entiers n'est plus annoncé « Bit-perfect » quand 24 bits sont
  transmis.
- **Les listes** reviennent là où vous les aviez laissées, et indiquent un
  chargement ou une analyse en cours au lieu de « Aucun morceau ». La barre
  alphabétique ne recouvre plus les boutons « ⋮ ». La durée restante de la file
  diminue.
- **Gestes** : un glissement en cours quand le morceau change est annulé au
  lieu de s'appliquer au suivant ; balayer la pochette en pause reste en pause.
  Les actions très rapprochées sont exécutées dans l'ordre.
- **Paroles et étiquettes** : fichiers .lrc en UTF-16, lignes
  `[Verse 1: Nom]`, plusieurs artistes ou genres par morceau, années mal
  écrites, `ALBUM ARTIST`. Feuilles .cue : casse du nom de fichier, albums de
  deux disques, pistes de données.
- **Premier lancement** : titre lisible, accès aux réglages de l'application
  après deux refus, dossiers inutilisables signalés. Si la bibliothèque ne
  s'ouvre pas, la raison est affichée avec un bouton « Réessayer ». Un stockage
  plein ne bloque plus l'analyse.
- Accessibilité : noms des interrupteurs et des curseurs, égaliseur en
  décibels ; les fenêtres de choix défilent en paysage.
- Après une analyse, la file en cours suit les fichiers déplacés. Le script de
  compilation utilise la version du NDK choisie par le projet.

### 3.5.0 (code de version 8) — favoris conservés, file fiable, 15 corrections

- **Une analyse n'efface plus rien.** Quand la carte SD (ou un dossier) manque,
  ses morceaux restent tels quels et le dossier est signalé. Un fichier
  supprimé est seulement masqué : favori, écoutes et playlists reviennent avec
  lui. Un fichier déplacé ou renommé les garde. Retirer un dossier dans les
  réglages demande une confirmation. La base est mise à niveau
  automatiquement.
- Modifier la file dans les dernières secondes d'un morceau (retirer,
  déplacer, lire ensuite, aléatoire, répétition, minuterie) n'arrête plus la
  musique et ne saute plus de titres : ce qui était déjà décodé est remplacé,
  avec un creux très bref seulement si c'est nécessaire.
- Compteur d'écoutes : une écoute par passage, après 30 secondes ou la moitié
  du morceau. Se déplacer dans un morceau n'en ajoute plus ; le premier
  morceau après l'ouverture et chaque tour de « répéter un » sont comptés.
- Le lecteur ne reste plus « en lecture » sans aucun son : un DSD refusé par
  le DAC est lu en PCM à chaque morceau, une recherche en erreur relit le
  fichier, un morceau impossible à préparer est sauté.
- « Mode bit-perfect USB » et « Mode exclusif » s'appliquent aussitôt, y
  compris quand un DAC est branché ou débranché pendant la lecture. En
  bit-perfect, un morceau 24 bits qui suit un 16 bits garde ses 24 bits.
- Un fichier qui fait planter la lecture des étiquettes (Opus de plus de 8
  canaux, date MP3 abîmée) ne bloque plus l'analyse : FFmpeg le lit. Un
  dossier ajouté pendant une analyse est analysé juste après.
- Une feuille .cue à côté d'un album déjà découpé n'abîme plus ses titres, ses
  durées ni son ReplayGain ; elle ne sert qu'à nommer les fichiers sans
  étiquettes.
- Une pochette ajoutée ou changée apparaît après une analyse. « Artiste
  inconnu » et « Sans genre » n'ont plus qu'une ligne chacun (un doublon
  pouvait faire planter la liste).
- « Ouvrir avec » : tourner le téléphone ne relance plus le fichier. Casque
  débranché pendant un appel : la musique ne reprend plus sur le
  haut-parleur. Le volume ne reste plus bas après une notification. Deux
  appuis rapides sur la flèche retour ne laissent plus d'écran noir.

### 3.4.0 (code de version 7) — multicanal confié à Android

- Le Dolby Atmos (E-AC-3 JOC) et les autres morceaux multicanaux
  parviennent à l'audio spatial d'Android avec tous leurs canaux, suivi de
  la tête compris : le décodeur Dolby matériel est désormais sollicité pour
  tous ses canaux, comme le fait ExoPlayer (Media3). Il mélangeait lui-même
  l'Atmos en stéréo, si bien que le spatialiseur ne recevait que de la
  stéréo et que le rendu différait d'autres lecteurs comme Apple Music.
- Le multicanal n'est plus mélangé par l'application à partir d'Android
  12L : le spatialiseur d'Android le restitue ou, sans audio spatial, le
  mixeur d'Android le mélange lui-même. La virtualisation binaurale de
  l'application ne sert plus qu'au casque, lorsqu'Android ne peut pas
  spatialiser le morceau.
- Inspecteur du trajet du signal : voies du matériel, « Mélange descendant
  par le mixeur Android » lorsqu'Android mélange le multicanal, et en
  Bluetooth « Remis au Bluetooth » avec une précision : le codec (LDAC,
  aptX, AAC…) réencode ensuite le signal à sa propre fréquence, qu'Android ne
  communique pas aux applications (48 kHz affichés alors que le LDAC tourne
  à 96 kHz).
- Sortie HDMI/USB multicanal : un 7.1 vers un amplificateur 5.1 garde le
  canal LFE (5.1 au lieu de 5.0).

### 3.3.0 (code de version 6) — anglais, français, espagnol

- Interface traduite en anglais, français et espagnol ; la langue suit celle
  du système (ou la langue de l'application sous Android 13+) et l'anglais
  est utilisé pour toute autre langue.
- Textes rangés par langue : `res/values` (anglais), `res/values-fr`,
  `res/values-es` pour l'interface, `core/i18n/<langue>/core.txt` pour les
  messages du cœur Rust (erreurs, inspecteur du signal, playlists
  intelligentes, préréglages de l'égaliseur).
- Nombres, fréquences et heures au format de la langue choisie ; les
  préréglages de l'égaliseur gardent leur identifiant, donc aucun réglage
  n'est perdu.
- README en anglais, avec ses versions française et espagnole dans `docs/`.

### 3.2.0 (code de version 5) — protection renforcée du mode OLED

- Protection contre le marquage à trois niveaux : désactivée, légère (le
  réglage de la 3.1.0, conservé tel quel) ou renforcée (dérive lente sans
  image supplémentaire, commandes masquées au repos, gris plus sombres).
- Fréquence d'image : les réglages ne promettent plus une fréquence d'écran
  fixe ; ils disent ce que l'application demande, listent les fréquences
  annoncées par l'écran et expliquent le va-et-vient d'une dalle LTPO sous
  HyperOS (1 Hz au repos, montée brève à chaque nouvelle image).

### 3.1.0 (code de version 4) — réglages d'affichage

- Mode OLED de nouveau centré : le décalage anti-marquage pouvait atteindre
  12 dp, l'encoche de la caméra n'était compensée que d'un côté, et la ligne
  de paroles apparaissait ou disparaissait selon les morceaux. Décalage
  ramené à 2 dp au plus (et désactivable), encoche compensée des deux côtés,
  place des paroles réservée.
- Mode OLED : fréquence d'image réglable de 1 à 60 images par seconde, ou
  fréquence par défaut du téléphone ; déplacement dans la barre de
  progression (désactivable).
- Réglage « Plein écran » pour toute l'application.
- Les réglages d'affichage (plein écran et mode OLED) forment un seul
  ensemble dans le cœur (`DisplaySettings`) ; les choix de la 3.0.0 sont
  conservés.

### 3.0.0 (code de version 3) — paysage, mode OLED, glisser-déposer, menus

- Bibliothèque et écrans de détail utilisables en paysage : en-tête sur une
  seule ligne (titre, onglets, actions), barres de titre et mini-lecteur plus
  bas, en-têtes d'album et d'artiste à l'horizontale, encoche de la caméra
  évitée. La marge de la barre d'état n'est plus comptée deux fois au-dessus
  des barres de titre (espace perdu aussi en portrait).
- Mode OLED : écran noir minimal, maintenu allumé pendant la lecture,
  barres système masquées, fréquence d'affichage minimale, une image par
  seconde au plus, décalage anti-marquage ; options dans Réglages › Mode OLED
  (pochette, paroles, heure).
- Réorganisation par glisser-déposer (poignée) de la file d'attente et des
  playlists, avec défilement automatique.
- Menus d'appui long sur les morceaux, albums, artistes, genres, dossiers et
  playlists (lire, aléatoire, lire ensuite, ajouter à la file ou à une
  playlist…), aussi accessibles par « ⋮ » dans les écrans de détail.

### 2.0.0 (code de version 2) — revue complète

- Toucher un morceau dans les titres, les favoris, la recherche ou l'accueil
  ne met plus toute la bibliothèque dans la file (réglage « En touchant un
  morceau ») ; les très grandes files restent fluides (tranches, fenêtre
  Media3, pochettes à la demande, insertion et aléatoire sans coût
  quadratique).
- Horloge de lecture exacte et unique pour la barre, les paroles et Media3 ;
  correction du décalage constant des paroles et de la barre après une
  recherche ou un changement de morceau (le flux AAudio n'est plus vidé) ;
  réglage « Compensation de latence » ; mesures en direct détaillées.
- Lecture à la fréquence et à la résolution natives, sans rééchantillonnage
  par l'application tant que la sortie accepte la fréquence ; mixeur USB
  bit-perfect, mode exclusif, sortie en entiers exacts ; inspecteur honnête
  (rééchantillonnage, audio spatial, DSD → PCM), sans doublons, flèches vers
  le bas.
- Égaliseur, crossfeed, volume, atténuation et ReplayGain appliqués en temps
  réel dans le rappel audio (environ 50 ms au lieu de plusieurs secondes).
- Règle Hi-Res d'Apple Music (24 bits et 88,2 kHz au moins) partout, avec
  migration de la base sans nouvelle analyse.
- Aléatoire restauré au lancement et visible des contrôleurs Bluetooth et de
  l'écran de verrouillage ; session enregistrée moins souvent ; analyse plus
  rapide (lofty d'abord, deux lectures parallèles sur carte SD) ; aide à
  l'exemption de l'optimisation de la batterie sur HyperOS ; bibliothèques
  natives réduites dans l'APK.
- Pochette du mini-lecteur qui ne suivait pas le changement de morceau ;
  carte « Éviter les coupures en arrière-plan » qui ne disparaissait pas
  toujours après l'exemption ; écran de lecture en paysage ; version affichée
  dans Réglages › À propos.

### 1.0.0 (code de version 1)

- Première version : moteur de lecture en Rust inspiré de mpv, FFmpeg et
  MediaCodec, sortie AAudio, bibliothèque, paroles synchronisées, pochettes.

## 6. Licences

Le moteur de lecture est un portage de fichiers de mpv sous **LGPL 2.1 ou
ultérieure** ; FFmpeg est compilé en configuration LGPL et lié dynamiquement.
Le projet est donc distribué sous **LGPL-2.1-or-later**.
