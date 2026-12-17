//! Reading access points out of 802.11 management frames.
//!
//! The frames here are assembled rather than captured, because the thing under
//! test is a classification ladder — the interesting cases are the ones a bench
//! capture is least likely to contain. Real frames go in `beacon_vectors.txt`
//! and are exercised by
//! `beacon_parser_yields_usable_observation_when_processing_captured_beacons`.

use wartui_proto::beacon::{is_report, parse_mgmt, rcoi_text};
use wartui_proto::bus::{SIGHTING_RECORD_MAX, SSID_MAX, Security, SightingMsg};

/// One `tag, len, data` element.
fn ie(tag: u8, data: &[u8]) -> Vec<u8> {
    let mut out = vec![tag, u8::try_from(data.len()).expect("element fits")];
    out.extend_from_slice(data);
    out
}

/// An RSN element body: version 1, CCMP group cipher and pairwise suite, then
/// the given AKM suite types under the `00-0F-AC` OUI.
fn rsn(akms: &[u8]) -> Vec<u8> {
    suites(&[0x00, 0x0F, 0xAC], akms)
}

/// A WPA vendor element body, which is the same shape behind Microsoft's OUI.
fn wpa(akms: &[u8]) -> Vec<u8> {
    let mut out = vec![0x00, 0x50, 0xF2, 0x01];
    out.extend_from_slice(&suites(&[0x00, 0x50, 0xF2], akms));
    out
}

/// An RSN element body like [`rsn`]'s whose AKM suites are whole selectors, for a key
/// management defined under another OUI than `00-0F-AC`.
fn rsn_selectors(akms: &[[u8; 4]]) -> Vec<u8> {
    selectors(&[0x00, 0x0F, 0xAC], akms)
}

fn suites(oui: &[u8; 3], akms: &[u8]) -> Vec<u8> {
    let akms: Vec<[u8; 4]> = akms.iter().map(|&akm| [oui[0], oui[1], oui[2], akm]).collect();
    selectors(oui, &akms)
}

fn selectors(oui: &[u8; 3], akms: &[[u8; 4]]) -> Vec<u8> {
    let mut out = vec![0x01, 0x00];
    out.extend_from_slice(oui);
    out.push(4); // group cipher: CCMP
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(oui);
    out.push(4); // pairwise: CCMP
    out.extend_from_slice(&u16::try_from(akms.len()).expect("few AKMs").to_le_bytes());
    for akm in akms {
        out.extend_from_slice(akm);
    }
    out.extend_from_slice(&0u16.to_le_bytes()); // RSN capabilities
    out
}

const BSSID: [u8; 6] = [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF];

/// A management frame with the given subtype, capability bits and elements.
fn mgmt(subtype: u8, capability: u16, ies: &[u8]) -> Vec<u8> {
    let mut frame = vec![subtype << 4, 0x00, 0x00, 0x00];
    frame.extend_from_slice(&[0xFF; 6]); // addr1, destination
    frame.extend_from_slice(&BSSID); // addr2, source
    frame.extend_from_slice(&BSSID); // addr3, BSSID
    frame.extend_from_slice(&[0x00, 0x00]); // sequence control
    frame.extend_from_slice(&[0u8; 8]); // timestamp
    frame.extend_from_slice(&100u16.to_le_bytes()); // beacon interval
    frame.extend_from_slice(&capability.to_le_bytes());
    frame.extend_from_slice(ies);
    frame
}

/// A beacon with privacy set, since everything but `[OPEN]` has it.
fn beacon(ies: &[u8]) -> Vec<u8> {
    mgmt(8, 0x0011, ies)
}

fn security_of(ies: &[u8]) -> Security {
    parse_mgmt(&beacon(ies), -50, 6).expect("a beacon").security
}

#[test]
fn beacon_parser_classifies_network_as_open_when_no_privacy_or_ciphers_present() {
    let frame = mgmt(8, 0x0001, &ie(0, b"cafe"));
    let ap = parse_mgmt(&frame, -50, 6).expect("a beacon");
    assert_eq!(ap.security, Security::Open);
    assert_eq!(ap.ssid(), b"cafe");
    assert_eq!(ap.bssid, BSSID);
    assert_eq!(ap.rssi, -50);
}

#[test]
fn beacon_parser_classifies_network_as_wep_when_privacy_set_without_ciphers() {
    // Nothing else can explain an encrypted network that names no suite.
    assert_eq!(security_of(&ie(0, b"old")), Security::Wep);

    // Only an RSN or WPA element moves it off WEP, not any other element.
    let mut ies = ie(0, b"old");
    ies.extend_from_slice(&ie(3, &[6]));
    ies.extend_from_slice(&ie(61, &[6, 0, 0, 0, 0, 0]));
    assert_eq!(security_of(&ies), Security::Wep);
}

#[test]
fn beacon_parser_classifies_network_as_undefined_when_rsn_names_only_fils() {
    // FILS-SHA256 and FILS-SHA384 have no `AuthMode` token. The host sources give
    // `[UNDEFINED]` for such a mode, and an RSN element rules WEP out.
    assert_eq!(security_of(&ie(48, &rsn(&[14]))), Security::Undefined);
    assert_eq!(security_of(&ie(48, &rsn(&[14, 15]))), Security::Undefined);
}

#[test]
fn beacon_parser_classifies_network_as_undefined_when_rsn_names_only_dpp() {
    // DPP's AKM is the Wi-Fi Alliance's `50-6F-9A:2`, outside `00-0F-AC`, and has
    // no `AuthMode` token.
    let dpp = [0x50, 0x6F, 0x9A, 2];
    assert_eq!(security_of(&ie(48, &rsn_selectors(&[dpp]))), Security::Undefined);
}

#[test]
fn beacon_parser_classifies_network_as_undefined_when_rsn_names_unknown_suite() {
    // A suite the parser does not read says nothing about the network but that it
    // is not WEP.
    assert_eq!(security_of(&ie(48, &rsn(&[0xEE]))), Security::Undefined);
    let vendor = [0x02, 0x00, 0x00, 1];
    assert_eq!(security_of(&ie(48, &rsn_selectors(&[vendor]))), Security::Undefined);
}

#[test]
fn beacon_parser_classifies_network_as_undefined_when_wpa_names_no_known_akm() {
    // The WPA element rules WEP out as the RSN one does.
    assert_eq!(security_of(&ie(221, &wpa(&[0xEE]))), Security::Undefined);
}

#[test]
fn beacon_parser_maps_akm_suites_to_security_tokens_when_parsing_rsn_and_wpa() {
    // These strings reach the WiGLE `AuthMode` column unaltered, so the ladder
    // in `classify` is a contract, not an interpretation.
    assert_eq!(security_of(&ie(48, &rsn(&[2]))), Security::Wpa2Psk);
    assert_eq!(security_of(&ie(221, &wpa(&[2]))), Security::WpaPsk);
    assert_eq!(security_of(&ie(48, &rsn(&[8]))), Security::Wpa3Psk);
    assert_eq!(security_of(&ie(48, &rsn(&[9]))), Security::Wpa3Psk);
    assert_eq!(security_of(&ie(48, &rsn(&[2, 8]))), Security::Wpa2Wpa3Psk);
    assert_eq!(security_of(&ie(48, &rsn(&[1]))), Security::Wpa2Enterprise);
    assert_eq!(security_of(&ie(48, &rsn(&[5]))), Security::Wpa2Enterprise);
    assert_eq!(security_of(&ie(68, &[])), Security::WapiPsk);

    // The SHA-256 PSK variant is still `[WPA2_PSK]`.
    assert_eq!(security_of(&ie(48, &rsn(&[6]))), Security::Wpa2Psk);
}

#[test]
fn beacon_parser_classifies_network_as_wpa_wpa2_psk_when_both_rsn_and_wpa_present() {
    let mut ies = ie(0, b"mixed");
    ies.extend_from_slice(&ie(48, &rsn(&[2])));
    ies.extend_from_slice(&ie(221, &wpa(&[2])));
    assert_eq!(security_of(&ies), Security::WpaWpa2Psk);
}

#[test]
fn beacon_parser_classifies_network_as_wpa2_enterprise_when_wpa_specifies_enterprise() {
    // `WIFI_AUTH_ENTERPRISE` and `WIFI_AUTH_WPA2_ENTERPRISE` share the `[WPA2]`
    // token, and the token is what has to match.
    assert_eq!(security_of(&ie(221, &wpa(&[1]))), Security::Wpa2Enterprise);
}

#[test]
fn beacon_parser_prioritizes_rsn_psk_over_legacy_wpa_when_both_elements_present() {
    // The WPA element names 802.1X and the RSN element names PSK. The enterprise
    // rung is guarded with `!has_rsn`, so RSN decides and this is `[WPA2_PSK]`.
    // Without that guard it reads as `[WPA2]`, for an access point that will
    // negotiate PSK.
    let mut ies = ie(0, b"legacy");
    ies.extend_from_slice(&ie(48, &rsn(&[2])));
    ies.extend_from_slice(&ie(221, &wpa(&[1])));
    assert_eq!(security_of(&ies), Security::Wpa2Psk);
}

#[test]
fn beacon_parser_classifies_network_as_undefined_when_given_unmapped_akm_suite() {
    // The firmware's `switch` has no arm for `WIFI_AUTH_OWE`, so it falls to
    // `default`. Reproducing the gap is deliberate: the column is a contract
    // with an exporter, not a description of the network.
    assert_eq!(security_of(&ie(48, &rsn(&[18]))), Security::Undefined);
}

#[test]
fn beacon_parser_classifies_network_as_wpa2_enterprise_when_rsn_names_ft_8021x() {
    // AKM 3, FT over 802.1X.
    assert_eq!(security_of(&ie(48, &rsn(&[3]))), Security::Wpa2Enterprise);
}

#[test]
fn beacon_parser_classifies_network_as_wpa2_psk_when_rsn_names_ft_psk() {
    // AKM 4, FT over PSK.
    assert_eq!(security_of(&ie(48, &rsn(&[4]))), Security::Wpa2Psk);
}

#[test]
fn beacon_parser_classifies_network_as_wpa2_enterprise_when_rsn_names_suite_b() {
    // AKM 11, 802.1X Suite B.
    assert_eq!(security_of(&ie(48, &rsn(&[11]))), Security::Wpa2Enterprise);
}

#[test]
fn beacon_parser_classifies_network_as_wpa2_enterprise_when_rsn_names_suite_b_192() {
    // AKM 12, 802.1X Suite B 192-bit.
    assert_eq!(security_of(&ie(48, &rsn(&[12]))), Security::Wpa2Enterprise);
}

#[test]
fn beacon_parser_classifies_network_as_wpa2_enterprise_when_rsn_names_ft_8021x_sha384() {
    // AKM 13, FT over 802.1X with SHA-384.
    assert_eq!(security_of(&ie(48, &rsn(&[13]))), Security::Wpa2Enterprise);
}

#[test]
fn beacon_parser_classifies_network_as_wpa2_psk_when_rsn_names_ft_psk_sha384() {
    // AKM 19, FT over PSK with SHA-384.
    assert_eq!(security_of(&ie(48, &rsn(&[19]))), Security::Wpa2Psk);
}

#[test]
fn beacon_parser_classifies_network_as_wpa2_psk_when_rsn_names_psk_sha384() {
    // AKM 20, PSK with SHA-384.
    assert_eq!(security_of(&ie(48, &rsn(&[20]))), Security::Wpa2Psk);
}

#[test]
fn beacon_parser_classifies_network_as_wpa2_enterprise_when_rsn_names_ft_8021x_sha384_unrestricted()
{
    // AKM 22, FT over 802.1X with SHA-384, unrestricted.
    assert_eq!(security_of(&ie(48, &rsn(&[22]))), Security::Wpa2Enterprise);
}

#[test]
fn beacon_parser_classifies_network_as_wpa2_enterprise_when_rsn_names_8021x_sha384() {
    // AKM 23, 802.1X with SHA-384.
    assert_eq!(security_of(&ie(48, &rsn(&[23]))), Security::Wpa2Enterprise);
}

#[test]
fn beacon_parser_classifies_network_as_wpa3_psk_when_rsn_names_sae_ext_key() {
    // AKM 24, SAE with a group-dependent hash.
    assert_eq!(security_of(&ie(48, &rsn(&[24]))), Security::Wpa3Psk);
}

#[test]
fn beacon_parser_classifies_network_as_wpa3_psk_when_rsn_names_ft_sae_ext_key() {
    // AKM 25, FT over SAE with a group-dependent hash.
    assert_eq!(security_of(&ie(48, &rsn(&[25]))), Security::Wpa3Psk);
}

#[test]
fn beacon_parser_classifies_network_as_wpa2_wpa3_psk_when_rsn_names_sae_ext_key_beside_psk() {
    // SAE-EXT-KEY beside PSK is a transition network, as SAE beside PSK is.
    assert_eq!(security_of(&ie(48, &rsn(&[2, 24]))), Security::Wpa2Wpa3Psk);
}

#[test]
fn beacon_parser_classifies_network_as_wpa2_wpa3_psk_when_rsn_names_psk_sae_and_sae_ext_key() {
    // A Wi-Fi 7 transition access point names all three.
    assert_eq!(security_of(&ie(48, &rsn(&[2, 8, 24]))), Security::Wpa2Wpa3Psk);
}

#[test]
fn beacon_parser_classifies_network_as_wpa2_psk_when_rsn_names_ft_psk_beside_psk() {
    // FT-PSK adds no rung to plain PSK.
    assert_eq!(security_of(&ie(48, &rsn(&[2, 4]))), Security::Wpa2Psk);
}

#[test]
fn beacon_parser_classifies_network_as_wpa2_enterprise_when_rsn_names_ft_8021x_beside_psk() {
    // 802.1X outranks PSK, FT-802.1X as AKM 1 does.
    assert_eq!(security_of(&ie(48, &rsn(&[2, 3]))), Security::Wpa2Enterprise);
}

#[test]
fn beacon_parser_prioritizes_wapi_security_when_multiple_security_ies_present() {
    // It is tested first, before RSN is consulted.
    let mut ies = ie(48, &rsn(&[2]));
    ies.extend_from_slice(&ie(68, &[]));
    assert_eq!(security_of(&ies), Security::WapiPsk);
}

#[test]
fn beacon_parser_extracts_bssid_when_ssid_element_is_empty() {
    // Twelve of the access points in the Phase 0 capture had empty SSIDs, and
    // a wardrive that dropped them would be missing the interesting ones.
    let ap = parse_mgmt(&beacon(&ie(0, b"")), -70, 11).expect("a beacon");
    assert!(ap.ssid().is_empty());
    assert_eq!(ap.bssid, BSSID);
}

#[test]
fn beacon_parser_recognizes_hidden_network_when_ssid_contains_only_zero_bytes() {
    // The other way of cloaking: the element carries the name's real length
    // with every byte zeroed. This is the exact shape that reached a WiGLE
    // export as eight NULs in the SSID column.
    let ap = parse_mgmt(&beacon(&ie(0, &[0u8; 8])), -70, 11).expect("a beacon");
    assert!(ap.ssid().is_empty());
    assert_eq!(ap.bssid, BSSID);
}

#[test]
fn beacon_parser_strips_trailing_null_bytes_when_ssid_is_zero_padded() {
    let ap = parse_mgmt(&beacon(&ie(0, b"Home\0\0\0")), -70, 11).expect("a beacon");
    assert_eq!(ap.ssid(), b"Home");
}

#[test]
fn beacon_parser_preserves_interior_null_bytes_when_parsing_ssid() {
    // The guard against over-trimming. Nothing here knows what a NUL in the
    // middle of a name was meant to be, so nothing here decides.
    let ap = parse_mgmt(&beacon(&ie(0, b"a\0b")), -70, 11).expect("a beacon");
    assert_eq!(ap.ssid(), b"a\0b");
    // And a name ending in a byte that is not zero is untouched.
    let ap = parse_mgmt(&beacon(&ie(0, b"plain")), -70, 11).expect("a beacon");
    assert_eq!(ap.ssid(), b"plain");
}

#[test]
fn beacon_parser_recognizes_hidden_network_when_overlong_ssid_contains_only_zeros() {
    let ap = parse_mgmt(&beacon(&ie(0, &[0u8; 40])), -50, 6).expect("a beacon");
    assert!(ap.ssid().is_empty());
}

#[test]
fn beacon_parser_clamps_before_trimming_when_ssid_exceeds_legal_length() {
    // The input that separates clamping first from trimming first, and so the
    // reason the parser does them in that order: trimmed first this keeps
    // thirty-nine bytes, and the clamp then yields thirty-two zeros — a
    // network named after its own padding.
    let mut ssid = [0u8; 40];
    ssid[39] = b'X';
    let ap = parse_mgmt(&beacon(&ie(0, &ssid)), -50, 6).expect("a beacon");
    assert!(ap.ssid().is_empty(), "clamped to padding, and padding is a hidden network");
}

#[test]
fn beacon_parser_extracts_channel_from_ds_or_ht_elements_when_present() {
    // DS Parameter Set on 2.4 GHz.
    let mut ies = ie(0, b"n");
    ies.extend_from_slice(&ie(3, &[11]));
    assert_eq!(parse_mgmt(&beacon(&ies), -50, 6).expect("beacon").channel, 11);

    // 5 GHz beacons omit it, so the HT Operation element's primary channel is
    // what says where a dual-band access point actually is.
    let mut ies = ie(0, b"n");
    ies.extend_from_slice(&ie(61, &[149, 0, 0, 0, 0]));
    assert_eq!(parse_mgmt(&beacon(&ies), -50, 153).expect("beacon").channel, 149);

    // With neither, the channel we were parked on is the honest answer.
    assert_eq!(parse_mgmt(&beacon(&ie(0, b"n")), -50, 44).expect("beacon").channel, 44);
}

#[test]
fn beacon_parser_keeps_ht_channel_when_ds_parameter_set_trails_it() {
    // A trailing tag 3, such as the frame check sequence read as an element, does
    // not override the channel named before it. Both channels are plausible, so
    // only arrival order decides.
    let mut ies = ie(61, &[149, 0, 0, 0, 0]);
    ies.extend_from_slice(&ie(3, &[153]));
    assert_eq!(parse_mgmt(&beacon(&ies), -50, 149).expect("beacon").channel, 149);
}

#[test]
fn beacon_parser_keeps_ds_channel_when_ht_operation_trails_it() {
    let mut ies = ie(3, &[6]);
    ies.extend_from_slice(&ie(61, &[1, 0, 0, 0, 0]));
    assert_eq!(parse_mgmt(&beacon(&ies), -50, 6).expect("beacon").channel, 6);
}

#[test]
fn beacon_parser_falls_back_to_ds_channel_when_earlier_ht_channel_is_implausible() {
    let mut ies = ie(61, &[41, 0, 0, 0, 0]);
    ies.extend_from_slice(&ie(3, &[36]));
    assert_eq!(parse_mgmt(&beacon(&ies), -50, 36).expect("beacon").channel, 36);
}

#[test]
fn beacon_parser_uses_parked_channel_when_parked_channel_is_off_the_table() {
    // With no center to measure from, no element channel is plausible.
    let frame = beacon(&ie(3, &[6]));
    assert_eq!(parse_mgmt(&frame, -50, 0).expect("beacon").channel, 0);
}

#[test]
fn beacon_parser_uses_parked_channel_when_ds_channel_is_off_the_ladder() {
    // Some outdoor gear announces numbers no regulator assigns.
    let frame = beacon(&ie(3, &[33]));
    assert_eq!(parse_mgmt(&frame, -50, 9).expect("beacon").channel, 9);
}

#[test]
fn beacon_parser_uses_parked_channel_when_ds_channel_is_zero() {
    let frame = beacon(&ie(3, &[0]));
    assert_eq!(parse_mgmt(&frame, -50, 2).expect("beacon").channel, 2);
}

#[test]
fn beacon_parser_uses_parked_channel_when_ht_channel_is_in_other_band() {
    // A radio parked on 2.4 GHz cannot hear a 5 GHz transmission.
    let frame = beacon(&ie(61, &[36, 0, 0, 0, 0]));
    assert_eq!(parse_mgmt(&frame, -50, 6).expect("beacon").channel, 6);
}

#[test]
fn beacon_parser_uses_parked_channel_when_ds_channel_is_in_other_band() {
    let frame = beacon(&ie(3, &[6]));
    assert_eq!(parse_mgmt(&frame, -50, 149).expect("beacon").channel, 149);
}

/// The channel parsed from a beacon whose only channel element is `tag` naming `named`,
/// heard while parked on `parked`.
fn channel_named(tag: u8, named: u8, parked: u8) -> u8 {
    let body = if tag == 61 { vec![named, 0, 0, 0, 0] } else { vec![named] };
    parse_mgmt(&beacon(&ie(tag, &body)), -50, parked).expect("beacon").channel
}

#[test]
fn beacon_parser_uses_parked_channel_when_ht_channel_is_beyond_widest_5ghz_bss() {
    // 149 is 345 MHz from 36, past any 160 MHz BSS.
    assert_eq!(channel_named(61, 149, 36), 36);
    // 100 is 180 MHz from 64: the limit is 160 MHz, not the UNII band.
    assert_eq!(channel_named(61, 100, 64), 64);
}

#[test]
fn beacon_parser_keeps_ht_channel_when_within_widest_5ghz_bss() {
    // 52 is 80 MHz from 36, and 64 is 140 MHz: both inside one 160 MHz block.
    assert_eq!(channel_named(61, 52, 36), 52);
    assert_eq!(channel_named(61, 64, 36), 64);
}

#[test]
fn beacon_parser_uses_parked_channel_when_ht_channel_is_off_the_table_but_near() {
    // 68 is 160 MHz from 36, but no scan table channel.
    assert_eq!(channel_named(61, 68, 36), 36);
}

#[test]
fn beacon_parser_keeps_ds_channel_when_parked_anywhere_in_2_4ghz_band() {
    // A strong access point is heard across the whole 2.4 GHz band, so distance rules
    // out no 2.4 GHz table channel. Drives show 1 and 11, 50 MHz apart, each heard from
    // the other.
    assert_eq!(channel_named(3, 11, 1), 11);
    assert_eq!(channel_named(3, 1, 11), 1);
    assert_eq!(channel_named(3, 10, 1), 10);
    assert_eq!(channel_named(3, 9, 1), 9);
    // 14 sits off the 5 MHz ladder at 2484, the far end of the band.
    assert_eq!(channel_named(3, 14, 6), 14);
    assert_eq!(channel_named(3, 14, 13), 14);
}

#[test]
fn beacon_parser_falls_back_to_ht_channel_when_ds_channel_is_implausible() {
    // An implausible DS channel must not hide a plausible HT one. Parked on 3, so 1 can
    // only come from the HT element, not from the fallback.
    let mut ies = ie(3, &[40]);
    ies.extend_from_slice(&ie(61, &[1, 0, 0, 0, 0]));
    assert_eq!(parse_mgmt(&beacon(&ies), -50, 3).expect("beacon").channel, 1);
}

#[test]
fn beacon_parser_uses_parked_channel_when_ht_channel_is_off_the_ladder() {
    let frame = beacon(&ie(61, &[41, 0, 0, 0, 0]));
    assert_eq!(parse_mgmt(&frame, -50, 44).expect("beacon").channel, 44);
}

#[test]
fn beacon_parser_accepts_probe_responses_and_rejects_other_frames_when_parsing_mgmt() {
    assert!(parse_mgmt(&mgmt(5, 0x0001, &ie(0, b"n")), -50, 6).is_some(), "probe response");
    assert!(parse_mgmt(&mgmt(4, 0x0001, &ie(0, b"n")), -50, 6).is_none(), "probe request");
    assert!(parse_mgmt(&mgmt(13, 0x0001, &[]), -50, 6).is_none(), "action frame");

    // Type 2 is data, which arrives constantly and carries none of this.
    let mut data = mgmt(8, 0x0001, &ie(0, b"n"));
    data[0] = 0b0000_1000;
    assert!(parse_mgmt(&data, -50, 6).is_none(), "data frame");
}

#[test]
fn beacon_parser_rejects_frame_when_length_is_insufficient_for_fixed_fields() {
    let frame = beacon(&ie(0, b"n"));
    for len in 0..36 {
        assert!(parse_mgmt(&frame[..len], -50, 6).is_none(), "{len} bytes is not a beacon");
    }
    assert!(parse_mgmt(&frame[..36], -50, 6).is_some(), "36 bytes is header plus fixed fields");
}

#[test]
fn beacon_parser_preserves_bssid_when_element_list_is_truncated() {
    // A frame that was received well enough to have a BSSID is worth reporting
    // even if its tail was clipped.
    let mut ies = ie(0, b"cafe");
    ies.extend_from_slice(&ie(48, &rsn(&[2])));
    let full = beacon(&ies);
    for cut in 36..full.len() {
        let ap = parse_mgmt(&full[..cut], -50, 6).expect("still a beacon");
        assert_eq!(ap.bssid, BSSID);
    }
}

#[test]
fn beacon_parser_handles_corrupt_suite_count_without_overrunning_when_parsing_rsn() {
    // Claiming 4000 pairwise suites inside a 20-byte element is either a bug or
    // an attack; either way it must not read past the frame.
    let mut body = vec![0x01, 0x00, 0x00, 0x0F, 0xAC, 4];
    body.extend_from_slice(&4000u16.to_le_bytes());
    let ap = parse_mgmt(&beacon(&ie(48, &body)), -50, 6).expect("still a beacon");
    // An RSN element arrived, though no AKM was readable, so the network is not WEP.
    assert_eq!(ap.security, Security::Undefined);
}

#[test]
fn beacon_parser_truncates_ssid_to_max_length_when_element_is_overlong() {
    let long = [b'x'; 60];
    let ap = parse_mgmt(&beacon(&ie(0, &long)), -50, 6).expect("a beacon");
    assert_eq!(ap.ssid().len(), SSID_MAX);
}

/// The OpenRoaming triple, the widest roaming consortium element anybody real
/// beacons: three five-byte identifiers behind a count byte and a
/// nibble-packed lengths byte.
const OPEN_ROAMING: [u8; 17] = [
    0x02, 0x55, //
    0x5A, 0x03, 0xBA, 0x00, 0x00, //
    0xBA, 0xA2, 0xD0, 0x00, 0x00, //
    0xBA, 0xA2, 0xD0, 0x20, 0x00,
];

#[test]
fn beacon_parser_extracts_roaming_consortium_verbatim_when_passpoint_ie_present() {
    // Kept raw — count and lengths bytes included — so reading it differently
    // later costs a re-export, never a reflash.
    let ap = parse_mgmt(&beacon(&ie(111, &OPEN_ROAMING)), -50, 6).expect("a beacon");
    assert_eq!(ap.rcoi(), &OPEN_ROAMING);

    let mut buf = [0u8; SIGHTING_RECORD_MAX];
    let len = ap.as_msg().encode_record_into(&mut buf).expect("fits");
    assert_eq!(SightingMsg::decode_record(&buf[..len]).expect("valid").0.ext, &OPEN_ROAMING);
}

#[test]
fn beacon_parser_drops_roaming_consortium_when_element_exceeds_wire_capacity() {
    // Truncating would invent an identifier nobody beaconed.
    let ap = parse_mgmt(&beacon(&ie(111, &[0u8; 18])), -50, 6).expect("a beacon");
    assert!(ap.rcoi().is_empty());
}

#[test]
fn beacon_parser_preserves_first_roaming_consortium_when_duplicate_elements_occur() {
    // The same rule the channel elements follow: a stray trailing element must
    // not rewrite what the access point actually said.
    let first = [0x01, 0x03, 0x5A, 0x03, 0xBA];
    let second = [0x01, 0x03, 0xBA, 0xA2, 0xD0];
    let mut ies = ie(111, &first);
    ies.extend_from_slice(&ie(111, &second));
    let ap = parse_mgmt(&beacon(&ies), -50, 6).expect("a beacon");
    assert_eq!(ap.rcoi(), &first);
}

#[test]
fn rcoi_text_formats_roaming_consortium_ids_when_rendering_wigle_strings() {
    // Three-byte identifiers get six hex digits and five-byte ones ten, which
    // are the two forms Hotspot 2.0 actually uses; the third identifier is
    // whatever of the body is left.
    assert_eq!(rcoi_text(&OPEN_ROAMING).to_string(), "5A03BA0000 BAA2D00000 BAA2D02000");

    // Lengths nibble 0x03: a three-byte first identifier, no second, and the
    // rest the third.
    let body = [0x01, 0x03, 0x5A, 0x03, 0xBA, 0x11, 0x22, 0x33];
    assert_eq!(rcoi_text(&body).to_string(), "5A03BA 112233");

    // A body whose claimed lengths do not fit is nobody's, and renders as
    // nothing rather than in part.
    let claims_more_than_it_carries = [0x01, 0x55, 0x5A, 0x03];
    assert_eq!(rcoi_text(&claims_more_than_it_carries).to_string(), "");
    assert_eq!(rcoi_text(&[]).to_string(), "");
}

#[test]
fn sighting_msg_survives_wire_round_trip_when_parsed_from_beacon() {
    // The point of the whole module: what the radio heard has to survive being
    // broadcast and read back by the host. The SSID here has a comma in it,
    // which the format this replaced could not carry — the sender rewrote it
    // as an underscore and the real name was gone.
    let mut ies = ie(0, b"My,Net");
    ies.extend_from_slice(&ie(3, &[11]));
    ies.extend_from_slice(&ie(48, &rsn(&[2])));
    let ap = parse_mgmt(&beacon(&ies), -42, 11).expect("a beacon");

    let mut buf = [0u8; SIGHTING_RECORD_MAX];
    let len = ap.as_msg().encode_record_into(&mut buf).expect("the frame fits");

    let (back, _) = SightingMsg::decode_record(&buf[..len]).expect("valid frame");
    assert_eq!(back.bssid, ap.bssid);
    assert_eq!(back.ssid, b"My,Net");
    assert_eq!(back.security, ap.security);
    assert_eq!(back.security.token(), Some("[WPA2_PSK]"));
    assert_eq!(back.channel, ap.channel);
    assert_eq!(back.rssi, ap.rssi);
}

/// Real frames, appended by `tools/beacons/extract.py`.
const CAPTURED: &str = include_str!("../beacon_vectors.txt");

/// Each frame in [`CAPTURED`], by name.
fn captured() -> impl Iterator<Item = (&'static str, Vec<u8>)> {
    CAPTURED.lines().filter(|l| !l.trim().is_empty() && !l.starts_with('#')).map(|line| {
        let mut parts = line.split_whitespace();
        let name = parts.next().expect("name");
        let len: usize = parts.next().expect("length").parse().expect("numeric length");
        let hex = parts.next().expect("hex");
        let frame: Vec<u8> = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("hex byte"))
            .collect();
        assert_eq!(frame.len(), len, "{name}: declared length disagrees with payload");
        (name, frame)
    })
}

#[test]
fn beacon_parser_yields_usable_observation_when_processing_captured_beacons() {
    // The question the assembled frames above cannot answer: whether the ladder
    // agrees with the air, rather than with a reading of the firmware. These
    // came off a real street through `tools/beacons/extract.py`, which scrubs
    // the addresses and names on the way past — a capture of the air around you
    // is a geolocation fingerprint, and none of that is what is under test. The
    // elements the parser reads are untouched.
    let mut checked = 0;
    let mut tokens = std::collections::BTreeSet::new();
    let mut hidden = 0;
    for (name, frame) in captured() {
        let ap = parse_mgmt(&frame, -50, 6).unwrap_or_else(|| panic!("{name}: not a beacon"));
        assert_ne!(ap.bssid, [0; 6], "{name}: an access point with no BSSID");
        assert!(ap.channel > 0, "{name}: no channel, and no fallback either");
        assert!(ap.ssid().len() <= SSID_MAX, "{name}: SSID longer than the standard allows");

        // The payload has to survive the wire, which is the only reason any of
        // this is parsed at all.
        let mut buf = [0u8; SIGHTING_RECORD_MAX];
        let written = ap
            .as_msg()
            .encode_record_into(&mut buf)
            .unwrap_or_else(|| panic!("{name}: record did not fit SIGHTING_RECORD_MAX"));
        let (back, _) =
            SightingMsg::decode_record(&buf[..written]).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(back.ssid, ap.ssid(), "{name}: SSID did not survive the wire");

        tokens.insert(ap.security.to_string());
        hidden += usize::from(ap.ssid().is_empty());
        checked += 1;
    }

    // Floors rather than exact figures, so a re-capture somewhere else still
    // passes. What they catch is a fixture that has quietly stopped being worth
    // having: emptied by a bad merge, or replaced by ninety copies of one
    // access point on one vendor's firmware.
    assert!(checked >= 20, "only {checked} captured beacons; the fixture is too thin to mean much");
    assert!(tokens.len() >= 3, "one street's worth of security modes should not be {tokens:?}");
    assert!(hidden > 0, "no hidden networks: the empty-SSID path is going untested");
}

#[test]
fn beacon_vectors_end_at_last_element_when_walked() {
    // Promiscuous mode hands the node a frame without its frame check sequence, so the
    // fixture must not carry one either: four trailing bytes would read as a stray element.
    for (name, frame) in captured() {
        let mut ies = &frame[HDR_AND_FIXED_LEN..];
        while let [_, len, rest @ ..] = ies {
            let len = usize::from(*len);
            assert!(len <= rest.len(), "{name}: an element runs past the frame's end");
            ies = &rest[len..];
        }
        assert!(ies.is_empty(), "{name}: {} bytes after the last element", ies.len());
    }
}

/// The 24-byte MAC header and the 12 bytes of fixed fields before the elements.
const HDR_AND_FIXED_LEN: usize = 36;

/// A locally administered BSSID.
const LOCAL_BSSID: [u8; 6] = [0x02, 0x00, 0x00, 0x00, 0x00, 0x01];

/// A beacon from [`LOCAL_BSSID`] whose last element, the OpenRoaming roaming consortium, ends
/// where the frame does, as promiscuous mode delivers it.
fn beacon_ending_in_rcoi() -> Vec<u8> {
    let mut ies = ie(0, b"ap");
    ies.extend_from_slice(&ie(3, &[6]));
    ies.extend_from_slice(&ie(111, &OPEN_ROAMING));
    let mut frame = beacon(&ies);
    frame[10..16].copy_from_slice(&LOCAL_BSSID);
    frame[16..22].copy_from_slice(&LOCAL_BSSID);
    frame
}

#[test]
fn beacon_parser_rejects_frame_when_frame_is_empty() {
    // A failed reception reaches the node's callback with no bytes.
    assert!(!is_report(&[]));
    assert!(parse_mgmt(&[], -50, 6).is_none());
}

#[test]
fn beacon_parser_keeps_last_element_when_frame_has_no_fcs() {
    let ap = parse_mgmt(&beacon_ending_in_rcoi(), -50, 6).expect("a beacon");
    assert_eq!(ap.bssid, LOCAL_BSSID);
    assert_eq!(ap.rcoi(), &OPEN_ROAMING);
}

#[test]
fn beacon_parser_loses_last_element_when_frame_is_cut_by_four() {
    // What stripping a frame check sequence the frame does not carry costs.
    let frame = beacon_ending_in_rcoi();
    let ap = parse_mgmt(&frame[..frame.len() - 4], -50, 6).expect("a beacon");
    assert_eq!(ap.bssid, LOCAL_BSSID);
    assert!(ap.rcoi().is_empty());
}
