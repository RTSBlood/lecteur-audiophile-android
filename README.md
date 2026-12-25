# Lecteur Audiophile — an Android music player in Rust

**English** · [Français](docs/fr/README.md) · [Español](docs/es/README.md)

Local music player for Android, with an interface in English, French and
Spanish (following the system language), whose entire logic (decoding,
signal processing, audio output, library, lyrics, artwork) is written in
**Rust**. The playback part is a **Rust port of the functional part of
[mpv](https://github.com/mpv-player/mpv)** (without its interface); Kotlin is
only a thin layer for the mandatory Android APIs (Compose interface,
foreground service, MediaSession, permissions).

## 1. Architecture

```
┌──────────────────────────── Android (Kotlin, thin layer) ──────────────────────────────┐
│ Jetpack Compose (screens)  PlaybackService + MediaSession (Media3)   Audio capabilities  │
│        │  uniffi calls (JNA)           │ state / commands             │ (MediaCodecList,  │
│        ▼                               ▼                              │  Spatializer,     │
│ ┌──────────────────────────── MusicEngine (api.rs) ──────────────────────┐  USB, HDMI)    │
└─┼──────────────────────────────────────────────────────────────────────────────────────┼─┘
  │ Rust core (liblecteur_core.so)                                                        │
  │                                                                                        │
  │  Library               Player (mpv port)                               Lyrics           │
  │  ─────────────         ─────────────────────────────────────────────    ────────        │
  │  multi-threaded        "engine" thread (player/playloop + audio.c)       .lrc / word-   │
  │  scanner               Queue, shuffle, repeat                            by-word        │
  │  lofty + FFmpeg        ┌───────────── TrackPipeline ──────────────┐      enhanced LRC,  │
  │  SQLite WAL + FTS5     │ demux_lavf → decoder → swresample →      │      SYLT, USLT,   │
  │  CUE sheets            │ binaural → ReplayGain                    │      ©lyr         │
  │  M3U/M3U8 playlists    └──────────────────────────────────────────┘                   │
  │  artwork: LRU +        Crossfade → channel order → SPSC buffer (float)                  │
  │  disk cache +          → AAudio callback: ReplayGain, equalizer, crossfeed, volume,     │
  │  palette (k-means)       limiter, pause fade, exact conversion → clock                  │
  └────────────────────────────────────────────────────────────────────────────────────────┘
```

### Mapping to mpv

| mpv (C) | This project (Rust) |
|---|---|
| `demux/demux_lavf.c` | `core/src/demux/mod.rs` |
| `demux/cue.c` | `core/src/demux/cue.rs` |
| `audio/decode/ad_lavc.c` | `core/src/audio/decode/ad_lavc.rs` |
| `audio/decode/ad_spdif.c` | `core/src/audio/decode/ad_spdif.rs` (AC-3/E-AC-3/DTS/DTS-HD/TrueHD passthrough) |
| `audio/decode/ad_dsd.c` | `core/src/audio/decode/ad_dsd.rs` (native DSD, DoP) |
| `filters/f_decoder_wrapper.c` | `core/src/audio/decode/mod.rs` (decoder list, fallback) |
| `filters/f_swresample.c` | `core/src/audio/filter/resample.rs` |
| `audio/chmap.c`, `chmap_sel.c` | `core/src/audio/chmap.rs`, `chmap_sel.rs` |
| `audio/out/ao.c`, `buffer.c` | `core/src/audio/out/mod.rs` + `audio/ring.rs` (+ `out/clock.rs`, `out/render.rs`) |
| `audio/out/ao_aaudio.c` | `core/src/audio/out/aaudio.rs` |
| `audio/out/ao_null.c` | `core/src/audio/out/null.rs` |
| `player/audio.c` (gapless, ReplayGain) | `core/src/player/engine.rs` |
| `player/playloop.c`, `loadfile.c` | `core/src/player/engine.rs`, `pipeline.rs` |
| `common/playlist.c` | `core/src/player/queue.rs` |

Additions not found in mpv: **MediaCodec** hardware decoder (NDK) for Dolby
Atmos E-AC-3 JOC and AC-4, **spatialized multichannel** output (Android
Spatializer), in-house **binaural** virtualization, parametric equalizer,
crossfeed, library, lyrics and artwork.

### Dolby / spatial playback (Path A) and universal playback (Path B)

The decoder is chosen for each track, in this order, with automatic fallback
on failure (even during playback):

1. **IEC 61937 passthrough** (Android 14+, HDMI/USB) if enabled and accepted
   by the output: the Dolby/DTS stream is sent as is to the amplifier.
2. **DoP** for DSD if enabled and a USB DAC is connected.
3. **Hardware MediaCodec** for E-AC-3 JOC (Atmos), AC-4, AC-3, E-AC-3,
   TrueHD, DTS if the manufacturer provides the decoder (detected through
   `MediaCodecList`). AC-4 samples from MP4 are converted into sync frames
   the way `MPEG4Extractor` does.
4. **FFmpeg** (libavcodec) for everything else: FLAC up to 32-bit/384 kHz,
   ALAC, WAV, AIFF, WavPack, APE, TTA, TAK, DSD (DSF/DFF, converted to
   352.8 kHz PCM then reduced if needed), Opus, Vorbis, MP3, AAC/HE-AAC,
   Musepack, WMA, and the core of Dolby/DTS streams.

**Multichannel is handed to the phone with all its channels**, as ExoPlayer
(Media3) does. The hardware Dolby decoder is asked for every channel it
can render (`KEY_MAX_OUTPUT_CHANNEL_COUNT`, Android 12L+): without that key,
it mixes Dolby Atmos down to stereo itself and Android's spatializer only
gets those two channels. The **AAudio** output is then opened with Android's
own channel mask (5.1, 7.1, 5.1.2, 5.1.4, 7.1.2, 7.1.4… up to 9.1.6; FFmpeg's
"5.1(side)" becomes Android's 5.1 by a simple relabeling, without mixing) and
spatialization allowed: the **Android Spatializer** renders it (with head
tracking when available) or, when spatial audio is off or not supported on
that output, the Android mixer mixes it down itself. The app only transforms
multichannel in two cases: **binaural** virtualization (Brown & Duda
spherical head model) on headphones when Android cannot spatialize the track
and the setting is on, and on Android 12 and earlier (no channel masks in
AAudio). An HDMI or USB multichannel output gets the closest layout it
accepts.

### Native playback, without resampling

Each track is sent at **its original sample rate and resolution**: the AAudio
output is reopened at the native rate (44.1, 96, 192 kHz…) and the app only
resamples **if the system refuses that rate** (fallback by integer
divisions, then 48 kHz). The capabilities advertised by Android (often only
48 kHz on the speaker or over Bluetooth) no longer trigger resampling by the
app.

Android's shared mixer may still convert the signal to its own rate: the
signal path inspector says so honestly ("Resampling by the app",
"Resampling by the Android mixer" or "No resampling", with the hardware rate
and format read through AAudio on Android 14+). Over **Bluetooth**, that
hardware rate is the one of the stream Android hands to the Bluetooth stack
(often 48 kHz, also with spatial audio); the codec (LDAC, aptX, AAC…) then
re-encodes it at its own rate (96 kHz with LDAC 96 kHz, for example), which
Android does not share with apps: the inspector shows "Sent to Bluetooth"
with this note instead of presenting it as the rate of the headphones.
Direct paths are used as soon as they exist:

- **USB bit-perfect mixer** (Android 14+, `setPreferredMixerAttributes`) at
  the exact rate of the track, with an integer format that carries the
  samples without rounding (16, 24 or 32 bits; float for lossy decoding);
- **MMAP exclusive mode** (AAudio) when the driver allows it;
- **Native DSD (DoP)** only to the bit-perfect mixer (otherwise DSD is
  converted to PCM); during an underrun, DoP silence keeps the DAC locked in
  DSD mode.

The "Bit-perfect" badge is only shown if the source is lossless, nothing
modifies it (no gain, equalizer, software volume, resampling — including by
the mixer —, spatial audio or DSD → PCM conversion) and the output is direct.
Otherwise: "No processing" (the app changes nothing, Android may still mix)
or "Processed signal".

### Real-time processing

Global processing (ReplayGain, equalizer, crossfeed, volume, ducking, sleep
timer, limiter) is applied **in the AAudio callback, after the 1.5 s software
buffer**: a setting is heard after the device latency alone (about 50 ms)
instead of several seconds. Parameters are passed without blocking locks; a
filter change is faded over 20 ms (no clicks). The equalizer screen applies
the setting live while dragging and only saves it on release.

### Playback clock

The position (progress bar, lyrics, Media3 notification) comes from a single
clock, computed in Rust from the device timestamps
(`AAudioStream_getTimestamp`): frozen until the first valid timestamp after a
start, a resume or a seek (the sound is not audible yet), estimated from the
frames read if timestamps remain unavailable, then smoothed (never going
backwards, progressive corrections, no drift). Silences inserted during an
underrun and gapless or crossfaded transitions are taken into account.

The AAudio stream is **never flushed** (`AAudioStream_requestFlush`): on
Android's AudioTrack path (shared mode), a flush resets the timestamp counter
without re-aligning it with the written frames, and the rest of playback was
then delayed by the output latency (lyrics and bar shifted by a constant
amount, accumulated at each seek). A seek or a track change applies a 12 ms
fade then pauses the stream: the end of its buffer, replayed on resume, is
only silence, and the clock waits for the first frame of the new content. If
the end of the buffer is not silent (pause without fade, passthrough, DoP),
the stream is reopened.

**Settings › Playback › Latency compensation** (−200 to +500 ms, "None" by
default) shifts the bar, the lyrics and Media3 when the output adds a delay
the system doesn't report (some Bluetooth headphones, manufacturer effects).
The inspector's **live measurements** show the displayed position, the
position measured at the last timestamp (and the offset between the two),
the measured output latency, the compensation and the clock source.

**Real technical limits**: no free library decodes AC-4 or Atmos objects
(JOC). Without the manufacturer's Dolby decoder, E-AC-3 Atmos is decoded in
software on its 5.1/7.1 bed, and AC-4 can only be played with the hardware
decoder or in passthrough. TrueHD and DTS-HD MA are decoded losslessly by
FFmpeg (Atmos / DTS:X object content is only rendered by an amplifier in
passthrough).

### Languages

The interface is available in **English**, **French** and **Spanish**. The
language follows the system (or the language chosen for the app in the
settings of Android 13 and later); for any other language, the app is shown
in **English**. Each language has its own folder:

| Language | Android interface | Rust core texts | README |
|---|---|---|---|
| English (default) | `android/app/src/main/res/values/strings.xml` | `core/i18n/en/core.txt` | `README.md` |
| French | `android/app/src/main/res/values-fr/strings.xml` | `core/i18n/fr/core.txt` | `docs/fr/README.md` |
| Spanish | `android/app/src/main/res/values-es/strings.xml` | `core/i18n/es/core.txt` | `docs/es/README.md` |

On the Kotlin side, `Langue` (`App.kt`) picks the language at startup and
texts are read with `tr(R.string.…)` / `trn(R.plurals.…)`. The same language
is passed to the core (`set_core_language`), which translates its messages
(errors, signal path inspector, smart playlists, equalizer presets) with
`crate::i18n::t` / `tf`; a missing key falls back to English. Decimal
separators follow the language ("44.1 kHz" in English, "44,1 kHz" in French
and Spanish). To add a language: copy `values/strings.xml` into
`values-xx/` and `core/i18n/en/` into `core/i18n/xx/`, then add `xx` to
`Langue.disponibles`, `resourceConfigurations` (Gradle),
`locales_config.xml` and `crate::i18n`.

## 2. Project layout

```
Cargo.toml                      workspace
ffsys/                          raw FFmpeg bindings (bindgen)
core/                           Rust core (cdylib liblecteur_core.so)
  uniffi.toml                   Kotlin package of the bindings
  i18n/en/  i18n/fr/  i18n/es/  core texts per language (core.txt)
  src/
    lib.rs  api.rs  error.rs  i18n.rs  platform.rs  util.rs
    ff/mod.rs                   FFmpeg RAII wrappers
    demux/mod.rs  cue.rs  fd.rs
    audio/chmap.rs  chmap_sel.rs  format.rs  quality.rs  ring.rs
    audio/decode/mod.rs  ad_lavc.rs  ad_spdif.rs  ad_dsd.rs  ad_mediacodec.rs
    audio/filter/mod.rs  resample.rs  biquad.rs  eq.rs  crossfeed.rs  binaural.rs  dynamics.rs
    audio/out/mod.rs  aaudio.rs  null.rs  clock.rs  render.rs
    player/mod.rs  engine.rs  pipeline.rs  output.rs  queue.rs  listen.rs  tests.rs
    library/mod.rs  db.rs  models.rs  labels.rs  scanner.rs  scan_gate.rs  metadata.rs
            artwork.rs  compilations.rs  genres.rs  greek.rs  m3u.rs  tests.rs
    lyrics/mod.rs  lrc.rs  id3.rs
uniffi-bindgen/                 Kotlin bindings generator (host)
essais/                         test bench for the computer (not shipped)
android/                        Gradle project
  app/src/main/
    AndroidManifest.xml
    java/fr/audiophile/lecteur/
      App.kt                    application, language (Langue, tr, trn)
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
      core/     (generated by uniffi: lecteur_core.kt)
    res/        theme, icons, languages:
      values/strings.xml        English (default)
      values-fr/strings.xml     French
      values-es/strings.xml     Spanish
docs/fr/README.md  docs/es/README.md   translated READMEs
scripts/
  build-ffmpeg-android.sh       LGPL FFmpeg for arm64-v8a / armeabi-v7a
  build-rust.ps1                cargo-ndk + Kotlin bindings
  build-apk.ps1                 installable APKs (64-bit and 32-bit)
  essais.ps1                    every core test, on the computer
```

## 3. Features

- **Gapless playback** (like mpv's gapless) and constant-power
  **crossfade**, automatically disabled between consecutive tracks of the
  same album.
- **ReplayGain** track / album / automatic, preamp, clipping prevention,
  default gain, support for Opus R128.
- 10-band **parametric equalizer** in double precision, 13 presets, response
  curve shown in real time; **limiter** that only acts if the signal exceeds
  0 dBFS.
- **Crossfeed** (bs2b algorithm) and **binaural virtualization** of
  multichannel on headphones.
- **Signal path inspector**: source → decoder → processing → resampling →
  output, read top to bottom, with a *Bit-perfect / No processing / Processed
  signal / Bitstream* indicator, hardware rate, format and channels, measured
  latency, clock source and buffer underruns. Each piece of information
  appears only once: "Processing" only lists what modifies the samples
  (ReplayGain, equalizer, volume, DSD → PCM conversion, Android spatial audio
  when the output actually spatializes, downmix by the Android mixer…) or
  shows "No processing"; resampling, by the
  app or by the Android mixer, is only described in its own block; the shared
  mixer appears in the output mode.
- **Badges** Hi-Res Lossless, Lossless, Dolby Atmos, Dolby Audio, DTS, DTS:X,
  DSD, Multichannel (see "Quality badges" below).
- **When tapping a track** (Settings › Playback): in tracks, favorites,
  search and home, "Play only this track" (default) or "Play this track then
  the rest of the list". In an album, a playlist, a folder, a genre or an
  artist, playback continues with the rest of the list. The "Play" and
  "Shuffle" buttons play the whole list; "Play next" and "Add to queue" are
  unchanged.
- **Large play queues**: the queue is never copied entirely to the
  interface; the queue sheet, the player artwork and the Media3 queue
  (notification, Bluetooth) only read slices of it.
- **USB bit-perfect mode** (Android 14, `setPreferredMixerAttributes`) at the
  exact rate of each track, **native DSD (DoP)**, **MMAP exclusive mode**.
- **CUE sheets**: each track of an album stored as a single file appears
  separately (lyrics shifted accordingly).
- **Smart playlists**: most played, recently added, never played, high
  resolution, immersive sound, lossless, rediscover.
- **Quick resume**: queue, track, position, shuffle (with the original order)
  and repeat restored at launch; the position is saved regularly during
  playback. The headphone button (or Android's quick settings) resumes it even
  when the app has been closed.
- **Android Auto**: playlists, favorites, albums, artists, recently played
  tracks, search and voice requests. The app doesn't come from the Play Store:
  in Android Auto's settings, tap the version number several times to enable
  developer mode, then turn on "Unknown sources" in the developer settings.
- **Background playback**: HyperOS and other skins kill apps in the
  background. Home and settings guide the user to the battery optimization
  exemption (and, on Xiaomi, to "Battery saver: No restrictions" and
  autostart). The home card disappears as soon as the exemption is granted
  (the state is read again several seconds after returning from the
  settings, as HyperOS records it with a slight delay) and never comes back.
- **Fast scanning**: tags and technical properties of common formats are
  read by lofty; FFmpeg is only opened for the others (Dolby, DTS, DSD,
  Matroska…). Only two parallel reads on an SD card. Tracks appear as they are
  found, and new ones are looked for when the app opens.
- **Compilations**: an album whose tracks have different artists and no "album
  artist" tag, stored in a single folder, appears as one album.
- **Power saving with the screen off** (option): large buffer and Android's
  low-power mixer, when neither bit-perfect, exclusive mode nor spatial audio
  is in use.
- **Sleep timer** with a 20 s fade, or stop at the end of the track.
- **Open with**: play an audio file directly from another app.
- Anti-click fade on pause, ducking during a notification, pause when
  headphones are unplugged, automatic output reconnection (headphone change,
  Bluetooth, DAC).
- Dynamic background of the playback screen computed from the artwork,
  alphabetical fast-scroll bar.
- **Landscape**: two-pane playback screen (artwork or lyrics on the left,
  title, bar and controls on the right); in the library, the title, tabs and
  actions fit on a single line, title bars and the mini-player are lower,
  album and artist headers become horizontal, and the content avoids the
  camera cutout. The queue sheet adapts to the screen height.
- **Full screen** (Settings › Display, off by default): status and navigation
  bars hidden throughout the app, bottom sheets included; swiping from an
  edge brings them back for a moment.
- **OLED mode** (button on the playback screen, or "⋮" menu): minimal black
  screen with the title, artist, current lyric line, a thin bar, elapsed and
  remaining time, the clock and controls, in dimmed grays, at the exact
  center of the screen (the camera cutout is compensated on both sides, and
  the lyrics space is reserved so that nothing jumps from one track to the
  next). The screen stays on during playback (and for 5 minutes after a
  pause, so as not to drain the battery if the music stops) and the system
  bars are hidden. Settings › OLED mode:
  - **Limit the frame rate** (on by default): from 1 to 60 frames per second
    (1 by default). The interface only redraws at that rate, every minute for
    the clock and when the lyric line changes; the window requests the
    slowest display mode that is enough (60 Hz instead of 120 Hz on most
    phones) and, on Android 15, the chosen rate, without touch boost. These
    are only requests: an LTPO panel drops on its own down to 1 Hz between
    two frames, and a skin like HyperOS may raise it briefly (up to 120 Hz)
    at each new frame; the settings show the rates advertised by the
    display. When disabled, nothing is imposed: the phone keeps its default
    rate and the bar scrolls smoothly, frame by frame.
  - **Seek in the progress bar** (on by default): tap or drag along the bar;
    a marker follows the finger with the target time, and the display
    follows the gesture without limit for the duration of the drag. TalkBack
    can also set the position.
  - **Burn-in protection** (uneven wear of pixels that show the same thing
    for hours):
    - *Disabled*: content stays still;
    - *Light* (default): shift of 2 dp at most, at each track and every two
      minutes; invisible, the content stays centered;
    - *Strong*: the content drifts slowly and constantly (Lissajous curve of
      16 dp at most, traveled in 7 and 11 minutes, less than one pixel per
      second) using frames already produced, so without extra frames; the
      controls disappear after 10 s without touch and a tap brings them back
      without triggering anything (never with TalkBack); grays are about 25 %
      darker and the artwork more dimmed.
  - Artwork (hidden by default: an image lights many pixels and, fixed for
    hours, may mark the screen), lyrics, clock.
- **Long-press menus** on tracks (lists, home, search, queue), albums,
  artists, genres, folders and playlists: play, shuffle, play next, add to
  the queue or to a playlist, and depending on the case go to the album or
  the artist, rename, export or delete a playlist. The same menus open with
  "⋮" in the album, artist, genre, folder and playlist screens. A collection
  is played, queued or added to a playlist in a single call to the core
  (`TrackSet`), in its order; a short confirmation is shown.
- **Drag and drop** in the queue and in the playlists' "Reorder" mode: each
  row has a handle; the list scrolls by itself near the edges, and the move
  is only sent to the core on drop, in a single call (no jumping back on
  screen, even in a queue of thousands of tracks read in slices). TalkBack
  offers "Move up" and "Move down" on each row.
- **Three languages**: English, French and Spanish, following the system
  language (English otherwise).

### Quality badges

A single rule (Apple Music's), applied everywhere from a single Rust function
(`core/src/audio/quality.rs`): track and album badges, the "High resolution"
smart playlist, library statistics, format summary and inspector.

- **Hi-Res Lossless**: lossless codec, **at least 24 bits** (32-bit integers
  and 32/64-bit floats included) **and at least 88.2 kHz** (88.2, 96, 176.4,
  192, 352.8, 384 kHz…). DSD (DSD64 and above) is always Hi-Res.
- **Lossless**: any other lossless file (16-bit/44.1 kHz, 24-bit at 44.1 or
  48 kHz, 16-bit at 96 kHz…).
- Nothing for lossy formats, whatever their sample rate.

The resolution taken into account is that of the file (FLAC header, ALAC
cookie, WAVE header…), never the decoder output format: a 16-bit FLAC
decoded as 32-bit remains a 16-bit file. Libraries already scanned are
corrected at startup by a database migration, without a new scan.

| Source | Badge |
|---|---|
| FLAC 24-bit / 48 kHz | Lossless |
| ALAC 24-bit / 88.2 kHz | Hi-Res Lossless |
| FLAC 24-bit / 96 kHz | Hi-Res Lossless |
| WAV 16-bit / 96 kHz | Lossless |
| FLAC 16-bit / 44.1 kHz | Lossless |
| DSD64 | Hi-Res Lossless + DSD |
| AAC 256 kb/s at 96 kHz | — |

## 4. Building

Requirements: Rust (recent stable), `cargo-ndk`, Android Studio with SDK 35
and **NDK 27**, and a Linux environment (WSL on Windows) to build FFmpeg
once.

```bash
# 1. FFmpeg for Android (on WSL / Linux / macOS, Linux or macOS NDK)
export ANDROID_NDK_HOME=$HOME/Android/Sdk/ndk/27.2.12479018
./scripts/build-ffmpeg-android.sh
```

```powershell
# 2. Rust core + Kotlin bindings (Windows, Windows NDK)
.\scripts\build-rust.ps1
```

```powershell
# 3. Installable APKs
.\scripts\build-apk.ps1
```

```powershell
# 4. Install on the phone
adb install -r .\LecteurAudiophile.apk
```

Two APKs are produced: `LecteurAudiophile.apk` for 64-bit phones (almost all of
them since 2017) and `LecteurAudiophile-32bits.apk` for older ones. If Android
refuses the first ("app not compatible"), use the second.

The Gradle build must use a JDK 17 to 23 (`JAVA_HOME`, for example a
JDK 21). The native libraries embedded in the APK are stripped
(`llvm-strip --strip-unneeded`) after the bindings are generated, which
needs the symbol table.

```powershell
# Full command (Rust for both ABIs + Kotlin bindings + APK)
$env:LIBCLANG_PATH="D:\outils\llvm"; $env:JAVA_HOME="D:\outils\jdk21"; .\scripts\build-apk.ps1
```

The core modules without FFmpeg (playback clock, real-time rendering, ring
buffer, filters, queue, lyrics, CUE, Hi-Res rule, database migration, output
selection, settings) have unit tests; since the core is linked to FFmpeg for
Android, they run on the computer in the `essais/` crate, which includes the
real modules through `#[path]` and only replaces FFmpeg and the decoders with
stand-ins. The whole engine (`player/tests.rs`) and the library
(`library/tests.rs`) are tested the same way.

```powershell
# Every test (about fifteen seconds once compiled)
.\scripts\essais.ps1
```

The "release" APKs are signed with the debug key so that they can be installed
directly; use your own key for public distribution.

The version number is in `android/app/build.gradle.kts` (`versionCode`,
`versionName`) and in the root `Cargo.toml` (`[workspace.package] version`);
both stay identical and the version is shown in Settings › About.

## 5. Version history

### 3.7.6 (version code 16) — signal inspector, lyrics, Greek search

- **Signal path**: in the last seconds of a track, the inspector keeps describing
  the track you hear instead of the next one, and is no longer empty at the end of
  the queue.
- **Lyrics and .cue sheets** saved in the old Windows format: curly quotes,
  ellipses and other special characters are shown correctly.
- **Search**: Greek titles are found with or without accents, also when they are
  written in capitals.
- **First launch**: the chosen folders are kept when the phone is rotated.

### 3.7.5 (version code 15) — genres gathered, cut-off or hard-to-read texts

- A genre appears only once even when the tags write it differently ("J-Pop" and
  "J-pop", "Hip Hop" and "Hip-Hop"), under its most common spelling. The files are
  not modified.
- The text of the shuffle button ("Lecture aléatoire" in French) is no longer
  cut off and fits on one line, also next to the alphabet bar. With a large
  font, both buttons grow together.
- Quality labels under album covers ("Dolby Atmos", "Hi-Res Lossless") are no
  longer cut off: the second one moves to the next line. Same for the two battery
  buttons in the settings.
- Texts stay readable on light artwork: genre names, the top of the player and
  the icon of the track being played.
- With no playlist yet, the help text is no longer hidden behind the "New
  playlist" button.

### 3.7.0 (version code 10) — Android Auto, headphone button, lighter on the battery

- **Headphone button**: "play" resumes the last queue where it stopped, even
  when the app has been closed. So does the player in Android's quick settings.
- **Android Auto**: playlists, favorites, albums, artists, recently played
  tracks, search and voice requests (see "Features" to enable it).
- **Compilations** are gathered into a single album, "Various artists", instead
  of one album per artist.
- **First scan**: tracks appear as they are found. A scan interrupted by Android
  keeps what it has already read.
- **New music** is looked for when the app opens, at most every half hour and
  without any message if nothing has changed (Settings › Library).
- **Hidden folder**: when a chosen folder contains a `.nomedia` file, the app
  says so and offers to read it anyway, instead of showing an empty library.
- **Battery**: during playback, the engine wakes up at most eight times per
  second instead of a hundred, two or three with the screen off; the progress
  bar and the lyrics are redrawn only when they change, and nothing is redrawn
  with the screen locked. Option "Save power with the screen off".
- **Speed**: lists come back immediately when returning to a screen, thumbnails
  are made about twice as fast and with less memory, and the app returns its
  images and lists when Android runs low on memory.
- **Messages** at the bottom of the screen replace each other instead of
  queueing up.
- **Lighter APKs**: one for 64-bit phones, one for 32-bit phones.
- The tests of the core are now in the project (`essais/`).

### 3.6.0 (version code 9) — playlists, search and calls, 30 fixes

- **Playlist import** (.m3u/.m3u8) recognizes files by the end of their path,
  then by title and duration: two "01 - Intro" are no longer mixed up,
  addresses with `%20` (VLC) are read, and the result is announced ("38 of
  40 tracks").
- **Search** finds Korean, Japanese, Russian and accented Greek titles.
- **Calls**: the player stays protected against being stopped by Android
  during a long call, resumes after two interruptions in a row, and a pause
  requested from the headphones during the call is respected. Opening the app
  no longer interrupts another app that is playing.
- **"Open with"**: the real file name and its own artwork are shown, private
  attachments can be read, and the previous queue no longer takes the place of
  the requested file.
- **Unreadable files**: a missing SD card gives a single message and the queue
  is kept, instead of thousands of errors. One bad file no longer disables
  crossfade, and the track after a missing one starts from the beginning. An
  invalid sample no longer silences the equalizer. A 32-bit integer file is no
  longer announced as bit-perfect when 24 bits are transmitted.
- **Lists** return to where you left them, and say "loading" or "scan in
  progress" instead of "no tracks". The alphabet bar no longer covers the "⋮"
  buttons. The queue shows a remaining time that goes down.
- **Gestures**: a slide or swipe in progress when the track changes is
  cancelled instead of applying to the next track; swiping while paused stays
  paused. Actions in quick succession are carried out in order.
- **Lyrics and tags**: UTF-16 .lrc files, `[Verse 1: Name]` lines, several
  artists or genres per track, badly written years, `ALBUM ARTIST`. .cue
  sheets: file name case, two-disc albums, data tracks.
- **First launch**: readable title, access to the app settings after two
  refusals, unusable folders reported. If the library cannot be opened, the
  reason is shown with a "Retry" button. A full storage no longer blocks the
  scan.
- Accessibility: names of switches and sliders, equalizer in decibels; choice
  windows scroll in landscape.
- After a scan, the current queue follows moved files. The build script uses
  the NDK version chosen by the project.

### 3.5.0 (version code 8) — favorites kept, reliable queue, 15 fixes

- **Nothing is erased by a scan anymore.** When the SD card (or a folder) is
  missing, its tracks are left untouched and the folder is reported. A deleted
  file is only hidden: favorite, play count and playlists come back with it. A
  moved or renamed file keeps them. Removing a folder in the settings asks for
  confirmation. The database is upgraded automatically.
- Editing the queue in the last seconds of a track (remove, move, play next,
  shuffle, repeat, sleep timer) no longer stops the music or skips tracks:
  what was already decoded is replaced, with a very short dip only when needed.
- Play counts: one play per listen, after 30 seconds or half of the track.
  Seeking no longer adds plays; the first track after launch and each round of
  "repeat one" are counted.
- The player no longer stays "playing" without sound: DSD that the DAC refuses
  is played as PCM on every track, a failed seek restarts the file, a track
  that cannot be prepared is skipped.
- "USB bit-perfect mode" and "Exclusive mode" apply immediately, also when a
  DAC is plugged in or unplugged during playback. In bit-perfect mode, a
  24-bit track following a 16-bit one keeps its 24 bits.
- A file that crashes the tag reader (Opus with more than 8 channels, damaged
  MP3 date) no longer blocks the scan: FFmpeg reads it. A folder added during
  a scan is scanned right after it.
- A .cue sheet next to an album already split into tracks no longer damages
  its titles, durations and ReplayGain; it only names untagged files.
- Added or changed artwork appears after a scan. "Unknown artist" and "No
  genre" each have a single row (duplicates could crash the list).
- "Open with": rotating the phone no longer restarts the file. Headphones
  unplugged during a call: the music no longer resumes on the speaker. The
  volume no longer stays low after a notification. Tapping back twice quickly
  no longer leaves a black screen.

### 3.4.0 (version code 7) — multichannel handed to Android

- Dolby Atmos (E-AC-3 JOC) and other multichannel tracks reach Android's
  spatial audio with all their channels, head tracking included: the
  hardware Dolby decoder is now asked for every channel, as ExoPlayer
  (Media3) does. It used to mix Atmos down to stereo itself, so the
  spatializer only received stereo and the rendering differed from other
  players such as Apple Music.
- Multichannel is no longer mixed down by the app on Android 12L and later:
  the Android spatializer renders it or, without spatial audio, the Android
  mixer mixes it down itself. The app's binaural virtualization is only used
  on headphones when Android cannot spatialize the track.
- Signal path inspector: hardware channels, "Downmix by the Android mixer"
  when Android mixes multichannel down, and over Bluetooth "Sent to
  Bluetooth" with a note: the codec (LDAC, aptX, AAC…) then re-encodes the
  signal at its own rate, which Android does not share with apps (48 kHz
  shown while LDAC runs at 96 kHz).
- HDMI/USB multichannel output: 7.1 to a 5.1 amplifier keeps the LFE channel
  (5.1 instead of 5.0).

### 3.3.0 (version code 6) — English, French, Spanish

- Interface translated into English, French and Spanish; the language
  follows the system (or the app language on Android 13+) and English is
  used for any other language.
- Texts organized by language: `res/values` (English), `res/values-fr`,
  `res/values-es` for the interface, `core/i18n/<language>/core.txt` for the
  Rust core messages (errors, signal inspector, smart playlists, equalizer
  presets).
- Numbers, sample rates and times in the format of the chosen language;
  equalizer presets keep their identifier, so no setting is lost.
- README in English, with its French and Spanish versions in `docs/`.

### 3.2.0 (version code 5) — stronger OLED mode protection

- Three-level burn-in protection: disabled, light (the 3.1.0 setting, kept
  as is) or strong (slow drift without extra frames, controls hidden when
  idle, darker grays).
- Frame rate: the settings no longer promise a fixed display rate; they say
  what the app requests, list the rates advertised by the display and
  explain the back-and-forth of an LTPO panel under HyperOS (1 Hz when idle,
  brief rise at each new frame).

### 3.1.0 (version code 4) — display settings

- OLED mode centered again: the anti-burn-in shift could reach 12 dp, the
  camera cutout was only compensated on one side, and the lyric line
  appeared or disappeared depending on the track. Shift reduced to 2 dp at
  most (and can be disabled), cutout compensated on both sides, lyrics space
  reserved.
- OLED mode: frame rate adjustable from 1 to 60 frames per second, or the
  phone's default rate; seeking in the progress bar (can be disabled).
- "Full screen" setting for the whole app.
- Display settings (full screen and OLED mode) form a single set in the core
  (`DisplaySettings`); the 3.0.0 choices are kept.

### 3.0.0 (version code 3) — landscape, OLED mode, drag and drop, menus

- Library and detail screens usable in landscape: single-line header (title,
  tabs, actions), lower title bars and mini-player, horizontal album and
  artist headers, camera cutout avoided. The status bar margin is no longer
  counted twice above title bars (space was also lost in portrait).
- OLED mode: minimal black screen, kept on during playback, system bars
  hidden, minimal display rate, one frame per second at most, anti-burn-in
  shift; options in Settings › OLED mode (artwork, lyrics, clock).
- Drag-and-drop reordering (handle) of the queue and playlists, with
  automatic scrolling.
- Long-press menus on tracks, albums, artists, genres, folders and playlists
  (play, shuffle, play next, add to the queue or to a playlist…), also
  available through "⋮" in the detail screens.

### 2.0.0 (version code 2) — complete review

- Tapping a track in tracks, favorites, search or home no longer puts the
  whole library in the queue ("When tapping a track" setting); very large
  queues stay smooth (slices, Media3 window, artwork on demand, insertion and
  shuffle without quadratic cost).
- Exact and single playback clock for the bar, lyrics and Media3; fix for the
  constant offset of lyrics and bar after a seek or a track change (the
  AAudio stream is no longer flushed); "Latency compensation" setting;
  detailed live measurements.
- Playback at the native rate and resolution, without resampling by the app
  as long as the output accepts the rate; USB bit-perfect mixer, exclusive
  mode, exact integer output; honest inspector (resampling, spatial audio,
  DSD → PCM), without duplicates, downward arrows.
- Equalizer, crossfeed, volume, ducking and ReplayGain applied in real time
  in the audio callback (about 50 ms instead of several seconds).
- Apple Music's Hi-Res rule (at least 24 bits and 88.2 kHz) everywhere, with
  a database migration without a new scan.
- Shuffle restored at launch and visible to Bluetooth controllers and the
  lock screen; session saved less often; faster scanning (lofty first, two
  parallel reads on an SD card); help with the battery optimization
  exemption on HyperOS; native libraries stripped in the APK.
- Mini-player artwork that didn't follow the track change; "Avoid background
  interruptions" card that didn't always disappear after the exemption;
  landscape playback screen; version shown in Settings › About.

### 1.0.0 (version code 1)

- First version: Rust playback engine inspired by mpv, FFmpeg and
  MediaCodec, AAudio output, library, synced lyrics, artwork.

## 6. Licenses

The playback engine is a port of mpv files under **LGPL 2.1 or later**;
FFmpeg is built in an LGPL configuration and linked dynamically. The project
is therefore distributed under **LGPL-2.1-or-later**.
