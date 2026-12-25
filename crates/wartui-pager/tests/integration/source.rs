//! The Pager's Wi-Fi source, in either mode: recon read into sightings, `pineapd`'s bits read as the node's tokens,
//! the request against a local socket, and the rules against a fake daemon, a fake `iw` and a
//! sysfs in a temp directory, stepped on a clock the test invents.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{self, BufRead as _, BufReader, Write as _};
use std::os::unix::net::UnixListener;
use std::rc::Rc;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use wartui_app::settings::PagerWifiMode;
use wartui_core::source::{Sighting, SightingFeed, SourceState};
use wartui_pager::shell::Shell;
use wartui_pager::source::recon::{Bands, Page, Recon};
use wartui_pager::source::security::security;
use wartui_pager::source::window::{FORGET_AFTER_S, MAX_PAGES};
use wartui_pager::source::{
    ANSWER_CAP, Answer, Api, CHECK_EVERY, Daemon, INTERFACES, PagerWifi, Poller, REPORT_EVERY,
    lists_6ghz, recon_path,
};
use wartui_proto::bus::Security;

/// The daemon's clock at the first page, in Unix seconds.
const T: i64 = 1_797_524_648;

/// Synthetic BSSIDs.
const AP1: &str = "02:00:5E:10:44:C0";
const AP2: &str = "02:00:5E:10:44:C1";
const AP3: &str = "02:00:5E:10:44:C2";
const AP4: &str = "02:00:5E:10:44:C3";
const AP1_MAC: [u8; 6] = [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC0];

/// WPA3-SAE with CCMP-128, as `pineapd` gave it.
const SAE: u64 = 0x200_0040_0110;

/// One SSID an access point beaconed, `ssid_hex` as given, with no channel.
fn beacon_hex(ssid_hex: &str, freq: u32, time: i64) -> Value {
    json!({
        "ssid": "",
        "ssid_hex": ssid_hex,
        "freq": freq,
        "signal": -47,
        "count": 28,
        "time": time,
        "encryption": SAE,
        "encryption_str": "WPA3",
    })
}

/// One SSID an access point beaconed, with `pineapd`'s security bits `encryption`.
fn beacon_bits(ssid: &str, freq: u32, time: i64, encryption: u64) -> Value {
    let mut beacon = beacon(ssid, freq, time);
    beacon["encryption"] = json!(encryption);
    beacon
}

/// One SSID an access point beaconed.
fn beacon(ssid: &str, freq: u32, time: i64) -> Value {
    let hex: String = ssid.bytes().map(|b| format!("{b:02x}")).collect();
    beacon_hex(&hex, freq, time)
}

/// An access point last heard at `time`.
fn device(mac: &str, time: i64, beacons: Vec<Value>) -> Value {
    json!({
        "mac": mac,
        "type": "ap",
        "ssid": "",
        "time": time,
        "signal": -50,
        "freq": 6135,
        "channel": 37,
        "hash": "ab12",
        "vendor": "",
        "packets": 99,
        "clients": [],
        "beacons": beacons,
    })
}

/// A page of recon as JSON.
fn page_json(page: u32, pages: u32, time: i64, devices: Vec<Value>) -> Value {
    json!({ "page": page, "pagesize": 64, "pages": pages, "total": 104, "time": time,
            "devices": devices })
}

/// A page of recon.
fn page(page: u32, pages: u32, time: i64, devices: Vec<Value>) -> Page {
    serde_json::from_value(page_json(page, pages, time, devices)).expect("a page")
}

/// The BSSID, SSID and frequency of each sighting.
fn heard(sightings: &[Sighting]) -> Vec<([u8; 6], Vec<u8>, u16)> {
    sightings
        .iter()
        .map(|sighting| match sighting {
            Sighting::Wifi { bssid, ssid, freq_mhz, .. } => (*bssid, ssid.clone(), *freq_mhz),
            Sighting::Bluetooth { .. } => panic!("a Wi-Fi sighting"),
        })
        .collect()
}

#[test]
fn recon_takes_only_6_ghz_beacons_when_page_mixes_bands() {
    let mut recon = Recon::new(Bands::SixGhz);
    let taken = recon.take(&page(
        0,
        1,
        T,
        vec![
            device(AP1, T, vec![beacon("net6", 6135, T), beacon("net5", 5180, T)]),
            device(AP2, T, vec![beacon("net2", 2437, T)]),
        ],
    ));
    assert_eq!(heard(&taken), [(AP1_MAC, b"net6".to_vec(), 6135)]);
    let Sighting::Wifi { heard_at_ms, security, channel, rssi, rcoi, .. } = &taken[0] else {
        panic!("a Wi-Fi sighting")
    };
    assert_eq!(*heard_at_ms, T * 1000, "the stamp's floor");
    assert_eq!(*security, Security::Wpa3Psk);
    assert_eq!(*channel, 37);
    assert_eq!(*rssi, -47, "the beacon's signal");
    assert_eq!(*rcoi, None);
}

#[test]
fn recon_pushes_entry_once_when_its_time_has_not_moved() {
    let mut recon = Recon::new(Bands::SixGhz);
    let first = page(0, 1, T, vec![device(AP1, T, vec![beacon("net6", 6135, T)])]);
    assert_eq!(recon.take(&first).len(), 1);
    let unmoved = page(0, 1, T + 1, vec![device(AP1, T, vec![beacon("net6", 6135, T)])]);
    assert!(recon.take(&unmoved).is_empty());
    let moved = page(0, 1, T + 2, vec![device(AP1, T + 2, vec![beacon("net6", 6135, T + 2)])]);
    assert_eq!(recon.take(&moved).len(), 1);
}

#[test]
fn recon_skips_entries_older_than_watermark_when_first_page_arrives() {
    let mut recon = Recon::new(Bands::SixGhz);
    let taken = recon.take(&page(
        0,
        1,
        T,
        vec![
            device(AP1, T - 2, vec![beacon("net6", 6135, T - 2)]),
            device(AP2, T - 3, vec![beacon("old6", 6135, T - 3)]),
        ],
    ));
    assert_eq!(recon.watermark(), Some(T - 2));
    assert_eq!(heard(&taken), [(AP1_MAC, b"net6".to_vec(), 6135)]);
}

#[test]
fn recon_asks_next_page_when_last_device_is_newer_than_watermark() {
    let mut recon = Recon::new(Bands::SixGhz);
    recon.begin();
    let first = page(0, 3, T, vec![device(AP1, T, vec![]), device(AP2, T - 2, vec![])]);
    recon.take(&first);
    assert!(recon.next_page(&first));
}

#[test]
fn recon_stops_paging_when_last_device_is_older_than_watermark() {
    let mut recon = Recon::new(Bands::SixGhz);
    recon.begin();
    let first = page(0, 3, T, vec![device(AP1, T, vec![]), device(AP2, T - 3, vec![])]);
    recon.take(&first);
    assert!(!recon.next_page(&first));
    // Nor past the last page, however new it is.
    let mut recon = Recon::new(Bands::SixGhz);
    let last = page(2, 3, T, vec![device(AP1, T, vec![])]);
    recon.take(&last);
    assert!(!recon.next_page(&last));
}

#[test]
fn recon_stops_paging_when_max_pages_read() {
    let mut recon = Recon::new(Bands::SixGhz);
    recon.begin();
    let pages = u32::try_from(MAX_PAGES).expect("a few") + 2;
    let mut asked = 0;
    for number in 0..pages {
        let fresh = page(number, pages, T, vec![device(AP1, T, vec![])]);
        recon.take(&fresh);
        asked += 1;
        if !recon.next_page(&fresh) {
            break;
        }
    }
    assert_eq!(asked, MAX_PAGES);
    // The next poll starts its count again.
    recon.begin();
    let fresh = page(0, pages, T, vec![device(AP1, T, vec![])]);
    recon.take(&fresh);
    assert!(recon.next_page(&fresh));
}

#[test]
fn recon_stops_paging_at_poll_before_when_recon_holds_more_than_a_page_since_the_run_began() {
    // Recon lists every band, so 64 access points heard since the run began fill page 0 long
    // after the first minute. A poll reads on only past what the poll before read.
    let mut recon = Recon::new(Bands::SixGhz);
    recon.begin();
    recon.take(&page(0, 1, T, vec![]));
    recon.begin();
    recon.take(&page(0, 1, T + 30, vec![]));
    recon.begin();
    let full = page(0, 4, T + 31, vec![device(AP1, T + 31, vec![]), device(AP2, T + 10, vec![])]);
    recon.take(&full);
    assert!(!recon.next_page(&full), "T + 10 is older than the poll before's T + 28");
    let newer = page(0, 4, T + 31, vec![device(AP1, T + 31, vec![]), device(AP2, T + 29, vec![])]);
    recon.take(&newer);
    assert!(recon.next_page(&newer));
}

#[test]
fn recon_reads_hidden_ssid_as_empty_when_ssid_hex_is_empty_or_nul_filled() {
    let mut recon = Recon::new(Bands::SixGhz);
    let taken = recon.take(&page(
        0,
        1,
        T,
        vec![
            device(AP1, T, vec![beacon_hex("", 6135, T)]),
            device(AP2, T, vec![beacon_hex("00000000", 6155, T)]),
        ],
    ));
    let ssids: Vec<_> = heard(&taken).into_iter().map(|(_, ssid, _)| ssid).collect();
    assert_eq!(ssids, [Vec::<u8>::new(), Vec::new()]);
}

#[test]
fn recon_skips_entry_when_mac_or_ssid_hex_is_malformed() {
    let mut recon = Recon::new(Bands::SixGhz);
    let taken = recon.take(&page(
        0,
        1,
        T,
        vec![
            device("02:00:5E:10:44", T, vec![beacon("short", 6135, T)]),
            device(AP1, T, vec![beacon_hex("6e6", 6135, T), beacon_hex("zz", 6135, T)]),
            device(AP2, T, vec![beacon("net6", 6135, T)]),
        ],
    ));
    assert_eq!(heard(&taken).len(), 1);
}

#[test]
fn recon_forgets_entries_when_older_than_30_s() {
    let mut recon = Recon::new(Bands::SixGhz);
    recon.take(&page(0, 1, T, vec![device(AP1, T, vec![beacon("net6", 6135, T)])]));
    assert_eq!(recon.remembered(), 1);
    recon.take(&page(0, 1, T + FORGET_AFTER_S, vec![]));
    assert_eq!(recon.remembered(), 1, "30 s behind is kept");
    recon.take(&page(0, 1, T + FORGET_AFTER_S + 1, vec![]));
    assert_eq!(recon.remembered(), 0);
}

#[test]
fn recon_pushes_nothing_again_when_unmoved_entry_is_forgotten() {
    // Recon lists a network long after it was last heard, and an idle page 0 still shows it.
    let mut recon = Recon::new(Bands::SixGhz);
    let heard = |now| page(0, 1, now, vec![device(AP1, T, vec![beacon("net6", 6135, T)])]);
    assert_eq!(recon.take(&heard(T)).len(), 1);
    for later in 1..=2 * FORGET_AFTER_S {
        assert!(recon.take(&heard(T + later)).is_empty(), "pushed again {later} s later");
    }
    assert_eq!(recon.remembered(), 0);
}

/// How far the Pager's clock steps back in a time sync, in seconds.
const STEP: i64 = 600;

#[test]
fn recon_pushes_an_entry_when_it_is_heard_after_the_clock_stepped_back() {
    let mut recon = Recon::new(Bands::SixGhz);
    let old = || device(AP1, T, vec![beacon("net6", 6135, T)]);
    recon.begin();
    recon.take(&page(0, 1, T, vec![old()]));
    // What the old clock stamped sorts first, so the entry just heard is on the page after. Either
    // clock could have stamped it on the poll that finds the step, which pushes nothing. The poll
    // after reads on past the old stamps too.
    for (now, pushed) in [(T - STEP, vec![]), (T - STEP + 1, vec![b"new6".to_vec()])] {
        recon.begin();
        let first = page(0, 2, now, vec![old()]);
        assert!(recon.take(&first).is_empty(), "{now}");
        assert!(recon.next_page(&first), "{now}");
        let second = page(1, 2, now, vec![device(AP2, now, vec![beacon("new6", 6135, now)])]);
        let ssids: Vec<_> = heard(&recon.take(&second)).into_iter().map(|(_, s, _)| s).collect();
        assert_eq!(ssids, pushed, "{now}");
    }
}

#[test]
fn recon_skips_an_entry_when_its_stamp_is_from_before_the_clock_stepped_back() {
    let mut recon = Recon::new(Bands::SixGhz);
    let mut take = |stamp, now| {
        recon.begin();
        let entry = device(AP1, stamp, vec![beacon("net6", 6135, stamp)]);
        recon.take(&page(0, 1, now, vec![entry])).len()
    };
    assert_eq!(take(T, T), 1);
    for later in 0..3 {
        assert_eq!(take(T, T - STEP + later), 0, "{later}");
    }
    // The new stamp is lower than the one noted, which does not hold it back.
    assert_eq!(take(T - STEP + 3, T - STEP + 3), 1, "heard again on the new clock");
    assert_eq!(take(T - STEP + 3, T - STEP + 4), 0, "not heard since");
}

#[test]
fn recon_pushes_an_entry_once_a_stamp_when_its_twin_keeps_an_old_stamp() {
    // One BSSID and SSID can have two entries. The one the old clock stamped is noted without
    // displacing the stamp the other was pushed with, whichever the page lists first.
    for old_first in [true, false] {
        let mut recon = Recon::new(Bands::SixGhz);
        recon.take(&page(0, 1, T, vec![device(AP1, T, vec![beacon("net6", 6135, T)])]));
        let mut take = |stamp, now| {
            let mut twins = vec![beacon("net6", 6135, T), beacon("net6", 5955, stamp)];
            if !old_first {
                twins.reverse();
            }
            recon.begin();
            recon.take(&page(0, 1, now, vec![device(AP1, T, twins)])).len()
        };
        assert_eq!(take(T - STEP, T - STEP), 0, "old first: {old_first}, the step is found");
        assert_eq!(take(T - STEP + 1, T - STEP + 1), 1, "old first: {old_first}");
        assert_eq!(take(T - STEP + 1, T - STEP + 1), 0, "old first: {old_first}");
        assert_eq!(take(T - STEP + 2, T - STEP + 2), 1, "old first: {old_first}");
    }
}

#[test]
fn recon_pushes_an_entry_once_when_the_clock_catches_up_with_its_old_stamp() {
    let mut recon = Recon::new(Bands::SixGhz);
    let mut pushed = Vec::new();
    for now in std::iter::once(T).chain(T - STEP..=T + FORGET_AFTER_S + 1) {
        recon.begin();
        // Listed all along, and never heard again.
        let entry = device(AP1, T, vec![beacon("net6", 6135, T)]);
        let taken = recon.take(&page(0, 1, now, vec![entry]));
        pushed.extend(taken.iter().map(|_| now - T));
    }
    assert_eq!(pushed, [0]);
    assert_eq!(recon.remembered(), 0);
}

#[test]
fn recon_pushes_nothing_again_when_the_clock_steps_back_two_seconds_or_less() {
    for step in 1..=2 {
        let mut recon = Recon::new(Bands::SixGhz);
        let mut take = |now| {
            // One BSSID and SSID can have two entries.
            let twins = vec![beacon("net6", 6135, T), beacon("net6", 5955, T - 1)];
            recon.begin();
            recon.take(&page(0, 1, now, vec![device(AP1, T, twins)])).len()
        };
        assert_eq!(take(T), 1);
        for now in T - step..=T + 1 {
            assert_eq!(take(now), 0, "{step}: {now}");
        }
    }
}

#[test]
fn recon_pushes_no_old_twin_when_the_clock_catches_up_with_its_stamp() {
    // One BSSID and SSID with three entries: two the old clock stamped, each in its own second, and
    // one heard all along.
    let mut recon = Recon::new(Bands::SixGhz);
    let mut pushed = Vec::new();
    for now in std::iter::once(T).chain(T - STEP..=T + FORGET_AFTER_S + 1) {
        let twins =
            vec![beacon("net6", 6135, T), beacon("net6", 6155, T - 1), beacon("net6", 5955, now)];
        recon.begin();
        let taken = recon.take(&page(0, 1, now, vec![device(AP1, now, twins)]));
        pushed.extend(heard(&taken).into_iter().map(|(_, _, freq)| freq));
    }
    // The first page lists the first twin first, at the same stamp as the third.
    let old: Vec<_> = pushed.iter().filter(|&&freq| freq != 5955).collect();
    assert_eq!(old, [&6135], "none again");
    // The third at each poll after the one that found the step, but for the two seconds whose
    // stamps the old clock also gave.
    let polls = usize::try_from(STEP + FORGET_AFTER_S + 1).expect("a few");
    assert_eq!(pushed.len() - old.len(), polls - 2);
}

#[test]
fn recon_pushes_an_entry_at_once_when_it_is_stamped_a_second_ahead_with_no_step() {
    // The daemon read its time, a second began, and it read its list.
    let mut recon = Recon::new(Bands::SixGhz);
    let mut take = |stamp, now| {
        recon.begin();
        let entry = device(AP1, stamp, vec![beacon("net6", 6135, stamp)]);
        recon.take(&page(0, 1, now, vec![entry])).len()
    };
    assert_eq!(take(T - 10, T), 0, "before the run");
    assert_eq!(take(T + 2, T + 1), 1);
    assert_eq!(take(T + 2, T + 2), 0, "not heard since");
    // Nor is it the old clock's after a step.
    let new = T - STEP;
    assert_eq!(take(T + 2, new), 0);
    assert_eq!(take(new + 2, new + 1), 1);
    assert_eq!(take(new + 2, new + 2), 0, "not heard since the step");
}

#[test]
fn recon_pushes_nothing_again_when_a_later_page_finds_the_step() {
    let mut recon = Recon::new(Bands::SixGhz);
    let entry = |mac, stamp| device(mac, stamp, vec![beacon("net6", 6135, stamp)]);
    let listed = || vec![entry(AP1, T), entry(AP2, T - 1)];
    recon.begin();
    assert_eq!(recon.take(&page(0, 2, T, listed())).len(), 2);
    assert!(recon.take(&page(1, 2, T - 3, vec![])).is_empty());
    for now in T - 2..=T + 1 {
        recon.begin();
        assert!(recon.take(&page(0, 1, now, listed())).is_empty(), "{now}");
    }
}

#[test]
fn recon_skips_an_entry_when_the_old_clock_stamped_it_near_the_new_time() {
    let new = T - STEP;
    // Whether the poll that finds the step lists it, or stops short of it.
    let listed = (-2..=2).map(|offset| (offset, true));
    let missed = (-2..=0).map(|offset| (offset, false));
    for (offset, on_the_first) in listed.chain(missed) {
        let mut recon = Recon::new(Bands::SixGhz);
        let mut take = |stamp, now, listed| {
            let entry = device(AP1, stamp, vec![beacon("net6", 6135, stamp)]);
            recon.begin();
            recon.take(&page(0, 1, now, if listed { vec![entry] } else { vec![] })).len()
        };
        let stamp = new + offset;
        assert_eq!(take(stamp, T, true), 0, "{offset}: before the run");
        for later in 0..=5 {
            let listed = later > 0 || on_the_first;
            assert_eq!(take(stamp, new + later, listed), 0, "{offset}: {later}");
        }
        assert_eq!(take(new + 6, new + 6, true), 1, "{offset}: heard again");
    }
}

#[test]
fn recon_skips_old_stamps_when_the_clock_stepped_back_before_the_run() {
    let mut recon = Recon::new(Bands::SixGhz);
    let entry = |mac, ssid, stamp| device(mac, stamp, vec![beacon(ssid, 6135, stamp)]);
    // The run's first page is on the new clock, so no page shows the step.
    for now in T - STEP..=T + FORGET_AFTER_S + 1 {
        let again = now - (T - STEP);
        let stamp = if again >= 5 { T - STEP + 5 } else { T - 1 };
        let listed = vec![entry(AP1, "old6", T), entry(AP2, "net6", stamp)];
        recon.begin();
        let taken = heard(&recon.take(&page(0, 1, now, listed)));
        let ssids: Vec<_> = taken.into_iter().map(|(_, ssid, _)| ssid).collect();
        let expected = if again == 5 { vec![b"net6".to_vec()] } else { vec![] };
        assert_eq!(ssids, expected, "{again}");
    }
}

#[test]
fn recon_pushes_only_what_is_heard_again_when_the_clock_steps_back_twice() {
    let (second, third) = (T - STEP, T - 2 * STEP);
    let mut recon = Recon::new(Bands::SixGhz);
    let mut take = |devices, now| {
        recon.begin();
        heard(&recon.take(&page(0, 1, now, devices)))
    };
    let entry = |mac, stamp| device(mac, stamp, vec![beacon("net6", 6135, stamp)]);
    let first_clock = || entry(AP1, T);
    let second_clock = || entry(AP2, second + 5);
    // Stamped by the first clock, and at the third's time when it starts.
    let near = || entry(AP3, third);
    // Stamped by the first clock too, and on no page read before the second step.
    let unread = || entry(AP4, T - 1);
    assert_eq!(take(vec![first_clock()], T).len(), 1);
    assert!(take(vec![near()], second).is_empty());
    assert_eq!(take(vec![second_clock(), near()], second + 5).len(), 1);
    assert!(take(vec![second_clock(), near()], third).is_empty());
    // The first clock's stamp is still known for one after the second step.
    for now in third + 1..=T + FORGET_AFTER_S + 1 {
        let listed = vec![first_clock(), unread(), second_clock(), near()];
        assert!(take(listed, now).is_empty(), "{now}");
    }
    let now = T + FORGET_AFTER_S + 2;
    assert_eq!(take(vec![entry(AP1, now)], now).len(), 1, "heard again");
}

#[test]
fn recon_derives_channel_from_frequency_when_beacon_has_no_channel() {
    let mut recon = Recon::new(Bands::SixGhz);
    let mut lone = beacon("net6", 5955, T);
    lone["channel"] = Value::Null;
    let taken = recon.take(&page(
        0,
        1,
        T,
        vec![
            device(AP1, T, vec![lone]),
            device(AP2, T, vec![beacon("ch2", 5935, T)]),
            device(AP3, T, vec![beacon("ch233", 7115, T)]),
        ],
    ));
    let channels: Vec<u16> = taken
        .iter()
        .map(|sighting| match sighting {
            Sighting::Wifi { channel, .. } => *channel,
            Sighting::Bluetooth { .. } => 0,
        })
        .collect();
    assert_eq!(channels, [1, 2, 233]);
}

#[test]
fn security_maps_each_observed_bitmask_onto_node_token() {
    // What `pineapd`'s detailed string called each value seen on the bench.
    let observed = [
        (0x0, "[OPEN]", Security::Open),
        (0x2_0040_0108, "[WPA2-802.1X-CCMP128]", Security::Wpa2Enterprise),
        (0x4_0040_0108, "[WPA2-PSK-CCMP128]", Security::Wpa2Psk),
        (0x4_0050_0048, "[WPA2-PSK-TKIP+CCMP128]", Security::Wpa2Psk),
        (0x4_0050_004c, "[WPA2-PSK-TKIP+CCMP128 WPA1-PSK-TKIP+CCMP128]", Security::WpaWpa2Psk),
        (0x20_0040_0108, "[WPA2-802.1X_SHA256-CCMP128]", Security::Wpa2Enterprise),
        (0x200_0040_0110, "[WPA3-SAE-CCMP128]", Security::Wpa3Psk),
        (0x204_0040_0118, "[WPA3-PSK+SAE-CCMP128 WPA2-PSK+SAE-CCMP128]", Security::Wpa2Wpa3Psk),
    ];
    for (bits, called, token) in observed {
        assert_eq!(security(bits, false), token, "{called}");
    }
}

#[test]
fn security_gives_undefined_when_no_bits_are_on_6_ghz() {
    assert_eq!(security(0, true), Security::Undefined);
    assert_eq!(security(0, false), Security::Open);
}

#[test]
fn security_gives_undefined_when_akm_is_unknown() {
    // WPA3 with an AKM bit never seen, as OWE, FT, SAE-EXT-KEY or Suite B would be.
    assert_eq!(security((1 << 4) | (1 << 8) | (1 << 45), true), Security::Undefined);
    assert_eq!(security(1 << 8, false), Security::Undefined, "a cipher alone");
    assert_eq!(security((1 << 1) | (1 << 5), false), Security::Wep);
}

/// A daemon on a socket in a temp directory that answers one request with `answer`, and hands back
/// the request it read.
fn listening(answer: Vec<u8>) -> (tempfile::TempDir, Api, thread::JoinHandle<String>) {
    let dir = tempfile::tempdir().expect("a temp dir");
    let socket = dir.path().join("api.sock");
    let listener = UnixListener::bind(&socket).expect("listening");
    let served = thread::spawn(move || {
        let (stream, _) = listener.accept().expect("a connection");
        let mut reader = BufReader::new(stream);
        let mut request = String::new();
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).expect("a line") == 0 || line == "\r\n" {
                break;
            }
            request.push_str(&line);
        }
        let mut stream = reader.into_inner();
        // A cap that cuts the answer short closes before reading it all.
        let _ = stream.write_all(&answer);
        request
    });
    (dir, Api::at(socket), served)
}

#[test]
fn api_reads_body_when_daemon_answers_http_1_0() {
    let body = br#"{"page":0,"pages":1,"time":1,"devices":[]}"#;
    let mut answer = format!(
        "HTTP/1.0 200 OK\r\nContent-Type: text/json\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    answer.extend_from_slice(body);
    let (_dir, mut api, served) = listening(answer);
    let got = api.get(&recon_path(0)).expect("an answer");
    assert_eq!(got, Answer { status: 200, body: body.to_vec() });
    let request = served.join().expect("served");
    assert!(
        request.starts_with(
            "GET /api/recon/wifi/devices?type=ap&pagesize=64&page=0 HTTP/1.0\r\nHost: localhost\r\n"
        ),
        "{request}"
    );
}

#[test]
fn api_errs_when_status_is_not_2xx() {
    let (_dir, mut api, served) = listening(b"HTTP/1.0 404 Not Found\r\n\r\nnot here".to_vec());
    assert!(api.get(INTERFACES).is_err());
    served.join().expect("served");
    let (_dir, mut api, served) = listening(b"garbage".to_vec());
    assert_eq!(api.get(INTERFACES).expect_err("no status").kind(), io::ErrorKind::InvalidData);
    served.join().expect("served");
}

#[test]
fn api_errs_when_body_exceeds_cap() {
    let mut answer = b"HTTP/1.0 200 OK\r\n\r\n".to_vec();
    answer.resize(ANSWER_CAP + 1, b' ');
    let (_dir, mut api, served) = listening(answer);
    assert_eq!(api.get(INTERFACES).expect_err("over the cap").kind(), io::ErrorKind::InvalidData);
    served.join().expect("served");
}

#[test]
fn lists_6ghz_finds_channel_when_iw_lists_one_enabled() {
    let channels = "Band 4:\n\t* 5955 MHz [1] \n\t  Maximum TX power: 12.0 dBm\n\t  No IR\n";
    assert!(lists_6ghz(channels));
    let info = "\t\tFrequencies:\n\t\t\t* 5955.0 MHz [1] (12.0 dBm) (no IR)\n";
    assert!(lists_6ghz(info));
    assert!(!lists_6ghz("\t* 5955 MHz [1] (disabled)\n\t* 5180 MHz [36] \n"));
    assert!(!lists_6ghz("\t* 2412 MHz [1] \n"));
    assert!(!lists_6ghz(""));
}

/// What the fake daemon answers each path with, and what it was asked.
#[derive(Default)]
pub struct Answers {
    /// Not answering at all.
    down: bool,
    bodies: HashMap<String, Value>,
    asked: Vec<String>,
}

/// The fake daemon, shared with the test.
#[derive(Clone, Default)]
pub struct FakeDaemon(Rc<RefCell<Answers>>);

impl FakeDaemon {
    pub fn answer(&self, path: &str, body: Value) {
        self.0.borrow_mut().bodies.insert(path.to_owned(), body);
    }

    pub fn down(&self, down: bool) {
        self.0.borrow_mut().down = down;
    }

    pub fn asked(&self) -> usize {
        self.0.borrow().asked.len()
    }
}

impl Daemon for FakeDaemon {
    fn get(&mut self, path: &str) -> io::Result<Answer> {
        let mut answers = self.0.borrow_mut();
        answers.asked.push(path.to_owned());
        if answers.down {
            return Err(io::ErrorKind::ConnectionRefused.into());
        }
        Ok(match answers.bodies.get(path) {
            Some(body) => Answer { status: 200, body: body.to_string().into_bytes() },
            None => Answer { status: 404, body: Vec::new() },
        })
    }
}

/// `iw`, listing each phy's channels.
#[derive(Clone)]
struct Iw(HashMap<&'static str, &'static str>);

impl Shell for Iw {
    fn output(&mut self, argv: &[&str]) -> io::Result<Option<String>> {
        match argv {
            ["iw", "phy", phy, "channels"] => Ok(self.0.get(phy).map(|&text| text.to_owned())),
            _ => Err(io::ErrorKind::NotFound.into()),
        }
    }

    fn restart(&mut self, _: &[&str], _: bool) -> io::Result<()> {
        panic!("the source restarts nothing")
    }

    fn exists(&mut self, _: &str) -> bool {
        false
    }

    fn write(&mut self, _: &str, _: &str) -> io::Result<()> {
        panic!("the source writes nothing")
    }
}

const PHY0: &str = "Band 1:\n\t* 2412 MHz [1] \n\t  Maximum TX power: 20.0 dBm\n";
const PHY1: &str = "Band 2:\n\t* 5180 MHz [36] \n\
                    Band 4:\n\t* 5955 MHz [1] \n\t  Maximum TX power: 12.0 dBm\n\t  No IR\n";

/// The Pager's radios as `iw` lists them: the MT7628 with no 6 GHz, the MT7921U with it.
fn pager_iw() -> Iw {
    Iw(HashMap::from([("phy0", PHY0), ("phy1", PHY1)]))
}

/// A sysfs with `phy0` and `phy1`, `wlan0mon` on the first and `wlan1mon` on the second.
fn sysfs() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a temp dir");
    for phy in ["phy0", "phy1"] {
        std::fs::create_dir_all(dir.path().join("class/ieee80211").join(phy)).expect("a phy");
    }
    for (device, phy) in [("wlan0mon", "phy0"), ("wlan1mon", "phy1")] {
        let at = dir.path().join("class/net").join(device).join("phy80211");
        std::fs::create_dir_all(&at).expect("an interface");
        std::fs::write(at.join("name"), format!("{phy}\n")).expect("its phy");
    }
    dir
}

/// The interfaces `pineapd` runs, as the daemon lists them.
fn interfaces(bands_1: &str, disabled_1: bool) -> Value {
    json!([
        {"device": "wlan0mon", "disable": false, "bands": "2,5,6", "primary": false},
        {"device": "wlan1mon", "disable": disabled_1, "bands": bands_1, "primary": true,
         "inject": true, "hop": true, "hopspeed": "fast", "chantype": "max"},
    ])
}

/// A source over a Pager whose `pineapd` hops 6 GHz on `wlan1mon`, its run wanting it.
struct Bench {
    feed: SightingFeed,
    daemon: FakeDaemon,
    poller: Poller<FakeDaemon, Iw>,
    now: Instant,
    _sysfs: tempfile::TempDir,
}

impl Bench {
    fn new(iw: Iw) -> Self {
        Self::taking(Bands::SixGhz, iw)
    }

    fn taking(bands: Bands, iw: Iw) -> Self {
        let sysfs = sysfs();
        let daemon = FakeDaemon::default();
        daemon.answer(INTERFACES, interfaces("2,5,6", false));
        daemon.answer(&recon_path(0), page_json(0, 1, T, vec![]));
        let feed = SightingFeed::new(PagerWifi::info(bands));
        feed.set_scanning(true);
        let poller = Poller::new(bands, feed.clone(), daemon.clone(), iw, sysfs.path());
        Self { feed, daemon, poller, now: Instant::now(), _sysfs: sysfs }
    }

    /// One step, `after` the last, the wall clock half a second past the daemon's `T`.
    fn step(&mut self, after: Duration) -> SourceState {
        self.now += after;
        self.poller.step(self.now, T * 1000 + 500)
    }
}

#[test]
fn pager_wifi_pushes_sightings_and_runs_when_daemon_answers() {
    let mut bench = Bench::new(pager_iw());
    let older = vec![beacon("net6", 6135, T - 1), beacon("net5", 5180, T - 1)];
    bench.daemon.answer(&recon_path(0), page_json(0, 2, T, vec![device(AP1, T - 1, older)]));
    bench.daemon.answer(
        &recon_path(1),
        page_json(1, 2, T, vec![device(AP2, T - 2, vec![beacon_hex("", 6155, T - 2)])]),
    );
    assert_eq!(bench.step(Duration::ZERO), SourceState::Running);
    let drained = bench.feed.drain();
    assert_eq!(drained.state, SourceState::Running);
    assert_eq!(drained.refused, 0, "0.5 s and 2.5 s old are within the limit");
    let heard = heard(&drained.sightings);
    assert_eq!(heard.len(), 2, "both pages read, 6 GHz alone taken");
    assert_eq!(heard[0], (AP1_MAC, b"net6".to_vec(), 6135));
    assert_eq!(heard[1].1, Vec::<u8>::new(), "hidden");
}

#[test]
fn pager_wifi_reports_radio_off_when_three_polls_fail() {
    let mut bench = Bench::new(pager_iw());
    bench.daemon.down(true);
    let states: Vec<_> = (0..4).map(|_| bench.step(Duration::from_secs(1))).collect();
    assert_eq!(
        states,
        [SourceState::Running, SourceState::Running, SourceState::RadioOff, SourceState::RadioOff]
    );
    assert_eq!(bench.feed.drain().state, SourceState::RadioOff);
    // A daemon that answers again is running again.
    bench.daemon.down(false);
    assert_eq!(bench.step(Duration::from_secs(1)), SourceState::Running);
    assert_eq!(bench.feed.drain().state, SourceState::Running);

    // An answer that is not the JSON expected fails as well.
    let mut bench = Bench::new(pager_iw());
    bench.daemon.answer(&recon_path(0), json!({"error": "busy"}));
    let states: Vec<_> = (0..3).map(|_| bench.step(Duration::from_secs(1))).collect();
    assert_eq!(states[2], SourceState::RadioOff);
}

#[test]
fn pager_wifi_reports_radio_off_when_no_interface_hops_6_ghz() {
    for (bands, disabled) in [("2,5", false), ("2,5,6", true)] {
        let mut bench = Bench::new(pager_iw());
        // `wlan0mon` lists 6 GHz too, but its radio has none.
        bench.daemon.answer(INTERFACES, interfaces(bands, disabled));
        assert_eq!(bench.step(Duration::ZERO), SourceState::RadioOff, "{bands} {disabled}");
        let asked = bench.daemon.asked();
        assert_eq!(bench.step(Duration::from_secs(1)), SourceState::RadioOff);
        assert_eq!(bench.daemon.asked(), asked, "no poll, and no check before it is due");
        // Turned on in `pineapd`, it is picked up at the next check.
        bench.daemon.answer(INTERFACES, interfaces("2,5,6", false));
        assert_eq!(bench.step(CHECK_EVERY), SourceState::Running);
    }
}

#[test]
fn pager_wifi_reports_absent_when_no_phy_has_6_ghz() {
    let no_six = "Band 2:\n\t* 5180 MHz [36] \n\t* 5955 MHz [1] (disabled)\n";
    let mut bench = Bench::new(Iw(HashMap::from([("phy0", PHY0), ("phy1", no_six)])));
    assert_eq!(bench.step(Duration::ZERO), SourceState::Absent);
    assert_eq!(bench.daemon.asked(), 0, "nothing to ask the daemon for");
    assert_eq!(bench.feed.drain().state, SourceState::Absent);
}

/// `iw` that fails its first `failures` calls, then answers as `Iw` does.
struct SlowIw {
    iw: Iw,
    failures: u32,
}

impl Shell for SlowIw {
    fn output(&mut self, argv: &[&str]) -> io::Result<Option<String>> {
        if self.failures > 0 {
            self.failures -= 1;
            return Err(io::ErrorKind::TimedOut.into());
        }
        self.iw.output(argv)
    }

    fn restart(&mut self, _: &[&str], _: bool) -> io::Result<()> {
        panic!("the source restarts nothing")
    }

    fn exists(&mut self, _: &str) -> bool {
        false
    }

    fn write(&mut self, _: &str, _: &str) -> io::Result<()> {
        panic!("the source writes nothing")
    }
}

#[test]
fn pager_wifi_asks_iw_again_when_it_failed_at_the_run_start() {
    let sysfs = sysfs();
    let daemon = FakeDaemon::default();
    daemon.answer(INTERFACES, interfaces("2,5,6", false));
    daemon.answer(&recon_path(0), page_json(0, 1, T, vec![]));
    let feed = SightingFeed::new(PagerWifi::info(Bands::SixGhz));
    feed.set_scanning(true);
    // Both phys time out at the first check, as on a busy start.
    let iw = SlowIw { iw: pager_iw(), failures: 2 };
    let mut poller = Poller::new(Bands::SixGhz, feed, daemon, iw, sysfs.path());
    let start = Instant::now();
    assert_eq!(poller.step(start, T * 1000), SourceState::Absent);
    assert_eq!(poller.step(start + CHECK_EVERY, T * 1000), SourceState::Running);
}

#[test]
fn pager_wifi_reports_off_when_run_does_not_want_it() {
    let mut bench = Bench::new(pager_iw());
    bench.feed.set_scanning(false);
    assert_eq!(bench.step(Duration::ZERO), SourceState::Off);
    let drained = bench.feed.drain();
    assert_eq!((drained.state, drained.reports), (SourceState::Off, 1));
    assert_eq!(bench.daemon.asked(), 0);
    // Said again at least every few seconds, and not at every step.
    bench.step(Duration::from_secs(1));
    assert_eq!(bench.feed.drain().reports, 1);
    bench.step(REPORT_EVERY);
    assert_eq!(bench.feed.drain().reports, 2);
}

#[test]
fn pager_wifi_starts_a_new_watermark_when_a_run_starts_again() {
    let mut bench = Bench::new(pager_iw());
    bench.step(Duration::ZERO);
    bench.feed.set_scanning(false);
    bench.step(Duration::from_secs(1));
    // Heard between the runs, before the next one's first page.
    let between = vec![device(AP1, T + 5, vec![beacon("net6", 6135, T + 5)])];
    bench.daemon.answer(&recon_path(0), page_json(0, 1, T + 10, between));
    bench.feed.set_scanning(true);
    bench.step(Duration::from_secs(1));
    assert!(bench.feed.drain().sightings.is_empty());
}

#[test]
fn pager_wifi_stops_its_thread_when_dropped() {
    let feed = SightingFeed::new(PagerWifi::info(Bands::SixGhz));
    // Never answering, so its thread has only its own wait to leave.
    struct Silent;
    impl Daemon for Silent {
        fn get(&mut self, _: &str) -> io::Result<Answer> {
            Err(io::ErrorKind::ConnectionRefused.into())
        }
    }
    let source = PagerWifi::spawn(Bands::SixGhz, feed.clone(), Silent, Iw(HashMap::new()));
    let began = Instant::now();
    while feed.drain().reports == 0 {
        assert!(began.elapsed() < Duration::from_secs(5), "a first report");
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(source.feed().id(), feed.id());
    let dropping = Instant::now();
    drop(source);
    assert!(dropping.elapsed() < Duration::from_secs(1), "{:?}", dropping.elapsed());
}

#[test]
fn pager_wifi_names_itself_the_pagers_wifi_source_when_either_mode_runs() {
    // All channels says what the phone's Wi-Fi source says.
    for (bands, capabilities) in [(Bands::SixGhz, "6 GHz"), (Bands::All, "2.4 5 6 GHz")] {
        let info = PagerWifi::info(bands);
        assert_eq!(info.id, wartui_pager::source::PAGER_WIFI);
        assert_eq!(info.kind, wartui_core::record::SourceKind::Pager);
        assert_eq!(info.radio, wartui_core::record::SourceRadio::Wifi);
        assert_eq!(info.capabilities, capabilities);
        assert_eq!(info.max_age, wartui_core::source::DEFAULT_MAX_AGE);
        assert_eq!(info.name, "pineapd");
    }
}

#[test]
fn pager_wifi_starts_nothing_when_the_mode_is_off() {
    assert!(PagerWifi::start(PagerWifiMode::Off).is_none());
    assert_eq!(Bands::of(PagerWifiMode::AllChannels), Some(Bands::All));
    assert_eq!(Bands::of(PagerWifiMode::SixGhzOnly), Some(Bands::SixGhz));
}

/// The BSSID, channel, frequency and security of each sighting.
fn tuned(sightings: &[Sighting]) -> Vec<([u8; 6], u16, u16, Security)> {
    sightings
        .iter()
        .map(|sighting| match sighting {
            Sighting::Wifi { bssid, channel, freq_mhz, security, .. } => {
                (*bssid, *channel, *freq_mhz, *security)
            }
            Sighting::Bluetooth { .. } => panic!("a Wi-Fi sighting"),
        })
        .collect()
}

const AP2_MAC: [u8; 6] = [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC1];
const AP3_MAC: [u8; 6] = [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC2];

#[test]
fn recon_takes_every_band_with_its_channel_when_all_channels_are_asked() {
    let mut recon = Recon::new(Bands::All);
    let taken = recon.take(&page(
        0,
        1,
        T,
        vec![
            device(AP1, T, vec![beacon("net2", 2437, T)]),
            device(AP2, T, vec![beacon("net5", 5180, T), beacon("net14", 2484, T)]),
            device(AP3, T, vec![beacon("net6", 6135, T)]),
        ],
    ));
    assert_eq!(
        tuned(&taken),
        [
            (AP1_MAC, 6, 2437, Security::Wpa3Psk),
            (AP2_MAC, 36, 5180, Security::Wpa3Psk),
            (AP2_MAC, 14, 2484, Security::Wpa3Psk),
            (AP3_MAC, 37, 6135, Security::Wpa3Psk),
        ]
    );
}

#[test]
fn recon_reads_no_bits_as_open_when_an_entry_is_off_6_ghz() {
    // 6 GHz has no open network, so no bits there means `pineapd` did not read the security. Off
    // it, a hidden network with no bits is open too: the nodes read the same BSSIDs `[OPEN]`.
    let cases = [
        (2412, "named2", Security::Open),
        (2412, "", Security::Open),
        (5745, "named5", Security::Open),
        (5745, "", Security::Open),
        (5955, "named6", Security::Undefined),
        (5955, "", Security::Undefined),
    ];
    for (freq, ssid, token) in cases {
        // The daemon leaves the field out for a zero bitmask, and a zero reads the same.
        let mut absent = beacon(ssid, freq, T);
        absent.as_object_mut().expect("an object").remove("encryption");
        for entry in [absent, beacon_bits(ssid, freq, T, 0)] {
            let taken =
                Recon::new(Bands::All).take(&page(0, 1, T, vec![device(AP1, T, vec![entry])]));
            let security: Vec<_> =
                tuned(&taken).into_iter().map(|(.., security)| security).collect();
            assert_eq!(security, [token], "{freq} MHz {ssid:?}");
        }
    }
}

#[test]
fn recon_reads_the_bits_of_a_hidden_entry_when_it_has_them() {
    let taken = Recon::new(Bands::All).take(&page(
        0,
        1,
        T,
        vec![device(AP1, T, vec![beacon("", 2412, T)])],
    ));
    let security: Vec<_> = tuned(&taken).into_iter().map(|(.., security)| security).collect();
    assert_eq!(security, [Security::Wpa3Psk]);
}

#[test]
fn recon_skips_entry_when_frequency_is_off_every_band() {
    let mut recon = Recon::new(Bands::All);
    let taken = recon.take(&page(
        0,
        1,
        T,
        vec![
            device(AP1, T, vec![beacon("off", 3000, T), beacon("between", 2477, T)]),
            device(AP2, T, vec![beacon("net2", 2412, T)]),
        ],
    ));
    assert_eq!(tuned(&taken).len(), 1);
}

#[test]
fn recon_drops_other_bands_when_6_ghz_alone_is_asked() {
    let mut recon = Recon::new(Bands::SixGhz);
    let taken = recon.take(&page(
        0,
        1,
        T,
        vec![device(AP1, T, vec![beacon("net2", 2412, T), beacon("net6", 5955, T)])],
    ));
    assert_eq!(tuned(&taken), [(AP1_MAC, 1, 5955, Security::Wpa3Psk)]);
}

#[test]
fn recon_pushes_no_band_again_when_its_entry_is_remembered() {
    // Within the 30 s memory, an unmoved entry on any band is pushed once.
    let mut recon = Recon::new(Bands::All);
    let heard = |now| {
        page(
            0,
            1,
            now,
            vec![device(AP1, T, vec![beacon("net2", 2412, T), beacon("net5", 5180, T)])],
        )
    };
    assert_eq!(recon.take(&heard(T)).len(), 2);
    for later in 1..=FORGET_AFTER_S {
        assert!(recon.take(&heard(T + later)).is_empty(), "pushed again {later} s later");
    }
    assert_eq!(recon.remembered(), 2);
}

#[test]
fn pager_wifi_pushes_every_band_when_all_channels_run() {
    let mut bench = Bench::taking(Bands::All, pager_iw());
    let beacons = vec![beacon("net6", 6135, T), beacon("net5", 5180, T), beacon("net2", 2437, T)];
    bench.daemon.answer(&recon_path(0), page_json(0, 1, T, vec![device(AP1, T, beacons)]));
    assert_eq!(bench.step(Duration::ZERO), SourceState::Running);
    let drained = bench.feed.drain();
    let freqs: Vec<u16> = heard(&drained.sightings).into_iter().map(|(.., freq)| freq).collect();
    assert_eq!(freqs, [6135, 5180, 2437]);
}

#[test]
fn pager_wifi_runs_on_any_enabled_interface_when_all_channels_run() {
    // `wlan1mon` lists no 6 GHz and is disabled: `wlan0mon` hops on its own radio.
    let mut bench = Bench::taking(Bands::All, pager_iw());
    bench.daemon.answer(INTERFACES, interfaces("2,5", true));
    assert_eq!(bench.step(Duration::ZERO), SourceState::Running);
}

#[test]
fn pager_wifi_reports_radio_off_when_all_channels_find_every_interface_disabled() {
    let mut bench = Bench::taking(Bands::All, pager_iw());
    bench.daemon.answer(
        INTERFACES,
        json!([
            {"device": "wlan0mon", "disable": true, "bands": "2,5,6"},
            {"device": "wlan1mon", "disable": true, "bands": "2,5,6"},
        ]),
    );
    assert_eq!(bench.step(Duration::ZERO), SourceState::RadioOff);
    let asked = bench.daemon.asked();
    assert_eq!(bench.step(Duration::from_secs(1)), SourceState::RadioOff);
    assert_eq!(bench.daemon.asked(), asked, "no poll");
}

#[test]
fn pager_wifi_reports_absent_when_all_channels_find_no_interface_on_a_radio() {
    let mut bench = Bench::taking(Bands::All, pager_iw());
    bench.daemon.answer(INTERFACES, json!([{"device": "wlan2mon", "bands": "2,5,6"}]));
    assert_eq!(bench.step(Duration::ZERO), SourceState::Absent);
    assert_eq!(bench.feed.drain().state, SourceState::Absent);
}

#[test]
fn pager_wifi_reads_its_own_narrowing_as_hopping_when_bands_are_6_alone() {
    // The helper narrows `wlan1mon` to `6` for 6 GHz only: that still hops 6 GHz.
    let mut bench = Bench::new(pager_iw());
    bench.daemon.answer(INTERFACES, interfaces("6", false));
    assert_eq!(bench.step(Duration::ZERO), SourceState::Running);
}
