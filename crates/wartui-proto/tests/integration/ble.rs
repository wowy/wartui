//! The Bluetooth host link's GATT identity, the phones' rest and the C6's notify buffer.

use wartui_proto::ble::{
    ByteRing, DOWN_UUID, ID_UUID, NAME_PREFIX, PAIRING_UUID, REST_FIRST_MS, REST_MAX_MS, Rest,
    SERVICE_UUID, UP_UUID, advertised_octets, link_address,
};

#[test]
fn ble_uuids_stay_pinned_when_built() {
    // The C6 firmware and every host read these; a change strands whichever was not rebuilt.
    assert_eq!(SERVICE_UUID, 0xf241_0001_d870_4eb6_a5a0_ed64_5732_a877);
    assert_eq!(UP_UUID, 0xf241_0002_d870_4eb6_a5a0_ed64_5732_a877);
    assert_eq!(DOWN_UUID, 0xf241_0003_d870_4eb6_a5a0_ed64_5732_a877);
    assert_eq!(NAME_PREFIX, "wartui ");
    assert_eq!(ID_UUID, 0x5754);
    assert_eq!(PAIRING_UUID, 0x5750);
}

#[test]
fn advertised_octets_reads_id_when_it_holds_two_bytes() {
    assert_eq!(advertised_octets(Some(&[0x44, 0xC0])), Some([0x44, 0xC0]));
}

#[test]
fn advertised_octets_finds_none_when_id_is_absent_or_another_length() {
    assert_eq!(advertised_octets(None), None);
    assert_eq!(advertised_octets(Some(&[])), None);
    assert_eq!(advertised_octets(Some(&[0x44])), None);
    assert_eq!(advertised_octets(Some(&[0x44, 0xC0, 0x01])), None);
}

#[test]
fn link_address_sets_static_random_bits_when_built_from_mac() {
    // The top two bits of the first octet mark a static random address.
    assert_eq!(
        link_address(&[0x02, 0x00, 0x5E, 0x10, 0x44, 0xC0]),
        [0xC2, 0x00, 0x5E, 0x10, 0x44, 0xC0]
    );
    // It ends in the bridge's own octets whatever the first octet holds.
    assert_eq!(link_address(&[0xDA, 1, 2, 3, 0x96, 0xC4]), [0xDA, 1, 2, 3, 0x96, 0xC4]);
}

#[test]
fn rest_doubles_up_to_its_cap_when_silent_kicks_repeat() {
    let mut rest = Rest::new();
    let lengths: Vec<u64> = (0..6).map(|_| rest.begin(0)).collect();
    assert_eq!(lengths, [5_000, 10_000, 20_000, 30_000, 30_000, 30_000]);
    // Far past the cap, the shift never overflows.
    for _ in 0..300 {
        assert_eq!(rest.begin(0), REST_MAX_MS);
    }
}

#[test]
fn rest_runs_until_its_end_when_begun() {
    let mut rest = Rest::new();
    assert_eq!(rest.until(1_000), None);
    assert_eq!(rest.begin(1_000), REST_FIRST_MS);
    assert_eq!(rest.until(1_000), Some(6_000));
    assert_eq!(rest.until(5_999), Some(6_000));
    assert_eq!(rest.until(6_000), None);
}

#[test]
fn rest_starts_over_when_cleared() {
    let mut rest = Rest::new();
    rest.begin(0);
    rest.begin(0);
    rest.clear();
    assert_eq!(rest.until(1), None);
    assert_eq!(rest.begin(0), REST_FIRST_MS);
}

#[test]
fn rest_starts_over_when_silent_run_has_ended() {
    let mut rest = Rest::new();
    assert_eq!(rest.begin(0), 5_000);
    // Dropped again 6 s after that rest's end: still the run.
    assert_eq!(rest.begin(11_000), 10_000);
    // That rest ends at 21 s; exactly REST_MAX_MS past it is still the run.
    assert_eq!(rest.begin(21_000 + REST_MAX_MS), 20_000);
    // That one ends at 71 s; later than REST_MAX_MS past it starts over.
    assert_eq!(rest.begin(71_000 + REST_MAX_MS + 1), REST_FIRST_MS);
}

#[test]
fn byte_ring_returns_bytes_in_order_when_they_wrap() {
    let mut ring = ByteRing::<8>::new();
    assert_eq!(ring.push(&[1, 2, 3, 4, 5, 6]), 6);
    let mut out = [0u8; 4];
    assert_eq!(ring.take(&mut out), 4);
    assert_eq!(out, [1, 2, 3, 4]);
    // Starts at index 6, so this wraps.
    assert_eq!(ring.push(&[7, 8, 9, 10, 11]), 5);
    assert_eq!(ring.len(), 7);
    let mut out = [0u8; 10];
    assert_eq!(ring.take(&mut out), 7);
    assert_eq!(out[..7], [5, 6, 7, 8, 9, 10, 11]);
    assert!(ring.is_empty());
}

#[test]
fn byte_ring_takes_what_fits_when_full() {
    let mut ring = ByteRing::<4>::new();
    assert_eq!(ring.push(&[1, 2, 3, 4, 5, 6]), 4);
    assert_eq!(ring.push(&[7]), 0);
    ring.clear();
    assert!(ring.is_empty());
    assert_eq!(ring.push(&[8]), 1);
    let mut out = [0u8; 2];
    assert_eq!(ring.take(&mut out), 1);
    assert_eq!(out[0], 8);
}

#[test]
fn byte_ring_stops_after_delimiter_when_taking_through() {
    let mut ring = ByteRing::<16>::new();
    ring.push(b"caps\nstop\n");
    let mut out = [0u8; 16];
    assert_eq!(ring.take_through(&mut out, b'\n'), 5);
    assert_eq!(&out[..5], b"caps\n");
    assert_eq!(ring.take_through(&mut out, b'\n'), 5);
    assert_eq!(&out[..5], b"stop\n");
    assert!(ring.is_empty());
    // Nothing held: nothing taken.
    assert_eq!(ring.take_through(&mut out, b'\n'), 0);
}

#[test]
fn byte_ring_fills_out_when_no_delimiter_is_held() {
    let mut ring = ByteRing::<16>::new();
    ring.push(b"abcdefgh");
    let mut out = [0u8; 3];
    assert_eq!(ring.take_through(&mut out, b'\n'), 3);
    assert_eq!(&out, b"abc");
    // Fewer held than `out` holds: all of it.
    let mut out = [0u8; 8];
    assert_eq!(ring.take_through(&mut out, b'\n'), 5);
    assert_eq!(&out[..5], b"defgh");
    // A delimiter past `out`'s length is not reached.
    ring.push(b"wxyz\n");
    let mut out = [0u8; 2];
    assert_eq!(ring.take_through(&mut out, b'\n'), 2);
    assert_eq!(ring.len(), 3);
}

#[test]
fn byte_ring_finds_delimiter_when_bytes_wrap() {
    let mut ring = ByteRing::<8>::new();
    ring.push(b"123456");
    let mut out = [0u8; 8];
    assert_eq!(ring.take(&mut out[..5]), 5);
    // Starts at index 5: the `\n` lands at index 1 after wrapping.
    assert_eq!(ring.push(b"6ab\nc"), 5);
    assert_eq!(ring.take_through(&mut out, b'\n'), 5);
    assert_eq!(&out[..5], b"66ab\n");
    assert_eq!(ring.take_through(&mut out, b'\n'), 1);
    assert_eq!(out[0], b'c');
}
