//! File de lecture — équivalent de `common/playlist.c` de mpv, avec lecture
//! aléatoire réversible (l'ordre d'origine est restauré) et répétition.

use std::collections::HashMap;
use std::sync::Arc;

use rand::seq::SliceRandom;

use crate::demux::ReplayGainInfo;

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum RepeatMode {
    Desactive,
    Tout,
    Un,
}

/// Ce que le lecteur sait d'un morceau.
#[derive(Clone, Debug, Default)]
pub struct PlayItem {
    /// Identifiant en base, −1 pour un fichier ouvert hors bibliothèque.
    pub track_id: i64,
    pub path: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub album_key: String,
    pub track_no: u32,
    pub disc_no: u32,
    pub duration_ms: i64,
    /// Début dans le fichier (pistes de feuilles CUE), en ms.
    pub start_ms: i64,
    /// Fin dans le fichier (pistes CUE), en ms.
    pub end_ms: Option<i64>,
    pub replaygain: ReplayGainInfo,
}

#[derive(Clone, Debug)]
pub struct QueueEntry {
    pub uid: u64,
    pub item: Arc<PlayItem>,
}

pub struct Queue {
    entries: Vec<QueueEntry>,
    original: Option<Vec<u64>>,
    current: Option<usize>,
    pub repeat: RepeatMode,
    next_uid: u64,
}

impl Queue {
    pub fn new() -> Self {
        Queue {
            entries: Vec::new(),
            original: None,
            current: None,
            repeat: RepeatMode::Desactive,
            next_uid: 1,
        }
    }

    fn make(&mut self, items: Vec<Arc<PlayItem>>) -> Vec<QueueEntry> {
        items
            .into_iter()
            .map(|item| {
                let uid = self.next_uid;
                self.next_uid += 1;
                QueueEntry { uid, item }
            })
            .collect()
    }

    pub fn entries(&self) -> &[QueueEntry] {
        &self.entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn shuffle(&self) -> bool {
        self.original.is_some()
    }

    pub fn current_index(&self) -> Option<usize> {
        self.current
    }

    pub fn current(&self) -> Option<&QueueEntry> {
        self.current.and_then(|i| self.entries.get(i))
    }

    pub fn index_of(&self, uid: u64) -> Option<usize> {
        self.entries.iter().position(|e| e.uid == uid)
    }

    pub fn get(&self, uid: u64) -> Option<&QueueEntry> {
        self.entries.iter().find(|e| e.uid == uid)
    }

    pub fn at(&self, index: usize) -> Option<&QueueEntry> {
        self.entries.get(index)
    }

    pub fn set_current_uid(&mut self, uid: u64) {
        if let Some(i) = self.index_of(uid) {
            self.current = Some(i);
        }
    }

    pub fn set_current_index(&mut self, index: usize) -> Option<&QueueEntry> {
        if index < self.entries.len() {
            self.current = Some(index);
        }
        self.current()
    }

    /// Remplace la file. Avec `shuffle`, le morceau de départ est placé en tête
    /// et le reste mélangé.
    pub fn replace(&mut self, items: Vec<Arc<PlayItem>>, start: usize, shuffle: bool) {
        self.entries = self.make(items);
        self.original = None;
        self.current = if self.entries.is_empty() {
            None
        } else {
            Some(start.min(self.entries.len() - 1))
        };
        if shuffle {
            self.set_shuffle(true);
        }
    }

    /// Reprise d'une session : la file est rétablie dans l'ordre enregistré.
    /// `original` donne l'ordre d'origine (positions dans `items`) d'une file
    /// mélangée, pour que désactiver l'aléatoire retrouve l'ordre initial.
    pub fn restore(&mut self, items: Vec<Arc<PlayItem>>, original: Option<Vec<usize>>, start: usize, shuffle: bool) {
        self.entries = self.make(items);
        let n = self.entries.len();
        self.current = (n > 0).then(|| start.min(n - 1));
        self.original = if shuffle {
            let valid = original.filter(|o| {
                let mut seen = vec![false; n];
                o.len() == n
                    && o.iter().all(|&i| {
                        let ok = i < n && !seen[i];
                        if ok {
                            seen[i] = true;
                        }
                        ok
                    })
            });
            Some(match valid {
                Some(o) => o.iter().map(|&i| self.entries[i].uid).collect(),
                None => self.entries.iter().map(|e| e.uid).collect(),
            })
        } else {
            None
        };
    }

    /// Ordre d'origine (identifiants) si l'aléatoire est actif.
    pub fn original_order(&self) -> Option<&[u64]> {
        self.original.as_deref()
    }

    /// Ajoute après le morceau courant (« Lire ensuite ») ou en fin de file.
    pub fn insert(&mut self, items: Vec<Arc<PlayItem>>, next: bool) {
        let new = self.make(items);
        if let Some(orig) = self.original.as_mut() {
            orig.extend(new.iter().map(|e| e.uid));
        }
        let at = if next {
            self.current.map(|c| c + 1).unwrap_or(0)
        } else {
            self.entries.len()
        };
        // Insertion en bloc : un seul décalage, même pour des milliers de
        // morceaux ajoutés dans une grande file.
        let at = at.min(self.entries.len());
        self.entries.splice(at..at, new);
        if self.current.is_none() && !self.entries.is_empty() {
            self.current = Some(0);
        }
    }

    pub fn remove(&mut self, index: usize) -> Option<QueueEntry> {
        if index >= self.entries.len() {
            return None;
        }
        let e = self.entries.remove(index);
        if let Some(orig) = self.original.as_mut() {
            orig.retain(|u| *u != e.uid);
        }
        self.current = match self.current {
            _ if self.entries.is_empty() => None,
            Some(c) if index < c => Some(c - 1),
            Some(c) if index == c => Some(c.min(self.entries.len() - 1)),
            other => other,
        };
        Some(e)
    }

    pub fn move_item(&mut self, from: usize, to: usize) {
        if from >= self.entries.len() || to >= self.entries.len() || from == to {
            return;
        }
        let cur_uid = self.current().map(|e| e.uid);
        let e = self.entries.remove(from);
        self.entries.insert(to, e);
        if let Some(u) = cur_uid {
            self.set_current_uid(u);
        }
    }

    /// Remplace la fiche des entrées dont le morceau figure dans `items`
    /// (identifiant en base → fiche à jour). Renvoie les entrées modifiées.
    pub fn replace_items(&mut self, items: &HashMap<i64, Arc<PlayItem>>) -> Vec<u64> {
        let mut changed = Vec::new();
        for e in self.entries.iter_mut() {
            if let Some(item) = items.get(&e.item.track_id) {
                e.item = item.clone();
                changed.push(e.uid);
            }
        }
        changed
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.original = None;
        self.current = None;
    }

    pub fn set_shuffle(&mut self, on: bool) {
        if on == self.shuffle() {
            return;
        }
        let cur_uid = self.current().map(|e| e.uid);
        if on {
            self.original = Some(self.entries.iter().map(|e| e.uid).collect());
            let mut rng = rand::thread_rng();
            match self.current {
                Some(c) => {
                    let cur = self.entries.remove(c);
                    self.entries.shuffle(&mut rng);
                    self.entries.insert(0, cur);
                    self.current = Some(0);
                }
                None => self.entries.shuffle(&mut rng),
            }
        } else if let Some(orig) = self.original.take() {
            // Tri stable selon le rang d'origine (n log n au lieu de n² pour
            // une file de plusieurs milliers de morceaux) ; les entrées
            // absentes de l'ordre d'origine restent à la fin, dans leur ordre.
            let rank: HashMap<u64, usize> = orig.iter().enumerate().map(|(i, u)| (*u, i)).collect();
            self.entries
                .sort_by_key(|e| rank.get(&e.uid).copied().unwrap_or(usize::MAX));
            if let Some(u) = cur_uid {
                self.set_current_uid(u);
            }
        }
    }

    /// Morceau suivant pour un enchaînement automatique (fin de piste).
    pub fn auto_next(&self, uid: u64) -> Option<QueueEntry> {
        let i = self.index_of(uid)?;
        match self.repeat {
            RepeatMode::Un => self.entries.get(i).cloned(),
            RepeatMode::Tout => self.entries.get((i + 1) % self.entries.len()).cloned(),
            RepeatMode::Desactive => self.entries.get(i + 1).cloned(),
        }
    }

    /// Morceau suivant demandé par l'utilisateur (ignore « répéter un »).
    pub fn manual_next(&self, uid: u64) -> Option<QueueEntry> {
        let i = self.index_of(uid)?;
        match self.entries.get(i + 1) {
            Some(e) => Some(e.clone()),
            None if self.repeat != RepeatMode::Desactive => self.entries.first().cloned(),
            None => None,
        }
    }

    pub fn manual_previous(&self, uid: u64) -> Option<QueueEntry> {
        let i = self.index_of(uid)?;
        if i > 0 {
            self.entries.get(i - 1).cloned()
        } else if self.repeat != RepeatMode::Desactive {
            self.entries.last().cloned()
        } else {
            self.entries.first().cloned()
        }
    }

    /// Les deux entrées se suivent-elles dans un même album (pour désactiver le
    /// fondu enchaîné et choisir le ReplayGain album en mode auto) ?
    pub fn consecutive_album(a: &PlayItem, b: &PlayItem) -> bool {
        !a.album_key.is_empty()
            && a.album_key == b.album_key
            && ((a.disc_no == b.disc_no && b.track_no == a.track_no + 1)
                || (b.disc_no == a.disc_no + 1 && b.track_no <= 1))
    }

    /// La file autour de `uid` suit-elle l'ordre d'un album ?
    pub fn album_context(&self, uid: u64) -> bool {
        let Some(i) = self.index_of(uid) else { return false };
        let cur = &self.entries[i].item;
        let prev_ok = i > 0 && Self::consecutive_album(&self.entries[i - 1].item, cur);
        let next_ok = self
            .entries
            .get(i + 1)
            .map(|n| Self::consecutive_album(cur, &n.item))
            .unwrap_or(false);
        prev_ok || next_ok
    }
}

impl Default for Queue {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(n: usize) -> Vec<Arc<PlayItem>> {
        (0..n)
            .map(|i| {
                Arc::new(PlayItem {
                    track_id: i as i64,
                    title: format!("T{i}"),
                    ..Default::default()
                })
            })
            .collect()
    }

    #[test]
    fn shuffle_roundtrip() {
        let mut q = Queue::new();
        q.replace(items(20), 5, false);
        let before: Vec<i64> = q.entries().iter().map(|e| e.item.track_id).collect();
        q.set_shuffle(true);
        assert_eq!(q.current().unwrap().item.track_id, 5);
        assert_eq!(q.current_index(), Some(0));
        q.set_shuffle(false);
        let after: Vec<i64> = q.entries().iter().map(|e| e.item.track_id).collect();
        assert_eq!(before, after);
        assert_eq!(q.current().unwrap().item.track_id, 5);
    }

    #[test]
    fn repeat_modes() {
        let mut q = Queue::new();
        q.replace(items(3), 2, false);
        let last = q.current().unwrap().uid;
        assert!(q.auto_next(last).is_none());
        q.repeat = RepeatMode::Tout;
        assert_eq!(q.auto_next(last).unwrap().item.track_id, 0);
        q.repeat = RepeatMode::Un;
        assert_eq!(q.auto_next(last).unwrap().item.track_id, 2);
    }

    #[test]
    fn reprise_de_session_melangee() {
        let mut q = Queue::new();
        q.replace(items(10), 3, true);
        let order: Vec<i64> = q.entries().iter().map(|e| e.item.track_id).collect();
        // Positions (dans l'ordre mélangé) de l'ordre d'origine.
        let uids: Vec<u64> = q.entries().iter().map(|e| e.uid).collect();
        let original: Vec<usize> = q
            .original_order()
            .unwrap()
            .iter()
            .map(|u| uids.iter().position(|x| x == u).unwrap())
            .collect();
        let saved: Vec<Arc<PlayItem>> = q.entries().iter().map(|e| e.item.clone()).collect();

        let mut r = Queue::new();
        r.restore(saved, Some(original), 0, true);
        assert!(r.shuffle());
        let restored: Vec<i64> = r.entries().iter().map(|e| e.item.track_id).collect();
        assert_eq!(restored, order);
        r.set_shuffle(false);
        let back: Vec<i64> = r.entries().iter().map(|e| e.item.track_id).collect();
        assert_eq!(back, (0..10).collect::<Vec<i64>>());
        assert_eq!(r.current().unwrap().item.track_id, 3);
    }

    #[test]
    fn grande_file_lire_ensuite_et_aleatoire() {
        let mut q = Queue::new();
        q.replace(items(20_000), 10, false);
        // « Lire ensuite » : le bloc s'insère juste après le morceau courant.
        let ajout: Vec<Arc<PlayItem>> = (0..3)
            .map(|i| {
                Arc::new(PlayItem {
                    track_id: 100_000 + i,
                    ..Default::default()
                })
            })
            .collect();
        q.insert(ajout, true);
        let ids: Vec<i64> = q.entries()[10..15].iter().map(|e| e.item.track_id).collect();
        assert_eq!(ids, vec![10, 100_000, 100_001, 100_002, 11]);
        assert_eq!(q.current().unwrap().item.track_id, 10);
        // Aller-retour de l'aléatoire sur une grande file : ordre retrouvé.
        let avant: Vec<i64> = q.entries().iter().map(|e| e.item.track_id).collect();
        let debut = std::time::Instant::now();
        q.set_shuffle(true);
        q.set_shuffle(false);
        assert!(debut.elapsed() < std::time::Duration::from_secs(1), "trop lent : {:?}", debut.elapsed());
        let apres: Vec<i64> = q.entries().iter().map(|e| e.item.track_id).collect();
        assert_eq!(avant, apres);
        assert_eq!(q.current().unwrap().item.track_id, 10);
    }

    #[test]
    fn glisser_deposer_garde_le_morceau_courant() {
        let ordre = |q: &Queue| q.entries().iter().map(|e| e.item.track_id).collect::<Vec<i64>>();
        let mut q = Queue::new();
        q.replace(items(6), 2, false);
        // Un morceau à venir glissé avant le morceau courant : le courant
        // reste le même, son index suit.
        q.move_item(4, 0);
        assert_eq!(ordre(&q), vec![4, 0, 1, 2, 3, 5]);
        assert_eq!(q.current().unwrap().item.track_id, 2);
        assert_eq!(q.current_index(), Some(3));
        // Le morceau courant lui-même déplacé vers la fin.
        q.move_item(3, 5);
        assert_eq!(ordre(&q), vec![4, 0, 1, 3, 5, 2]);
        assert_eq!(q.current_index(), Some(5));
        assert_eq!(q.current().unwrap().item.track_id, 2);
        // Indices hors de la file ou identiques : rien ne change.
        q.move_item(1, 6);
        q.move_item(9, 0);
        q.move_item(2, 2);
        assert_eq!(ordre(&q), vec![4, 0, 1, 3, 5, 2]);
        // L'ordre choisi à la main devient l'ordre rétabli après l'aléatoire.
        q.set_shuffle(true);
        q.set_shuffle(false);
        assert_eq!(ordre(&q), vec![4, 0, 1, 3, 5, 2]);
        assert_eq!(q.current().unwrap().item.track_id, 2);
    }

    #[test]
    fn fiches_des_fichiers_deplaces() {
        let mut q = Queue::new();
        q.replace(items(3), 1, false);
        let moved = Arc::new(PlayItem {
            track_id: 40,
            path: "ailleurs".into(),
            ..Default::default()
        });
        let uid = q.entries()[2].uid;
        assert_eq!(q.replace_items(&HashMap::from([(2, moved)])), vec![uid]);
        let ids: Vec<i64> = q.entries().iter().map(|e| e.item.track_id).collect();
        assert_eq!(ids, vec![0, 1, 40]);
        assert_eq!(q.entries()[2].item.path, "ailleurs");
        assert!(q.replace_items(&HashMap::from([(2, items(1)[0].clone())])).is_empty());
    }

    #[test]
    fn remove_adjusts_current() {
        let mut q = Queue::new();
        q.replace(items(5), 3, false);
        q.remove(1);
        assert_eq!(q.current().unwrap().item.track_id, 3);
        q.insert(items(1), true);
        assert_eq!(q.entries()[3].item.track_id, 0);
    }
}
