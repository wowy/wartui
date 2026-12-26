//! A cell tower's identity: its technology, network, area and cell ID.
//!
//! [`CellId::new`] is the one rule for a full identity, so every adapter drops the same cells. A
//! phone often knows a neighboring cell by its physical ID alone, which is reused and names no
//! tower. A placeholder for "not known" names none either, and stored as a tower it would put
//! sightings from unrelated places under one identity. These are refused:
//!
//! - **An area of 0, or of its field's maximum less one**: FFFE, or FFFFFE for a 5G TAC. 3GPP TS
//!   23.003 (§ 4.1, § 19.4.2.3, § 28.6) reserves both for a phone with no valid area.
//! - **An area of all ones.** The standard does not reserve it, but it is what a field with nothing
//!   in it reads.
//! - **A cell ID of 0 or of all ones.** The standard reserves neither. A real cell with one is
//!   missed, at most two in an area, which costs less than a placeholder taken for a tower.
//! - **Anything past its field's width**, which is where Android's "not known", the largest `int`
//!   or `long`, falls.
//!
//! **The digits keep their length.** A leading zero is part of an MNC, so `01` and `001` are two
//! networks and neither is a number.
//!
//! **Nothing here prints an identity.** With a time, a cell says where the operator was, so no log
//! line at any level holds a network code, an area, a cell ID or an operator's name. The `Debug` of
//! [`CellId`] and [`OperatorName`] leaves them out, and every type that holds one derives its own
//! from these. Only the store and the export read them, through the accessors.

use std::fmt;

/// The cellular technology a cell was heard on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CellTech {
    /// 2G.
    Gsm,
    /// 3G.
    Wcdma,
    /// 4G.
    Lte,
    /// 5G.
    Nr,
}

impl CellTech {
    /// The `cell_observation.tech` token.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Gsm => "gsm",
            Self::Wcdma => "wcdma",
            Self::Lte => "lte",
            Self::Nr => "nr",
        }
    }

    /// The technology a `cell_observation.tech` token names, or `None` for a token this build does
    /// not write.
    #[must_use]
    pub fn parse(token: &str) -> Option<Self> {
        [Self::Gsm, Self::Wcdma, Self::Lte, Self::Nr]
            .into_iter()
            .find(|tech| tech.as_str() == token)
    }

    /// The largest area code and cell ID that name one: below the field's top two values for an
    /// area and its top one for a cell, which the module docs say are placeholders.
    const fn limits(self) -> (i64, i64) {
        let (area_bits, cell_bits) = match self {
            Self::Gsm => (16, 16),
            Self::Wcdma | Self::Lte => (16, 28),
            Self::Nr => (24, 36),
        };
        ((1 << area_bits) - 3, (1 << cell_bits) - 2)
    }
}

/// A cell's whole identity. One exists only when every part is known ([`Self::new`]).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct CellId {
    tech: CellTech,
    /// ASCII digits.
    mcc: [u8; 3],
    /// ASCII digits, the first [`Self::mnc_len`] of them. The rest is 0.
    mnc: [u8; 3],
    mnc_len: u8,
    area: i64,
    cell: i64,
}

impl CellId {
    /// The cell `cell` of area `area` on the network `mcc` and `mnc`, or `None` when that is no
    /// full identity: an MCC that is not three digits, an MNC that is not two or three, or an area
    /// or cell ID that is negative, wider than `tech`'s field or a placeholder for one not known.
    ///
    /// `area` is the LAC on GSM and WCDMA and the TAC on LTE and NR.
    #[must_use]
    pub fn new(tech: CellTech, mcc: &str, mnc: &str, area: i64, cell: i64) -> Option<Self> {
        let digits = |text: &str| text.bytes().all(|b| b.is_ascii_digit());
        let (max_area, max_cell) = tech.limits();
        if !digits(mcc)
            || !digits(mnc)
            || !(1..=max_area).contains(&area)
            || !(1..=max_cell).contains(&cell)
        {
            return None;
        }
        let mcc = mcc.as_bytes().try_into().ok()?;
        let (mnc, mnc_len) = match *mnc.as_bytes() {
            [a, b] => ([a, b, 0], 2),
            [a, b, c] => ([a, b, c], 3),
            _ => return None,
        };
        Some(Self { tech, mcc, mnc, mnc_len, area, cell })
    }

    /// Its technology.
    #[must_use]
    pub const fn tech(&self) -> CellTech {
        self.tech
    }

    /// Its mobile country code, three digits.
    #[must_use]
    pub fn mcc(&self) -> &str {
        // Checked as ASCII digits when it was made.
        std::str::from_utf8(&self.mcc).unwrap_or_default()
    }

    /// Its mobile network code, two or three digits, leading zeros kept.
    #[must_use]
    pub fn mnc(&self) -> &str {
        std::str::from_utf8(&self.mnc[..usize::from(self.mnc_len)]).unwrap_or_default()
    }

    /// Its area code: the LAC or the TAC.
    #[must_use]
    pub const fn area(&self) -> i64 {
        self.area
    }

    /// Its cell ID within the network.
    #[must_use]
    pub const fn cell(&self) -> i64 {
        self.cell
    }
}

/// The technology alone, so no log can hold the identity.
impl fmt::Debug for CellId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CellId").field("tech", &self.tech).finish_non_exhaustive()
    }
}

/// The name of the operator whose network a cell is on.
#[derive(Clone, PartialEq, Eq)]
pub struct OperatorName(String);

impl OperatorName {
    /// `name`, or `None` when it is blank: empty, or nothing but spaces and control characters.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Option<Self> {
        let name = name.into();
        let blank = name.chars().all(|c| c.is_whitespace() || c.is_control());
        (!blank).then_some(Self(name))
    }

    /// The name, as the platform gave it.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// That there is a name, never the name.
impl fmt::Debug for OperatorName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("OperatorName").finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TECHS: [CellTech; 4] = [CellTech::Gsm, CellTech::Wcdma, CellTech::Lte, CellTech::Nr];

    #[test]
    fn cell_id_keeps_every_part_when_identity_is_full() {
        let id = CellId::new(CellTech::Nr, "001", "01", 0xFF_FFFD, 0xF_FFFF_FFFE).expect("full");
        assert_eq!((id.tech(), id.mcc(), id.mnc()), (CellTech::Nr, "001", "01"));
        assert_eq!((id.area(), id.cell()), (0xFF_FFFD, 0xF_FFFF_FFFE));
    }

    #[test]
    fn cell_id_differs_when_mnc_has_a_leading_zero_more() {
        let of = |mnc| CellId::new(CellTech::Lte, "001", mnc, 1_234, 56_789).expect("full");
        assert_eq!(of("001").mnc(), "001");
        assert_ne!(of("01"), of("001"));
    }

    #[test]
    fn cell_id_refuses_network_code_when_not_its_digits() {
        for (mcc, mnc) in [
            ("", "01"),
            ("01", "01"),
            ("0001", "01"),
            ("0a1", "01"),
            ("+01", "01"),
            ("001", ""),
            ("001", "1"),
            ("001", "0001"),
            ("001", "0x"),
            // Digits, and not ASCII ones.
            ("001", "\u{0661}"),
        ] {
            assert_eq!(CellId::new(CellTech::Lte, mcc, mnc, 1_234, 56_789), None, "{mcc} {mnc}");
        }
    }

    #[test]
    fn cell_id_refuses_area_and_cell_when_zero_or_past_the_width() {
        for (tech, area_bits, cell_bits) in [
            (CellTech::Gsm, 16, 16),
            (CellTech::Wcdma, 16, 28),
            (CellTech::Lte, 16, 28),
            (CellTech::Nr, 24, 36),
        ] {
            let of = |area, cell| CellId::new(tech, "001", "01", area, cell);
            let (past_area, past_cell) = (1 << area_bits, 1 << cell_bits);
            let largest = of(past_area - 3, past_cell - 2);
            assert!(of(1, 1).is_some() && largest.is_some(), "{tech:?}");
            for (area, cell) in [(0, 1), (1, 0), (-1, 1), (1, -1), (past_area, 1), (1, past_cell)] {
                assert_eq!(of(area, cell), None, "{tech:?} {area} {cell}");
            }
            // What Android gives for an area and a cell ID it does not know.
            assert_eq!(of(i64::from(i32::MAX), 1), None, "{tech:?}");
            // An NR cell ID is a `long` there, whose "not known" is the largest one.
            assert_eq!(of(1, i64::from(i32::MAX)).is_none(), tech != CellTech::Nr, "{tech:?}");
            assert_eq!(of(1, i64::MAX), None, "{tech:?}");
        }
    }

    #[test]
    fn cell_id_refuses_area_and_cell_when_a_placeholder() {
        for (tech, reserved_area, ones_area, ones_cell) in [
            (CellTech::Gsm, 0xFFFE, 0xFFFF, 0xFFFF),
            (CellTech::Wcdma, 0xFFFE, 0xFFFF, 0xFFF_FFFF),
            (CellTech::Lte, 0xFFFE, 0xFFFF, 0xFFF_FFFF),
            (CellTech::Nr, 0xFF_FFFE, 0xFF_FFFF, 0xF_FFFF_FFFF),
        ] {
            let of = |area, cell| CellId::new(tech, "001", "01", area, cell);
            assert_eq!(of(reserved_area, 1), None, "{tech:?}");
            assert_eq!(of(ones_area, 1), None, "{tech:?}");
            assert_eq!(of(1, ones_cell), None, "{tech:?}");
        }
    }

    #[test]
    fn cell_id_keeps_nr_area_when_a_placeholder_in_16_bits() {
        // An NR TAC is 24 bits wide, so these are ordinary ones.
        for area in [0xFFFE, 0xFFFF] {
            assert!(CellId::new(CellTech::Nr, "001", "01", area, 1).is_some(), "{area}");
        }
    }

    #[test]
    fn cell_tech_parses_every_token_when_written() {
        for tech in TECHS {
            assert_eq!(CellTech::parse(tech.as_str()), Some(tech));
        }
        assert_eq!(CellTech::parse("cdma"), None);
    }

    #[test]
    fn operator_name_is_none_when_blank() {
        for blank in ["", "  ", "\0\0", "\t\n"] {
            assert_eq!(OperatorName::new(blank), None, "{blank:?}");
        }
        assert_eq!(OperatorName::new("Test Net").expect("a name").as_str(), "Test Net");
    }
}
