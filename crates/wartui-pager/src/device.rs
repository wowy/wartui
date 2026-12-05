//! The Pager itself, on two threads of its own, because every pagerctl call that reaches the
//! hardware runs a firmware command or sleeps, and none may block a tokio worker.
//!
//! **The paint thread owns the [`Pager`].** It takes [`Request`]s from a std channel: frames,
//! status LED settings and vibrations. It paints only the newest frame queued, since a frame
//! older than the next is never worth showing, and skips one equal to the last it showed. A
//! [`Request::Stop`] ends it, and the `Pager`'s drop closes the input and gives the screen back
//! (`UI_RELEASE`).
//!
//! **The input thread blocks on the `Pager`'s [`InputHandle`]** and forwards each press into a
//! tokio channel. It ends when the handle closes, which the `Pager`'s drop does, or when no one
//! reads the channel any more. [`Device::stop`] joins both, so the screen is released before the
//! process exits.

use std::sync::mpsc;
use std::thread::{self, JoinHandle};

use pagerctl::{Backend, Buttons, Color, EventKind, InputHandle, Pager};

use crate::fonts::Fonts;
use crate::screen::{Frame, Item};

/// What the paint thread does.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    /// Show this frame.
    Frame(Frame),
    /// Set the firmware status LED (`LED state [pattern]`).
    Led {
        /// A color or state, such as `R` or `G`.
        state: String,
        /// The firmware's pattern, such as `SOLID`.
        pattern: Option<String>,
    },
    /// Run the vibration motor for about this many milliseconds.
    Vibrate(u32),
    /// Give the screen back and end.
    Stop,
}

/// The Pager's two threads.
#[derive(Debug)]
pub struct Device {
    requests: mpsc::Sender<Request>,
    paint: JoinHandle<()>,
    input: JoinHandle<()>,
}

impl Device {
    /// Hand `pager` to the paint thread, drawing with `fonts`, and forward its presses into
    /// `buttons`.
    #[must_use]
    pub fn spawn<B: Backend + Send + 'static>(
        pager: Pager<B>,
        fonts: Fonts,
        buttons: tokio::sync::mpsc::Sender<Buttons>,
    ) -> Self {
        let handle = pager.input();
        let (requests, queue) = mpsc::channel();
        let paint = thread::spawn(move || paint_loop(pager, &fonts, &queue));
        let input = thread::spawn(move || input_loop(&handle, &buttons));
        Self { requests, paint, input }
    }

    /// Queue `request` for the paint thread. One sent after the thread has ended goes nowhere.
    pub fn send(&self, request: Request) {
        let _ = self.requests.send(request);
    }

    /// Give the screen back and join both threads.
    pub fn stop(self) {
        self.send(Request::Stop);
        if self.paint.join().is_err() {
            tracing::error!("the paint thread panicked");
        }
        if self.input.join().is_err() {
            tracing::error!("the input thread panicked");
        }
    }
}

/// Serve `queue` until a [`Request::Stop`] or until every sender is gone, then drop `pager`.
fn paint_loop<B: Backend>(mut pager: Pager<B>, fonts: &Fonts, queue: &mpsc::Receiver<Request>) {
    let mut shown: Option<Frame> = None;
    while let Ok(first) = queue.recv() {
        let mut frame = None;
        let mut stop = false;
        // Everything queued behind it too, so a slow paint never falls behind the view.
        for request in std::iter::once(first).chain(queue.try_iter()) {
            match request {
                Request::Frame(next) => frame = Some(next),
                Request::Led { state, pattern } => pager.led_status(&state, pattern.as_deref()),
                Request::Vibrate(ms) => pager.vibrate(ms),
                Request::Stop => {
                    stop = true;
                    break;
                }
            }
        }
        if let Some(frame) = frame
            && shown.as_ref() != Some(&frame)
        {
            paint(&mut pager, &frame, fonts);
            if let Err(error) = pager.flip() {
                tracing::warn!(%error, "showing a frame");
            }
            shown = Some(frame);
        }
        if stop {
            break;
        }
    }
}

/// Forward each press `handle` reads into `buttons`, until the handle closes or no one reads.
fn input_loop(handle: &InputHandle, buttons: &tokio::sync::mpsc::Sender<Buttons>) {
    while let Some(event) = handle.wait_event(None) {
        if event.kind == EventKind::Press && buttons.blocking_send(event.button).is_err() {
            break;
        }
        if handle.is_closed() {
            break;
        }
    }
}

/// Draw `frame` into `pager`'s back buffer over black, without showing it.
pub fn paint<B: Backend>(pager: &mut Pager<B>, frame: &Frame, fonts: &Fonts) {
    pager.clear(Color::BLACK);
    for item in &frame.items {
        match item {
            Item::Fill { x, y, w, h, color } => pager.fill_rect(*x, *y, *w, *h, *color),
            Item::Line { x0, y0, x1, y1, color } => pager.line(*x0, *y0, *x1, *y1, *color),
            Item::Text { x, y, text, color, size, .. } => {
                pager.draw_ttf(*x, *y, text, *color, fonts.font(), f64::from(*size));
            }
        }
    }
}
