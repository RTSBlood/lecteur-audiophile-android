# Lecteur Audiophile — reproductor de música Android en Rust

[English](../../README.md) · [Français](../fr/README.md) · **Español**

Reproductor de música local para Android, con interfaz en inglés, francés y
español (según el idioma del sistema), cuya lógica completa (decodificación,
procesamiento de la señal, salida de audio, biblioteca, letras, carátulas)
está escrita en **Rust**. La parte de reproducción es un **port a Rust de la
parte funcional de [mpv](https://github.com/mpv-player/mpv)** (sin su
interfaz); Kotlin solo es una capa fina para las API de Android obligatorias
(interfaz Compose, servicio en primer plano, MediaSession, permisos).

## 1. Arquitectura

```
┌──────────────────────────── Android (Kotlin, capa fina) ───────────────────────────────┐
│ Jetpack Compose (pantallas)  PlaybackService + MediaSession (Media3)  Capacidades de    │
│        │  llamadas uniffi (JNA)        │ estado / comandos            │ audio (MediaCodec-│
│        ▼                               ▼                              │ List, Spatializer,│
│ ┌──────────────────────────── MusicEngine (api.rs) ──────────────────────┐  USB, HDMI)    │
└─┼──────────────────────────────────────────────────────────────────────────────────────┼─┘
  │ Núcleo Rust (liblecteur_core.so)                                                      │
  │                                                                                        │
  │  Biblioteca            Reproductor (port de mpv)                       Letras           │
  │  ─────────────         ─────────────────────────────────────────────    ────────        │
  │  escáner multihilo     Hilo «motor» (player/playloop + audio.c)          .lrc / LRC     │
  │  lofty + FFmpeg        Cola, aleatorio, repetición                       enriquecido    │
  │  SQLite WAL + FTS5     ┌───────────── TrackPipeline ──────────────┐      palabra a      │
  │  hojas CUE             │ demux_lavf → decodificador → swresample →│      palabra,      │
  │  listas M3U/M3U8       │ binaural → ReplayGain                    │      SYLT, USLT,   │
  │  carátulas: LRU +      └──────────────────────────────────────────┘      ©lyr         │
  │  caché en disco +      Fundido → orden de canales → búfer SPSC (flotante)               │
  │  paleta (k-medias)     → callback AAudio: ReplayGain, ecualizador, crossfeed, volumen,  │
  │                          limitador, fundido de pausa, conversión exacta → reloj         │
  └────────────────────────────────────────────────────────────────────────────────────────┘
```

### Correspondencia con mpv

| mpv (C) | Este proyecto (Rust) |
|---|---|
| `demux/demux_lavf.c` | `core/src/demux/mod.rs` |
| `demux/cue.c` | `core/src/demux/cue.rs` |
| `audio/decode/ad_lavc.c` | `core/src/audio/decode/ad_lavc.rs` |
| `audio/decode/ad_spdif.c` | `core/src/audio/decode/ad_spdif.rs` (passthrough AC-3/E-AC-3/DTS/DTS-HD/TrueHD) |
| `audio/decode/ad_dsd.c` | `core/src/audio/decode/ad_dsd.rs` (DSD nativo, DoP) |
| `filters/f_decoder_wrapper.c` | `core/src/audio/decode/mod.rs` (lista de decodificadores, alternativa) |
| `filters/f_swresample.c` | `core/src/audio/filter/resample.rs` |
| `audio/chmap.c`, `chmap_sel.c` | `core/src/audio/chmap.rs`, `chmap_sel.rs` |
| `audio/out/ao.c`, `buffer.c` | `core/src/audio/out/mod.rs` + `audio/ring.rs` (+ `out/clock.rs`, `out/render.rs`) |
| `audio/out/ao_aaudio.c` | `core/src/audio/out/aaudio.rs` |
| `audio/out/ao_null.c` | `core/src/audio/out/null.rs` |
| `player/audio.c` (sin pausas, ReplayGain) | `core/src/player/engine.rs` |
| `player/playloop.c`, `loadfile.c` | `core/src/player/engine.rs`, `pipeline.rs` |
| `common/playlist.c` | `core/src/player/queue.rs` |

Añadidos que no existen en mpv: decodificador por hardware **MediaCodec**
(NDK) para Dolby Atmos E-AC-3 JOC y AC-4, salida **multicanal espacializada**
(Spatializer de Android), virtualización **binaural** propia, ecualizador
paramétrico, crossfeed, biblioteca, letras y carátulas.

### Reproducción Dolby / espacial (Path A) y universal (Path B)

El decodificador se elige para cada canción, en este orden, con alternativa
automática en caso de fallo (incluso durante la reproducción):

1. **Passthrough IEC 61937** (Android 14+, HDMI/USB) si está activado y la
   salida lo acepta: el flujo Dolby/DTS se transmite tal cual al
   amplificador.
2. **DoP** para el DSD si está activado y hay un DAC USB conectado.
3. **MediaCodec por hardware** para E-AC-3 JOC (Atmos), AC-4, AC-3, E-AC-3,
   TrueHD, DTS si el fabricante proporciona el decodificador (detectado con
   `MediaCodecList`). Las muestras AC-4 del MP4 se convierten en tramas de
   sincronización como hace `MPEG4Extractor`.
4. **FFmpeg** (libavcodec) para todo lo demás: FLAC hasta 32 bits/384 kHz,
   ALAC, WAV, AIFF, WavPack, APE, TTA, TAK, DSD (DSF/DFF, convertido a PCM
   352,8 kHz y luego reducido si es necesario), Opus, Vorbis, MP3,
   AAC/HE-AAC, Musepack, WMA, y el núcleo de los flujos Dolby/DTS.

**El multicanal se entrega al teléfono con todos sus canales**, como hace
ExoPlayer (Media3). Al decodificador Dolby por hardware se le piden
todos los canales que sabe reproducir (`KEY_MAX_OUTPUT_CHANNEL_COUNT`,
Android 12L+): sin esa clave, él mismo mezcla el Dolby Atmos en estéreo y el
espacializador de Android solo recibe esas dos vías. La salida **AAudio** se
abre luego con la máscara de canales de Android (5.1, 7.1, 5.1.2, 5.1.4,
7.1.2, 7.1.4… hasta 9.1.6; el «5.1(side)» de FFmpeg se convierte en el 5.1 de
Android con un simple cambio de nombre, sin mezcla) y la espacialización
permitida: el **Spatializer de Android** lo reproduce (con seguimiento de la
cabeza si está disponible) o, si el audio espacial está desactivado o no es
compatible con esa salida, el mezclador de Android lo mezcla él mismo. La
aplicación solo transforma el multicanal en dos casos: la virtualización
**binaural** (modelo de cabeza esférica de Brown & Duda) en auriculares
cuando Android no puede espacializar la canción y el ajuste está activado, y
en Android 12 y anteriores (sin máscaras de canales en AAudio). Una salida
HDMI o USB multicanal recibe la disposición más cercana que acepta.

### Reproducción nativa, sin remuestreo

Cada canción se envía a **su frecuencia y resolución originales**: la salida
AAudio se vuelve a abrir a la frecuencia nativa (44,1, 96, 192 kHz…) y la
aplicación solo remuestrea **si el sistema rechaza esa frecuencia**
(alternativa por divisiones enteras, luego 48 kHz). Las capacidades
anunciadas por Android (a menudo solo 48 kHz en el altavoz o por Bluetooth)
ya no provocan un remuestreo por la aplicación.

El mezclador compartido de Android aún puede convertir la señal a su propia
frecuencia: el inspector de la ruta de la señal lo indica con honestidad
(«Remuestreo por la aplicación», «Remuestreo por el mezclador de Android» o
«Sin remuestreo», con la frecuencia y el formato del hardware leídos con
AAudio en Android 14+). Por **Bluetooth**, esa frecuencia del hardware es la
del flujo que Android entrega a la pila Bluetooth (a menudo 48 kHz, también
con audio espacial); el códec (LDAC, aptX, AAC…) lo vuelve a codificar
después a su propia frecuencia (96 kHz con LDAC 96 kHz, por ejemplo), que
Android no comunica a las aplicaciones: el inspector muestra «Entregado al
Bluetooth» con esta aclaración en lugar de presentarla como la frecuencia de
los auriculares. Las rutas directas se usan en cuanto existen:

- **mezclador USB bit-perfect** (Android 14+, `setPreferredMixerAttributes`)
  a la frecuencia exacta de la canción, con un formato entero que transporta
  las muestras sin redondeo (16, 24 o 32 bits; flotante para una
  decodificación con pérdida);
- **modo exclusivo MMAP** (AAudio) cuando el controlador lo permite;
- **DSD nativo (DoP)** solo hacia el mezclador bit-perfect (si no, el DSD se
  convierte a PCM); durante un vaciado del búfer, el silencio DoP mantiene
  el DAC en modo DSD.

La insignia «Bit-perfect» solo se muestra si la fuente es sin pérdida, nada
la modifica (ni ganancia, ni ecualizador, ni volumen por software, ni
remuestreo —incluido el del mezclador—, ni audio espacial, ni conversión
DSD → PCM) y la salida es directa. Si no: «Sin procesamiento» (la aplicación
no modifica nada, Android aún puede mezclar) o «Señal procesada».

### Procesamiento en tiempo real

Los procesamientos globales (ReplayGain, ecualizador, crossfeed, volumen,
atenuación, temporizador, limitador) se aplican **en el callback de AAudio,
después del búfer por software** de 1,5 s: un ajuste se oye tras la sola
latencia del dispositivo (unos 50 ms) en lugar de varios segundos. Los
parámetros se transmiten sin bloqueos; un cambio de filtro se funde en 20 ms
(sin chasquidos). La pantalla del ecualizador aplica el ajuste en directo
mientras se desliza y solo lo guarda al soltar.

### Reloj de reproducción

La posición (barra de progreso, letras, notificación Media3) procede de un
único reloj, calculado en Rust a partir de las marcas de tiempo del
dispositivo (`AAudioStream_getTimestamp`): congelado hasta la primera marca
válida tras un inicio, una reanudación o una búsqueda (el sonido aún no es
audible), estimado a partir de las tramas leídas si las marcas siguen sin
estar disponibles, y luego suavizado (nunca retrocede, correcciones
progresivas, sin deriva). Se tienen en cuenta los silencios insertados
durante un vaciado del búfer y las transiciones sin pausas o con fundido.

El flujo AAudio **nunca se vacía** (`AAudioStream_requestFlush`): en la ruta
AudioTrack de Android (modo compartido), un vaciado reinicia el contador de
marcas de tiempo sin realinearlo con las tramas escritas, y todo el resto de
la reproducción se retrasaba entonces la latencia de salida (letras y barra
desplazadas un valor constante, acumulado en cada búsqueda). Una búsqueda o
un cambio de canción aplica un fundido de 12 ms y luego pausa el flujo: el
final de su búfer, reproducido al reanudar, solo es silencio, y el reloj
espera la primera trama del nuevo contenido. Si el final del búfer no es
silencioso (pausa sin fundido, passthrough, DoP), el flujo se vuelve a
abrir.

**Ajustes › Reproducción › Compensación de latencia** (−200 a +500 ms,
«Ninguna» por defecto) desplaza la barra, las letras y Media3 cuando la
salida añade un retraso que el sistema no indica (algunos auriculares
Bluetooth, efectos del fabricante). Las **mediciones en directo** del
inspector muestran la posición mostrada, la posición medida en la última
marca de tiempo (y la diferencia entre ambas), la latencia de salida medida,
la compensación y el origen del reloj.

**Límites técnicos reales**: ninguna biblioteca libre decodifica el AC-4 ni
los objetos Atmos (JOC). Sin el decodificador Dolby del fabricante, el
E-AC-3 Atmos se decodifica por software en su base 5.1/7.1, y el AC-4 solo
se puede reproducir con el decodificador por hardware o en passthrough.
TrueHD y DTS-HD MA se decodifican sin pérdida con FFmpeg (el contenido de
objetos Atmos / DTS:X solo lo reproduce un amplificador en passthrough).

### Idiomas

La interfaz está disponible en **inglés**, **francés** y **español**. El
idioma sigue al del sistema (o el idioma elegido para la aplicación en los
ajustes de Android 13 y posteriores); para cualquier otro idioma, la
aplicación se muestra en **inglés**. Cada idioma tiene su propia carpeta:

| Idioma | Interfaz Android | Textos del núcleo Rust | README |
|---|---|---|---|
| Inglés (por defecto) | `android/app/src/main/res/values/strings.xml` | `core/i18n/en/core.txt` | `README.md` |
| Francés | `android/app/src/main/res/values-fr/strings.xml` | `core/i18n/fr/core.txt` | `docs/fr/README.md` |
| Español | `android/app/src/main/res/values-es/strings.xml` | `core/i18n/es/core.txt` | `docs/es/README.md` |

En Kotlin, `Langue` (`App.kt`) elige el idioma al iniciar y los textos se
leen con `tr(R.string.…)` / `trn(R.plurals.…)`. El mismo idioma se transmite
al núcleo (`set_core_language`), que traduce sus mensajes (errores,
inspector de la ruta de la señal, listas inteligentes, preajustes del
ecualizador) con `crate::i18n::t` / `tf`; una clave ausente recurre al
inglés. Los separadores decimales siguen el idioma («44,1 kHz» en francés y
español, «44.1 kHz» en inglés). Para añadir un idioma: copiar
`values/strings.xml` en `values-xx/` y `core/i18n/en/` en `core/i18n/xx/`, y
luego añadir `xx` a `Langue.disponibles`, `resourceConfigurations` (Gradle),
`locales_config.xml` y `crate::i18n`.

## 2. Estructura del proyecto

```
Cargo.toml                      espacio de trabajo
ffsys/                          enlaces FFmpeg en bruto (bindgen)
core/                           núcleo Rust (cdylib liblecteur_core.so)
  uniffi.toml                   paquete Kotlin de los enlaces
  i18n/en/  i18n/fr/  i18n/es/  textos del núcleo por idioma (core.txt)
  src/
    lib.rs  api.rs  error.rs  i18n.rs  platform.rs  util.rs
    ff/mod.rs                   envoltorios RAII de FFmpeg
    demux/mod.rs  cue.rs  fd.rs
    audio/chmap.rs  chmap_sel.rs  format.rs  quality.rs  ring.rs
    audio/decode/mod.rs  ad_lavc.rs  ad_spdif.rs  ad_dsd.rs  ad_mediacodec.rs
    audio/filter/mod.rs  resample.rs  biquad.rs  eq.rs  crossfeed.rs  binaural.rs  dynamics.rs
    audio/out/mod.rs  aaudio.rs  null.rs  clock.rs  render.rs
    player/mod.rs  engine.rs  pipeline.rs  output.rs  queue.rs  listen.rs  tests.rs
    library/mod.rs  db.rs  models.rs  labels.rs  scanner.rs  scan_gate.rs  metadata.rs
            artwork.rs  compilations.rs  genres.rs  greek.rs  m3u.rs  tests.rs
    lyrics/mod.rs  lrc.rs  id3.rs
uniffi-bindgen/                 generador de los enlaces Kotlin (anfitrión)
essais/                         banco de pruebas en el ordenador (no se distribuye)
android/                        proyecto Gradle
  app/src/main/
    AndroidManifest.xml
    java/fr/audiophile/lecteur/
      App.kt                    aplicación, idioma (Langue, tr, trn)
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
      core/     (generado por uniffi: lecteur_core.kt)
    res/        tema, iconos, idiomas:
      values/strings.xml        inglés (por defecto)
      values-fr/strings.xml     francés
      values-es/strings.xml     español
docs/fr/README.md  docs/es/README.md   README traducidos
scripts/
  build-ffmpeg-android.sh       FFmpeg LGPL para arm64-v8a / armeabi-v7a
  build-rust.ps1                cargo-ndk + enlaces Kotlin
  build-apk.ps1                 APK instalables (64 y 32 bits)
  essais.ps1                    todas las pruebas del núcleo, en el ordenador
```

## 3. Funciones

- **Reproducción sin pausas** (como el «gapless» de mpv) y **fundido
  encadenado** de potencia constante, desactivado automáticamente entre
  canciones consecutivas del mismo álbum.
- **ReplayGain** por canción / álbum / automático, preamplificación,
  prevención del recorte, ganancia por defecto, compatibilidad con el R128 de
  Opus.
- **Ecualizador paramétrico** de 10 bandas en doble precisión, 13
  preajustes, curva de respuesta mostrada en tiempo real; **limitador** que
  solo actúa si la señal supera 0 dBFS.
- **Crossfeed** (algoritmo bs2b) y **virtualización binaural** del
  multicanal en auriculares.
- **Inspector de la ruta de la señal**: fuente → decodificador →
  procesamiento → remuestreo → salida, leído de arriba abajo, con indicador
  *Bit-perfect / Sin procesamiento / Señal procesada / Bitstream*,
  frecuencia, formato y vías del hardware, latencia medida, origen del reloj
  e interrupciones del búfer. Cada dato aparece una sola vez:
  «Procesamiento» solo enumera lo que modifica las muestras (ReplayGain,
  ecualizador, volumen, conversión DSD → PCM, audio espacial de Android
  cuando la salida realmente lo espacializa, mezcla descendente por el
  mezclador de Android…) o muestra «Sin procesamiento»; el remuestreo, por la
  aplicación o por el mezclador de Android, solo se describe en su propio
  bloque; el mezclador compartido figura en el modo de salida.
- **Insignias** Hi-Res Lossless, Lossless, Dolby Atmos, Dolby Audio, DTS,
  DTS:X, DSD, Multicanal (ver «Insignias de calidad» más abajo).
- **Al tocar una canción** (Ajustes › Reproducción): en canciones, favoritos,
  búsqueda e inicio, «Reproducir solo esta canción» (por defecto) o
  «Reproducir esta canción y luego el resto de la lista». En un álbum, una
  lista, una carpeta, un género o un artista, la reproducción continúa con
  el resto de la lista. Los botones «Reproducir» y «Aleatorio» reproducen
  toda la lista; «Reproducir a continuación» y «Añadir a la cola» no cambian.
- **Colas de reproducción grandes**: la cola nunca se copia entera a la
  interfaz; la hoja de la cola, las carátulas del reproductor y la cola
  Media3 (notificación, Bluetooth) solo leen fragmentos.
- **Modo bit-perfect USB** (Android 14, `setPreferredMixerAttributes`) a la
  frecuencia exacta de cada canción, **DSD nativo (DoP)**, **modo exclusivo
  MMAP**.
- **Hojas CUE**: cada pista de un álbum guardado en un solo archivo aparece
  por separado (letras desplazadas en consecuencia).
- **Listas inteligentes**: las más escuchadas, añadidas recientemente, nunca
  escuchadas, alta resolución, sonido inmersivo, sin pérdida, para
  redescubrir.
- **Reanudación rápida**: cola, canción, posición, aleatorio (con el orden
  original) y repetición restaurados al iniciar; la posición se guarda con
  regularidad durante la reproducción. El botón de los auriculares (o los
  ajustes rápidos de Android) la reanuda aunque la aplicación se haya cerrado.
- **Android Auto**: listas, favoritos, álbumes, artistas, canciones escuchadas
  recientemente, búsqueda y peticiones de voz. La aplicación no viene de Play
  Store: en los ajustes de Android Auto, toque varias veces el número de versión
  para activar el modo desarrollador y marque «Fuentes desconocidas» en los
  ajustes para desarrolladores.
- **Reproducción en segundo plano**: HyperOS y otras capas cierran las
  aplicaciones en segundo plano. El inicio y los ajustes guían hacia la
  exención de la optimización de batería (y, en Xiaomi, hacia «Ahorro de
  batería: Sin restricciones» y el inicio automático). La tarjeta del inicio
  desaparece en cuanto se concede la exención (el estado se vuelve a leer
  varios segundos después de volver de los ajustes, ya que HyperOS lo
  registra con un ligero retraso) y no vuelve a aparecer.
- **Análisis rápido**: las etiquetas y las características técnicas de los
  formatos habituales se leen con lofty; FFmpeg solo se abre para los demás
  (Dolby, DTS, DSD, Matroska…). Solo dos lecturas en paralelo en una tarjeta
  SD. Las canciones aparecen a medida que se encuentran, y las novedades se
  buscan al abrir la aplicación.
- **Recopilatorios**: un álbum cuyas canciones tienen artistas distintos y
  ningún «artista del álbum», guardado en una sola carpeta, aparece como un solo
  álbum.
- **Ahorro de batería con la pantalla apagada** (opción): búfer grande y
  mezclador de bajo consumo de Android, sin bit-perfect, modo exclusivo ni audio
  espacial.
- **Temporizador de apagado** con fundido de 20 s, o parada al final de la
  canción.
- **Abrir con**: reproducción directa de un archivo de audio desde otra
  aplicación.
- Fundido anti-chasquidos al pausar, atenuación (ducking) durante una
  notificación, pausa al desconectar los auriculares, reconexión automática
  de la salida (cambio de auriculares, Bluetooth, DAC).
- Fondo dinámico de la pantalla de reproducción calculado a partir de la
  carátula, barra alfabética de desplazamiento rápido.
- **Horizontal**: pantalla de reproducción en dos paneles (carátula o letras
  a la izquierda, título, barra y controles a la derecha); en la biblioteca,
  el título, las pestañas y las acciones caben en una sola línea, las barras
  de título y el minirreproductor son más bajos, las cabeceras de álbum y de
  artista pasan a horizontal, y el contenido evita el recorte de la cámara.
  La hoja de la cola se adapta a la altura de la pantalla.
- **Pantalla completa** (Ajustes › Pantalla, desactivada por defecto):
  barras de estado y de navegación ocultas en toda la aplicación, incluidas
  las hojas inferiores; deslizar desde un borde las hace reaparecer un
  momento.
- **Modo OLED** (botón de la pantalla de reproducción, o menú «⋮»): pantalla
  negra mínima con el título, el artista, la línea de letra actual, una barra
  fina, el tiempo transcurrido y restante, la hora y los controles, en grises
  atenuados, en el centro exacto de la pantalla (el recorte de la cámara se
  compensa en ambos lados, y el espacio de las letras se reserva para que
  nada salte de una canción a otra). La pantalla permanece encendida durante
  la reproducción (y 5 minutos después de una pausa, para no agotar la
  batería si la música se detiene) y las barras del sistema se ocultan.
  Ajustes › Modo OLED:
  - **Limitar la frecuencia de imagen** (activado por defecto): de 1 a 60
    imágenes por segundo (1 por defecto). La interfaz solo se redibuja a ese
    ritmo, cada minuto para la hora y al cambiar la línea de la letra; la
    ventana solicita el modo de pantalla más lento que baste (60 Hz en lugar
    de 120 Hz en la mayoría de los teléfonos) y, en Android 15, la frecuencia
    elegida, sin aceleración al tocar. Solo son solicitudes: un panel LTPO
    baja por sí solo hasta 1 Hz entre dos imágenes, y una capa como HyperOS
    puede subirla brevemente (hasta 120 Hz) en cada nueva imagen; los
    ajustes muestran las frecuencias anunciadas por la pantalla. Desactivado,
    no se impone nada: el teléfono mantiene su frecuencia por defecto y la
    barra avanza con fluidez, imagen a imagen.
  - **Desplazarse en la barra de progreso** (activado por defecto): tocar o
    deslizar a lo largo de la barra; una marca sigue al dedo con el tiempo
    elegido, y la pantalla sigue el gesto sin límite mientras dura el
    deslizamiento. TalkBack también puede ajustar la posición.
  - **Protección contra el marcado** (desgaste desigual de los píxeles que
    muestran lo mismo durante horas):
    - *Desactivada*: contenido inmóvil;
    - *Ligera* (por defecto): desplazamiento de 2 dp como máximo, en cada
      canción y cada dos minutos; invisible, el contenido permanece
      centrado;
    - *Reforzada*: el contenido deriva lenta y constantemente (curva de
      Lissajous de 16 dp como máximo, recorrida en 7 y 11 minutos, menos de
      un píxel por segundo) aprovechando las imágenes ya producidas, por lo
      tanto sin imágenes adicionales; los controles desaparecen tras 10 s sin
      tocar y un toque los recupera sin activar nada (nunca con TalkBack); los
      grises son un 25 % más oscuros y la carátula está más atenuada.
  - Carátula (oculta por defecto: una imagen enciende muchos píxeles y, fija
    durante horas, puede marcar la pantalla), letras, hora.
- **Menús de pulsación larga** en canciones (listas, inicio, búsqueda,
  cola), álbumes, artistas, géneros, carpetas y listas: reproducir,
  aleatorio, reproducir a continuación, añadir a la cola o a una lista, y
  según el caso ir al álbum o al artista, cambiar el nombre, exportar o
  eliminar una lista. Los mismos menús se abren con «⋮» en las pantallas de
  álbum, artista, género, carpeta y lista. Una colección se reproduce, se
  añade a la cola o a una lista con una sola llamada al núcleo (`TrackSet`),
  en su orden; se muestra una breve confirmación.
- **Arrastrar y soltar** en la cola y en el modo «Reordenar» de las listas:
  cada fila tiene un asa; la lista se desplaza sola cerca de los bordes, y el
  movimiento solo se envía al núcleo al soltar, en una sola llamada (sin
  saltos atrás en pantalla, incluso en una cola de miles de canciones leída
  por fragmentos). TalkBack ofrece «Subir» y «Bajar» en cada fila.
- **Tres idiomas**: inglés, francés y español, según el idioma del sistema
  (inglés en otro caso).

### Insignias de calidad

Una única regla (la de Apple Music), aplicada en todas partes desde una sola
función Rust (`core/src/audio/quality.rs`): insignias de canciones y
álbumes, lista inteligente «Alta resolución», estadísticas de la biblioteca,
resumen del formato e inspector.

- **Hi-Res Lossless**: códec sin pérdida, **al menos 24 bits** (enteros de
  32 bits y flotantes de 32/64 bits incluidos) **y al menos 88,2 kHz** (88,2,
  96, 176,4, 192, 352,8, 384 kHz…). El DSD (DSD64 y superior) siempre es
  Hi-Res.
- **Lossless**: cualquier otro archivo sin pérdida (16 bits/44,1 kHz, 24
  bits a 44,1 o 48 kHz, 16 bits a 96 kHz…).
- Nada para los formatos con pérdida, sea cual sea su frecuencia.

La resolución que se tiene en cuenta es la del archivo (cabecera FLAC,
cookie ALAC, cabecera WAVE…), nunca el formato de salida del decodificador:
un FLAC de 16 bits decodificado en 32 bits sigue siendo un archivo de 16
bits. Las bibliotecas ya analizadas se corrigen al iniciar mediante una
migración de la base de datos, sin nuevo análisis.

| Fuente | Insignia |
|---|---|
| FLAC 24 bits / 48 kHz | Lossless |
| ALAC 24 bits / 88,2 kHz | Hi-Res Lossless |
| FLAC 24 bits / 96 kHz | Hi-Res Lossless |
| WAV 16 bits / 96 kHz | Lossless |
| FLAC 16 bits / 44,1 kHz | Lossless |
| DSD64 | Hi-Res Lossless + DSD |
| AAC 256 kb/s a 96 kHz | — |

## 4. Compilación

Requisitos: Rust (estable reciente), `cargo-ndk`, Android Studio con el SDK
35 y el **NDK 27**, y un entorno Linux (WSL en Windows) para compilar FFmpeg
una sola vez.

```bash
# 1. FFmpeg para Android (en WSL / Linux / macOS, NDK de Linux o macOS)
export ANDROID_NDK_HOME=$HOME/Android/Sdk/ndk/27.2.12479018
./scripts/build-ffmpeg-android.sh
```

```powershell
# 2. Núcleo Rust + enlaces Kotlin (Windows, NDK de Windows)
.\scripts\build-rust.ps1
```

```powershell
# 3. APK instalables
.\scripts\build-apk.ps1
```

```powershell
# 4. Instalación en el teléfono
adb install -r .\LecteurAudiophile.apk
```

Se generan dos APK: `LecteurAudiophile.apk` para teléfonos de 64 bits (casi
todos desde 2017) y `LecteurAudiophile-32bits.apk` para los más antiguos. Si
Android rechaza el primero («aplicación no compatible»), use el segundo.

La compilación Gradle debe usar un JDK 17 a 23 (`JAVA_HOME`, por ejemplo un
JDK 21). Las bibliotecas nativas incluidas en el APK se reducen
(`llvm-strip --strip-unneeded`) después de generar los enlaces, que
necesitan la tabla de símbolos.

```powershell
# Comando completo (Rust para ambas ABI + enlaces Kotlin + APK)
$env:LIBCLANG_PATH="D:\outils\llvm"; $env:JAVA_HOME="D:\outils\jdk21"; .\scripts\build-apk.ps1
```

Los módulos del núcleo sin FFmpeg (reloj de reproducción, renderizado en
tiempo real, búfer circular, filtros, cola, letras, CUE, regla Hi-Res,
migración de la base de datos, elección de la salida, ajustes) tienen
pruebas unitarias; como el núcleo está enlazado a FFmpeg para Android, se
ejecutan en el ordenador en la crate `essais/`, que incluye los módulos reales
mediante `#[path]` y solo sustituye FFmpeg y los decodificadores. El motor
completo (`player/tests.rs`) y la biblioteca (`library/tests.rs`) se prueban
igual.

```powershell
# Todas las pruebas (unos quince segundos una vez compiladas)
.\scripts\essais.ps1
```

Los APK «release» están firmados con la clave de depuración para poder
instalarlos directamente; use su propia clave para una distribución pública.

El número de versión figura en `android/app/build.gradle.kts`
(`versionCode`, `versionName`) y en el `Cargo.toml` raíz
(`[workspace.package] version`); ambos son idénticos y la versión se muestra
en Ajustes › Acerca de.

## 5. Historial de versiones

### 3.7.6 (código de versión 16) — inspector de la señal, letras, búsqueda en griego

- **Ruta de la señal**: en los últimos segundos de una canción, el inspector sigue
  describiendo la que se oye en lugar de la siguiente, y ya no queda vacío al final
  de la cola.
- **Letras y hojas .cue** guardadas en el antiguo formato de Windows: las comillas
  tipográficas, los puntos suspensivos y los demás caracteres especiales se
  muestran correctamente.
- **Búsqueda**: los títulos griegos se encuentran con o sin acentos, también cuando
  están escritos en mayúsculas.
- **Primer inicio**: las carpetas elegidas se conservan al girar el teléfono.

### 3.7.5 (código de versión 15) — géneros reunidos, textos cortados o poco legibles

- Un género aparece una sola vez aunque las etiquetas lo escriban de otra forma
  («J-Pop» y «J-pop», «Hip Hop» y «Hip-Hop»), con su forma más habitual. Los
  archivos no se modifican.
- El texto del botón aleatorio («Lecture aléatoire» en francés) ya no se corta y
  cabe en una línea, también junto a la barra alfabética. Con una letra grande,
  los dos botones crecen juntos.
- Las etiquetas de calidad bajo las carátulas de álbum («Dolby Atmos», «Hi-Res
  Lossless») ya no se cortan: la segunda pasa a la línea siguiente. Lo mismo para
  los dos botones de batería de los ajustes.
- Los textos siguen siendo legibles sobre una carátula clara: nombres de los
  géneros, parte superior del reproductor e icono de la canción en curso.
- Sin listas, el texto de ayuda ya no queda oculto tras el botón «Nueva lista».

### 3.7.0 (código de versión 10) — Android Auto, botón de los auriculares, menos batería

- **Botón de los auriculares**: «reproducir» reanuda la última cola donde se
  detuvo, aunque la aplicación se haya cerrado. También el reproductor de los
  ajustes rápidos de Android.
- **Android Auto**: listas, favoritos, álbumes, artistas, canciones escuchadas
  recientemente, búsqueda y peticiones de voz (véase «Funciones» para
  activarlo).
- **Los recopilatorios** se reúnen en un solo álbum, «Varios artistas», en lugar
  de un álbum por artista.
- **Primer análisis**: las canciones aparecen a medida que se encuentran. Un
  análisis interrumpido por Android conserva lo que ya ha leído.
- **Las novedades** se buscan al abrir la aplicación, como máximo cada media hora
  y sin mensaje si nada ha cambiado (Ajustes › Biblioteca).
- **Carpeta oculta**: cuando una carpeta elegida contiene un archivo `.nomedia`,
  la aplicación lo indica y propone leerla de todos modos, en lugar de mostrar
  una biblioteca vacía.
- **Batería**: durante la reproducción, el motor se despierta como máximo ocho
  veces por segundo en lugar de cien, dos o tres con la pantalla apagada; la
  barra de progreso y las letras solo se redibujan cuando cambian, y nada se
  redibuja con el teléfono bloqueado. Opción «Ahorrar batería con la pantalla
  apagada».
- **Rapidez**: las listas vuelven de inmediato al regresar a una pantalla, las
  miniaturas se crean aproximadamente el doble de rápido y con menos memoria, y
  la aplicación devuelve sus imágenes y listas cuando Android anda escaso de
  memoria.
- **Los mensajes** de la parte inferior se sustituyen en lugar de acumularse.
- **APK más ligeros**: uno para teléfonos de 64 bits y otro para los de 32 bits.
- Las pruebas del núcleo forman parte del proyecto (`essais/`).

### 3.6.0 (código de versión 9) — listas, búsqueda y llamadas, 30 correcciones

- **La importación de listas** (.m3u/.m3u8) reconoce los archivos por el final
  de su ruta y después por el título y la duración: ya no se confunden dos
  «01 - Intro», se leen las direcciones con `%20` (VLC) y se anuncia el
  resultado («38 de 40 canciones»).
- **La búsqueda** encuentra títulos coreanos, japoneses, rusos y griegos con
  acentos.
- **Llamadas**: el reproductor sigue protegido contra la detención por Android
  durante una llamada larga, continúa tras dos interrupciones seguidas y se
  respeta una pausa pedida desde los auriculares durante la llamada. Abrir la
  aplicación ya no corta el sonido de otra.
- **«Abrir con»**: se muestran el nombre real del archivo y su propia carátula,
  se pueden leer adjuntos privados y la cola anterior ya no ocupa el lugar del
  archivo pedido.
- **Archivos ilegibles**: una tarjeta SD retirada da un solo mensaje y la cola
  se conserva, en lugar de miles de errores. Un archivo dañado ya no desactiva
  el fundido encadenado y la canción que sigue a una desaparecida empieza desde
  el principio. Una muestra no válida ya no deja mudo el ecualizador. Un
  archivo de 32 bits enteros ya no se anuncia como bit-perfect cuando se
  transmiten 24 bits.
- **Las listas** vuelven a donde las dejó e indican una carga o un análisis en
  curso en lugar de «ninguna canción». La barra alfabética ya no tapa los
  botones «⋮». El tiempo restante de la cola disminuye.
- **Gestos**: un deslizamiento en curso cuando cambia la canción se cancela en
  lugar de aplicarse a la siguiente; deslizar la carátula en pausa mantiene la
  pausa. Las acciones muy seguidas se ejecutan en orden.
- **Letras y etiquetas**: archivos .lrc en UTF-16, líneas
  `[Verse 1: Nombre]`, varios artistas o géneros por canción, años mal
  escritos, `ALBUM ARTIST`. Hojas .cue: mayúsculas del nombre de archivo,
  álbumes de dos discos, pistas de datos.
- **Primer inicio**: título legible, acceso a los ajustes de la aplicación tras
  dos rechazos, carpetas inutilizables señaladas. Si la biblioteca no se abre,
  se muestra el motivo con un botón «Reintentar». Un almacenamiento lleno ya no
  bloquea el análisis.
- Accesibilidad: nombres de interruptores y controles deslizantes, ecualizador
  en decibelios; las ventanas de selección se desplazan en horizontal.
- Tras un análisis, la cola en curso sigue los archivos movidos. El script de
  compilación usa la versión del NDK elegida por el proyecto.

### 3.5.0 (código de versión 8) — favoritos conservados, cola fiable, 15 correcciones

- **Un análisis ya no borra nada.** Cuando falta la tarjeta SD (o una
  carpeta), sus canciones quedan intactas y se avisa de la carpeta. Un archivo
  eliminado solo se oculta: favorito, reproducciones y listas vuelven con él.
  Un archivo movido o renombrado los conserva. Quitar una carpeta en los
  ajustes pide confirmación. La base de datos se actualiza automáticamente.
- Modificar la cola en los últimos segundos de una canción (quitar, mover,
  reproducir a continuación, aleatorio, repetición, temporizador) ya no
  detiene la música ni salta canciones: lo que ya estaba decodificado se
  sustituye, con una caída muy breve solo cuando hace falta.
- Contador de reproducciones: una por escucha, tras 30 segundos o la mitad de
  la canción. Desplazarse por la canción ya no añade ninguna; se cuentan la
  primera canción tras abrir la aplicación y cada vuelta de «repetir una».
- El reproductor ya no se queda «reproduciendo» sin sonido: un DSD rechazado
  por el DAC se reproduce en PCM en cada canción, un desplazamiento fallido
  vuelve a leer el archivo y una canción imposible de preparar se salta.
- «Modo bit-perfect USB» y «Modo exclusivo» se aplican al momento, también al
  conectar o desconectar un DAC durante la reproducción. En bit-perfect, una
  canción de 24 bits que sigue a una de 16 conserva sus 24 bits.
- Un archivo que hace fallar la lectura de etiquetas (Opus de más de 8
  canales, fecha MP3 dañada) ya no bloquea el análisis: lo lee FFmpeg. Una
  carpeta añadida durante un análisis se analiza justo después.
- Una hoja .cue junto a un álbum ya dividido no daña sus títulos, duraciones
  ni ReplayGain; solo sirve para nombrar archivos sin etiquetas.
- Una carátula añadida o cambiada aparece tras un análisis. «Artista
  desconocido» y «Sin género» tienen una sola línea cada uno (un duplicado
  podía cerrar la aplicación).
- «Abrir con»: girar el teléfono ya no reinicia el archivo. Auriculares
  desconectados durante una llamada: la música ya no continúa por el altavoz.
  El volumen ya no se queda bajo tras una notificación. Dos toques rápidos en
  la flecha de volver ya no dejan una pantalla negra.

### 3.4.0 (código de versión 7) — multicanal entregado a Android

- El Dolby Atmos (E-AC-3 JOC) y las demás canciones multicanal llegan al
  audio espacial de Android con todos sus canales, seguimiento de la cabeza
  incluido: ahora se piden todos los canales al decodificador Dolby por
  hardware, como hace ExoPlayer (Media3). Antes mezclaba él mismo el Atmos
  en estéreo, de modo que el espacializador solo recibía estéreo y el
  resultado difería de otros reproductores como Apple Music.
- La aplicación ya no mezcla el multicanal a partir de Android 12L: el
  espacializador de Android lo reproduce o, sin audio espacial, el mezclador
  de Android lo mezcla él mismo. La virtualización binaural de la aplicación
  solo se usa en auriculares cuando Android no puede espacializar la
  canción.
- Inspector de la ruta de la señal: vías del hardware, «Mezcla descendente
  por el mezclador de Android» cuando Android mezcla el multicanal y, por
  Bluetooth, «Entregado al Bluetooth» con una aclaración: el códec (LDAC,
  aptX, AAC…) vuelve a codificar después la señal a su propia frecuencia,
  que Android no comunica a las aplicaciones (se muestran 48 kHz mientras el
  LDAC funciona a 96 kHz).
- Salida HDMI/USB multicanal: un 7.1 hacia un amplificador 5.1 conserva el
  canal LFE (5.1 en lugar de 5.0).

### 3.3.0 (código de versión 6) — inglés, francés, español

- Interfaz traducida al inglés, francés y español; el idioma sigue al del
  sistema (o el idioma de la aplicación en Android 13+) y se usa el inglés
  para cualquier otro idioma.
- Textos organizados por idioma: `res/values` (inglés), `res/values-fr`,
  `res/values-es` para la interfaz, `core/i18n/<idioma>/core.txt` para los
  mensajes del núcleo Rust (errores, inspector de la señal, listas
  inteligentes, preajustes del ecualizador).
- Números, frecuencias y horas en el formato del idioma elegido; los
  preajustes del ecualizador conservan su identificador, por lo que no se
  pierde ningún ajuste.
- README en inglés, con sus versiones francesa y española en `docs/`.

### 3.2.0 (código de versión 5) — protección reforzada del modo OLED

- Protección contra el marcado en tres niveles: desactivada, ligera (el
  ajuste de la 3.1.0, conservado tal cual) o reforzada (deriva lenta sin
  imágenes adicionales, controles ocultos en reposo, grises más oscuros).
- Frecuencia de imagen: los ajustes ya no prometen una frecuencia de
  pantalla fija; indican lo que solicita la aplicación, enumeran las
  frecuencias anunciadas por la pantalla y explican el vaivén de un panel
  LTPO en HyperOS (1 Hz en reposo, subida breve en cada nueva imagen).

### 3.1.0 (código de versión 4) — ajustes de pantalla

- Modo OLED de nuevo centrado: el desplazamiento anti-marcado podía alcanzar
  12 dp, el recorte de la cámara solo se compensaba en un lado, y la línea
  de la letra aparecía o desaparecía según la canción. Desplazamiento
  reducido a 2 dp como máximo (y desactivable), recorte compensado en ambos
  lados, espacio de las letras reservado.
- Modo OLED: frecuencia de imagen ajustable de 1 a 60 imágenes por segundo,
  o frecuencia por defecto del teléfono; desplazamiento en la barra de
  progreso (desactivable).
- Ajuste «Pantalla completa» para toda la aplicación.
- Los ajustes de pantalla (pantalla completa y modo OLED) forman un solo
  conjunto en el núcleo (`DisplaySettings`); se conservan las opciones de la
  3.0.0.

### 3.0.0 (código de versión 3) — horizontal, modo OLED, arrastrar y soltar, menús

- Biblioteca y pantallas de detalle utilizables en horizontal: cabecera en
  una sola línea (título, pestañas, acciones), barras de título y
  minirreproductor más bajos, cabeceras de álbum y de artista en horizontal,
  recorte de la cámara evitado. El margen de la barra de estado ya no se
  cuenta dos veces encima de las barras de título (también se perdía espacio
  en vertical).
- Modo OLED: pantalla negra mínima, encendida durante la reproducción,
  barras del sistema ocultas, frecuencia de pantalla mínima, una imagen por
  segundo como máximo, desplazamiento anti-marcado; opciones en Ajustes ›
  Modo OLED (carátula, letras, hora).
- Reordenación por arrastrar y soltar (asa) de la cola y de las listas, con
  desplazamiento automático.
- Menús de pulsación larga en canciones, álbumes, artistas, géneros,
  carpetas y listas (reproducir, aleatorio, reproducir a continuación,
  añadir a la cola o a una lista…), también accesibles con «⋮» en las
  pantallas de detalle.

### 2.0.0 (código de versión 2) — revisión completa

- Tocar una canción en canciones, favoritos, búsqueda o inicio ya no pone
  toda la biblioteca en la cola (ajuste «Al tocar una canción»); las colas
  muy grandes siguen siendo fluidas (fragmentos, ventana Media3, carátulas
  bajo demanda, inserción y aleatorio sin coste cuadrático).
- Reloj de reproducción exacto y único para la barra, las letras y Media3;
  corrección del desfase constante de las letras y la barra tras una
  búsqueda o un cambio de canción (el flujo AAudio ya no se vacía); ajuste
  «Compensación de latencia»; mediciones en directo detalladas.
- Reproducción a la frecuencia y resolución nativas, sin remuestreo por la
  aplicación mientras la salida acepte la frecuencia; mezclador USB
  bit-perfect, modo exclusivo, salida en enteros exactos; inspector honesto
  (remuestreo, audio espacial, DSD → PCM), sin duplicados, flechas hacia
  abajo.
- Ecualizador, crossfeed, volumen, atenuación y ReplayGain aplicados en
  tiempo real en el callback de audio (unos 50 ms en lugar de varios
  segundos).
- Regla Hi-Res de Apple Music (al menos 24 bits y 88,2 kHz) en todas partes,
  con migración de la base de datos sin nuevo análisis.
- Aleatorio restaurado al iniciar y visible para los controladores Bluetooth
  y la pantalla de bloqueo; sesión guardada con menos frecuencia; análisis
  más rápido (lofty primero, dos lecturas en paralelo en tarjeta SD); ayuda
  para la exención de la optimización de batería en HyperOS; bibliotecas
  nativas reducidas en el APK.
- Carátula del minirreproductor que no seguía el cambio de canción; tarjeta
  «Evitar cortes en segundo plano» que no siempre desaparecía tras la
  exención; pantalla de reproducción en horizontal; versión mostrada en
  Ajustes › Acerca de.

### 1.0.0 (código de versión 1)

- Primera versión: motor de reproducción en Rust inspirado en mpv, FFmpeg y
  MediaCodec, salida AAudio, biblioteca, letras sincronizadas, carátulas.

## 6. Licencias

El motor de reproducción es un port de archivos de mpv bajo **LGPL 2.1 o
posterior**; FFmpeg se compila en configuración LGPL y se enlaza
dinámicamente. Por lo tanto, el proyecto se distribuye bajo
**LGPL-2.1-or-later**.
