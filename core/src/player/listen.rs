//! Compteur d'écoutes : une écoute par passage d'un morceau, comptée quand
//! 30 secondes, ou la moitié du morceau, ont réellement été entendues.
//!
//! Un « passage » va du début d'un morceau (choisi, ou atteint par
//! enchaînement) à sa fin. Une recherche, un changement de réglage ou une
//! reconnexion de la sortie prolongent le passage en cours : ils ne comptent
//! rien de plus. « Répéter un » ouvre un passage à chaque tour.
//!
//! Module sans dépendance native (testé sur l'hôte).

use std::collections::VecDeque;

use super::Segment;

/// Durée entendue qui suffit à compter une écoute.
const LISTEN_SECONDS: f64 = 30.0;

/// Durée à entendre pour qu'un morceau de `duration` secondes compte (0 si
/// la durée est inconnue).
pub fn threshold(duration: f64) -> f64 {
    if duration > 0.0 {
        (duration * 0.5).min(LISTEN_SECONDS)
    } else {
        LISTEN_SECONDS
    }
}

#[derive(Debug, Default)]
pub struct ListenCounter {
    passage: u64,
    /// Secondes entendues depuis le début du passage.
    heard: f64,
    /// Trame du tampon jusqu'à laquelle l'écoute est déjà créditée.
    mark: f64,
    /// Durée à entendre, une fois celle du morceau connue (0 sinon).
    needed: f64,
    counted: bool,
}

impl ListenCounter {
    /// Passage en cours.
    pub fn passage(&self) -> u64 {
        self.passage
    }

    /// Un morceau vient d'être chargé dans la sortie : ouvre le passage
    /// `passage`, ou prolonge celui en cours. Le compte des trames a pu
    /// repartir de zéro (sortie rouverte).
    pub fn attach(&mut self, passage: u64) {
        if passage != self.passage {
            *self = ListenCounter {
                passage,
                ..Default::default()
            };
        }
        self.mark = 0.0;
    }

    /// Le passage en cours a déjà été compté (session reprise au milieu d'un
    /// morceau).
    pub fn mark_counted(&mut self) {
        self.counted = true;
    }

    /// Crédite ce qui a été entendu jusqu'à la trame `played`. `timeline`
    /// commence par le morceau audible lors de l'appel précédent ;
    /// `duration_of` donne la durée d'une entrée (0 si inconnue). Renvoie les
    /// entrées de la file dont l'écoute vient d'être acquise.
    pub fn advance(
        &mut self,
        timeline: &VecDeque<Segment>,
        played: f64,
        rate: f64,
        duration_of: impl Fn(u64) -> f64,
    ) -> Vec<u64> {
        let mut acquired = Vec::new();
        for (i, s) in timeline.iter().enumerate() {
            let start = s.start_frame as f64;
            if i > 0 && start > played {
                break;
            }
            if s.passage != self.passage {
                *self = ListenCounter {
                    passage: s.passage,
                    mark: self.mark,
                    ..Default::default()
                };
            }
            let end = timeline
                .get(i + 1)
                .map(|n| played.min(n.start_frame as f64))
                .unwrap_or(played);
            let from = self.mark.max(start);
            if end > from {
                self.heard += (end - from) / rate.max(1.0);
                self.mark = end;
            }
            if self.counted || self.heard <= 0.0 {
                continue;
            }
            if self.needed <= 0.0 {
                let duration = duration_of(s.uid);
                if duration > 0.0 {
                    self.needed = threshold(duration);
                }
            }
            let needed = if self.needed > 0.0 { self.needed } else { LISTEN_SECONDS };
            if self.heard >= needed {
                self.counted = true;
                acquired.push(s.uid);
            }
        }
        acquired
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 100.0;

    fn seg(start_frame: u64, uid: u64, passage: u64) -> Segment {
        Segment {
            start_frame,
            uid,
            pts: 0.0,
            passage,
        }
    }

    /// Fait avancer la lecture par pas de 10 ms, comme le moteur.
    fn play(c: &mut ListenCounter, tl: &mut VecDeque<Segment>, from: u64, to: u64, duration: f64) -> Vec<u64> {
        let mut out = Vec::new();
        for f in from..=to {
            out.extend(c.advance(tl, f as f64, RATE, |_| duration));
            while tl.len() > 1 && tl[1].start_frame <= f {
                tl.pop_front();
            }
        }
        out
    }

    #[test]
    fn seuil_trente_secondes_ou_la_moitie() {
        assert_eq!(threshold(240.0), 30.0);
        assert_eq!(threshold(60.0), 30.0);
        assert_eq!(threshold(20.0), 10.0);
        assert_eq!(threshold(0.0), 30.0);
    }

    #[test]
    fn une_ecoute_apres_trente_secondes_entendues() {
        let mut c = ListenCounter::default();
        c.attach(1);
        let mut tl = VecDeque::from([seg(0, 7, 1)]);
        assert!(play(&mut c, &mut tl, 0, 2_990, 240.0).is_empty());
        assert_eq!(play(&mut c, &mut tl, 2_991, 3_010, 240.0), vec![7]);
        // La suite du morceau n'ajoute rien.
        assert!(play(&mut c, &mut tl, 3_011, 24_000, 240.0).is_empty());
    }

    #[test]
    fn recherches_et_sortie_rouverte_n_ajoutent_rien() {
        let mut c = ListenCounter::default();
        c.attach(1);
        // 20 s entendues, puis une recherche : même passage, nouvelle position.
        let mut tl = VecDeque::from([seg(0, 7, 1)]);
        assert!(play(&mut c, &mut tl, 0, 2_000, 240.0).is_empty());
        c.attach(1);
        let mut tl = VecDeque::from([seg(2_300, 7, 1)]);
        // Le tampon jeté (2 000 à 2 300) n'a pas été entendu.
        assert!(play(&mut c, &mut tl, 2_300, 3_290, 240.0).is_empty());
        assert_eq!(play(&mut c, &mut tl, 3_291, 3_400, 240.0), vec![7]);
        // Sortie rouverte : les trames repartent de zéro, rien n'est recompté.
        c.attach(1);
        let mut tl = VecDeque::from([seg(0, 7, 1)]);
        assert!(play(&mut c, &mut tl, 0, 6_000, 240.0).is_empty());
    }

    #[test]
    fn repeter_un_compte_chaque_passage() {
        let mut c = ListenCounter::default();
        c.attach(1);
        // Même entrée de la file enchaînée avec elle-même : 3 passages de 10 s.
        let mut tl = VecDeque::from([seg(0, 7, 1), seg(1_000, 7, 2), seg(2_000, 7, 3)]);
        assert_eq!(play(&mut c, &mut tl, 0, 3_000, 10.0), vec![7, 7, 7]);
    }

    #[test]
    fn morceaux_courts_franchis_d_un_coup() {
        // Moteur occupé pendant que deux morceaux d'une seconde défilent.
        let mut c = ListenCounter::default();
        c.attach(1);
        let tl = VecDeque::from([seg(0, 7, 1), seg(100, 8, 2), seg(200, 9, 3)]);
        assert_eq!(c.advance(&tl, 210.0, RATE, |_| 1.0), vec![7, 8]);
    }

    #[test]
    fn morceau_passe_non_compte_et_session_reprise() {
        let mut c = ListenCounter::default();
        c.attach(1);
        let mut tl = VecDeque::from([seg(0, 7, 1)]);
        assert!(play(&mut c, &mut tl, 0, 500, 240.0).is_empty());
        // Morceau suivant choisi à la main : son compte part de zéro.
        c.attach(2);
        let mut tl = VecDeque::from([seg(600, 8, 2)]);
        assert!(play(&mut c, &mut tl, 600, 3_500, 240.0).is_empty());
        // Reprise de session au-delà du seuil : déjà compté la fois d'avant.
        c.attach(3);
        c.mark_counted();
        let mut tl = VecDeque::from([seg(0, 9, 3)]);
        assert!(play(&mut c, &mut tl, 0, 10_000, 240.0).is_empty());
    }
}
