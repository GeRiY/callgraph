//! Minta: Value Object. A kimenő sávok: pontos szám soha nem megy el, csak a sáv címkéje. Az első három a pingé, a
//! többi a napi alap-csomagé (3-as séma); az `OutputBand` és a `RankBand` a helyi számlálás rekesze is.

/// A telepítés kora: hány napja futott először.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AgeBand {
    Zero,
    To7,
    To30,
    To90,
    Over90,
    /// A telepítés már e verzió előtt megvolt (nincs első nap az állapotfájlban).
    Old,
}

impl From<Option<i64>> for AgeBand {
    /// Napokban; `None` = ismeretlen (régi telepítés). A visszaállított óra (negatív) 0.
    fn from(days: Option<i64>) -> Self {
        match days {
            None => Self::Old,
            Some(..=0) => Self::Zero,
            Some(1..=7) => Self::To7,
            Some(8..=30) => Self::To30,
            Some(31..=90) => Self::To90,
            Some(_) => Self::Over90,
        }
    }
}

impl AgeBand {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Zero => "0",
            Self::To7 => "1-7",
            Self::To30 => "8-30",
            Self::To90 => "31-90",
            Self::Over90 => "90+",
            Self::Old => "old",
        }
    }
}

/// Az aktív napok száma a mai előtti 30 napban.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Days30Band {
    Zero,
    One,
    To5,
    To15,
    To30,
}

impl From<usize> for Days30Band {
    fn from(days: usize) -> Self {
        match days {
            0 => Self::Zero,
            1 => Self::One,
            2..=5 => Self::To5,
            6..=15 => Self::To15,
            _ => Self::To30,
        }
    }
}

impl Days30Band {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Zero => "0",
            Self::One => "1",
            Self::To5 => "2-5",
            Self::To15 => "6-15",
            Self::To30 => "16-30",
        }
    }
}

/// A hívások száma az előző aktív napon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CallsBand {
    Zero,
    To10,
    To50,
    To200,
    Over200,
}

impl From<u64> for CallsBand {
    fn from(calls: u64) -> Self {
        match calls {
            0 => Self::Zero,
            1..=10 => Self::To10,
            11..=50 => Self::To50,
            51..=200 => Self::To200,
            _ => Self::Over200,
        }
    }
}

impl CallsBand {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Zero => "0",
            Self::To10 => "1-10",
            Self::To50 => "11-50",
            Self::To200 => "51-200",
            Self::Over200 => "200+",
        }
    }
}

/// Egy szám sávja (3-as séma, `CB`); nullánál nincs sáv (a bejegyzés kimarad).
pub(super) fn count_band(n: u64) -> Option<&'static str> {
    match n {
        0 => None,
        1..=10 => Some("1-10"),
        11..=50 => Some("11-50"),
        51..=200 => Some("51-200"),
        _ => Some("200p"),
    }
}

/// Arány sávja (`RB`): `part` a `whole` hány százaléka; a pontosan nulla külön sáv, a határ a felső sávé.
pub(super) fn rate_band(part: u64, whole: u64) -> &'static str {
    let scaled = part.saturating_mul(100);
    if part == 0 || whole == 0 {
        "0"
    } else if scaled < whole.saturating_mul(5) {
        "lt5"
    } else if scaled < whole.saturating_mul(20) {
        "5-20"
    } else if scaled < whole.saturating_mul(50) {
        "20-50"
    } else {
        "50p"
    }
}

/// A medián rekesz indexe egy rekesz-hisztogramban (páros számnál az alsó medián); üresnél `None`.
pub(super) fn median_index(counts: &[u64]) -> Option<usize> {
    let total: u64 = counts.iter().sum();
    if total == 0 {
        return None;
    }
    let mut seen = 0;
    counts.iter().position(|n| {
        seen += n;
        seen * 2 >= total
    })
}

/// A medián futási idő (`LB`), a `LatencyBucket` hisztogramjából.
pub(super) fn latency_band(counts: &[u64]) -> Option<&'static str> {
    const LABELS: [&str; 5] = ["lt50ms", "50-200ms", "200ms-1s", "1-5s", "5sp"];
    median_index(counts).and_then(|i| LABELS.get(i).copied())
}

/// A kimenet mérete karakterben (`SB`): <1k, 1–4k, 4–16k, 16k+ (k = 1000; a határ a felső sávé).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OutputBand {
    Under1K,
    To4K,
    To16K,
    Over16K,
}

impl OutputBand {
    pub(crate) const COUNT: usize = 4;

    pub(crate) fn from_chars(chars: usize) -> Self {
        match chars {
            0..1_000 => Self::Under1K,
            1_000..4_000 => Self::To4K,
            4_000..16_000 => Self::To16K,
            _ => Self::Over16K,
        }
    }

    pub(crate) fn index(self) -> usize {
        self as usize
    }

    /// A medián méret címkéje a rekesz-hisztogramból.
    pub(super) fn median(counts: &[u64; Self::COUNT]) -> Option<&'static str> {
        const LABELS: [&str; OutputBand::COUNT] = ["lt1k", "1-4k", "4-16k", "16kp"];
        median_index(counts).and_then(|i| LABELS.get(i).copied())
    }
}

/// A következő hívás által használt elem helye az előző kimenetben (`KB`): 1., 2–3., 4–10., azon túl.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RankBand {
    First,
    To3,
    To10,
    Over10,
}

impl RankBand {
    pub(crate) const COUNT: usize = 4;

    /// 0-tól számolt helyből.
    pub(crate) fn from_position(position: usize) -> Self {
        match position {
            0 => Self::First,
            1..=2 => Self::To3,
            3..=9 => Self::To10,
            _ => Self::Over10,
        }
    }

    pub(crate) fn index(self) -> usize {
        self as usize
    }

    /// A tipikus (medián) hely; ha egyetlen hívás sem használt elemet, `none`.
    pub(super) fn typical(counts: &[u64; Self::COUNT]) -> &'static str {
        const LABELS: [&str; RankBand::COUNT] = ["1", "2-3", "4-10", "10p"];
        median_index(counts)
            .and_then(|i| LABELS.get(i).copied())
            .unwrap_or("none")
    }
}

/// A medián munkamenet-hossz (`NB`) a lezárt munkamenetek sávjaiból (`Sessions::len`: 1, 2–5, 6–20, 21–50, 50+).
pub(super) fn session_band(len: &[u64; 5]) -> Option<&'static str> {
    const LABELS: [&str; 5] = ["1", "2-5", "6-20", "20p", "20p"];
    median_index(len).and_then(|i| LABELS.get(i).copied())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_band_edges() {
        for (n, label) in [
            (0, None),
            (1, Some("1-10")),
            (10, Some("1-10")),
            (11, Some("11-50")),
            (50, Some("11-50")),
            (51, Some("51-200")),
            (200, Some("51-200")),
            (201, Some("200p")),
        ] {
            assert_eq!(count_band(n), label, "{n}");
        }
        for (part, whole, label) in [
            (0, 10, "0"),
            (0, 0, "0"),
            (1, 1000, "lt5"),
            (49, 1000, "lt5"),
            (5, 100, "5-20"),
            (199, 1000, "5-20"),
            (20, 100, "20-50"),
            (499, 1000, "20-50"),
            (1, 2, "50p"),
            (3, 3, "50p"),
        ] {
            assert_eq!(rate_band(part, whole), label, "{part}/{whole}");
        }
        assert_eq!(median_index(&[0, 0]), None);
        assert_eq!(median_index(&[1, 1]), Some(0));
        assert_eq!(median_index(&[1, 2]), Some(1));
        for (i, label) in ["lt50ms", "50-200ms", "200ms-1s", "1-5s", "5sp"]
            .into_iter()
            .enumerate()
        {
            let mut counts = [0u64; 5];
            counts[i] = 1;
            assert_eq!(latency_band(&counts), Some(label));
        }
        assert_eq!(latency_band(&[0; 5]), None);
        for (chars, index, label) in [
            (0, 0, "lt1k"),
            (999, 0, "lt1k"),
            (1_000, 1, "1-4k"),
            (3_999, 1, "1-4k"),
            (4_000, 2, "4-16k"),
            (15_999, 2, "4-16k"),
            (16_000, 3, "16kp"),
        ] {
            assert_eq!(OutputBand::from_chars(chars).index(), index, "{chars}");
            let mut counts = [0u64; 4];
            counts[index] = 1;
            assert_eq!(OutputBand::median(&counts), Some(label), "{chars}");
        }
        assert_eq!(OutputBand::median(&[0; 4]), None);
        for (position, label) in [
            (0, "1"),
            (1, "2-3"),
            (2, "2-3"),
            (3, "4-10"),
            (9, "4-10"),
            (10, "10p"),
        ] {
            let mut counts = [0u64; 4];
            counts[RankBand::from_position(position).index()] = 1;
            assert_eq!(RankBand::typical(&counts), label, "{position}");
        }
        assert_eq!(RankBand::typical(&[0; 4]), "none");
        for (i, label) in ["1", "2-5", "6-20", "20p", "20p"].into_iter().enumerate() {
            let mut len = [0u64; 5];
            len[i] = 1;
            assert_eq!(session_band(&len), Some(label));
        }
        assert_eq!(session_band(&[0; 5]), None);
    }
    #[test]
    fn every_edge() {
        for (days, label) in [
            (None, "old"),
            (Some(-3), "0"),
            (Some(0), "0"),
            (Some(1), "1-7"),
            (Some(7), "1-7"),
            (Some(8), "8-30"),
            (Some(30), "8-30"),
            (Some(31), "31-90"),
            (Some(90), "31-90"),
            (Some(91), "90+"),
        ] {
            assert_eq!(AgeBand::from(days).label(), label, "{days:?}");
        }
        for (days, label) in [
            (0, "0"),
            (1, "1"),
            (2, "2-5"),
            (5, "2-5"),
            (6, "6-15"),
            (15, "6-15"),
            (16, "16-30"),
            (30, "16-30"),
        ] {
            assert_eq!(Days30Band::from(days).label(), label, "{days}");
        }
        for (calls, label) in [
            (0, "0"),
            (1, "1-10"),
            (10, "1-10"),
            (11, "11-50"),
            (50, "11-50"),
            (51, "51-200"),
            (200, "51-200"),
            (201, "200+"),
        ] {
            assert_eq!(CallsBand::from(calls).label(), label, "{calls}");
        }
    }
}
