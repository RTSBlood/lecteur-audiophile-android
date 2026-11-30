//! Cartes de canaux — portage de `audio/chmap.c` de mpv.
//!
//! Un `ChMap` est une liste ordonnée de haut-parleurs. L'ordre « natif »
//! FFmpeg trie par bit `AV_CHAN_*` ; l'ordre AAudio trie par bit
//! `AAUDIO_CHANNEL_*`. Les deux coïncident jusqu'à `TBR`, mais diffèrent pour
//! les canaux larges et latéraux supérieurs (9.1.6), d'où `reorder_to`.

use std::fmt;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, PartialOrd, Ord)]
pub enum Speaker {
    FL,
    FR,
    FC,
    LFE,
    BL,
    BR,
    FLC,
    FRC,
    BC,
    SL,
    SR,
    TC,
    TFL,
    TFC,
    TFR,
    TBL,
    TBC,
    TBR,
    WL,
    WR,
    LFE2,
    TSL,
    TSR,
    BFC,
    BFL,
    BFR,
}

use Speaker::*;

pub const ALL_SPEAKERS: [Speaker; 26] = [
    FL, FR, FC, LFE, BL, BR, FLC, FRC, BC, SL, SR, TC, TFL, TFC, TFR, TBL, TBC, TBR, WL, WR, LFE2,
    TSL, TSR, BFC, BFL, BFR,
];

impl Speaker {
    /// Position du bit dans `AVChannel` (FFmpeg).
    pub fn av_bit(self) -> u32 {
        match self {
            FL => 0,
            FR => 1,
            FC => 2,
            LFE => 3,
            BL => 4,
            BR => 5,
            FLC => 6,
            FRC => 7,
            BC => 8,
            SL => 9,
            SR => 10,
            TC => 11,
            TFL => 12,
            TFC => 13,
            TFR => 14,
            TBL => 15,
            TBC => 16,
            TBR => 17,
            WL => 31,
            WR => 32,
            LFE2 => 35,
            TSL => 36,
            TSR => 37,
            BFC => 38,
            BFL => 39,
            BFR => 40,
        }
    }

    pub fn from_av_bit(bit: u32) -> Option<Speaker> {
        ALL_SPEAKERS.iter().copied().find(|s| s.av_bit() == bit)
    }

    /// Position du bit dans `aaudio_channel_mask_t` (API 32+).
    pub fn aaudio_bit(self) -> u32 {
        match self {
            FL => 0,
            FR => 1,
            FC => 2,
            LFE => 3,
            BL => 4,
            BR => 5,
            FLC => 6,
            FRC => 7,
            BC => 8,
            SL => 9,
            SR => 10,
            TC => 11,
            TFL => 12,
            TFC => 13,
            TFR => 14,
            TBL => 15,
            TBC => 16,
            TBR => 17,
            TSL => 18,
            TSR => 19,
            BFL => 20,
            BFC => 21,
            BFR => 22,
            LFE2 => 23,
            WL => 24,
            WR => 25,
        }
    }

    pub fn is_lfe(self) -> bool {
        matches!(self, LFE | LFE2)
    }

    pub fn is_top(self) -> bool {
        matches!(self, TC | TFL | TFC | TFR | TBL | TBC | TBR | TSL | TSR)
    }

    /// Azimut en degrés (0 = face, positif vers la gauche), selon les
    /// recommandations ITU-R BS.775 / BS.2051.
    pub fn azimuth_deg(self) -> f32 {
        match self {
            FL => 30.0,
            FR => -30.0,
            FC | LFE | LFE2 | TC | TFC | BFC => 0.0,
            BL => 135.0,
            BR => -135.0,
            FLC => 15.0,
            FRC => -15.0,
            BC | TBC => 180.0,
            SL => 90.0,
            SR => -90.0,
            TFL | BFL => 45.0,
            TFR | BFR => -45.0,
            TBL => 135.0,
            TBR => -135.0,
            WL => 60.0,
            WR => -60.0,
            TSL => 90.0,
            TSR => -90.0,
        }
    }

    /// Élévation en degrés.
    pub fn elevation_deg(self) -> f32 {
        match self {
            TC => 90.0,
            TFL | TFC | TFR | TBL | TBC | TBR | TSL | TSR => 45.0,
            BFL | BFC | BFR => -30.0,
            _ => 0.0,
        }
    }

    pub fn short_name(self) -> &'static str {
        match self {
            FL => "AvG",
            FR => "AvD",
            FC => "C",
            LFE => "LFE",
            BL => "ArG",
            BR => "ArD",
            FLC => "AvCG",
            FRC => "AvCD",
            BC => "ArC",
            SL => "LatG",
            SR => "LatD",
            TC => "H",
            TFL => "HAvG",
            TFC => "HAvC",
            TFR => "HAvD",
            TBL => "HArG",
            TBC => "HArC",
            TBR => "HArD",
            WL => "LargG",
            WR => "LargD",
            LFE2 => "LFE2",
            TSL => "HLatG",
            TSR => "HLatD",
            BFC => "BAvC",
            BFL => "BAvG",
            BFR => "BAvD",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Hash, Default)]
pub struct ChMap(pub Vec<Speaker>);

impl fmt::Debug for ChMap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ChMap({})", self.describe())
    }
}

impl ChMap {
    pub fn new(speakers: &[Speaker]) -> Self {
        ChMap(speakers.to_vec())
    }

    pub fn mono() -> Self {
        ChMap(vec![FC])
    }

    pub fn stereo() -> Self {
        ChMap(vec![FL, FR])
    }

    pub fn num(&self) -> usize {
        self.0.len()
    }

    pub fn contains(&self, s: Speaker) -> bool {
        self.0.contains(&s)
    }

    /// Construit la carte en ordre natif FFmpeg à partir d'un masque `AV_CH_*`.
    pub fn from_av_mask(mask: u64) -> Self {
        let mut v = Vec::new();
        for bit in 0..64u32 {
            if mask & (1u64 << bit) != 0 {
                if let Some(s) = Speaker::from_av_bit(bit) {
                    v.push(s);
                }
            }
        }
        ChMap(v)
    }

    pub fn to_av_mask(&self) -> u64 {
        self.0.iter().fold(0u64, |m, s| m | (1u64 << s.av_bit()))
    }

    pub fn to_aaudio_mask(&self) -> u32 {
        self.0.iter().fold(0u32, |m, s| m | (1u32 << s.aaudio_bit()))
    }

    /// Disposition par défaut pour un nombre de canaux (comme
    /// `mp_chmap_from_channels`).
    pub fn from_channels(n: usize) -> Self {
        match n {
            0 => ChMap(vec![]),
            1 => ChMap::mono(),
            2 => ChMap::stereo(),
            3 => ChMap(vec![FL, FR, FC]),
            4 => ChMap(vec![FL, FR, BL, BR]),
            5 => ChMap(vec![FL, FR, FC, BL, BR]),
            6 => ChMap(vec![FL, FR, FC, LFE, BL, BR]),
            7 => ChMap(vec![FL, FR, FC, LFE, BL, BR, BC]),
            8 => ChMap(vec![FL, FR, FC, LFE, BL, BR, SL, SR]),
            10 => ChMap(vec![FL, FR, FC, LFE, BL, BR, SL, SR, TSL, TSR]),
            12 => ChMap(vec![FL, FR, FC, LFE, BL, BR, SL, SR, TFL, TFR, TBL, TBR]),
            _ => {
                let mut v = ALL_SPEAKERS.to_vec();
                v.truncate(n.min(ALL_SPEAKERS.len()));
                ChMap(v)
            }
        }
    }

    /// Même ensemble de haut-parleurs, indépendamment de l'ordre.
    pub fn same_set(&self, other: &ChMap) -> bool {
        self.num() == other.num() && self.to_av_mask() == other.to_av_mask()
    }

    /// Ordre natif FFmpeg.
    pub fn native_order(&self) -> ChMap {
        let mut v = self.0.clone();
        v.sort_by_key(|s| s.av_bit());
        ChMap(v)
    }

    /// Ordre attendu par AAudio pour un masque de canaux.
    pub fn aaudio_order(&self) -> ChMap {
        let mut v = self.0.clone();
        v.sort_by_key(|s| s.aaudio_bit());
        ChMap(v)
    }

    /// Indices de permutation : `out[i] = self[perm[i]]` pour obtenir `target`.
    pub fn reorder_to(&self, target: &ChMap) -> Option<Vec<usize>> {
        if !self.same_set(target) {
            return None;
        }
        let perm: Vec<usize> = target
            .0
            .iter()
            .map(|s| self.0.iter().position(|x| x == s).unwrap_or(0))
            .collect();
        if perm.iter().enumerate().all(|(i, p)| i == *p) {
            None
        } else {
            Some(perm)
        }
    }

    pub fn lfe_count(&self) -> usize {
        self.0.iter().filter(|s| s.is_lfe()).count()
    }

    pub fn top_count(&self) -> usize {
        self.0.iter().filter(|s| s.is_top()).count()
    }

    pub fn is_multichannel(&self) -> bool {
        self.num() > 2
    }

    /// Nom lisible : « Mono », « Stéréo », « 5.1 », « 7.1.4 »…
    pub fn describe(&self) -> String {
        match self.num() {
            0 => return crate::i18n::t("ch_none").into(),
            1 => return "Mono".into(),
            2 if self.contains(FL) && self.contains(FR) => return crate::i18n::t("ch_stereo").into(),
            _ => {}
        }
        let lfe = self.lfe_count();
        let top = self.top_count();
        let bed = self.num() - lfe - top;
        if top > 0 {
            format!("{bed}.{lfe}.{top}")
        } else {
            format!("{bed}.{lfe}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describe_layouts() {
        assert_eq!(ChMap::stereo().describe(), crate::i18n::t("ch_stereo"));
        assert_eq!(ChMap::from_channels(6).describe(), "5.1");
        assert_eq!(ChMap::from_channels(12).describe(), "7.1.4");
    }

    #[test]
    fn reorder_916() {
        let src = ChMap(vec![
            FL, FR, FC, LFE, BL, BR, SL, SR, TFL, TFR, TBL, TBR, TSL, TSR, WL, WR,
        ])
        .native_order();
        let dst = src.aaudio_order();
        let perm = src.reorder_to(&dst).expect("permutation attendue");
        let mapped: Vec<Speaker> = perm.iter().map(|i| src.0[*i]).collect();
        assert_eq!(mapped, dst.0);
    }

    #[test]
    fn mask_roundtrip() {
        let m = ChMap::from_channels(8);
        assert_eq!(ChMap::from_av_mask(m.to_av_mask()), m.native_order());
    }
}
