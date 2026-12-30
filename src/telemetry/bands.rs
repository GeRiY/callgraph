//! Minta: Value Object. A pingbe kerülő sávok: pontos szám soha nem megy el, csak a sáv címkéje.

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

#[cfg(test)]
mod tests {
    use super::*;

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
