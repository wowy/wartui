//! A pairing as the loop runs it, over a fake stack and radio: which device it looks for, and that
//! pairing again touches that one alone. The clock is paused, so the scans and the proof's wait cost
//! nothing.

use std::sync::{Arc, Mutex, MutexGuard};

use futures_util::StreamExt as _;
use futures_util::future::BoxFuture;
use futures_util::stream::{self, BoxStream};
use pagerctl::Buttons;
use wartui_app::ops::{PairFailure, PairStep, Paired};
use wartui_bridge::ble::Advertiser;
use wartui_bridge::pairer::{Pairer, PairerError, Pairing as Bond};
use wartui_bridge::pipe::{
    Connected, Radio, RadioError, RadioErrorKind, RadioTraits, Recalled, Sighting,
};
use wartui_pager::pairing::{News, Pairing, Wanted};
use wartui_pager::ui::{Effect, PairPage, Screen, UiState};

use crate::common::heard;

/// Another device, near too.
const OTHER: &str = "02:00:5E:10:44:C0";

#[derive(Debug, Default)]
struct Air {
    /// The devices that advertise.
    near: Vec<Sighting>,
    /// The devices this Pager holds a pairing with, by address.
    held: Vec<String>,
    /// Each device a pairing was asked for with, or removed from.
    touched: Vec<String>,
}

/// The stack and the radio. No device answers a connection.
#[derive(Debug, Clone, Default)]
struct Bench(Arc<Mutex<Air>>);

impl Bench {
    fn air(&self) -> MutexGuard<'_, Air> {
        self.0.lock().expect("no test panicked holding it")
    }

    /// Pair with `wanted` to the end, through `ui`.
    async fn pair(&self, wanted: Wanted, ui: &mut UiState) -> Result<Paired, PairFailure> {
        let mut pairing = Pairing::start(Arc::new(self.clone()), wanted);
        loop {
            match pairing.news().await {
                News::Step(step) => ui.pair_step(&step),
                News::Ended(ended) => {
                    ui.pair_ended(&ended);
                    return ended;
                }
            }
        }
    }
}

impl Pairer for Bench {
    fn pairing<'a>(&'a self, peer: &'a str) -> BoxFuture<'a, Result<Bond, PairerError>> {
        Box::pin(async move {
            let held = self.air().held.iter().any(|held| held == peer);
            Ok(if held { Bond::Held } else { Bond::NotHeld })
        })
    }

    fn pair<'a>(&'a self, peer: &'a str) -> BoxFuture<'a, Result<(), PairerError>> {
        Box::pin(async move {
            let mut air = self.air();
            air.touched.push(format!("pair {peer}"));
            air.held.push(peer.to_owned());
            Ok(())
        })
    }

    fn remove<'a>(&'a self, peer: &'a str) -> BoxFuture<'a, Result<(), PairerError>> {
        Box::pin(async move {
            let mut air = self.air();
            air.touched.push(format!("remove {peer}"));
            air.held.retain(|held| held != peer);
            Ok(())
        })
    }
}

impl Radio for Bench {
    fn traits(&self) -> RadioTraits {
        RadioTraits { pairs_on_connect: false, macos: false }
    }

    fn recall<'a>(&'a self, _key: &'a str) -> BoxFuture<'a, Result<Option<Recalled>, RadioError>> {
        Box::pin(async { Ok(None) })
    }

    fn scan(&self) -> BoxFuture<'_, Result<BoxStream<'static, Sighting>, RadioError>> {
        Box::pin(async {
            Ok(stream::iter(self.air().near.clone()).chain(stream::pending()).boxed())
        })
    }

    fn stop_scan(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }

    fn known(&self) -> BoxFuture<'_, Result<Vec<Sighting>, RadioError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn connect<'a>(
        &'a self,
        _peer: &'a str,
        _may_pair: bool,
    ) -> BoxFuture<'a, Result<Connected, RadioError>> {
        Box::pin(async { Err(RadioError::new(RadioErrorKind::Other, "no answer")) })
    }

    fn abandon<'a>(&'a self, _peer: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }
}

fn advertises(device: &Advertiser) -> Sighting {
    let Advertiser { octets, name, address } = device.clone();
    Sighting { peer: address, octets, name, live: true }
}

fn other() -> Advertiser {
    Advertiser { octets: [0x44, 0xC0], name: None, address: OTHER.to_owned() }
}

/// A pairing held with both devices, only the first near, which does not answer: the screen that
/// offers to pair with it again, and what A on it asks for.
async fn unserved() -> (Bench, UiState, Effect) {
    let bench = Bench::default();
    {
        let mut air = bench.air();
        air.near = vec![advertises(&heard())];
        air.held = vec![heard().address, OTHER.to_owned()];
    }
    let mut ui = UiState::at(Screen::Pairing(PairPage::default()));
    let ended = bench.pair(Wanted::Near { preferred: None }, &mut ui).await;
    assert!(matches!(ended, Err(PairFailure::Unserved { .. })), "{ended:?}");
    assert!(bench.air().touched.is_empty(), "an answer that did not come removes nothing");
    let asked = ui.on_button(Buttons::A, None);
    (bench, ui, asked)
}

#[tokio::test(start_paused = true)]
async fn pairing_again_touches_no_other_device_when_the_one_named_is_gone() {
    let (bench, mut ui, asked) = unserved().await;
    let Effect::PairAgain(found) = asked else { panic!("{asked:?}") };
    bench.air().near = vec![advertises(&other())];

    let ended = bench.pair(Wanted::Again(found), &mut ui).await;
    assert!(matches!(ended, Err(PairFailure::NotFound(_))), "{ended:?}");
    assert!(bench.air().touched.is_empty(), "{:?}", bench.air().touched);
    assert_eq!(bench.air().held, [heard().address, OTHER.to_owned()], "both pairings stay");
    let Screen::Pairing(PairPage { end: Some(end), .. }) = &ui.screen else {
        panic!("{:?}", ui.screen)
    };
    assert_eq!(end.text, "9D:6C was not heard over Bluetooth: check it is powered and near");
    assert_eq!(end.again, None);
}

#[tokio::test(start_paused = true)]
async fn pairing_again_forgets_and_pairs_the_one_named_when_another_is_near_too() {
    let (bench, mut ui, asked) = unserved().await;
    let Effect::PairAgain(found) = asked else { panic!("{asked:?}") };
    bench.air().near = vec![advertises(&other()), advertises(&heard())];

    let _ = bench.pair(Wanted::Again(found), &mut ui).await;
    let address = heard().address;
    assert_eq!(bench.air().touched, [format!("remove {address}"), format!("pair {address}")]);
    let Screen::Pairing(page) = &ui.screen else { panic!("{:?}", ui.screen) };
    let first = wartui_pager::wording::pair_step(&PairStep::Removing(heard()));
    assert_eq!(page.steps.first().map(|(text, _)| text.as_str()), Some(first.as_str()));
}
