// Linker setup for esp-hal, taken from `esp-generate` 1.3.0's template. The
// `linker_be_nice` hook turns the linker's undefined-symbol errors into the
// advice you actually need, which is worth keeping verbatim so it stays easy to
// diff against upstream.

fn main() {
    linker_be_nice();
    check_phy_version();
    silence_mac();
    wrap_calibration();
    // make sure linkall.x is the last linker script (otherwise might cause problems with flip-link)
    println!("cargo:rustc-link-arg=-Tlinkall.x");
}

/// Sends the Wi-Fi driver's calls to the two functions that let the MAC answer frames to
/// `src/silence.rs`, whose `//!` says why. `--wrap` of a symbol the driver does not define is
/// silent, so the wrappers refer to the originals, and the link fails without them.
fn silence_mac() {
    for function in ["hal_mac_set_addr", "hal_mac_rx_set_policy"] {
        println!("cargo:rustc-link-arg-bin=wartui-node-fw=--wrap={function}");
    }
}

/// Sends the PHY library's calls to its receive I/Q calibration to `src/calibrate.rs`, which skips
/// it while it calibrates the receiver again. The wrapper refers to the original, as above.
fn wrap_calibration() {
    println!("cargo:rustc-link-arg-bin=wartui-node-fw=--wrap=phy_set_rx_gain_cal_iq");
}

/// The `esp-wifi-sys-esp32c5` whose PHY library `src/calibrate.rs` was read from.
const PHY_VERSION: &str = "0.4.0";

/// Fails the build unless `Cargo.lock` holds one `esp-wifi-sys-esp32c5`, at [`PHY_VERSION`].
/// `src/calibrate.rs` writes to the PHY library's own state by offset, and nothing else would
/// notice the library changing under it.
fn check_phy_version() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=Cargo.lock");
    let lock = std::fs::read_to_string("Cargo.lock").expect("Cargo.lock is readable");
    let versions: Vec<&str> = lock
        .split("[[package]]")
        .filter(|package| {
            package.lines().any(|line| line.trim() == r#"name = "esp-wifi-sys-esp32c5""#)
        })
        .filter_map(|package| {
            package.lines().find_map(|line| line.trim().strip_prefix("version = "))
        })
        .map(|version| version.trim_matches('"'))
        .collect();
    assert!(
        versions == [PHY_VERSION],
        "Cargo.lock resolves esp-wifi-sys-esp32c5 to {versions:?}, and src/calibrate.rs holds for \
         {PHY_VERSION} alone. Disassemble the new libphy.a and check the phy_param offsets, the \
         30-unit gate and the arguments of phy_set_rx_gain_cal_iq against src/calibrate.rs, then \
         change PHY_VERSION in build.rs."
    );
}

fn linker_be_nice() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() > 1 {
        let kind = &args[1];
        let what = &args[2];

        match kind.as_str() {
            "undefined-symbol" => match what.as_str() {
                what if what.starts_with("_defmt_") => {
                    eprintln!();
                    eprintln!(
                        "💡 `defmt` not found - make sure `defmt.x` is added as a linker script and you have included `use defmt_rtt as _;`"
                    );
                    eprintln!();
                }
                "_stack_start" => {
                    eprintln!();
                    eprintln!("💡 Is the linker script `linkall.x` missing?");
                    eprintln!();
                }
                what if what.starts_with("esp_rtos_") => {
                    eprintln!();
                    eprintln!(
                        "💡 `esp-radio` has no scheduler enabled. Make sure you have initialized `esp-rtos` or provided an external scheduler."
                    );
                    eprintln!();
                }
                "embedded_test_linker_file_not_added_to_rustflags" => {
                    eprintln!();
                    eprintln!(
                        "💡 `embedded-test` not found - make sure `embedded-test.x` is added as a linker script for tests"
                    );
                    eprintln!();
                }
                "free"
                | "malloc"
                | "calloc"
                | "get_free_internal_heap_size"
                | "malloc_internal"
                | "realloc_internal"
                | "calloc_internal"
                | "free_internal" => {
                    eprintln!();
                    eprintln!(
                        "💡 Did you forget the `esp-alloc` dependency or didn't enable the `compat` feature on it?"
                    );
                    eprintln!();
                }
                _ => (),
            },
            // we don't have anything helpful for "missing-lib" yet
            _ => {
                std::process::exit(1);
            }
        }

        std::process::exit(0);
    }

    println!(
        "cargo:rustc-link-arg=--error-handling-script={}",
        std::env::current_exe().unwrap().display()
    );
}
