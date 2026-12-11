//! What an advertisement says: whether its sender is a wartui device, and which.
//!
//! The device advertises from a static random address made from its MAC
//! (`wartui_proto::ble::link_address`), so a peer's key is that address as text and the address
//! kind is never stored: an address of another kind is not a device's.

use bt_hci::param::{AddrKind, BdAddr};
use trouble_host::Address;
use wartui_bridge::pipe::{RadioError, RadioErrorKind, Sighting};
use wartui_proto::ble::{ID_UUID, advertised_octets};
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
    use super::*;

    const PEER: Mac = [0xC2, 0x00, 0x5E, 0x10, 0x57, 0x84];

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
