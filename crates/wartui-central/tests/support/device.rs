//! A wartui device's Bluetooth: TrouBLE's peripheral on a virtual controller, serving the link
//! service under the C6's rules (`firmware/p4-radio/src/ble.rs`). Up's subscription and Down need
//! an encrypted link, refused with ATT 0x05, and bonds and subscriptions outlive a connection. A
//! connection made while the pairing window is closed is not bondable, and is disconnected when it
//! encrypts with no bond or asks to pair afresh over the one the device holds.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use bt_hci::controller::ExternalController;
use embassy_sync::blocking_mutex::raw::NoopRawMutex;
use tokio::sync::{mpsc, oneshot};
use trouble_host::prelude::*;
use wartui_proto::ble::{ATT_MTU, DOWN_UUID, ID_UUID, SERVICE_UUID, UP_UUID};
use wartui_proto::mac::Mac;

use crate::vctrl::Controller;

/// What the device has seen.
#[derive(Debug, Default)]
pub struct Seen {
    pub connections: usize,
    /// Pairings that made a bond, so a resumed one counts as none.
    pub pairings: usize,
    /// Links encrypted, by a pairing or a stored bond.
    pub encryptions: usize,
    /// Every write to Down, in order.
    pub written: Vec<Vec<u8>>,
    /// The values [`Device::notify`] asked for that the device has sent.
    pub notified: usize,
}

enum Do {
    Advertise(bool, oneshot::Sender<()>),
    Window(bool, oneshot::Sender<()>),
    ForgetBonds(oneshot::Sender<()>),
    Notify(Vec<Vec<u8>>),
}

/// How the device answers a write to Down: with these notifications.
pub type Answers = Box<dyn FnMut(&[u8]) -> Vec<Vec<u8>> + Send>;

pub struct Device {
    commands: mpsc::UnboundedSender<Do>,
    seen: Arc<Mutex<Seen>>,
}

impl Device {
    /// Start a device at `address` on `controller`, advertising.
    pub fn start(address: Mac, controller: Arc<Controller>, answers: Answers) -> Self {
        let (device, asked) = Self::new();
        let seen = Arc::clone(&device.seen);
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build();
            let running = run(address, controller, answers, asked, seen);
            // As a task, whose waker equals its clones where `block_on`'s may not (the radio's own
            // `waker.rs`). Otherwise an optimized build has it fill the timer queue it shares with
            // the radio, which wakes the radio without end.
            let local = tokio::task::LocalSet::new();
            let running = local.spawn_local(running);
            local.block_on(&runtime.expect("a runtime"), running).expect("the device runs");
        });
        device
    }

    /// As [`start`](Self::start), as a task of the caller's `LocalSet`, so on its clock.
    pub fn start_local(address: Mac, controller: Arc<Controller>, answers: Answers) -> Self {
        let (device, asked) = Self::new();
        let seen = Arc::clone(&device.seen);
        tokio::task::spawn_local(run(address, controller, answers, asked, seen));
        device
    }

    fn new() -> (Self, mpsc::UnboundedReceiver<Do>) {
        let (commands, asked) = mpsc::unbounded_channel();
        (Self { commands, seen: Arc::default() }, asked)
    }

    pub fn seen(&self) -> MutexGuard<'_, Seen> {
        self.seen.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether to start advertising while no central is connected. An advertisement under way
    /// stops a moment later.
    pub async fn advertise(&self, on: bool) {
        let (done, taken) = oneshot::channel();
        self.ask(Do::Advertise(on, done));
        taken.await.expect("the device runs");
    }

    /// Open the pairing window, as it starts, or close it, for each connection made from now on.
    pub async fn open_window(&self, open: bool) {
        let (done, taken) = oneshot::channel();
        self.ask(Do::Window(open, done));
        taken.await.expect("the device runs");
    }

    /// Send `values` on Up, in order.
    pub fn notify(&self, values: Vec<Vec<u8>>) {
        self.ask(Do::Notify(values));
    }

    /// Lose every bond, as an erased device does.
    pub async fn forget_bonds(&self) {
        let (done, forgotten) = oneshot::channel();
        self.ask(Do::ForgetBonds(done));
        forgotten.await.expect("the device runs");
    }

    fn ask(&self, command: Do) {
        assert!(self.commands.send(command).is_ok(), "the device runs");
    }
}

/// The transport as the device reads it: one packet, then a turn for the rest of its task, so the
/// device loses none of a burst of writes.
struct Paced(Arc<Controller>);

impl embedded_io::ErrorType for Paced {
    type Error = <Controller as embedded_io::ErrorType>::Error;
}

impl bt_hci_transport::Transport for Paced {
    async fn read<'a, P: bt_hci_transport::PacketToHost<'a>>(
        &self,
        rx: &'a mut [u8],
    ) -> Result<P, Self::Error> {
        tokio::task::yield_now().await;
        self.0.read(rx).await
    }

    async fn write<P: bt_hci_transport::PacketToController>(
        &self,
        tx: &P,
    ) -> Result<(), Self::Error> {
        self.0.write(tx).await
    }
}

/// Packets of the size the C6 holds, so the MTU is its own, from the heap, so a test's device
/// takes none of the central's.
struct HeapPool;
struct HeapPacket(Box<[u8; HeapPool::MTU]>);

impl PacketPool for HeapPool {
    type Packet = HeapPacket;
    const MTU: usize = ATT_MTU as usize + 4;

    fn allocate() -> Option<HeapPacket> {
        Some(HeapPacket(Box::new([0; Self::MTU])))
    }

    fn capacity() -> usize {
        usize::MAX
    }
}

impl Packet for HeapPacket {}

impl AsRef<[u8]> for HeapPacket {
    fn as_ref(&self) -> &[u8] {
        &*self.0
    }
}

impl AsMut<[u8]> for HeapPacket {
    fn as_mut(&mut self) -> &mut [u8] {
        &mut *self.0
    }
}

type Link<'a, 's> = GattConnection<'a, 's, HeapPool>;

async fn run(
    address: Mac,
    controller: Arc<Controller>,
    mut answers: Answers,
    mut asked: mpsc::UnboundedReceiver<Do>,
    seen: Arc<Mutex<Seen>>,
) {
    let mut random = address;
    random.reverse();
    let controller = ExternalController::<_, 10>::new(Paced(controller));
    let mut resources = HostResources::<HeapPool, 1, 1>::new();
    let stack = trouble_host::new(controller, &mut resources)
        .set_random_address(Address::random(random))
        .set_io_capabilities(IoCapabilities::NoInputNoOutput)
        .build();

    let uuid = |value: u128| Uuid::new_long(value.to_le_bytes());
    let mut store = [0; ATT_MTU as usize];
    let mut table = AttributeTable::<'_, NoopRawMutex, 10>::new();
    let mut service = table.add_service(Service::new(uuid(SERVICE_UUID)));
    let up = service
        .add_characteristic_small(uuid(UP_UUID), [CharacteristicProp::Notify], [0u8; 1])
        .cccd_permission(PermissionLevel::EncryptionRequired)
        .build();
    let down = service
        .add_characteristic(
            uuid(DOWN_UUID),
            [CharacteristicProp::Write, CharacteristicProp::WriteWithoutResponse],
            [0u8; ATT_MTU as usize - 3],
            &mut store,
        )
        .write_permission(PermissionLevel::EncryptionRequired)
        .build();
    service.build();
    let server = AttributeServer::<NoopRawMutex, HeapPool, 10, 1>::new(table);

    let mut runner = stack.runner();
    let mut peripheral = stack.peripheral();
    let note = || seen.lock().unwrap_or_else(PoisonError::into_inner);
    let forget = |done: oneshot::Sender<()>| {
        let held: Vec<_> =
            stack.with_bond_information(|bonds| bonds.iter().map(|bond| bond.identity).collect());
        for identity in held {
            stack.remove_bond_information(identity).expect("a bond it holds");
        }
        let _ = done.send(());
    };
    let serving = async {
        let mut advertising = true;
        let mut window = true;
        loop {
            let on = advertising;
            let advertiser = async {
                if !on {
                    std::future::pending::<()>().await;
                }
                let [low, high] = ID_UUID.to_le_bytes();
                let adv_data =
                    [2, 0x01, 0x06, 5, 0x16, low, high, address[4], address[5], 2, 0x09, b'w'];
                let data = Advertisement::ConnectableScannableUndirected {
                    adv_data: &adv_data,
                    scan_data: &[],
                };
                let advertiser = peripheral.advertise(&Default::default(), data).await;
                advertiser.expect("advertising starts").accept().await.expect("a central")
            };
            let mut advertiser = std::pin::pin!(advertiser);
            // Only a change of advertising drops the one under way: a central that connects as it is
            // dropped has a link that nothing accepts.
            let connection = loop {
                tokio::select! {
                    connection = &mut advertiser => break Some(connection),
                    command = asked.recv() => match command {
                        None => return,
                        Some(Do::Advertise(on, done)) => {
                            advertising = on;
                            let _ = done.send(());
                            break None;
                        }
                        Some(Do::Window(open, done)) => {
                            window = open;
                            let _ = done.send(());
                        }
                        Some(Do::ForgetBonds(done)) => forget(done),
                        Some(Do::Notify(_)) => {}
                    },
                }
            };
            let Some(connection) = connection else { continue };
            note().connections += 1;
            let bondable = window;
            connection.set_bondable(bondable).expect("a new link");
            let link = connection.with_attribute_server(&server).expect("room for one central");
            loop {
                tokio::select! {
                    event = link.next() => match event {
                        GattConnectionEvent::Disconnected { .. } => break,
                        GattConnectionEvent::PairingComplete { bond: Some(_), .. } => {
                            note().pairings += 1;
                        }
                        GattConnectionEvent::BondLost if !bondable => link.raw().disconnect(),
                        GattConnectionEvent::Encrypted { bond, .. } => {
                            note().encryptions += 1;
                            if !bondable && !bond.is_some_and(|bond| bond.is_bonded) {
                                link.raw().disconnect();
                            }
                        }
                        GattConnectionEvent::Gatt { event: GattEvent::Write(event) }
                            if event.handle() == down.handle =>
                        {
                            let value = event.with_data(|_, data| data.to_vec());
                            event.accept().expect("a write the table allows").send().await;
                            let answered = answers(&value);
                            note().written.push(value);
                            notify(&link, &up, answered).await;
                        }
                        // Dropped, each answers itself by the table's rules.
                        _ => {}
                    },
                    command = asked.recv() => match command {
                        None => return,
                        Some(Do::Advertise(on, done)) => {
                            advertising = on;
                            let _ = done.send(());
                        }
                        Some(Do::Window(open, done)) => {
                            window = open;
                            let _ = done.send(());
                        }
                        Some(Do::ForgetBonds(done)) => forget(done),
                        Some(Do::Notify(values)) => {
                            let count = values.len();
                            notify(&link, &up, values).await;
                            note().notified += count;
                        }
                    },
                }
            }
        }
    };
    tokio::select! {
        // In this order, so a new link is bondable before the runner reads a Pairing Request.
        biased;
        _ = runner.run() => {}
        () = serving => {}
    }
    // Takes this task's timer out of embassy's queue, as the radio's `run` does (`src/actor.rs`).
    embassy_time::Timer::at(embassy_time::Instant::MIN).await;
}

/// Sends nothing to a central that has not subscribed.
async fn notify(link: &Link<'_, '_>, up: &Characteristic<[u8; 1]>, values: Vec<Vec<u8>>) {
    for value in values {
        let _ = up.notify_raw(link, &value, false).await;
    }
}
