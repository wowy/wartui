//! A host receiver's configuration: what is written, in what order, and at what rate.

use wartui_core::nmea::{pair050, pair062, pmtk220, pmtk314};
use wartui_core::receiver::{ReceiverLink, host_config, rate_for};
use wartui_core::ubx::{
    RATE_HZ, Sentence, cfg_msg, cfg_rate, valset_host_rate, valset_host_usb, valset_rate,
};

const LINKS: [ReceiverLink; 2] = [ReceiverLink::OwnUsb, ReceiverLink::Serial];

/// The rates of a legacy `CFG-MSG` frame's six targets: I2C, UART1, UART2, USB, SPI, reserved.
fn cfg_msg_targets(frame: &[u8]) -> &[u8] {
    // Sync, class, id and length, then the NMEA class and the message id.
    &frame[8..14]
}

#[test]
fn receiver_orders_sentence_set_before_rate_when_sky_is_on() {
    // In each dialect the set comes first and the rate last, and the USB set, which carries no
    // rate, goes before the frame that does.
    let expected = vec![
        valset_host_usb(5, true, false),
        valset_host_rate(5, true, true),
        cfg_msg(Sentence::Gga, 1, 0),
        cfg_msg(Sentence::Rmc, 1, 0),
        cfg_msg(Sentence::Gsa, 5, 0),
        cfg_msg(Sentence::Gsv, 5, 0),
        cfg_msg(Sentence::Gll, 0, 0),
        cfg_msg(Sentence::Vtg, 0, 0),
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
    assert_eq!(host_config(5, true, 38_400, ReceiverLink::Serial), expected);
}

#[test]
fn receiver_sets_usb_sentences_and_turns_uart1_off_when_read_on_own_usb() {
    // 9600 baud with the sky would cap a serial line at 1 Hz; a u-blox's own USB has no line.
    let frames = host_config(5, true, 9_600, ReceiverLink::OwnUsb);
    assert_eq!(frames[0], valset_host_usb(5, true, true));
    assert_eq!(frames[1], valset_host_rate(5, true, false));
    let legacy: Vec<&[u8]> = frames[2..8].iter().map(|frame| cfg_msg_targets(frame)).collect();
    let expected: [[u8; 6]; 6] = [
        [0, 0, 0, 1, 0, 0],
        [0, 0, 0, 1, 0, 0],
        [0, 0, 0, 5, 0, 0],
        [0, 0, 0, 5, 0, 0],
        [0, 0, 0, 0, 0, 0],
        [0, 0, 0, 0, 0, 0],
    ];
    assert_eq!(legacy, expected.iter().map(<[u8; 6]>::as_slice).collect::<Vec<_>>());
    assert!(frames.contains(&cfg_rate(5)));
    assert!(frames.contains(&pmtk220(5)));
    assert!(frames.contains(&pair050(5)));
    assert_eq!(ReceiverLink::OwnUsb.rate(5, true, 9_600), 5);
}

#[test]
fn receiver_sets_uart1_sentences_and_turns_usb_off_when_read_over_serial() {
    // Capped to 1 Hz by the line, whose sky goes every solution.
    let frames = host_config(5, true, 9_600, ReceiverLink::Serial);
    assert_eq!(frames[0], valset_host_usb(1, true, false));
    assert_eq!(frames[1], valset_host_rate(1, true, true));
    let legacy: Vec<&[u8]> = frames[2..8].iter().map(|frame| cfg_msg_targets(frame)).collect();
    let expected: [[u8; 6]; 6] = [
        [0, 1, 0, 0, 0, 0],
        [0, 1, 0, 0, 0, 0],
        [0, 1, 0, 0, 0, 0],
        [0, 1, 0, 0, 0, 0],
        [0, 0, 0, 0, 0, 0],
        [0, 0, 0, 0, 0, 0],
    ];
    assert_eq!(legacy, expected.iter().map(<[u8; 6]>::as_slice).collect::<Vec<_>>());
    assert!(frames.contains(&cfg_rate(1)));
    assert_eq!(ReceiverLink::Serial.rate(5, true, 9_600), 1);
}

#[test]
fn receiver_turns_gsa_and_gsv_off_when_sky_is_off() {
    let frames = host_config(3, false, 115_200, ReceiverLink::Serial);
    assert!(frames.contains(&cfg_msg(Sentence::Gsa, 0, 0)));
    assert!(frames.contains(&cfg_msg(Sentence::Gsv, 0, 0)));
    assert!(frames.contains(&valset_host_rate(3, false, true)));
    assert!(frames.contains(&pmtk314(3, false)));
    assert!(frames.contains(&pair062(Sentence::Gsa, 0)));
    assert!(frames.contains(&pair062(Sentence::Gsv, 0)));
    assert!(!frames.contains(&cfg_msg(Sentence::Gsa, 3, 0)));
    assert!(!frames.contains(&pair062(Sentence::Gsa, 3)));
    assert!(!frames.contains(&pair062(Sentence::Gsv, 3)));
}

#[test]
fn receiver_clamps_rate_when_out_of_range() {
    for link in LINKS {
        for sky in [false, true] {
            assert_eq!(host_config(0, sky, 38_400, link), host_config(1, sky, 38_400, link));
            assert_eq!(host_config(9, sky, 38_400, link), host_config(5, sky, 38_400, link));
        }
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
        assert_eq!(ReceiverLink::Serial.rate(5, true, baud), sky, "{baud} baud over serial");
    }
    // A rate the line carries goes as asked.
    assert_eq!(rate_for(1, 4_800, false), 1);
    assert_eq!(rate_for(3, 115_200, true), 3);
}

#[test]
fn receiver_skips_line_cap_when_read_on_own_usb() {
    for baud in [4_800, 9_600, 38_400, 115_200] {
        for sky in [false, true] {
            assert_eq!(ReceiverLink::OwnUsb.rate(5, sky, baud), 5, "{baud} baud, sky {sky}");
            assert_eq!(ReceiverLink::OwnUsb.rate(9, sky, baud), 5, "clamped");
        }
    }
}

#[test]
fn receiver_writes_capped_rate_when_line_cannot_carry_it() {
    let serial = ReceiverLink::Serial;
    assert_eq!(host_config(5, false, 4_800, serial), host_config(2, false, 38_400, serial));
    assert_eq!(host_config(5, true, 9_600, serial), host_config(1, true, 38_400, serial));
    assert_eq!(host_config(5, true, 19_200, serial), host_config(3, true, 38_400, serial));
}

#[test]
fn receiver_never_turns_uart1_output_off_when_configuring_a_host_receiver() {
    // `valset_rate`'s CFG-UART1OUTPROT-UBX and -NMEA keys, little-endian. UART1 is the port a
    // puck's serial chip reads.
    let uart1_protocol_keys = [[0x01, 0x00, 0x74, 0x10], [0x02, 0x00, 0x74, 0x10]];
    for link in LINKS {
        for rate in RATE_HZ {
            for sky in [false, true] {
                for frame in host_config(rate, sky, 9_600, link) {
                    assert_ne!(frame, valset_rate(rate, sky));
                    for key in uart1_protocol_keys {
                        assert!(!frame.windows(4).any(|w| w == key), "{frame:02X?}");
                    }
                }
            }
        }
    }
}
