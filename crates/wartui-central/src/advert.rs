//! What an advertisement says: whether its sender is a wartui device, and which ([`sighting`]), or
//! what a capture keeps of any sender ([`advert`]).
//!
//! The device advertises from a static random address made from its MAC
//! (`wartui_proto::ble::link_address`), so a peer's key is that address as text and the address
//! kind is never stored: an address of another kind is not a device's.

use std::fmt;

use bt_hci::param::{AddrKind, BdAddr, LeAdvReport};
use trouble_host::Address;
use wartui_bridge::pipe::{RadioError, RadioErrorKind, Sighting};
use wartui_proto::ble::{ID_UUID, advertised_octets};
use wartui_proto::hci;
use wartui_proto::mac::{self, Mac};

const SHORT_NAME: u8 = 0x08;
const COMPLETE_NAME: u8 = 0x09;
const SERVICE_DATA_16: u8 = 0x16;

/// The peer key `text` names: a static random address in display order.
pub(crate) fn peer(text: &str) -> Result<Mac, RadioError> {
    mac::parse(text).filter(is_static).ok_or_else(|| {
        let text = format!("{text:?} is not a Bluetooth device's address");
        RadioError::new(RadioErrorKind::Other, text)
    })
}

/// The key `peer` is known by.
pub(crate) fn key(peer: &Mac) -> String {
    mac::full(peer).to_string()
}

/// `peer` as TrouBLE takes it, least significant octet first.
pub(crate) fn address(peer: &Mac) -> Address {
    let mut octets = *peer;
    octets.reverse();
    Address::random(octets)
}

/// The sighting one advertising report makes, and the peer it is of. `None` for anything but a
/// wartui device.
pub(crate) fn sighting(kind: AddrKind, addr: &BdAddr, data: &[u8]) -> Option<(Mac, Sighting)> {
    let mut peer: Mac = addr.raw().try_into().ok()?;
    peer.reverse();
    // The low bit is the kind; the one above says the controller resolved the address.
    if kind.as_raw() & 1 != AddrKind::RANDOM.as_raw() || !is_static(&peer) {
        return None;
    }
    let mut octets = None;
    let mut name = None;
    for (ty, value) in structures(data) {
        match ty {
            SERVICE_DATA_16 => {
                if let Some((uuid, id)) = value.split_first_chunk::<2>()
                    && u16::from_le_bytes(*uuid) == ID_UUID
                {
                    octets = advertised_octets(Some(id));
                }
            }
            SHORT_NAME | COMPLETE_NAME => {
                name = Some(String::from_utf8_lossy(value).into_owned());
            }
            _ => {}
        }
    }
    Some((peer, Sighting { peer: key(&peer), octets: octets?, name, live: true }))
}

/// One advertisement a [`Listening`](crate::Listening) heard.
#[derive(Clone, PartialEq, Eq)]
pub struct Advert {
    /// The advertiser's address, in display order.
    pub address: Mac,
    /// The name it advertised, as its bytes, empty when it sent none.
    pub name: Vec<u8>,
    /// The Bluetooth SIG company identifier from its manufacturer data, when it sent one.
    pub mfgr_id: Option<u16>,
    /// Its signal strength, in dBm.
    pub rssi: i8,
}

impl fmt::Debug for Advert {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The address and the name are a real device's, often a person's.
        f.debug_struct("Advert")
            .field("mfgr_id", &self.mfgr_id)
            .field("rssi", &self.rssi)
            .finish_non_exhaustive()
    }
}

/// What a capture keeps of one advertising report, as the nodes read theirs. `None` when it has no
/// signal strength, or when the controller resolved its address: that is a bonded device's
/// identity, which it never sent.
///
/// The report is laid out again as the packet it came in, for the nodes' own parser
/// (`wartui_proto::hci`) to read. A second reading of names and companies here could differ from
/// the nodes', and the one capture holds both.
pub(crate) fn advert(report: &LeAdvReport<'_>) -> Option<Advert> {
    if !matches!(report.addr_kind, AddrKind::PUBLIC | AddrKind::RANDOM) {
        return None;
    }
    let mut packet = [0; hci::PACKET_MAX];
    let len = report.data.len();
    let end = REPORT_HEAD + len;
    // The signal strength follows the data.
    let (head, tail) = packet.get_mut(..=end)?.split_at_mut(REPORT_HEAD);
    // An event packet, an LE Meta event, its length, an advertising report, and one of them.
    head[..5].copy_from_slice(&[0x04, 0x3E, u8::try_from(end - 2).ok()?, 0x02, 1]);
    head[5..7].copy_from_slice(&[report.event_kind as u8, report.addr_kind.as_raw()]);
    head[7..13].copy_from_slice(report.addr.raw());
    head[13] = u8::try_from(len).ok()?;
    tail[..len].copy_from_slice(report.data);
    tail[len] = report.rssi.to_le_bytes()[0];
    let read = hci::adv_reports(&packet[..=end]).next().filter(hci::AdvReport::has_rssi)?;
    Some(Advert {
        address: read.address,
        name: read.name().to_vec(),
        mfgr_id: read.mfgr,
        rssi: read.rssi,
    })
}

/// The bytes of a packet with one report before its data: the event's head, the report's kind, the
/// address's, the address and the data's length.
const REPORT_HEAD: usize = 14;

/// Whether the top two bits mark `address` as static random.
fn is_static(address: &Mac) -> bool {
    address[0] & 0xC0 == 0xC0
}

/// The type and value of each whole structure in advertising `data`, up to the first that runs
/// past its end.
fn structures(mut data: &[u8]) -> impl Iterator<Item = (u8, &[u8])> {
    std::iter::from_fn(move || {
        let (&len, rest) = data.split_first()?;
        let (structure, rest) = rest.split_at_checked(usize::from(len))?;
        data = rest;
        structure.split_first().map(|(&ty, value)| (ty, value))
    })
}

#[cfg(test)]
mod tests {
    use bt_hci::param::LeAdvEventKind;

    use super::*;

    const PEER: Mac = [0xC2, 0x00, 0x5E, 0x10, 0x57, 0x84];
    /// An advertiser that is no device.
    const ADVERTISER: Mac = [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC0];

    fn reported(peer: Mac) -> BdAddr {
        let mut octets = peer;
        octets.reverse();
        BdAddr::new(octets)
    }

    /// Flags, the id's service data and a name, as a device advertises them.
    fn advertisement(id: &[u8], name: Option<&str>) -> Vec<u8> {
        let mut data = vec![2, 0x01, 0x06, id.len() as u8 + 3, SERVICE_DATA_16];
        data.extend(ID_UUID.to_le_bytes());
        data.extend(id);
        if let Some(name) = name {
            data.extend([name.len() as u8 + 1, COMPLETE_NAME]);
            data.extend(name.as_bytes());
        }
        data
    }

    #[test]
    fn sighting_names_the_device_when_the_service_data_carries_the_id() {
        let data = advertisement(&[0x57, 0x84], Some("wartui 57:84"));
        let heard = sighting(AddrKind::RANDOM, &reported(PEER), &data);
        let expected = Sighting {
            peer: "C2:00:5E:10:57:84".to_owned(),
            octets: [0x57, 0x84],
            name: Some("wartui 57:84".to_owned()),
            live: true,
        };
        assert_eq!(heard, Some((PEER, expected)));
    }

    #[test]
    fn sighting_has_no_name_when_the_advertisement_carries_none() {
        let data = advertisement(&[0x57, 0x84], None);
        let (_, heard) = sighting(AddrKind::RANDOM, &reported(PEER), &data).unwrap();
        assert_eq!(heard.name, None);
    }

    #[test]
    fn sighting_is_made_when_the_controller_resolved_the_address() {
        let data = advertisement(&[0x57, 0x84], None);
        let kind = AddrKind::RESOLVABLE_PRIVATE_OR_RANDOM;
        assert!(sighting(kind, &reported(PEER), &data).is_some());
    }

    #[test]
    fn sighting_is_none_when_the_sender_is_no_device() {
        let ours = advertisement(&[0x57, 0x84], None);
        assert_eq!(sighting(AddrKind::PUBLIC, &reported(PEER), &ours), None);
        let private = [0x42, 0x00, 0x5E, 0x10, 0x57, 0x84];
        assert_eq!(sighting(AddrKind::RANDOM, &reported(private), &ours), None);
        let other_service = [4, SERVICE_DATA_16, 0x0A, 0x18, 0x57];
        assert_eq!(sighting(AddrKind::RANDOM, &reported(PEER), &other_service), None);
        assert_eq!(sighting(AddrKind::RANDOM, &reported(PEER), &[]), None);
    }

    #[test]
    fn sighting_ignores_the_rest_when_a_structure_overruns() {
        let mut data = advertisement(&[0x57, 0x84], None);
        data.extend([200, COMPLETE_NAME, b'x']);
        assert!(sighting(AddrKind::RANDOM, &reported(PEER), &data).is_some());
        for cut in 0..data.len() {
            // Whatever is cut off, it is read without a panic.
            let _ = sighting(AddrKind::RANDOM, &reported(PEER), &data[..cut]);
        }
        let short = [1, SERVICE_DATA_16, 0, 2, SERVICE_DATA_16, 0x54];
        assert_eq!(sighting(AddrKind::RANDOM, &reported(PEER), &short), None);
    }

    fn report(data: &[u8]) -> LeAdvReport<'_> {
        LeAdvReport {
            event_kind: LeAdvEventKind::AdvNonconnInd,
            addr_kind: AddrKind::RANDOM,
            addr: reported(ADVERTISER),
            data,
            rssi: -61,
        }
    }

    #[test]
    fn advert_reads_name_company_and_signal_when_a_report_carries_them() {
        let data = [2, 0x01, 0x06, 4, 0x09, b't', b'a', b'g', 4, 0xFF, 0x4C, 0x00, 0x10];
        let expected =
            Advert { address: ADVERTISER, name: b"tag".to_vec(), mfgr_id: Some(0x004C), rssi: -61 };
        assert_eq!(advert(&report(&data)), Some(expected.clone()));
        let public = LeAdvReport { addr_kind: AddrKind::PUBLIC, ..report(&data) };
        assert_eq!(advert(&public), Some(expected));
        let bare = advert(&report(&[])).unwrap();
        assert_eq!((bare.name, bare.mfgr_id), (Vec::new(), None));
    }

    #[test]
    fn advert_is_none_when_it_has_no_signal_or_a_resolved_address() {
        assert_eq!(advert(&LeAdvReport { rssi: 127, ..report(&[]) }), None);
        for kind in [2, 3] {
            let resolved = LeAdvReport { addr_kind: AddrKind::new(kind), ..report(&[]) };
            assert_eq!(advert(&resolved), None, "{kind}");
        }
    }

    #[test]
    fn advert_is_read_without_a_panic_when_the_data_is_of_any_length() {
        for len in 0..=255 {
            // Nothing legal is past 31 bytes, and the longest an event could claim does not fit.
            let data = vec![0; len];
            assert_eq!(advert(&report(&data)).is_some(), len <= 243, "{len}");
        }
    }

    #[test]
    fn advert_debug_prints_no_address_or_name_when_it_is_formatted() {
        let data = [4, 0x09, b't', b'a', b'g'];
        let printed = format!("{:?}", advert(&report(&data)).unwrap());
        assert_eq!(printed, "Advert { mfgr_id: None, rssi: -61, .. }");
    }

    #[test]
    fn peer_reads_a_key_when_it_is_a_static_random_address() {
        assert_eq!(peer("C2:00:5E:10:57:84"), Ok(PEER));
        assert_eq!(key(&PEER), "C2:00:5E:10:57:84");
        assert_eq!(address(&PEER).addr, reported(PEER));
    }

    #[test]
    fn peer_is_an_error_when_the_key_is_malformed() {
        let bad = ["", "C2", "C2:00:5E:10:57", "C2:00:5E:10:57:84:00", "C2:00:5E:10:57:+8", "é:"];
        // The last is well formed and not static random.
        for text in bad.into_iter().chain(["02:00:5E:10:57:84"]) {
            assert_eq!(peer(text).unwrap_err().kind, RadioErrorKind::Other, "{text}");
        }
    }
}
