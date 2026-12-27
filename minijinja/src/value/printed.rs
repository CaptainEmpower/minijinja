//! Notices an unusable value being written into a container's text.
//!
//! `fmt` cannot return an [`Error`], so while [`checked`] runs, the writer of a
//! container's elements reports each to [`note`], and the first unusable one
//! is the outcome.

use std::cell::RefCell;

use crate::error::Error;
use crate::utils::UndefinedBehavior;
use crate::value::Value;

struct Watch {
    undefined: UndefinedBehavior,
    found: Option<Error>,
}

thread_local! {
    static WATCH: RefCell<Option<Watch>> = const { RefCell::new(None) };
}

/// Puts back the watch that was there before, also when a render panics.
struct Restore(Option<Watch>);

impl Drop for Restore {
    fn drop(&mut self) {
        WATCH.with(|watch| *watch.borrow_mut() = self.0.take());
    }
}

/// What `write` answers, or the error of the first unusable element it wrote.
pub(crate) fn checked<T>(
    undefined: UndefinedBehavior,
    write: impl FnOnce() -> T,
) -> Result<T, Error> {
    let watch = Watch {
        undefined,
        found: None,
    };
    let _restore = Restore(WATCH.with(|slot| slot.borrow_mut().replace(watch)));
    let written = write();
    match WATCH.with(|slot| {
        slot.borrow_mut()
            .as_mut()
            .and_then(|watch| watch.found.take())
    }) {
        Some(error) => Err(error),
        None => Ok(written),
    }
}

/// Notices nothing until the guard is dropped.
pub(crate) fn suspended() -> impl Drop {
    Restore(WATCH.with(|slot| slot.borrow_mut().take()))
}

/// `value` is being written as an element of a container.
pub(crate) fn note(value: &Value) {
    if !value.is_undefined() && value.kind() != crate::value::ValueKind::Invalid {
        return;
    }
    WATCH.with(|slot| {
        if let Some(watch) = slot.borrow_mut().as_mut() {
            if watch.found.is_none() {
                watch.found = value.assert_usable(watch.undefined).err();
            }
        }
    });
}
