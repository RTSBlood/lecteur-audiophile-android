//! Une seule analyse à la fois. Une demande reçue pendant une analyse est
//! notée puis traitée à la suite, avec la liste de dossiers du moment : un
//! dossier ajouté entre-temps n'est jamais oublié.

use std::sync::atomic::{AtomicBool, Ordering};

use parking_lot::Mutex;

/// Ce qui est demandé, du moins au plus complet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ScanKind {
    /// Au lancement, sans que l'utilisateur l'ait demandé : aucun message, et
    /// rien n'est rechargé si rien n'a changé.
    Quiet,
    /// Nouveaux morceaux et morceaux modifiés.
    Changes,
    /// Relire tous les fichiers.
    Full,
}

#[derive(Default)]
struct State {
    running: bool,
    /// Demande en attente.
    pending: Option<ScanKind>,
}

#[derive(Default)]
pub struct ScanGate {
    state: Mutex<State>,
    cancel: AtomicBool,
}

impl ScanGate {
    /// Demande une analyse. `true` : c'est à l'appelant de la lancer ; `false` :
    /// une analyse est en cours et enchaînera sur cette demande.
    pub fn request(&self, kind: ScanKind) -> bool {
        let mut s = self.state.lock();
        if s.running {
            // Rien à ajouter à l'analyse en cours pour une vérification.
            if kind > ScanKind::Quiet {
                s.pending = s.pending.max(Some(kind));
            }
            return false;
        }
        s.running = true;
        self.cancel.store(false, Ordering::Release);
        true
    }

    /// Fin d'une passe : renvoie la demande à traiter ensuite, sinon libère
    /// la place.
    pub fn next(&self) -> Option<ScanKind> {
        let mut s = self.state.lock();
        let next = s.pending.take();
        s.running = next.is_some();
        self.cancel.store(false, Ordering::Release);
        next
    }

    /// Interrompt l'analyse en cours et oublie la demande en attente.
    pub fn cancel(&self) {
        let mut s = self.state.lock();
        s.pending = None;
        self.cancel.store(true, Ordering::Release);
    }

    /// Libère la place sans lancer la demande en attente (l'analyse n'a pas
    /// pu démarrer).
    pub fn release(&self) {
        *self.state.lock() = State::default();
    }

    pub fn is_running(&self) -> bool {
        self.state.lock().running
    }

    /// Indicateur d'interruption, lu par l'analyse.
    pub fn cancel_flag(&self) -> &AtomicBool {
        &self.cancel
    }
}

#[cfg(test)]
mod tests {
    use super::ScanKind::*;
    use super::*;

    #[test]
    fn demande_pendant_une_analyse_traitee_a_la_suite() {
        let g = ScanGate::default();
        assert!(g.request(Changes));
        assert!(!g.request(Changes));
        assert!(!g.request(Full));
        assert!(!g.request(Changes));
        // Une seule analyse de plus, la plus complète des trois demandées.
        assert_eq!(g.next(), Some(Full));
        assert!(g.is_running());
        assert_eq!(g.next(), None);
        assert!(!g.is_running());
        assert!(g.request(Changes));
    }

    #[test]
    fn verification_au_lancement_jamais_mise_en_attente() {
        let g = ScanGate::default();
        assert!(g.request(Quiet));
        assert!(!g.request(Quiet));
        assert_eq!(g.next(), None);
        // Une vraie demande pendant la vérification est traitée à la suite.
        assert!(g.request(Quiet));
        assert!(!g.request(Changes));
        assert_eq!(g.next(), Some(Changes));
        assert!(!g.request(Quiet));
        assert_eq!(g.next(), None);
    }

    #[test]
    fn interruption_oublie_la_demande_en_attente() {
        let g = ScanGate::default();
        assert!(g.request(Changes));
        assert!(!g.request(Full));
        g.cancel();
        assert!(g.cancel_flag().load(Ordering::Relaxed));
        assert_eq!(g.next(), None);
        assert!(!g.is_running());
        // Une demande faite après l'interruption, elle, est honorée.
        assert!(g.request(Changes));
        g.cancel();
        assert!(!g.request(Changes));
        assert_eq!(g.next(), Some(Changes));
        assert!(!g.cancel_flag().load(Ordering::Relaxed));
    }

    #[test]
    fn echec_de_lancement_libere_la_place() {
        let g = ScanGate::default();
        assert!(g.request(Full));
        g.release();
        assert!(!g.is_running());
        assert!(g.request(Changes));
    }
}
