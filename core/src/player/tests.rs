//! Essais du moteur complet : file, enchaînements, écoutes, sortie.
//!
//! Ils s'exécutent sur l'ordinateur, par la crate `essais` : vrai moteur, vrai
//! pipeline, vrai rendu et sortie nulle cadencée en temps réel ; seuls FFmpeg
//! et les décodeurs y sont remplacés par des doublures. Le « chemin » d'un morceau y décrit le
//! fichier simulé, par des champs séparés par « ; » :
//! `dur` (secondes, 5 par défaut), `rate` (44100), `bits` (16), `dsd=1`,
//! `dopseul=1` (DSD sans décodage PCM possible), `absent=1` (fichier
//! introuvable), `seekko=1` (recherche toujours en erreur), `hw=1`
//! (décodeur matériel) et `float=1` (échantillons flottants 32 bits).
//!
//! Les identifiants de file étant attribués dans l'ordre d'ajout à partir de
//! 1, chaque essai numérote ses morceaux de même : `uid` = `track_id`.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use super::*;
use crate::audio::format::OutFormat;
use crate::platform::{
    DsdMode, OutputKind, OutputRequest, PlatformBridge, PreferredFormat, PreparedOutput,
};

/// Android simulé : le mixeur bit-perfect n'est accordé que s'il est demandé
/// et qu'un DAC USB est branché.
struct Android {
    dac: AtomicBool,
    prepared: AtomicUsize,
}

impl PlatformBridge for Android {
    fn prepare_output(&self, r: OutputRequest) -> PreparedOutput {
        self.prepared.fetch_add(1, Ordering::SeqCst);
        if !(r.bit_perfect_usb && self.dac.load(Ordering::SeqCst)) {
            return PreparedOutput::neutral();
        }
        PreparedOutput {
            format: PreferredFormat::Pcm32,
            bit_perfect: true,
        }
    }
}

fn caps(dac: bool) -> DeviceCaps {
    DeviceCaps {
        api_level: 35,
        usb_dac: dac,
        output_kind: if dac { OutputKind::Usb } else { OutputKind::HautParleur },
        output_name: if dac { "DAC USB".into() } else { "Haut-parleur".into() },
        ..DeviceCaps::default()
    }
}

struct Bench {
    p: Player,
    android: Arc<Android>,
    events: Arc<Mutex<Vec<PlayerEvent>>>,
}

impl Bench {
    fn with(settings: AudioSettings, dac: bool) -> Bench {
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        let android = Arc::new(Android {
            dac: AtomicBool::new(dac),
            prepared: AtomicUsize::new(0),
        });
        let p = Player::new(settings, caps(dac), android.clone(), Arc::new(move |e| sink.lock().push(e))).unwrap();
        Bench { p, android, events }
    }

    fn new() -> Bench {
        Self::with(AudioSettings::default(), false)
    }

    fn send(&self, c: Command) {
        self.p.send(c).unwrap();
    }

    /// Charge et lit les morceaux 1, 2, 3…
    fn play(&self, specs: &[&str]) {
        let items = specs.iter().enumerate().map(|(i, s)| item(i as i64 + 1, s)).collect();
        self.send(Command::Load {
            items,
            start: 0,
            position: 0.0,
            shuffle: false,
            play: true,
        });
    }

    fn status(&self) -> PlaybackStatus {
        self.p.shared.state.read().status
    }

    fn position(&self) -> f64 {
        self.p.shared.position()
    }

    fn current(&self) -> Option<u64> {
        self.p.shared.state.read().current_uid
    }

    fn queue(&self) -> Vec<i64> {
        self.p.shared.state.read().entries.iter().map(|e| e.item.track_id).collect()
    }

    fn signal(&self) -> SignalPath {
        self.p.shared.state.read().signal.clone().expect("trajet du signal")
    }

    /// Débuts de lecture annoncés. Un rechargement du morceau en cours
    /// l'annonce de nouveau : une seule annonce = aucune coupure.
    fn announced(&self) -> Vec<u64> {
        let ev = self.events.lock();
        ev.iter()
            .filter_map(|e| match e {
                PlayerEvent::TrackChanged { uid } => *uid,
                _ => None,
            })
            .collect()
    }

    /// Morceaux entendus, dans l'ordre.
    fn heard(&self) -> Vec<u64> {
        let mut v = self.announced();
        v.dedup();
        v
    }

    fn listened(&self) -> Vec<i64> {
        let ev = self.events.lock();
        ev.iter()
            .filter_map(|e| match e {
                PlayerEvent::TrackListened { track_id } => Some(*track_id),
                _ => None,
            })
            .collect()
    }

    fn errors(&self) -> usize {
        self.events.lock().iter().filter(|e| matches!(e, PlayerEvent::Error(_))).count()
    }

    fn wait(&self, what: &str, f: impl Fn(&Bench) -> bool) {
        let t = Instant::now();
        while !f(self) {
            assert!(
                t.elapsed() < Duration::from_secs(25),
                "délai dépassé : {what} (statut {:?}, entendus {:?})",
                self.status(),
                self.heard()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn wait_position(&self, uid: u64, t: f64) {
        self.wait("position", |b| b.current() == Some(uid) && b.position() >= t);
    }

    fn wait_end(&self) {
        self.wait("fin de la file", |b| b.status() == PlaybackStatus::Termine);
    }
}

fn item(id: i64, spec: &str) -> Arc<PlayItem> {
    let dur = spec
        .split(';')
        .find_map(|p| p.strip_prefix("dur="))
        .and_then(|v| v.parse::<f64>().ok())
        .unwrap_or(5.0);
    Arc::new(PlayItem {
        track_id: id,
        path: spec.into(),
        title: format!("T{id}"),
        duration_ms: (dur * 1000.0) as i64,
        ..Default::default()
    })
}

fn pause(s: f64) {
    std::thread::sleep(Duration::from_secs_f64(s));
}

/// Instant où la suite d'un morceau de 4 s est déjà dans le tampon.
const LATE: f64 = 2.6;

// ---------------------------------------------------------------- file

#[test]
fn enchainement_normal() {
    let b = Bench::new();
    b.play(&["dur=1", "dur=1", "dur=1"]);
    b.wait_end();
    assert_eq!(b.announced(), vec![1, 2, 3]);
}

#[test]
fn retirer_le_morceau_deja_engage() {
    let b = Bench::new();
    b.play(&["dur=4", "dur=1", "dur=1", "dur=1"]);
    b.wait_position(1, LATE);
    let before = b.position();
    b.send(Command::Remove(2));
    pause(0.3);
    // Le morceau en cours continue, sans recul ni saut.
    assert_eq!(b.current(), Some(1));
    let after = b.position();
    assert!(after > before - 0.02 && after < before + 0.5, "{before} -> {after}");
    b.wait_end();
    assert_eq!(b.heard(), vec![1, 3, 4]);
}

#[test]
fn lire_ensuite_en_fin_de_morceau() {
    let b = Bench::new();
    b.play(&["dur=4", "dur=1", "dur=1"]);
    b.wait_position(1, LATE);
    b.send(Command::Insert {
        items: vec![item(4, "dur=1")],
        next: true,
    });
    b.wait_end();
    assert_eq!(b.queue(), vec![1, 4, 2, 3]);
    assert_eq!(b.heard(), vec![1, 4, 2, 3]);
}

#[test]
fn deplacer_un_morceau_en_fin_de_morceau() {
    let b = Bench::new();
    b.play(&["dur=4", "dur=1", "dur=1"]);
    b.wait_position(1, LATE);
    b.send(Command::Move { uid: 3, to: 1 });
    b.wait_end();
    assert_eq!(b.heard(), vec![1, 3, 2]);
}

#[test]
fn aleatoire_en_fin_de_morceau_ne_saute_rien() {
    let b = Bench::new();
    let mut specs = vec!["dur=4"];
    specs.extend(["dur=0.3"; 11]);
    b.play(&specs);
    // Plusieurs morceaux courts sont déjà dans le tampon.
    b.wait_position(1, 3.4);
    b.send(Command::SetShuffle(true));
    b.wait_end();
    let order: Vec<u64> = b.queue().iter().map(|i| *i as u64).collect();
    assert_eq!(b.heard(), order);
    assert_eq!(order.len(), 12);
}

#[test]
fn repeter_un_puis_non_en_fin_de_morceau() {
    let b = Bench::new();
    b.play(&["dur=4", "dur=1"]);
    b.wait_position(1, LATE);
    b.send(Command::SetRepeat(RepeatMode::Un));
    b.wait_position(1, 3.8);
    // Le morceau recommence au lieu de laisser la place au suivant.
    b.wait("second passage", |b| b.position() < 2.0);
    assert_eq!(b.heard(), vec![1]);
    b.wait_position(1, LATE);
    b.send(Command::SetRepeat(RepeatMode::Desactive));
    b.wait_end();
    assert_eq!(b.heard(), vec![1, 2]);
}

#[test]
fn ajout_et_repetition_pendant_la_fin_de_la_file() {
    // Tout est décodé, il ne reste qu'à entendre la fin : la file s'allonge
    // sans la moindre coupure.
    let b = Bench::new();
    b.play(&["dur=3"]);
    b.wait_position(1, 1.5);
    b.send(Command::Insert {
        items: vec![item(2, "dur=3")],
        next: false,
    });
    b.wait_position(2, 1.5);
    assert_eq!(b.announced(), vec![1, 2]);
    b.send(Command::SetRepeat(RepeatMode::Tout));
    b.wait_position(1, 0.2);
    assert_eq!(b.announced(), vec![1, 2, 1]);
}

#[test]
fn ajout_en_fin_de_file_sans_coupure() {
    let b = Bench::new();
    b.play(&["dur=4", "absent=1", "dur=1"]);
    b.wait_position(1, LATE);
    // Le 2 est illisible : le 3 est engagé à sa place, et c'est bien lui que
    // la file donne encore après cet ajout.
    b.send(Command::Insert {
        items: vec![item(4, "dur=1")],
        next: false,
    });
    b.wait_end();
    assert_eq!(b.announced(), vec![1, 3, 4]);
    assert_eq!(b.errors(), 1);
}

#[test]
fn retirer_un_morceau_en_attente_de_reouverture() {
    // Autre fréquence : la suite attend la fin du morceau, hors du tampon.
    let b = Bench::new();
    b.play(&["dur=4", "dur=1;rate=96000", "dur=1", "dur=1"]);
    b.wait_position(1, LATE);
    b.send(Command::Remove(2));
    b.wait_end();
    assert_eq!(b.announced(), vec![1, 3, 4]);
}

#[test]
fn retirer_le_morceau_entrant_d_un_fondu() {
    let s = AudioSettings {
        crossfade_ms: 2000,
        ..Default::default()
    };
    let b = Bench::with(s, false);
    b.play(&["dur=6", "dur=4", "dur=4"]);
    // Le fondu (à partir de 4 s) est décodé mais pas encore audible.
    b.wait_position(1, 3.0);
    b.send(Command::Remove(2));
    b.wait_position(3, 0.5);
    assert_eq!(b.heard(), vec![1, 3]);
}

#[test]
fn modifier_la_file_en_pause() {
    let b = Bench::new();
    b.play(&["dur=4", "dur=1", "dur=1"]);
    b.wait_position(1, LATE);
    b.send(Command::Pause);
    b.wait("pause", |b| b.status() == PlaybackStatus::Pause);
    let at = b.position();
    b.send(Command::Remove(2));
    pause(0.2);
    assert_eq!(b.status(), PlaybackStatus::Pause);
    assert!((b.position() - at).abs() < 0.1, "{at} -> {}", b.position());
    b.send(Command::Play);
    b.wait_end();
    assert_eq!(b.heard(), vec![1, 3]);
}

#[test]
fn minuterie_fin_de_morceau_demandee_tard() {
    let b = Bench::new();
    b.play(&["dur=4", "dur=4", "dur=1"]);
    b.wait_position(1, LATE);
    b.send(Command::SleepTimer {
        minutes: 0,
        end_of_track: true,
    });
    b.wait("arrêt", |b| b.status() == PlaybackStatus::Pause);
    // Arrêt à la fin du 1 ; le 2 est prêt, au début, sans avoir été entendu.
    assert_eq!(b.current(), Some(2));
    assert!(b.position() < 0.05);
    assert!(!b.p.shared.state.read().sleep_end_of_track);
}

#[test]
fn minuterie_fin_de_morceau_annulee_tard() {
    let b = Bench::new();
    b.play(&["dur=4", "dur=1"]);
    b.wait_position(1, 0.5);
    b.send(Command::SleepTimer {
        minutes: 0,
        end_of_track: true,
    });
    b.wait_position(1, LATE);
    b.send(Command::CancelSleepTimer);
    b.wait_end();
    assert_eq!(b.announced(), vec![1, 2]);
}

/// Reprise de session en pause, à `position` secondes.
fn restore(specs: &[&str], position: f64) -> Command {
    Command::Restore {
        items: specs.iter().enumerate().map(|(i, s)| item(i as i64 + 1, s)).collect(),
        original: None,
        start: 0,
        position,
        shuffle: false,
        play: false,
    }
}

#[test]
fn support_retire_un_seul_message_et_file_conservee() {
    let b = Bench::new();
    let mut specs = vec!["dur=1"];
    specs.extend(["absent=1"; 60]);
    b.play(&specs);
    b.wait_end();
    assert_eq!((b.errors(), b.queue().len(), b.current()), (1, 61, Some(1)));
    // Au chargement : la file reste sur le morceau demandé et sa position.
    let b = Bench::new();
    b.send(restore(&["absent=1"; 60], 12.0));
    b.wait("message", |b| b.errors() == 1);
    pause(0.1);
    assert_eq!((b.errors(), b.queue().len(), b.current()), (1, 60, Some(1)));
    assert_eq!(b.status(), PlaybackStatus::Arret);
    assert!((b.position() - 12.0).abs() < 0.01);
}

#[test]
fn quelques_fichiers_illisibles_sont_sautes() {
    let b = Bench::new();
    b.play(&["dur=1", "absent=1", "absent=1", "absent=1", "dur=1"]);
    b.wait_end();
    assert_eq!(b.heard(), vec![1, 5]);
    assert_eq!(b.errors(), 1);
}

#[test]
fn reprise_d_un_fichier_disparu_au_debut_du_suivant() {
    let b = Bench::new();
    b.send(restore(&["absent=1", "dur=30"], 12.0));
    b.wait("pause", |b| b.status() == PlaybackStatus::Pause);
    assert_eq!(b.current(), Some(2));
    assert!(b.position() < 0.01, "{}", b.position());
}

#[test]
fn file_preparee_en_pause_sans_annoncer_de_chargement() {
    let b = Bench::new();
    b.send(restore(&["dur=30"], 5.0));
    b.wait("pause", |b| b.status() == PlaybackStatus::Pause);
    let loading = |b: &Bench| {
        let ev = b.events.lock();
        ev.iter().filter(|e| matches!(e, PlayerEvent::Status(PlaybackStatus::Chargement))).count()
    };
    assert_eq!(loading(&b), 0);
    b.play(&["dur=30"]);
    b.wait("lecture", |b| b.status() == PlaybackStatus::Lecture);
    assert_eq!(loading(&b), 1);
}

#[test]
fn fondu_enchaine_apres_un_fichier_illisible() {
    let s = AudioSettings {
        crossfade_ms: 1000,
        ..Default::default()
    };
    let b = Bench::with(s, false);
    b.play(&["dur=2", "absent=1", "dur=3", "dur=3"]);
    b.wait_position(3, 0.05);
    let t = Instant::now();
    b.wait_position(4, 0.0);
    // Fondu d'une seconde : le 4 commence 2 s après le 3, pas 3 s.
    let gap = t.elapsed().as_secs_f64();
    assert!(gap > 1.5 && gap < 2.5, "{gap}");
}

#[test]
fn double_retrait_et_changement_en_pause() {
    let b = Bench::new();
    b.play(&["dur=30", "dur=30", "dur=30", "dur=30"]);
    b.wait_position(1, 0.1);
    // Double appui sur la même ligne : un seul morceau retiré.
    b.send(Command::Remove(2));
    b.send(Command::Remove(2));
    b.send(Command::Pause);
    b.wait("pause", |b| b.status() == PlaybackStatus::Pause);
    assert_eq!(b.queue(), vec![1, 3, 4]);
    b.send(Command::JumpTo { uid: 4, keep_paused: true });
    b.wait("morceau 4", |b| b.current() == Some(4));
    pause(0.1);
    assert_eq!(b.status(), PlaybackStatus::Pause);
    b.send(Command::JumpTo { uid: 3, keep_paused: false });
    b.wait("lecture du 3", |b| b.current() == Some(3) && b.status() == PlaybackStatus::Lecture);
}

#[test]
fn fichier_deplace_pendant_la_lecture() {
    let b = Bench::new();
    b.play(&["dur=3", "absent=1", "dur=1"]);
    // Le 2 est déjà sauté : le 3 est engagé à sa place.
    b.wait_position(1, 1.5);
    b.send(Command::UpdateItems(HashMap::from([(2, item(2, "dur=1"))])));
    b.wait_end();
    assert_eq!(b.heard(), vec![1, 2, 3]);
}

// ---------------------------------------------------------------- écoutes

#[test]
fn recherches_comptees_une_seule_fois() {
    let b = Bench::new();
    b.play(&["dur=4;rate=48000", "dur=1"]);
    for _ in 0..4 {
        b.wait_position(1, 0.7);
        b.send(Command::Seek(0.2));
        pause(0.1);
    }
    // 2 s entendues en plusieurs fois : la moitié du morceau.
    b.wait("écoute", |b| !b.listened().is_empty());
    let s = AudioSettings {
        max_sample_rate: 44_100,
        ..Default::default()
    };
    b.send(Command::Settings(s));
    pause(0.2);
    b.p.shared.ao.read().as_ref().unwrap().disconnected.store(true, Ordering::SeqCst);
    b.wait_end();
    assert_eq!(b.listened(), vec![1, 2]);
}

#[test]
fn morceau_charge_en_pause_puis_lu() {
    let b = Bench::new();
    let restore = |position: f64| Command::Restore {
        items: vec![item(1, "dur=2"), item(2, "dur=1")],
        original: None,
        start: 0,
        position,
        shuffle: false,
        play: false,
    };
    b.send(restore(0.0));
    pause(0.3);
    assert!(b.listened().is_empty());
    b.send(Command::Play);
    b.wait_end();
    assert_eq!(b.listened(), vec![1, 2]);
    // Session reprise après la moitié : déjà comptée avant la fermeture.
    let b = Bench::new();
    b.send(restore(1.2));
    b.send(Command::Play);
    b.wait_end();
    assert_eq!(b.listened(), vec![2]);
}

#[test]
fn repeter_un_compte_chaque_passage() {
    let b = Bench::new();
    b.send(Command::SetRepeat(RepeatMode::Un));
    b.play(&["dur=1"]);
    b.wait("trois écoutes", |b| b.listened().len() == 3);
    b.send(Command::SetRepeat(RepeatMode::Desactive));
    b.wait_end();
    assert!(b.listened().len() <= 4, "{:?}", b.listened());
}

#[test]
fn morceau_passe_non_compte() {
    let b = Bench::new();
    b.play(&["dur=4", "dur=1"]);
    b.wait_position(1, 0.8);
    b.send(Command::Next);
    b.wait_end();
    assert_eq!(b.listened(), vec![2]);
}

// ---------------------------------------------------------------- « en lecture » sans son

#[test]
fn dsd_natif_refuse_relu_en_pcm_a_chaque_morceau() {
    let s = AudioSettings {
        dsd_mode: DsdMode::Dop,
        ..Default::default()
    };
    // DAC présent, mais mode bit-perfect éteint : le DoP est refusé.
    let b = Bench::with(s, true);
    b.play(&["dsd=1;dur=1", "dsd=1;dur=1", "dsd=1;dur=1"]);
    b.wait_end();
    assert_eq!(b.heard(), vec![1, 2, 3]);
    assert_eq!(b.errors(), 0);
}

#[test]
fn sortie_refusee_a_repetition_arrete_la_lecture() {
    let s = AudioSettings {
        dsd_mode: DsdMode::Dop,
        ..Default::default()
    };
    let b = Bench::with(s, true);
    b.play(&["dur=1", "dopseul=1", "dopseul=1", "dopseul=1", "dopseul=1", "dur=1"]);
    b.wait_position(1, 0.1);
    b.wait("arrêt", |b| b.status() == PlaybackStatus::Arret);
    assert_eq!(b.errors(), 3);
    // Un seul morceau refusé est simplement sauté.
    let s = AudioSettings {
        dsd_mode: DsdMode::Dop,
        ..Default::default()
    };
    let b = Bench::with(s, true);
    b.play(&["dur=1", "dopseul=1", "dur=1"]);
    b.wait_end();
    assert_eq!(b.heard(), vec![1, 3]);
    assert_eq!(b.errors(), 1);
}

#[test]
fn recherche_en_erreur_ne_reste_pas_muette() {
    let b = Bench::new();
    b.play(&["dur=3;seekko=1", "dur=1"]);
    b.wait_position(1, 0.5);
    b.send(Command::Seek(2.0));
    // Le fichier est rouvert et relu depuis le début.
    b.wait("relecture", |b| b.errors() == 1 && b.position() < 0.4);
    b.wait_end();
    assert_eq!(b.heard(), vec![1, 2]);
}

#[test]
fn suivant_impossible_a_preparer_est_saute() {
    // Décodeur matériel dont la trame d'essai ne peut pas être rembobinée.
    let b = Bench::new();
    b.play(&["dur=1", "dur=1;hw=1;seekko=1", "dur=1"]);
    b.wait_end();
    assert_eq!(b.heard(), vec![1, 3]);
    assert_eq!(b.errors(), 1);
}

// ---------------------------------------------------------------- sortie

fn bit_perfect(on: bool) -> AudioSettings {
    AudioSettings {
        bit_perfect_usb: on,
        ..Default::default()
    }
}

#[test]
fn bit_perfect_active_et_desactive_pendant_la_lecture() {
    let b = Bench::with(bit_perfect(false), true);
    b.play(&["dur=20"]);
    b.wait_position(1, 0.5);
    let before = b.position();
    b.send(Command::Settings(bit_perfect(true)));
    pause(0.4);
    assert_eq!(b.signal().quality, SignalQuality::BitPerfect);
    assert_eq!(b.signal().output_mode, crate::i18n::t("om_usb_bitperfect"));
    let after = b.position();
    assert!(after > before && after < before + 0.6, "{before} -> {after}");
    b.send(Command::Settings(bit_perfect(false)));
    pause(0.4);
    assert_ne!(b.signal().output_mode, crate::i18n::t("om_usb_bitperfect"));
}

#[test]
fn mode_exclusif_rouvre_la_sortie_meme_a_l_arret() {
    let b = Bench::new();
    b.play(&["dur=1"]);
    b.wait_end();
    let n = b.android.prepared.load(Ordering::SeqCst);
    let mut s = AudioSettings {
        exclusive_mode: true,
        ..Default::default()
    };
    b.send(Command::Settings(s.clone()));
    b.send(Command::Play);
    b.wait("relecture", |b| b.status() == PlaybackStatus::Lecture);
    assert_eq!(b.android.prepared.load(Ordering::SeqCst), n + 1);
    // Un réglage sans rapport ne rouvre pas la sortie.
    s.spatial_audio = !s.spatial_audio;
    s.headphone_virtualizer = !s.headphone_virtualizer;
    s.passthrough = true;
    let before = b.android.prepared.load(Ordering::SeqCst);
    s.spatial_audio = !s.spatial_audio;
    b.send(Command::Settings(s));
    pause(0.2);
    assert_eq!(b.android.prepared.load(Ordering::SeqCst), before);
}

#[test]
fn dac_branche_puis_debranche_pendant_la_lecture() {
    let b = Bench::with(bit_perfect(true), false);
    b.play(&["dur=20"]);
    b.wait_position(1, 0.4);
    assert_ne!(b.signal().output_mode, crate::i18n::t("om_usb_bitperfect"));
    let plug = |on: bool| {
        // Android coupe le flux, puis annonce le nouveau périphérique.
        b.android.dac.store(on, Ordering::SeqCst);
        b.p.shared.ao.read().as_ref().unwrap().disconnected.store(true, Ordering::SeqCst);
        pause(0.3);
    };
    plug(true);
    // La reconnexion seule suffit : la préparation Android est refaite.
    assert_eq!(b.signal().output_mode, crate::i18n::t("om_usb_bitperfect"));
    b.send(Command::Caps(caps(true)));
    pause(0.3);
    assert_eq!(b.signal().output_mode, crate::i18n::t("om_usb_bitperfect"));
    assert_eq!(b.signal().output_device, "DAC USB");
    plug(false);
    assert_ne!(b.signal().output_mode, crate::i18n::t("om_usb_bitperfect"));
    b.send(Command::Caps(caps(false)));
    pause(0.3);
    assert_ne!(b.signal().output_mode, crate::i18n::t("om_usb_bitperfect"));
    assert_eq!(b.signal().output_device, "Haut-parleur");
    assert_eq!(b.status(), PlaybackStatus::Lecture);
    assert_eq!(b.heard(), vec![1]);
}

#[test]
fn coupure_sans_changement_de_peripherique_garde_le_tampon() {
    let b = Bench::new();
    b.play(&["dur=20"]);
    b.wait_position(1, 0.5);
    b.p.shared.ao.read().as_ref().unwrap().disconnected.store(true, Ordering::SeqCst);
    b.wait_position(1, 1.0);
    // Ni rechargement ni seconde annonce du morceau.
    assert_eq!(b.announced(), vec![1]);
}

#[test]
fn vingt_quatre_bits_apres_seize_en_bit_perfect() {
    let b = Bench::with(bit_perfect(true), true);
    b.play(&["bits=16;dur=1", "bits=24;dur=3"]);
    b.wait_position(1, 0.2);
    assert_eq!(b.signal().quality, SignalQuality::BitPerfect);
    b.wait_position(2, 0.3);
    // Format assez large dès l'ouverture : enchaînement sans réouverture ni
    // réduction de précision.
    assert_eq!(b.p.shared.ao.read().as_ref().unwrap().config.format, OutFormat::I32);
    assert_eq!(b.signal().quality, SignalQuality::BitPerfect);
    assert_eq!(b.android.prepared.load(Ordering::SeqCst), 1);
}

#[test]
fn trente_deux_bits_annonces_sans_exces() {
    let b = Bench::with(bit_perfect(true), true);
    b.play(&["bits=32;dur=4", "bits=32;float=1;dur=4"]);
    b.wait_position(1, 0.2);
    // Des entiers de 32 bits passent par une chaîne exacte jusqu'à 24 bits.
    assert_eq!(b.signal().quality, SignalQuality::Traite);
    assert_eq!(b.signal().processing.len(), 1);
    // Une source flottante, elle, est transmise telle quelle.
    b.wait_position(2, 0.2);
    assert_eq!(b.signal().quality, SignalQuality::BitPerfect);
}

/// La fin d'un morceau s'entend encore quand le suivant est déjà décodé.
#[test]
fn inspecteur_fidele_en_fin_de_morceau() {
    let b = Bench::new();
    b.play(&["bits=24;dur=4", "bits=16;dur=0.3", "bits=32;dur=4"]);
    b.wait_position(1, 0.2);
    let first = b.signal().source_details;
    assert!(first.contains("24"), "{first}");
    b.wait_position(1, LATE);
    // Un réglage changé à ce moment refait l'inspecteur.
    b.send(Command::SetVolume(0.5));
    b.wait("volume pris en compte", |b| !b.signal().processing.is_empty());
    assert_eq!(b.current(), Some(1));
    assert_eq!(b.signal().source_details, first);
    b.wait_position(3, 0.2);
    assert!(b.signal().source_details.contains("32"));
}

/// De même à la fin de la file, et quand le morceau suivant rouvre la sortie.
#[test]
fn inspecteur_fidele_en_fin_de_file() {
    let b = Bench::new();
    b.play(&["bits=24;dur=4"]);
    b.wait_position(1, LATE);
    b.send(Command::SetVolume(0.5));
    b.wait("volume pris en compte", |b| {
        b.p.shared.state.read().signal.as_ref().is_some_and(|s| !s.processing.is_empty())
    });
    assert_eq!(b.current(), Some(1));
    assert!(b.signal().source_details.contains("24"));
}

// ---------------------------------------------------------------- réveils du moteur, mode économe

impl Bench {
    fn ticks(&self) -> u64 {
        self.p.shared.ticks.load(Ordering::Relaxed)
    }

    /// Réveils par seconde pendant `seconds`.
    fn rate(&self, seconds: f64) -> f64 {
        let before = self.ticks();
        pause(seconds);
        (self.ticks() - before) as f64 / seconds
    }

    fn mode(&self) -> String {
        self.signal().output_mode
    }
}

fn saving() -> Bench {
    Bench::with(AudioSettings { power_saving: true, ..Default::default() }, false)
}

fn economical() -> String {
    crate::i18n::t("om_power_saving").to_string()
}

#[test]
fn moteur_au_repos_entre_deux_echeances() {
    let b = Bench::new();
    b.play(&["dur=60", "dur=60"]);
    b.wait_position(1, 0.5);
    // Cent fois par seconde auparavant.
    let playing = b.rate(1.5);
    assert!(playing <= 8.0, "en lecture : {playing} réveils par seconde");
    b.send(Command::Screen(false));
    let dark = b.rate(2.0);
    assert!(dark <= 2.5, "écran éteint : {dark} réveils par seconde");
    // Une commande est traitée tout de suite malgré l'attente.
    let t = Instant::now();
    b.send(Command::Pause);
    b.wait("pause", |b| b.status() == PlaybackStatus::Pause);
    assert!(t.elapsed() < Duration::from_millis(300), "{:?}", t.elapsed());
    let paused = b.rate(1.5);
    assert!(paused <= 2.0, "en pause : {paused} réveils par seconde");
}

#[test]
fn pause_dans_les_dernieres_secondes_au_repos() {
    let b = Bench::new();
    b.play(&["dur=2"]);
    b.wait_position(1, 0.8);
    b.send(Command::Pause);
    b.wait("pause", |b| b.status() == PlaybackStatus::Pause);
    let paused = b.rate(1.5);
    assert!(paused <= 2.0, "{paused} réveils par seconde");
    b.send(Command::Play);
    b.wait_end();
}

#[test]
fn changement_de_morceau_annonce_a_temps_ecran_eteint() {
    let b = Bench::new();
    b.send(Command::Screen(false));
    b.play(&["dur=3", "dur=3"]);
    b.wait("second morceau", |b| b.announced().len() == 2);
    // Annoncé au moment où on l'entend, pas à la prochaine ronde.
    let p = b.position();
    assert!(p < 0.1, "annoncé avec {p} s de retard");
    b.wait_end();
}

#[test]
fn coupure_de_la_sortie_vue_aussitot() {
    let b = Bench::new();
    b.send(Command::Screen(false));
    b.play(&["dur=30"]);
    b.wait_position(1, 0.5);
    let ao = b.p.shared.ao.read().clone().unwrap();
    let t = Instant::now();
    ao.disconnect();
    b.wait("reconnexion", |_| !ao.disconnected.load(Ordering::Acquire));
    assert!(t.elapsed() < Duration::from_millis(200), "{:?}", t.elapsed());
}

#[test]
fn minuterie_exacte_malgre_les_attentes() {
    let b = Bench::new();
    b.play(&["dur=30"]);
    b.wait_position(1, 0.3);
    b.send(Command::SleepTimer { minutes: 0, end_of_track: false });
    b.wait("arrêt", |b| b.status() == PlaybackStatus::Pause);
}

#[test]
fn mode_econome_entre_deux_morceaux() {
    let b = saving();
    b.play(&["dur=4", "dur=4", "dur=4"]);
    b.wait_position(1, 0.3);
    assert_ne!(b.mode(), economical());
    // Écran éteint : le morceau en cours n'est pas coupé.
    b.send(Command::Screen(false));
    pause(0.5);
    assert_ne!(b.mode(), economical());
    b.wait_position(2, 0.2);
    assert_eq!(b.mode(), economical());
    // Pause et reprise sans perdre ni répéter de musique.
    b.send(Command::Pause);
    b.wait("pause", |b| b.status() == PlaybackStatus::Pause);
    let at = b.position();
    pause(0.3);
    b.send(Command::Play);
    b.wait_position(2, at + 0.3);
    assert_eq!(b.mode(), economical());
    // Écran rallumé : retour au mode réactif au morceau suivant.
    b.send(Command::Screen(true));
    b.wait_position(3, 0.2);
    assert_ne!(b.mode(), economical());
    b.wait_end();
    assert_eq!(b.announced(), vec![1, 2, 3]);
}

#[test]
fn mode_econome_jamais_au_milieu_d_un_album() {
    let b = saving();
    let track = |n: u32| {
        Arc::new(PlayItem {
            album_key: "a".into(),
            track_no: n,
            ..(*item(n as i64, "dur=3")).clone()
        })
    };
    b.send(Command::Load { items: vec![track(1), track(2)], start: 0, position: 0.0, shuffle: false, play: true });
    b.wait_position(1, 0.3);
    let ao = b.p.shared.ao.read().clone().unwrap();
    b.send(Command::Screen(false));
    b.wait_position(2, 0.2);
    // Même sortie, donc aucun blanc.
    assert!(Arc::ptr_eq(&ao, b.p.shared.ao.read().as_ref().unwrap()));
    assert_ne!(b.mode(), economical());
}

#[test]
fn reglage_du_son_ecran_rallume_quitte_le_mode_econome() {
    let b = saving();
    b.send(Command::Screen(false));
    b.play(&["dur=30"]);
    b.wait_position(1, 0.5);
    assert_eq!(b.mode(), economical());
    b.send(Command::Screen(true));
    pause(0.2);
    assert_eq!(b.mode(), economical());
    let at = b.position();
    b.send(Command::Settings(AudioSettings { power_saving: true, eq_enabled: true, ..Default::default() }));
    b.wait("mode réactif", |b| b.mode() != economical());
    assert!((b.position() - at).abs() < 0.8);
}

#[test]
fn mode_econome_seulement_si_demande_et_possible() {
    let b = Bench::new();
    b.send(Command::Screen(false));
    b.play(&["dur=10"]);
    b.wait_position(1, 0.3);
    assert_ne!(b.mode(), economical());
    // Son spatialisé par Android : un grand retard gênerait le suivi de la tête.
    let c = saving();
    c.send(Command::Caps(DeviceCaps {
        spatializer_available: true,
        spatializer_enabled: true,
        spatializer_stereo: true,
        ..caps(false)
    }));
    c.send(Command::Screen(false));
    c.play(&["dur=10"]);
    c.wait_position(1, 0.3);
    assert_ne!(c.mode(), economical());
}
