//! Two virtual Bluetooth controllers that hear only each other, each an HCI transport.
//!
//! They answer what TrouBLE sends to start, scan, advertise, connect, encrypt and disconnect, and
//! carry ACL data between the two. Encryption compares the two hosts' keys and encrypts nothing. A
//! command they do not know panics, so a TrouBLE that starts to send one is noticed.
//!
//! A packet is delivered the moment it is sent, and completed as fast, so a sender never waits on
//! the air: the hardest case for a receiver's queues.

use std::convert::Infallible;
use std::fmt;
use std::future::{Future as _, poll_fn};
use std::pin::pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use bt_hci_transport::{PacketKind, PacketToController, PacketToHost, ReadHciError, Transport};
use embedded_io::ErrorType;
use tokio::sync::mpsc;

/// Reasons and statuses, as HCI numbers them.
const UNKNOWN_CONNECTION: u8 = 0x02;
const KEY_MISSING: u8 = 0x06;
const DISALLOWED: u8 = 0x0C;
pub const REMOTE_USER: u8 = 0x13;
const LOCAL_HOST: u8 = 0x16;
const MIC_FAILURE: u8 = 0x3D;
pub const NEVER_ESTABLISHED: u8 = 0x3E;

const ACL_LEN: u16 = 251;
const ACL_PACKETS: u8 = 8;

/// What a virtual controller's transport fails with.
#[derive(Debug)]
pub enum Failed {
    /// The test took the adapter away.
    Gone,
    Malformed(ReadHciError<Infallible>),
}

impl fmt::Display for Failed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Gone => f.write_str("the virtual adapter is gone"),
            Self::Malformed(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for Failed {}

impl embedded_io::Error for Failed {
    fn kind(&self) -> embedded_io::ErrorKind {
        embedded_io::ErrorKind::Other
    }
}

impl From<ReadHciError<Infallible>> for Failed {
    fn from(error: ReadHciError<Infallible>) -> Self {
        Self::Malformed(error)
    }
}

type Packet = (PacketKind, Vec<u8>);

/// One of the two controllers.
#[derive(Debug)]
pub struct Controller {
    air: Arc<Mutex<Air>>,
    side: usize,
    inbox: tokio::sync::Mutex<mpsc::UnboundedReceiver<Packet>>,
    polls: AtomicUsize,
}

/// The two controllers, and what is between them.
#[derive(Debug)]
struct Air {
    sides: [Side; 2],
    link: Option<LinkUp>,
    handle: u16,
    random: u64,
    /// Whether an encryption fails as for a missing key, without asking the peripheral's host.
    refuses_keys: bool,
    /// Whether the next encryption is held, and the one that is, as its key request to the
    /// peripheral.
    holds_encryption: bool,
    held: Option<Vec<u8>>,
    /// The reason the next encryption dies with its link for, in place of going on.
    dies_encrypting: Option<u8>,
    /// Whether the peripheral ends the link in place of taking the next MTU exchange.
    kicks_at_mtu: bool,
    /// How the next connection comes to nothing, if it does.
    unanswered: Option<Unanswered>,
}

/// How a controller says that the peer never answered on the link it was making.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unanswered {
    /// It reports the link up, then ended.
    EndedAfterUp,
    /// It reports the connection failed, and no link.
    Failed,
}

#[derive(Debug)]
struct Side {
    /// `None` once the test took the adapter away.
    inbox: Option<mpsc::UnboundedSender<Packet>>,
    public: [u8; 6],
    random: [u8; 6],
    /// Whether it advertises, and with its random address.
    advertising: Option<bool>,
    advertises_random: bool,
    data: Vec<u8>,
    scanning: bool,
    /// The parameters of the last scan it was asked for, as HCI lays them out.
    scan_parameters: Vec<u8>,
    /// How many scans it was asked to start.
    scans: usize,
    /// Whether it refuses to start a scan.
    refuses_scans: bool,
    /// Whether it starts the next scan and holds its answer, and the opcode of the one it holds.
    holds_scan: bool,
    held_scan: Option<u16>,
    /// Whether it takes commands and data and answers none.
    silent: bool,
    /// The address kind and address it is connecting to.
    connecting: Option<(u8, [u8; 6])>,
}

#[derive(Debug)]
struct LinkUp {
    handle: u16,
    central: usize,
    /// The key the central offered, until the peripheral answers.
    key: Option<[u8; 16]>,
}

/// Two controllers with the public addresses `02:00:00:00:00:01` and `02:00:00:00:00:02`.
pub fn pair() -> [Arc<Controller>; 2] {
    let side = |last: u8| {
        let (inbox, packets) = mpsc::unbounded_channel();
        let side = Side {
            inbox: Some(inbox),
            public: [last, 0, 0, 0, 0, 0x02],
            random: [0; 6],
            advertising: None,
            advertises_random: false,
            data: Vec::new(),
            scanning: false,
            scan_parameters: Vec::new(),
            scans: 0,
            refuses_scans: false,
            holds_scan: false,
            held_scan: None,
            silent: false,
            connecting: None,
        };
        (side, tokio::sync::Mutex::new(packets))
    };
    let ((a, a_inbox), (b, b_inbox)) = (side(1), side(2));
    let air = Air {
        sides: [a, b],
        link: None,
        handle: 0x40,
        random: 0x9E37_79B9_7F4A_7C15,
        refuses_keys: false,
        holds_encryption: false,
        held: None,
        dies_encrypting: None,
        kicks_at_mtu: false,
        unanswered: None,
    };
    let air = Arc::new(Mutex::new(air));
    [
        Arc::new(Controller {
            air: Arc::clone(&air),
            side: 0,
            inbox: a_inbox,
            polls: AtomicUsize::new(0),
        }),
        Arc::new(Controller { air, side: 1, inbox: b_inbox, polls: AtomicUsize::new(0) }),
    ]
}

impl Controller {
    /// Drop the link, with `reason` for both ends.
    pub fn drop_link(&self, reason: u8) {
        self.air().end_link(reason, reason);
    }

    /// Fail every encryption as a peer's controller does for a key its host does not hold.
    pub fn refuse_keys(&self) {
        self.air().refuses_keys = true;
    }

    /// Lose the link for `reason` during the next encryption: the central hears the encryption fail,
    /// then the link end.
    pub fn die_encrypting(&self, reason: u8) {
        self.air().dies_encrypting = Some(reason);
    }

    /// Have the peripheral end the link in place of taking the next MTU exchange, which a pairing
    /// ends with and a connection starts with.
    pub fn kick_at_mtu(&self) {
        self.air().kicks_at_mtu = true;
    }

    /// Have the peer never answer on the next connection. It goes on advertising.
    pub fn leave_unanswered(&self, how: Unanswered) {
        self.air().unanswered = Some(how);
    }

    /// Hold the next encryption. A disconnect that finds it held ends it first, as a controller
    /// may: with its Encryption Change, then the Disconnection Complete.
    pub fn hold_encryption(&self) {
        self.air().holds_encryption = true;
    }

    /// Whether an encryption is held.
    pub fn encrypting(&self) -> bool {
        self.air().held.is_some()
    }

    /// Let the held encryption go on.
    pub fn release_encryption(&self) {
        let mut air = self.air();
        if let (Some(request), Some(link)) = (air.held.take(), &air.link) {
            air.event(1 - link.central, 0x3E, &request);
        }
    }

    /// From here, take commands and data and answer none.
    pub fn silence(&self) {
        self.air().sides[self.side].silent = true;
    }

    /// Whether a link is up.
    pub fn linked(&self) -> bool {
        self.air().link.is_some()
    }

    /// Whether this one is making a connection.
    pub fn connecting(&self) -> bool {
        self.air().sides[self.side].connecting.is_some()
    }

    /// Whether the other one advertises.
    pub fn hears(&self) -> bool {
        self.air().sides[1 - self.side].advertising.is_some()
    }

    /// Whether this one scans.
    pub fn scanning(&self) -> bool {
        self.air().sides[self.side].scanning
    }

    /// Let this one hear an advertiser that is neither of the two, `address` in display order, and
    /// say whether it scans.
    pub fn hear(&self, kind: u8, address: [u8; 6], data: &[u8], rssi: i8) -> bool {
        let air = self.air();
        if !air.sides[self.side].scanning {
            return false;
        }
        let mut event = vec![0x02, 1, 3, kind];
        event.extend(address.iter().rev());
        event.push(data.len() as u8);
        event.extend(data);
        event.extend(rssi.to_le_bytes());
        air.event(self.side, 0x3E, &event);
        true
    }

    /// The parameters of the last scan asked for: its type, interval, window, own address type and
    /// filter policy, then whether it filters duplicates.
    pub fn scan_parameters(&self) -> Vec<u8> {
        self.air().sides[self.side].scan_parameters.clone()
    }

    /// How many scans this one was asked to start.
    pub fn scans(&self) -> usize {
        self.air().sides[self.side].scans
    }

    /// Refuse to start a scan, or stop refusing.
    pub fn refuse_scans(&self, refuse: bool) {
        self.air().sides[self.side].refuses_scans = refuse;
    }

    /// Start the next scan and hold the answer to it.
    pub fn hold_scan(&self) {
        self.air().sides[self.side].holds_scan = true;
    }

    /// Whether the answer to a scan's start is held.
    pub fn holds_scan(&self) -> bool {
        self.air().sides[self.side].held_scan.is_some()
    }

    /// Give the held answer.
    pub fn release_scan(&self) {
        let mut air = self.air();
        if let Some(opcode) = air.sides[self.side].held_scan.take() {
            air.complete(self.side, opcode, &[0]);
        }
    }

    /// How often a read of this one has been polled. The stack always has one waiting, and its
    /// runner goes first, so that is how often the stack's task has run.
    pub fn polls(&self) -> usize {
        self.polls.load(Ordering::Relaxed)
    }

    /// Take this adapter away: its transport's reads fail from here.
    pub fn unplug(&self) {
        self.air().sides[self.side].inbox = None;
    }

    fn air(&self) -> MutexGuard<'_, Air> {
        self.air.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl ErrorType for Controller {
    type Error = Failed;
}

impl Transport for Controller {
    async fn read<'a, P: PacketToHost<'a>>(&self, rx: &'a mut [u8]) -> Result<P, Failed> {
        let mut packet = pin!(async { self.inbox.lock().await.recv().await });
        let packet = poll_fn(|cx| {
            self.polls.fetch_add(1, Ordering::Relaxed);
            packet.as_mut().poll(cx)
        });
        let (kind, bytes) = packet.await.ok_or(Failed::Gone)?;
        P::read_hci(kind, &mut &bytes[..], rx).map_err(Failed::Malformed)
    }

    async fn write<P: PacketToController>(&self, tx: &P) -> Result<(), Failed> {
        let mut bytes = vec![0; tx.size()];
        tx.write_hci(&mut bytes[..]).expect("the packet is as long as it says");
        let mut air = self.air();
        if air.sides[self.side].silent {
            return Ok(());
        }
        match P::KIND {
            PacketKind::Cmd => {
                let opcode = u16::from_le_bytes([bytes[0], bytes[1]]);
                air.command(self.side, opcode, &bytes[3..]);
            }
            PacketKind::AclData => air.data(self.side, bytes),
            kind => panic!("a {kind:?} packet"),
        }
        air.meet();
        Ok(())
    }
}

impl Air {
    fn send(&self, side: usize, kind: PacketKind, bytes: Vec<u8>) {
        if let Some(inbox) = &self.sides[side].inbox {
            let _ = inbox.send((kind, bytes));
        }
    }

    fn event(&self, side: usize, code: u8, parameters: &[u8]) {
        let mut bytes = vec![code, parameters.len() as u8];
        bytes.extend(parameters);
        self.send(side, PacketKind::Event, bytes);
    }

    /// A Command Complete with `answer`, whose first byte is the status.
    fn complete(&self, side: usize, opcode: u16, answer: &[u8]) {
        let mut parameters = vec![1];
        parameters.extend(opcode.to_le_bytes());
        parameters.extend(answer);
        self.event(side, 0x0E, &parameters);
    }

    /// A Command Status.
    fn status(&self, side: usize, opcode: u16, status: u8) {
        let mut parameters = vec![status, 1];
        parameters.extend(opcode.to_le_bytes());
        self.event(side, 0x0F, &parameters);
    }

    fn command(&mut self, side: usize, opcode: u16, p: &[u8]) {
        match opcode {
            // Disconnect.
            0x0406 => {
                let up = self.link.is_some();
                self.status(side, opcode, if up { 0 } else { UNKNOWN_CONNECTION });
                if self.held.take().is_some() {
                    self.event(side, 0x08, &[LOCAL_HOST, p[0], p[1], 0]);
                }
                let (local, remote) = (LOCAL_HOST, p[2]);
                if side == 0 { self.end_link(local, remote) } else { self.end_link(remote, local) }
            }
            // Reset, the event masks, the host's buffers, the filter, scan response, and the
            // resolving list, which is kept empty.
            0x0C03 | 0x0C01 | 0x0C63 | 0x0C33 | 0x2001 | 0x2009 | 0x2010 | 0x2011 | 0x2027
            | 0x2028 | 0x2029 | 0x202D | 0x202E | 0x204E => {
                self.complete(side, opcode, &[0]);
            }
            // Read BD_ADDR.
            0x1009 => {
                let mut answer = vec![0];
                answer.extend(self.sides[side].public);
                self.complete(side, opcode, &answer);
            }
            // LE Read Buffer Size.
            0x2002 => {
                let [low, high] = ACL_LEN.to_le_bytes();
                self.complete(side, opcode, &[0, low, high, ACL_PACKETS]);
            }
            // LE Set Random Address.
            0x2005 => {
                self.sides[side].random.copy_from_slice(p);
                self.complete(side, opcode, &[0]);
            }
            // LE Set Advertising Parameters.
            0x2006 => {
                self.sides[side].advertises_random = p[5] & 1 == 1;
                self.complete(side, opcode, &[0]);
            }
            // LE Set Advertising Data.
            0x2008 => {
                self.sides[side].data = p[1..=usize::from(p[0])].to_vec();
                self.complete(side, opcode, &[0]);
            }
            // LE Set Advertising Enable.
            0x200A => {
                let random = self.sides[side].advertises_random;
                self.sides[side].advertising = (p[0] == 1).then_some(random);
                self.complete(side, opcode, &[0]);
                self.advertise();
            }
            // LE Set Scan Parameters.
            0x200B => {
                let scanning = self.sides[side].scanning;
                if !scanning {
                    self.sides[side].scan_parameters = p.to_vec();
                }
                self.complete(side, opcode, &[if scanning { DISALLOWED } else { 0 }]);
            }
            // LE Set Scan Enable.
            0x200C => {
                let starts = p[0] == 1;
                let scanner = &mut self.sides[side];
                if starts {
                    scanner.scans += 1;
                    scanner.scan_parameters.push(p[1]);
                    if scanner.refuses_scans {
                        return self.complete(side, opcode, &[DISALLOWED]);
                    }
                }
                scanner.scanning = starts;
                if starts && std::mem::take(&mut scanner.holds_scan) {
                    scanner.held_scan = Some(opcode);
                } else {
                    self.complete(side, opcode, &[0]);
                }
                self.advertise();
            }
            // LE Create Connection.
            0x200D => {
                let busy = self.sides[side].connecting.is_some() || self.sides[side].scanning;
                self.status(side, opcode, if busy { DISALLOWED } else { 0 });
                if !busy {
                    let address = p[6..12].try_into().expect("six octets");
                    self.sides[side].connecting = Some((p[5], address));
                }
            }
            // LE Create Connection Cancel.
            0x200E => {
                let cancelled = self.sides[side].connecting.take().is_some();
                self.complete(side, opcode, &[if cancelled { 0 } else { DISALLOWED }]);
                if cancelled {
                    self.connection_complete(side, UNKNOWN_CONNECTION, 0, 0, (0, [0; 6]));
                }
            }
            // LE Read Filter Accept List Size.
            0x200F => self.complete(side, opcode, &[0, 8]),
            // LE Connection Update.
            0x2013 => {
                self.status(side, opcode, 0);
                let mut event = vec![0x03, 0];
                event.extend([&p[0..2], &p[4..6], &p[6..8], &p[8..10]].concat());
                self.event(0, 0x3E, &event);
                self.event(1, 0x3E, &event);
            }
            // LE Rand.
            0x2018 => {
                // Any generator does: the keys guard nothing here.
                self.random ^= self.random << 13;
                self.random ^= self.random >> 7;
                self.random ^= self.random << 17;
                let mut answer = vec![0];
                answer.extend(self.random.to_le_bytes());
                self.complete(side, opcode, &answer);
            }
            // LE Enable Encryption.
            0x2019 => {
                let Some(link) = &mut self.link else {
                    return self.status(side, opcode, UNKNOWN_CONNECTION);
                };
                link.key = Some(p[12..28].try_into().expect("sixteen octets"));
                let peripheral = 1 - link.central;
                self.status(side, opcode, 0);
                if self.refuses_keys {
                    return self.event(side, 0x08, &[KEY_MISSING, p[0], p[1], 0]);
                }
                if let Some(reason) = self.dies_encrypting.take() {
                    self.event(side, 0x08, &[reason, p[0], p[1], 0]);
                    return self.end_link(reason, reason);
                }
                // The long term key request: the handle, the random number and the diversifier.
                let mut event = vec![0x05];
                event.extend(&p[0..12]);
                if std::mem::take(&mut self.holds_encryption) {
                    self.held = Some(event);
                } else {
                    self.event(peripheral, 0x3E, &event);
                }
            }
            // LE Long Term Key Request Reply.
            0x201A => {
                let mut answer = vec![0];
                answer.extend(&p[0..2]);
                self.complete(side, opcode, &answer);
                let offered = self.link.as_mut().and_then(|link| link.key.take());
                if offered.is_some_and(|key| key == p[2..18]) {
                    for side in [0, 1] {
                        self.event(side, 0x08, &[0, p[0], p[1], 1]);
                    }
                } else {
                    self.end_link(MIC_FAILURE, MIC_FAILURE);
                }
            }
            opcode => panic!("a virtual controller does not answer command {opcode:#06x}"),
        }
    }

    /// Send a scanner what the other advertises. Once for each time either starts.
    fn advertise(&self) {
        for (side, other) in [(0, 1), (1, 0)] {
            let Side { advertising: Some(random), data, .. } = &self.sides[other] else { continue };
            if self.sides[side].scanning {
                let mut event = vec![0x02, 1, 0, u8::from(*random)];
                event.extend(self.sides[other].address(*random));
                event.push(data.len() as u8);
                event.extend(data);
                event.push(0xC8);
                self.event(side, 0x3E, &event);
            }
        }
    }

    /// Connect a side that asked for the other's advertised address.
    fn meet(&mut self) {
        for (side, other) in [(0, 1), (1, 0)] {
            let Some(random) = self.sides[other].advertising else { continue };
            let wanted = (u8::from(random), self.sides[other].address(random));
            if self.link.is_some() || self.sides[side].connecting != Some(wanted) {
                continue;
            }
            self.sides[side].connecting = None;
            if let Some(how) = self.unanswered.take() {
                self.leave(side, how, wanted);
                continue;
            }
            self.sides[other].advertising = None;
            self.handle += 1;
            self.link = Some(LinkUp { handle: self.handle, central: side, key: None });
            self.connection_complete(side, 0, self.handle, 0, wanted);
            self.connection_complete(other, 0, self.handle, 1, (0, self.sides[side].public));
        }
    }

    /// Tell `side` that the peer it was connecting to never answered.
    fn leave(&mut self, side: usize, how: Unanswered, peer: (u8, [u8; 6])) {
        self.handle += 1;
        let [low, high] = self.handle.to_le_bytes();
        match how {
            Unanswered::EndedAfterUp => {
                self.connection_complete(side, 0, self.handle, 0, peer);
                self.event(side, 0x05, &[0, low, high, NEVER_ESTABLISHED]);
            }
            Unanswered::Failed => {
                self.connection_complete(side, NEVER_ESTABLISHED, 0, 0, peer);
            }
        }
    }

    fn connection_complete(
        &self,
        side: usize,
        status: u8,
        handle: u16,
        role: u8,
        (kind, address): (u8, [u8; 6]),
    ) {
        let mut event = vec![0x01, status];
        event.extend(handle.to_le_bytes());
        event.extend([role, kind]);
        event.extend(address);
        // 15 ms, no latency, 4 s, and the clock's accuracy.
        event.extend([12, 0, 0, 0, 0x90, 0x01, 0]);
        self.event(side, 0x3E, &event);
    }

    /// End the link, each side with its own reason.
    fn end_link(&mut self, first: u8, second: u8) {
        let Some(link) = self.link.take() else { return };
        self.held = None;
        let [low, high] = link.handle.to_le_bytes();
        self.event(0, 0x05, &[0, low, high, first]);
        self.event(1, 0x05, &[0, low, high, second]);
    }

    fn data(&mut self, side: usize, mut bytes: Vec<u8>) {
        let Some(link) = &self.link else { return };
        // An Exchange MTU Request on the attribute channel.
        let exchanges_mtu = bytes.get(6..9) == Some(&[4, 0, 2]);
        if side == link.central && exchanges_mtu && std::mem::take(&mut self.kicks_at_mtu) {
            let (central, peripheral) = (REMOTE_USER, LOCAL_HOST);
            return if side == 0 {
                self.end_link(central, peripheral)
            } else {
                self.end_link(peripheral, central)
            };
        }
        // A host sends a start as not flushable, and a controller delivers it as flushable.
        if bytes[1] & 0x30 == 0 {
            bytes[1] |= 0x20;
        }
        let [low, high] = link.handle.to_le_bytes();
        self.send(1 - side, PacketKind::AclData, bytes);
        self.event(side, 0x13, &[1, low, high, 1, 0]);
    }
}

impl Side {
    fn address(&self, random: bool) -> [u8; 6] {
        if random { self.random } else { self.public }
    }
}
