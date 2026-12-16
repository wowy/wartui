//! A host receiver's configuration: what is written, in what order, and at what rate.

use wartui_core::nmea::{pair050, pair062, pmtk220, pmtk314};
use wartui_core::receiver::{host_config, rate_for};
use wartui_core::ubx::{
    RATE_HZ, Sentence, cfg_msg, cfg_rate, valset_host_rate, valset_host_usb, valset_rate,
};

#[test]
fn receiver_orders_sentence_set_before_rate_when_sky_is_on() {
    // In each dialect the set comes first and the rate last, and the USB set, which carries no
    // rate, goes before the frame that does.
    let expected = vec![
        valset_host_usb(5, true),
        valset_host_rate(5, true),
        cfg_msg(Sentence::Gga, 1),
        cfg_msg(Sentence::Rmc, 1),
        cfg_msg(Sentence::Gsa, 5),
        cfg_msg(Sentence::Gsv, 5),
        cfg_msg(Sentence::Gll, 0),
        cfg_msg(Sentence::Vtg, 0),
        cfg_rate(5),
        pmtk314(5, true),
        pmtk220(5),
        pair062(Sentence::Gga, 1),
        pair062(Sentence::Rmc, 1),
        pair062(Sentence::Gsa, 5),
        pair062(Sentence::Gsv, 5),
        pair062(Sentence::Gll, 0),
        pair062(Sentence::Vtg, 0),
        pair050(5),
    ];
    assert_eq!(host_config(5, true, 38_400), expected);
}

#[test]
fn receiver_turns_gsa_and_gsv_off_when_sky_is_off() {
    let frames = host_config(3, false, 115_200);
    assert!(frames.contains(&cfg_msg(Sentence::Gsa, 0)));
    assert!(frames.contains(&cfg_msg(Sentence::Gsv, 0)));
    assert!(frames.contains(&valset_host_rate(3, false)));
    assert!(frames.contains(&pmtk314(3, false)));
    assert!(frames.contains(&pair062(Sentence::Gsa, 0)));
    assert!(frames.contains(&pair062(Sentence::Gsv, 0)));
    assert!(!frames.contains(&cfg_msg(Sentence::Gsa, 3)));
    assert!(!frames.contains(&pair062(Sentence::Gsa, 3)));
    assert!(!frames.contains(&pair062(Sentence::Gsv, 3)));
}

#[test]
fn receiver_clamps_rate_when_out_of_range() {
    for sky in [false, true] {
        assert_eq!(host_config(0, sky, 38_400), host_config(1, sky, 38_400));
        assert_eq!(host_config(9, sky, 38_400), host_config(5, sky, 38_400));
    }
}

#[test]
fn receiver_caps_rate_when_line_cannot_carry_it() {
    // (baud, without the sky, with it), for 5 Hz asked: the highest rate whose sentences fill at
    // most 80% of the line, and never below 1 Hz.
    let rows = [
        (4_800, 2, 1),
        (9_600, 5, 1),
        (19_200, 5, 3),
        (38_400, 5, 5),
        (57_600, 5, 5),
        (115_200, 5, 5),
    ];
    for (baud, bare, sky) in rows {
        assert_eq!(rate_for(5, baud, false), bare, "{baud} baud without the sky");
        assert_eq!(rate_for(5, baud, true), sky, "{baud} baud with the sky");
    }
    // A rate the line carries goes as asked.
    assert_eq!(rate_for(1, 4_800, false), 1);
    assert_eq!(rate_for(3, 115_200, true), 3);
}

#[test]
fn receiver_writes_capped_rate_when_line_cannot_carry_it() {
    assert_eq!(host_config(5, false, 4_800), host_config(2, false, 38_400));
    assert_eq!(host_config(5, true, 9_600), host_config(1, true, 38_400));
    assert_eq!(host_config(5, true, 19_200), host_config(3, true, 38_400));
}

#[test]
fn receiver_never_turns_uart1_output_off_when_configuring_a_host_receiver() {
    // `valset_rate`'s CFG-UART1OUTPROT-UBX and -NMEA keys, little-endian. UART1 is the port a
    // puck's serial chip reads.
    let uart1_protocol_keys = [[0x01, 0x00, 0x74, 0x10], [0x02, 0x00, 0x74, 0x10]];
    for rate in RATE_HZ {
        for sky in [false, true] {
            for frame in host_config(rate, sky, 9_600) {
                assert_ne!(frame, valset_rate(rate, sky));
                for key in uart1_protocol_keys {
                    assert!(!frame.windows(4).any(|w| w == key), "{frame:02X?}");
                }
            }
        }
    }
}
