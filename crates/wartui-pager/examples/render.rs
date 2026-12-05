//! Every screen drawn from the test fixtures and written as a PNG, so a reviewer or an agent sees
//! the Pager's screens without one:
//!
//!   cargo run -p wartui-pager --example render -- OUT_DIR
//!
//! Each goes through `screen::draw` and the device's own painter onto a kept `FakeBackend`, and is
//! read back as the logical 480×222 frame (`Pager::frame`). It never opens the device.

#[path = "../tests/common/mod.rs"]
mod common;

use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};

use common::{fleet_of, longest_view, view, with_each_fault, with_sky};
use pagerctl::{Config, FakeBackend, Pager};
use wartui_app::view::View;
use wartui_pager::device::paint;
use wartui_pager::fonts::Fonts;
use wartui_pager::screen::{self, HEIGHT, WIDTH};
use wartui_pager::ui::{Screen, UiState};
use wartui_proto::bus::NodeBoard;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let Some(out) = std::env::args_os().nth(1).map(PathBuf::from) else {
        return Err("usage: render OUT_DIR".into());
    };
    std::fs::create_dir_all(&out)?;
    let fonts = Fonts::load()?;
    // Fake, and the takeover is someone else's: nothing reaches a device.
    let mut pager =
        Pager::with_backend(FakeBackend::new(), Config { external_takeover: true, fake: true })?;

    let fleet = view(&fleet_of(14, NodeBoard::Carrier14));
    let bare = view(&fleet_of(7, NodeBoard::NoCarrier));
    let one = view(&fleet_of(1, NodeBoard::Carrier14));
    let empty = view(&fleet_of(0, NodeBoard::Carrier14));
    let longest = longest_view();
    let sky = view(&with_sky(30));
    let faulted = with_each_fault().into_iter().nth(3).expect("a link fault");
    let mut refused = UiState::new();
    refused.refused("creating wartui-2026-12-05-09-20-00.db: the file exists".to_owned());

    let shots: Vec<(&str, UiState, Option<&View>)> = vec![
        ("home", UiState::new(), None),
        ("home-refused", refused, None),
        ("fleet-14", UiState::at(Screen::Fleet { selected: 2 }), Some(&fleet)),
        ("fleet-7-no-carrier", UiState::at(Screen::Fleet { selected: 0 }), Some(&bare)),
        ("fleet-1", UiState::at(Screen::Fleet { selected: 0 }), Some(&one)),
        ("fleet-0", UiState::at(Screen::Fleet { selected: 0 }), Some(&empty)),
        ("fleet-link-down", UiState::at(Screen::Fleet { selected: 0 }), Some(&faulted)),
        ("fleet-longest", UiState::at(Screen::Fleet { selected: 5 }), Some(&longest)),
        ("node-rebooted", UiState::at(Screen::Node { index: 2 }), Some(&fleet)),
        ("node-pending", UiState::at(Screen::Node { index: 1 }), Some(&fleet)),
        ("node-needs-update", UiState::at(Screen::Node { index: 9 }), Some(&fleet)),
        ("node-longest", UiState::at(Screen::Node { index: 0 }), Some(&longest)),
        ("menu", UiState::at(Screen::Menu { cursor: 0 }), Some(&fleet)),
        ("gps", UiState::at(Screen::Gps), Some(&sky)),
        ("gps-off", UiState::at(Screen::Gps), Some(&fleet)),
        ("faults", UiState::at(Screen::Faults { scroll: 0 }), Some(&longest)),
        ("faults-scrolled", UiState::at(Screen::Faults { scroll: 17 }), Some(&longest)),
        ("stopping", UiState::at(Screen::Stopping), Some(&fleet)),
    ];
    for (name, ui, view) in shots {
        let frame = screen::draw(&ui, view, &fonts);
        paint(&mut pager, &frame, &fonts);
        let path = out.join(format!("{name}.png"));
        write_png(&path, &pager.frame())?;
        println!("{}", path.display());
    }
    Ok(())
}

/// `frame`, logical RGB565 row-major, as an 8-bit RGB PNG at `path`.
fn write_png(path: &Path, frame: &[u16]) -> Result<(), Box<dyn std::error::Error>> {
    let rgb: Vec<u8> = frame
        .iter()
        .flat_map(|&px| {
            let (r, g, b) = ((px >> 11) & 0x1F, (px >> 5) & 0x3F, px & 0x1F);
            // Each channel widened to eight bits, its top bits repeated into the bottom.
            [(r << 3) | (r >> 2), (g << 2) | (g >> 4), (b << 3) | (b >> 2)].map(|c| c as u8)
        })
        .collect();
    let mut encoder = png::Encoder::new(
        BufWriter::new(File::create(path)?),
        u32::try_from(WIDTH)?,
        u32::try_from(HEIGHT)?,
    );
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header()?.write_image_data(&rgb)?;
    Ok(())
}
