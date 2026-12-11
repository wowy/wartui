//! The bench check of `UsbHci` on a Linux host's one Bluetooth adapter, with the kernel's driver
//! unbound from it and a wartui device advertising nearby. It switches the adapter off and on,
//! sends data both ways in the controller's loopback, scans for the device, and leaves the adapter
//! switched off, ready to be bound again.
//!
//! Each step prints the milliseconds since the start and PASS or FAIL, and any FAIL makes the exit
//! code 1. It prints no address whole, and no other device's at all.

fn main() -> std::process::ExitCode {
    #[cfg(target_os = "linux")]
    return check::main();
    #[cfg(not(target_os = "linux"))]
    {
        eprintln!("hci_check runs on Linux only");
        std::process::ExitCode::FAILURE
    }
}

#[cfg(target_os = "linux")]
mod check {
    use std::collections::BTreeMap;
    use std::fmt::Display;
    use std::process::ExitCode;
    use std::time::Duration;

    use bt_hci_transport::{
        PacketKind, PacketToController, PacketToHost, ReadHciError, Transport as _,
    };
    use embedded_io::ReadExactError;
    use tokio::time::{Instant, timeout, timeout_at};
    use wartui_proto::ble::{ID_UUID, advertised_octets};
    use wartui_usb::hci::ACL_DATA_MAX;
    use wartui_usb::{UsbHci, adapters};

    const RESET: u16 = 0x0c03;
    const SET_EVENT_MASK: u16 = 0x0c01;
    const READ_BUFFER_SIZE: u16 = 0x1005;
    const READ_BD_ADDR: u16 = 0x1009;
    const WRITE_LOOPBACK_MODE: u16 = 0x1802;
    const LE_SET_SCAN_PARAMETERS: u16 = 0x200b;
    const LE_SET_SCAN_ENABLE: u16 = 0x200c;

    const CONNECTION_COMPLETE: u8 = 0x03;
    const COMMAND_COMPLETE: u8 = 0x0e;
    const COMPLETED_PACKETS: u8 = 0x13;
    const LE_META: u8 = 0x3e;
    const LE_ADVERTISING_REPORT: u8 = 0x02;

    /// The default events and LE Meta, which a reset leaves masked.
    const EVENT_MASK: u64 = 0x2000_1fff_ffff_ffff;
    /// The bulk endpoint's packet size at high speed.
    const BULK_PACKET: usize = 512;
    const ACL_HEADER: usize = 4;

    const ANSWER_WAIT: Duration = Duration::from_secs(3);
    const COLD_WAIT: Duration = Duration::from_secs(2);
    const SCAN: Duration = Duration::from_secs(5);

    type Outcome = Result<String, String>;

    struct Command(Vec<u8>);

    impl Command {
        fn new(opcode: u16, parameters: &[u8]) -> Self {
            let mut bytes = opcode.to_le_bytes().to_vec();
            bytes.push(parameters.len() as u8);
            bytes.extend_from_slice(parameters);
            Self(bytes)
        }
    }

    struct Acl(Vec<u8>);

    impl Acl {
        /// The start of a packet that the controller may flush, as a host sends one.
        fn new(handle: u16, data: &[u8]) -> Self {
            let mut bytes = (handle | 0x2000).to_le_bytes().to_vec();
            bytes.extend((data.len() as u16).to_le_bytes());
            bytes.extend_from_slice(data);
            Self(bytes)
        }
    }

    macro_rules! to_controller {
        ($packet:ty, $kind:expr) => {
            impl PacketToController for $packet {
                const KIND: PacketKind = $kind;

                fn size(&self) -> usize {
                    self.0.len()
                }

                fn write_hci<W: embedded_io::Write>(&self, mut writer: W) -> Result<(), W::Error> {
                    writer.write_all(&self.0)
                }

                async fn write_hci_async<W: embedded_io_async::Write>(
                    &self,
                    mut writer: W,
                ) -> Result<(), W::Error> {
                    writer.write_all(&self.0).await
                }
            }
        };
    }
    to_controller!(Command, PacketKind::Cmd);
    to_controller!(Acl, PacketKind::AclData);

    /// A packet from the controller, header included.
    #[derive(Debug)]
    struct Received<'a> {
        kind: PacketKind,
        bytes: &'a [u8],
    }

    impl<'a> PacketToHost<'a> for Received<'a> {
        fn read_hci<R: embedded_io::Read>(
            kind: PacketKind,
            data: &mut R,
            buf: &'a mut [u8],
        ) -> Result<Self, ReadHciError<R::Error>> {
            let mut len = 0;
            while len < buf.len() {
                match data.read(&mut buf[len..]) {
                    Ok(0) => return Ok(Self { kind, bytes: &buf[..len] }),
                    Ok(read) => len += read,
                    Err(e) => return Err(ReadHciError::Read(ReadExactError::Other(e))),
                }
            }
            Err(ReadHciError::BufferTooSmall)
        }

        async fn read_hci_async<R: embedded_io_async::Read>(
            kind: PacketKind,
            data: &mut R,
            buf: &'a mut [u8],
        ) -> Result<Self, ReadHciError<R::Error>> {
            let mut len = 0;
            while len < buf.len() {
                match data.read(&mut buf[len..]).await {
                    Ok(0) => return Ok(Self { kind, bytes: &buf[..len] }),
                    Ok(read) => len += read,
                    Err(e) => return Err(ReadHciError::Read(ReadExactError::Other(e))),
                }
            }
            Err(ReadHciError::BufferTooSmall)
        }
    }

    struct Report {
        start: Instant,
        failed: bool,
    }

    impl Report {
        /// Print a step's outcome, and say whether it passed.
        fn step(&mut self, name: &str, outcome: Result<impl Display, impl Display>) -> bool {
            let ms = self.start.elapsed().as_millis();
            match &outcome {
                Ok(detail) => println!("{ms:7} ms  PASS  {name}: {detail}"),
                Err(why) => println!("{ms:7} ms  FAIL  {name}: {why}"),
            }
            self.failed |= outcome.is_err();
            outcome.is_ok()
        }
    }

    #[tokio::main(flavor = "current_thread")]
    pub async fn main() -> ExitCode {
        let mut report = Report { start: Instant::now(), failed: false };
        run(&mut report).await;
        println!("{}", if report.failed { "FAILED" } else { "PASSED" });
        if report.failed { ExitCode::FAILURE } else { ExitCode::SUCCESS }
    }

    async fn run(report: &mut Report) {
        let mut hci = match open().await {
            Ok((hci, detail)) => {
                report.step("open", Ok::<_, String>(detail));
                hci
            }
            Err(why) => {
                report.step("open", Err::<String, _>(why));
                return;
            }
        };
        report.step("cold", cold(&hci).await);
        let on = hci.power_on().await;
        if report.step("power on", on.map(|()| "switched on and reset"))
            && report.step("reset", reset(&hci).await)
        {
            report.step("address", address(&hci).await);
            report.step("loopback", loopback(&hci).await);
            report.step("scan", scan(&hci).await);
        }
        let off = hci.power_off().await;
        report.step("power off", off.map(|()| "switched off, no answer left"));
    }

    async fn open() -> Result<(UsbHci, String), String> {
        let found = adapters().await.map_err(text)?;
        let [adapter] = found.as_slice() else {
            return Err(format!("{} Bluetooth adapters found, and it takes one", found.len()));
        };
        let detail = format!(
            "{:04x}:{:04x} at {}",
            adapter.vendor_id(),
            adapter.product_id(),
            adapter.sysfs_name()
        );
        let hci = adapter.open().await.map_err(|e| format!("{detail}: {e}"))?;
        Ok((hci, detail))
    }

    /// Switch the controller off, and prove it: a reset goes unanswered.
    async fn cold(hci: &UsbHci) -> Outcome {
        hci.power_off().await.map_err(text)?;
        send(hci, RESET, &[]).await?;
        let mut buf = [0; 260];
        match timeout(COLD_WAIT, hci.read::<Received>(&mut buf)).await {
            Err(_) => Ok(format!("no answer to a reset in {} s", COLD_WAIT.as_secs())),
            Ok(Ok(_)) => Err("the controller answered a reset while switched off".to_owned()),
            Ok(Err(e)) => Err(text(e)),
        }
    }

    async fn reset(hci: &UsbHci) -> Outcome {
        ask(hci, RESET, &[]).await?;
        Ok("answered".to_owned())
    }

    async fn address(hci: &UsbHci) -> Outcome {
        match ask(hci, READ_BD_ADDR, &[]).await?.as_slice() {
            // Least significant octet first.
            &[last, before, _, _, _, _] => Ok(format!("{before:02X}:{last:02X}")),
            other => Err(format!("an address of {} octets", other.len())),
        }
    }

    /// Send three packets through the controller's own loopback and read them back.
    async fn loopback(hci: &UsbHci) -> Outcome {
        let &[low, high, ..] = ask(hci, READ_BUFFER_SIZE, &[]).await?.as_slice() else {
            return Err("no buffer size".to_owned());
        };
        let largest = usize::from(u16::from_le_bytes([low, high])).min(ACL_DATA_MAX);
        let echoed = echo(hci, largest).await;
        // Left as it was found, whatever the echo did.
        let off = ask(hci, WRITE_LOOPBACK_MODE, &[0]).await;
        let reset = ask(hci, RESET, &[]).await;
        let detail = echoed?;
        off?;
        reset?;
        Ok(detail)
    }

    async fn echo(hci: &UsbHci, largest: usize) -> Outcome {
        let multiple = BULK_PACKET - ACL_HEADER;
        if largest < multiple {
            return Err(format!("the buffer holds {largest} bytes, under one USB packet"));
        }
        let handle = enter_loopback(hci).await?;
        // A small one, one that ends in a full USB packet, and the longest the buffer allows.
        let packets: Vec<Acl> = [8, multiple, largest]
            .into_iter()
            .zip(1u8..)
            .map(|(len, seed)| {
                let data: Vec<u8> = (0..len).map(|i| (i as u8).wrapping_mul(seed)).collect();
                Acl::new(handle, &data)
            })
            .collect();
        for packet in &packets {
            timeout(ANSWER_WAIT, hci.write(packet))
                .await
                .map_err(|_| format!("a write of {} bytes did not complete", packet.0.len()))?
                .map_err(text)?;
        }
        let (mut echoed, mut completed) = (0, 0);
        let until = Instant::now() + ANSWER_WAIT;
        let mut buf = [0; 2048];
        while echoed < packets.len() || completed < packets.len() {
            let Ok(read) = timeout_at(until, hci.read::<Received>(&mut buf)).await else {
                return Err(format!("{echoed} of 3 echoed, {completed} of 3 completed"));
            };
            let received = read.map_err(text)?;
            match (received.kind, received.bytes) {
                (PacketKind::AclData, bytes) => {
                    // The flags beside the handle may differ. The rest may not.
                    let sent = &packets.get(echoed).ok_or("more echoed than sent")?.0;
                    if handle_of(bytes) != Some(handle) || bytes.get(2..) != sent.get(2..) {
                        return Err(format!("echo {} is not what was sent", echoed + 1));
                    }
                    echoed += 1;
                }
                (PacketKind::Event, [COMPLETED_PACKETS, _, _, entries @ ..]) => {
                    completed += entries
                        .as_chunks()
                        .0
                        .iter()
                        .filter(|entry: &&[u8; 4]| handle_of(*entry) == Some(handle))
                        .map(|&[_, _, low, high]| usize::from(u16::from_le_bytes([low, high])))
                        .sum::<usize>();
                }
                _ => {}
            }
        }
        let lengths: Vec<_> = packets.iter().map(|packet| packet.0.len().to_string()).collect();
        Ok(format!("packets of {} bytes echoed and completed", lengths.join(", ")))
    }

    /// Turn local loopback on, and return the ACL connection handle it gives.
    async fn enter_loopback(hci: &UsbHci) -> Result<u16, String> {
        send(hci, WRITE_LOOPBACK_MODE, &[1]).await?;
        let (mut handle, mut answered) = (None, false);
        let until = Instant::now() + ANSWER_WAIT;
        let mut buf = [0; 2048];
        loop {
            if let (Some(handle), true) = (handle, answered) {
                return Ok(handle);
            }
            let received = timeout_at(until, hci.read::<Received>(&mut buf))
                .await
                .map_err(|_| "loopback gave no ACL connection".to_owned())?
                .map_err(text)?;
            match received.bytes {
                // Status 0 and link type 1, ACL; the others are its three voice links.
                [CONNECTION_COMPLETE, _, 0, low, high, _, _, _, _, _, _, 1, ..] => {
                    handle = handle.or(handle_of(&[*low, *high]));
                }
                bytes => {
                    if let Some(status) = completion(bytes, WRITE_LOOPBACK_MODE) {
                        status?;
                        answered = true;
                    }
                }
            }
        }
    }

    /// Scan passively for wartui devices.
    async fn scan(hci: &UsbHci) -> Outcome {
        ask(hci, SET_EVENT_MASK, &EVENT_MASK.to_le_bytes()).await?;
        // Passive, a 60 ms window in every 60 ms, from the public address, accepting all.
        ask(hci, LE_SET_SCAN_PARAMETERS, &[0, 0x60, 0, 0x60, 0, 0, 0]).await?;
        ask(hci, LE_SET_SCAN_ENABLE, &[1, 0]).await?;
        let mut devices: BTreeMap<[u8; 2], u32> = BTreeMap::new();
        let mut reports = 0;
        let until = Instant::now() + SCAN;
        let mut buf = [0; 2048];
        while let Ok(read) = timeout_at(until, hci.read::<Received>(&mut buf)).await {
            let received = read.map_err(text)?;
            let [LE_META, _, LE_ADVERTISING_REPORT, _, rest @ ..] = received.bytes else {
                continue;
            };
            let mut rest = rest;
            // The report's type, its address's type and address, its data and its signal.
            while let [_, _, _, _, _, _, _, _, len, after @ ..] = rest {
                let Some((data, next)) = after.split_at_checked(usize::from(*len)) else { break };
                reports += 1;
                if let Some(octets) = device_octets(data) {
                    *devices.entry(octets).or_default() += 1;
                }
                rest = next.get(1..).unwrap_or_default();
            }
        }
        ask(hci, LE_SET_SCAN_ENABLE, &[0, 0]).await?;
        if devices.is_empty() {
            return Err(format!("no wartui device in {reports} reports"));
        }
        let heard: Vec<_> =
            devices.iter().map(|([a, b], count)| format!("{a:02X}:{b:02X} x{count}")).collect();
        Ok(format!("{} in {reports} reports", heard.join(", ")))
    }

    /// The last two octets a wartui device advertises, from an advertisement's structures.
    fn device_octets(mut data: &[u8]) -> Option<[u8; 2]> {
        while let &[len, ref rest @ ..] = data {
            let (structure, next) = rest.split_at_checked(usize::from(len))?;
            // Service data under a 16-bit UUID.
            if let &[0x16, low, high, ref id @ ..] = structure
                && u16::from_le_bytes([low, high]) == ID_UUID
            {
                return advertised_octets(Some(id));
            }
            data = next;
        }
        None
    }

    /// The connection handle that starts `bytes`, without the flags above it.
    fn handle_of(bytes: &[u8]) -> Option<u16> {
        let &[low, high, ..] = bytes else { return None };
        Some(u16::from_le_bytes([low, high]) & 0x0fff)
    }

    /// What `event` returns for `opcode`, past its status, when it is that command's completion.
    fn completion(event: &[u8], opcode: u16) -> Option<Result<Vec<u8>, String>> {
        let &[COMMAND_COMPLETE, _, _, low, high, status, ref returned @ ..] = event else {
            return None;
        };
        if u16::from_le_bytes([low, high]) != opcode {
            return None;
        }
        Some(match status {
            0 => Ok(returned.to_vec()),
            _ => Err(format!("command {opcode:#06x} failed with status {status:#04x}")),
        })
    }

    async fn send(hci: &UsbHci, opcode: u16, parameters: &[u8]) -> Result<(), String> {
        hci.write(&Command::new(opcode, parameters)).await.map_err(text)
    }

    /// Send a command and wait for its completion, passing over everything else.
    async fn ask(hci: &UsbHci, opcode: u16, parameters: &[u8]) -> Result<Vec<u8>, String> {
        send(hci, opcode, parameters).await?;
        let until = Instant::now() + ANSWER_WAIT;
        let mut buf = [0; 2048];
        loop {
            let received = timeout_at(until, hci.read::<Received>(&mut buf))
                .await
                .map_err(|_| format!("command {opcode:#06x} was not answered"))?
                .map_err(text)?;
            if received.kind == PacketKind::Event
                && let Some(answer) = completion(received.bytes, opcode)
            {
                return answer;
            }
        }
    }

    fn text(e: impl Display) -> String {
        e.to_string()
    }
}
