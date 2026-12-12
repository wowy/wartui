//! The bench check of `CentralRadio` over `UsbHci`, on a Linux host's one Bluetooth adapter with
//! the kernel's driver unbound from it and a wartui device advertising nearby.
//!
//! ```text
//! link pair <AA:BB> <bond-file>
//! link stream <AA:BB> <bond-file> <secs> [--no-close]
//! ```
//!
//! `AA:BB` is the device's last two octets. `pair` finds the device by a scan, pairs with it while
//! its pairing window is open, and saves the bond. `stream` runs the link driver over the radio for
//! `secs` from the device's `Ready`, asks for its status every 5 s, and reports what arrived.
//! With `--no-close` it streams until it is killed, to see what a host that died with its link up
//! leaves behind.
//!
//! Each step prints the milliseconds since the start. The last line is PASSED or FAILED, and a
//! failure makes the exit code 1. Whatever fails, the radio is stopped and the adapter switched
//! off. It prints no address whole, and no key.

fn main() -> std::process::ExitCode {
    #[cfg(target_os = "linux")]
    return check::main();
    #[cfg(not(target_os = "linux"))]
    {
        eprintln!("link runs on Linux only");
        std::process::ExitCode::FAILURE
    }
}

#[cfg(target_os = "linux")]
mod check {
    use std::collections::BTreeMap;
    use std::fmt::{self, Display, Write as _};
    use std::process::ExitCode;
    use std::sync::Arc;
    use std::time::Duration;

    use futures_util::StreamExt as _;
    use tokio::time::{Instant, timeout_at};
    use wartui_bridge::ble::BleTransport;
    use wartui_bridge::pipe::Radio as _;
    use wartui_bridge::spec::BridgeSpec;
    use wartui_bridge::{LinkEvent, LinkHandle};
    use wartui_central::{BondStore, CentralRadio};
    use wartui_proto::link::{BridgeToHost, HostToBridge, MAX_FRAME, encode_frame};
    use wartui_usb::{UsbHci, adapters};

    const USAGE: &str = "usage: link pair <AA:BB> <bond-file>
       link stream <AA:BB> <bond-file> <secs> [--no-close]";
    const SCAN_WITHIN: Duration = Duration::from_secs(15);
    const CONNECT_WITHIN: Duration = Duration::from_secs(45);
    const STATUS_EVERY: Duration = Duration::from_secs(5);

    struct Args {
        octets: [u8; 2],
        bonds: String,
        job: Job,
    }

    enum Job {
        Pair,
        /// For this long, or until killed.
        Stream(Option<Duration>),
    }

    fn args() -> Option<Args> {
        let mut args: Vec<String> = std::env::args().skip(1).collect();
        let no_close = args.iter().position(|arg| arg == "--no-close").map(|at| args.remove(at));
        let (device, bonds, job) = match args.as_slice() {
            [job, device, bonds] if job == "pair" && no_close.is_none() => {
                (device, bonds, Job::Pair)
            }
            [job, device, bonds, secs] if job == "stream" => {
                let held = Duration::from_secs(secs.parse().ok()?);
                (device, bonds, Job::Stream(no_close.is_none().then_some(held)))
            }
            _ => return None,
        };
        let (first, last) = device.split_once(':')?;
        let octet = |text| u8::from_str_radix(text, 16).ok();
        Some(Args { octets: [octet(first)?, octet(last)?], bonds: bonds.clone(), job })
    }

    struct Clock(Instant);

    impl Clock {
        fn say(&self, line: impl Display) {
            println!("{:7} ms  {line}", self.0.elapsed().as_millis());
        }
    }

    #[tokio::main(flavor = "current_thread")]
    pub async fn main() -> ExitCode {
        let Some(args) = args() else {
            eprintln!("{USAGE}");
            return ExitCode::FAILURE;
        };
        tracing_subscriber::fmt().with_writer(std::io::stderr).with_ansi(false).init();
        let clock = Clock(Instant::now());
        match run(&clock, &args).await {
            Ok(()) => {
                println!("PASSED");
                ExitCode::SUCCESS
            }
            Err(why) => {
                clock.say(format_args!("FAIL  {why}"));
                println!("FAILED");
                ExitCode::FAILURE
            }
        }
    }

    async fn run(clock: &Clock, args: &Args) -> Result<(), String> {
        let found = adapters().await.map_err(text)?;
        let [adapter] = found.as_slice() else {
            return Err(format!("{} Bluetooth adapters found, and it takes one", found.len()));
        };
        let mut hci = adapter.open().await.map_err(text)?;
        let powered = hci.power_on().await;
        let hci = Arc::new(hci);
        let done = match powered {
            Ok(()) => {
                clock.say("adapter switched on");
                with_radio(clock, args, &hci).await
            }
            Err(error) => Err(text(error)),
        };
        let off = hci.power_off().await;
        done?;
        off.map_err(text)?;
        clock.say("adapter switched off");
        Ok(())
    }

    async fn with_radio(clock: &Clock, args: &Args, hci: &Arc<UsbHci>) -> Result<(), String> {
        let bonds = BondStore::open(&args.bonds);
        clock.say(format_args!("{} bonds in the file", bonds.peers().len()));
        let radio = Arc::new(CentralRadio::start(Arc::clone(hci), bonds.clone()).map_err(text)?);
        let done = match args.job {
            Job::Pair => pair(clock, &radio, &bonds, args.octets).await,
            Job::Stream(held) => stream(clock, &radio, args.octets, held).await,
        };
        radio.stop().await;
        clock.say(format_args!("radio stopped, {} on the adapter", Arc::strong_count(hci)));
        done
    }

    async fn pair(
        clock: &Clock,
        radio: &CentralRadio,
        bonds: &BondStore,
        octets: [u8; 2],
    ) -> Result<(), String> {
        let mut sightings = radio.scan().await.map_err(text)?;
        let until = Instant::now() + SCAN_WITHIN;
        let peer = loop {
            let heard = timeout_at(until, sightings.next()).await;
            let heard = heard.map_err(|_| "the device was not heard".to_owned())?;
            let sighting = heard.ok_or("the scan ended")?;
            if sighting.octets == octets {
                break sighting.peer;
            }
        };
        clock.say("device heard");
        radio.stop_scan().await;
        radio.pair(&peer).await.map_err(text)?;
        if bonds.get(&peer).is_none() {
            return Err("paired, and no bond was saved".to_owned());
        }
        clock.say("paired, and the bond saved");
        Ok(())
    }

    async fn stream(
        clock: &Clock,
        radio: &Arc<CentralRadio>,
        octets: [u8; 2],
        held: Option<Duration>,
    ) -> Result<(), String> {
        let spec = BridgeSpec::Tail(octets.to_vec());
        let mut link =
            BleTransport::with_spec(Arc::clone(radio) as _, spec).start().map_err(text)?;
        let mut tally = Tally::default();
        let streamed = match connected(clock, &mut link).await {
            Ok(()) => hold(clock, &mut link, &mut tally, held).await,
            Err(why) => Err(why),
        };
        link.close().await;
        clock.say("link closed");
        streamed?;
        tally.verdict()
    }

    async fn connected(clock: &Clock, link: &mut LinkHandle) -> Result<(), String> {
        let started = Instant::now();
        loop {
            let event = timeout_at(started + CONNECT_WITHIN, link.recv()).await;
            match event.map_err(|_| "no connection in time")?.ok_or("the link driver ended")? {
                LinkEvent::Connected(info) => {
                    let took = started.elapsed().as_millis();
                    let version = info.fw_version;
                    clock.say(format_args!("connected in {took} ms, device firmware {version}"));
                    return Ok(());
                }
                LinkEvent::Incompatible { .. } => {
                    return Err("the device's firmware is another major".to_owned());
                }
                LinkEvent::Disconnected { reason, cause } => {
                    clock.say(format_args!("not connected ({cause:?}): {reason}"));
                }
                _ => {}
            }
        }
    }

    async fn hold(
        clock: &Clock,
        link: &mut LinkHandle,
        tally: &mut Tally,
        held: Option<Duration>,
    ) -> Result<(), String> {
        let started = Instant::now();
        let mut ask = tokio::time::interval(STATUS_EVERY);
        let ending = async {
            match held {
                Some(held) => tokio::time::sleep(held).await,
                None => std::future::pending().await,
            }
        };
        tokio::pin!(ending);
        tally.last = Some(started);
        loop {
            tokio::select! {
                () = &mut ending => break,
                _ = ask.tick() => {
                    if let Err(error) = link.send_urgent(HostToBridge::GetStatus) {
                        clock.say(format_args!("no status asked for: {error}"));
                    }
                }
                event = link.recv() => tally.note(clock, event.ok_or("the link driver ended")?),
            }
        }
        tally.heard(Instant::now());
        tally.print(clock, started.elapsed());
        Ok(())
    }

    #[derive(Default)]
    struct Tally {
        frames: BTreeMap<String, u32>,
        bytes: usize,
        garbled: u32,
        drops: u32,
        last: Option<Instant>,
        longest_gap: Duration,
    }

    impl Tally {
        fn heard(&mut self, now: Instant) {
            if let Some(last) = self.last.replace(now) {
                self.longest_gap = self.longest_gap.max(now - last);
            }
        }

        fn note(&mut self, clock: &Clock, event: LinkEvent) {
            match event {
                LinkEvent::Message(message) => {
                    self.heard(Instant::now());
                    *self.frames.entry(name(&message)).or_default() += 1;
                    let mut buf = [0; MAX_FRAME];
                    self.bytes += encode_frame(&message, &mut buf).unwrap_or_default();
                    if let BridgeToHost::Status { bluetooth: b, uptime_ms, .. } = message {
                        clock.say(format_args!(
                            "status at {uptime_ms} ms up: owner {:?}, bonds {}, central {:?}, {:?}",
                            b.owner, b.bonds, b.central, b.counters
                        ));
                    }
                }
                LinkEvent::Garbled(error) => {
                    self.garbled += 1;
                    clock.say(format_args!("a frame did not decode: {error}"));
                }
                LinkEvent::Disconnected { reason, cause } => {
                    self.drops += 1;
                    clock.say(format_args!("link down ({cause:?}): {reason}"));
                }
                LinkEvent::Connected(_) => clock.say("connected again, or the device restarted"),
                LinkEvent::Incompatible { .. } => clock.say("a Ready this host cannot read"),
                LinkEvent::Again(_) => {}
            }
        }

        fn print(&self, clock: &Clock, over: Duration) {
            let total: u32 = self.frames.values().sum();
            let secs = over.as_secs_f64().max(0.001);
            let kinds: Vec<_> =
                self.frames.iter().map(|(kind, count)| format!("{kind} {count}")).collect();
            clock.say(format_args!("{total} frames in {secs:.1} s: {}", kinds.join(", ")));
            clock.say(format_args!(
                "{:.1} frames/s, {:.0} bytes/s as framed, longest gap {} ms",
                f64::from(total) / secs,
                self.bytes as f64 / secs,
                self.longest_gap.as_millis()
            ));
            clock.say(format_args!("{} undecodable, {} drops", self.garbled, self.drops));
        }

        fn verdict(&self) -> Result<(), String> {
            if self.garbled > 0 || self.drops > 0 {
                return Err(format!("{} undecodable, {} drops", self.garbled, self.drops));
            }
            if !self.frames.contains_key("Status") {
                return Err("the device answered no status".to_owned());
            }
            Ok(())
        }
    }

    /// The message's variant: its `Debug` up to the first character no name holds, where the
    /// formatting stops.
    fn name(message: &BridgeToHost) -> String {
        struct Name(String);

        impl fmt::Write for Name {
            fn write_str(&mut self, text: &str) -> fmt::Result {
                let end = text.find(|c: char| !c.is_alphanumeric());
                self.0.push_str(&text[..end.unwrap_or(text.len())]);
                end.map_or(Ok(()), |_| Err(fmt::Error))
            }
        }

        let mut name = Name(String::new());
        let _ = write!(name, "{message:?}");
        name.0
    }

    fn text(error: impl Display) -> String {
        error.to_string()
    }
}
