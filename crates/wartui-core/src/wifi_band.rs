//! The Wi-Fi band a frequency lies in.
//!
//! The export's band counts and the engine's band estimates read a band one way, so the two
//! agree. Both read it from the frequency, never a channel number alone, since a 6 GHz channel
//! number is also a 2.4 or 5 GHz one (`.claude/rules/sources.md`).

/// A Wi-Fi band, as [`crate::export::Bands`] and the engine's band estimates count it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WifiBand {
    Ghz2_4,
    Ghz5,
    Ghz6,
}

/// The band `freq_mhz` lies in, or `None` with no frequency or one outside the three bands. The
/// ranges are wide enough to hold every channel a regulator allows in each, and leave the gap
/// between 5 and 6 GHz to neither.
pub(crate) fn wifi_band(freq_mhz: Option<i64>) -> Option<WifiBand> {
    match freq_mhz? {
        2400..=2500 => Some(WifiBand::Ghz2_4),
        4900..=5900 => Some(WifiBand::Ghz5),
        5925..=7125 => Some(WifiBand::Ghz6),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{WifiBand, wifi_band};

    #[test]
    fn wifi_band_reads_band_from_frequency_when_in_a_known_range() {
        assert_eq!(wifi_band(Some(2412)), Some(WifiBand::Ghz2_4));
        assert_eq!(wifi_band(Some(2484)), Some(WifiBand::Ghz2_4));
        assert_eq!(wifi_band(Some(5180)), Some(WifiBand::Ghz5));
        assert_eq!(wifi_band(Some(5885)), Some(WifiBand::Ghz5));
        // 6 GHz channel 2, below channel 1, and the band's last channel.
        assert_eq!(wifi_band(Some(5935)), Some(WifiBand::Ghz6));
        assert_eq!(wifi_band(Some(6135)), Some(WifiBand::Ghz6));
        assert_eq!(wifi_band(Some(7115)), Some(WifiBand::Ghz6));
        // Each range's edges, and the frequencies just outside them.
        assert_eq!(wifi_band(Some(2400)), Some(WifiBand::Ghz2_4));
        assert_eq!(wifi_band(Some(2500)), Some(WifiBand::Ghz2_4));
        assert_eq!(wifi_band(Some(4900)), Some(WifiBand::Ghz5));
        assert_eq!(wifi_band(Some(5900)), Some(WifiBand::Ghz5));
        assert_eq!(wifi_band(Some(5925)), Some(WifiBand::Ghz6));
        assert_eq!(wifi_band(Some(7125)), Some(WifiBand::Ghz6));
        assert_eq!(wifi_band(Some(2399)), None);
        assert_eq!(wifi_band(Some(4899)), None);
        assert_eq!(wifi_band(Some(7126)), None);
        // No frequency, and ones in no band: the gap between 5 and 6 GHz among them.
        assert_eq!(wifi_band(None), None);
        assert_eq!(wifi_band(Some(0)), None);
        assert_eq!(wifi_band(Some(5901)), None);
        assert_eq!(wifi_band(Some(5910)), None);
        assert_eq!(wifi_band(Some(60_480)), None);
    }
}
