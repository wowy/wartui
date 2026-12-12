//! The waker the stack runs under: one whose clones compare equal to it.
//!
//! **Without it an optimized build never sleeps.** embassy's wait slots and its timer queue keep a
//! clone of the last poll's waker, and ask [`Waker::will_wake`] whether the next poll's wakes the
//! same task. On a no, a slot wakes the waker it held, to let another task wait again. Here every
//! wait is one task's, so that wakes the task for its own next poll, forever: 95% of the Pager's
//! one core, with nothing to do.
//!
//! `will_wake` compares the address of the waker's vtable, and tokio's `block_on` makes its vtable
//! in a generic function, of which an optimized build may keep several copies. The waker it polls
//! with then names one copy and its clones another, so it equals none of them, though a clone does
//! equal its own clones. So [`with_steady_waker`] polls with such a clone. Tokio's task wakers have
//! one static vtable for this reason; `block_on`'s does not.
//!
//! A debug build has one copy, so the tests that guard this (`tests/integration/link.rs`, `rests`)
//! pass there with or without it. They can fail with `--release`, or with tokio alone optimized:
//!
//! ```sh
//! cargo test -p wartui-central --config profile.dev.package.tokio.opt-level=3 sleeps
//! ```

use std::future::{Future, poll_fn};
use std::pin::pin;
use std::ptr;
use std::task::{Context, RawWakerVTable, Waker};

/// The clones tried. The first is enough for the one build seen to need it.
const CLONES: usize = 8;

/// Run `work` with a waker that equals its own clones, in place of the one it is polled with. The
/// module's `//!` has why.
///
/// The waker is kept from poll to poll, since the slots compare it across polls too. A `block_on`
/// on a current-thread runtime makes one waker and polls with it to the end. Were another given,
/// as a task moved between executors is, the kept one would wake the wrong task, so it is made
/// again.
pub(crate) async fn with_steady_waker<F: Future>(work: F) -> F::Output {
    let mut work = pin!(work);
    let mut steady: Option<Steady> = None;
    poll_fn(|cx| {
        let given = cx.waker();
        let steady = match steady.take() {
            Some(kept) if kept.stands_for(given) => steady.insert(kept),
            _ => steady.insert(Steady::new(given)),
        };
        work.as_mut().poll(&mut Context::from_waker(&steady.waker))
    })
    .await
}

/// A waker kept in place of the one given.
struct Steady {
    waker: Waker,
    /// The given one's data and vtable, which say whether it is given again. `waker` keeps the data
    /// alive, so no other task's has its address.
    data: *const (),
    vtable: &'static RawWakerVTable,
}

impl Steady {
    fn new(given: &Waker) -> Self {
        let waker = settle(given, Waker::will_wake).unwrap_or_else(|| {
            // It wakes the task all the same, so the radio works.
            tracing::warn!("no waker equals its clones: the Bluetooth radio will keep a core busy");
            given.clone()
        });
        Self { waker, data: given.data(), vtable: given.vtable() }
    }

    fn stands_for(&self, given: &Waker) -> bool {
        self.data == given.data() && ptr::eq(self.vtable, given.vtable())
    }
}

/// The first clone of `given`, or of a clone of it, that is the `same` as its own clone, or `None`
/// when none of [`CLONES`] is.
fn settle<W: Clone>(given: &W, same: impl Fn(&W, &W) -> bool) -> Option<W> {
    let mut waker = given.clone();
    for _ in 0..CLONES {
        let next = waker.clone();
        if same(&waker, &next) {
            return Some(waker);
        }
        waker = next;
    }
    None
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::task::{Poll, Wake};

    use super::*;

    /// A waker by the copy of the vtable it names, whose clones name the copy `next` gives. A real
    /// one that differs from its clones takes `unsafe` to build.
    #[derive(Debug)]
    struct Copied {
        copy: usize,
        next: fn(usize) -> usize,
    }

    impl Clone for Copied {
        fn clone(&self) -> Self {
            Self { copy: (self.next)(self.copy), next: self.next }
        }
    }

    fn settled(next: fn(usize) -> usize) -> Option<usize> {
        settle(&Copied { copy: 0, next }, |a, b| a.copy == b.copy).map(|waker| waker.copy)
    }

    #[test]
    fn waker_settles_on_a_clone_when_the_given_one_differs_from_its_clones() {
        assert_eq!(settled(|_| 0), Some(0), "one that never differed");
        assert_eq!(settled(|_| 1), Some(1));
        assert_eq!(settled(|copy| (copy + 1).min(3)), Some(3));
    }

    #[test]
    fn waker_search_ends_when_no_clone_equals_its_own() {
        assert_eq!(settled(|copy| 1 - copy), None);
    }

    /// A task that counts its wakes.
    #[derive(Default)]
    struct Task(AtomicUsize);

    impl Wake for Task {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[test]
    fn waker_wakes_the_task_that_polled_last_when_another_takes_the_work_over() {
        let mut work = pin!(with_steady_waker(poll_fn(|cx| {
            cx.waker().wake_by_ref();
            Poll::<()>::Pending
        })));
        let tasks = [Arc::new(Task::default()), Arc::new(Task::default())];
        let wakers = tasks.clone().map(Waker::from);
        for polled in [0, 0, 1, 0] {
            let mut cx = Context::from_waker(&wakers[polled]);
            assert!(work.as_mut().poll(&mut cx).is_pending());
        }
        assert_eq!(tasks.map(|task| task.0.load(Ordering::Relaxed)), [3, 1]);
    }
}
