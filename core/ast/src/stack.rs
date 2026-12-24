//! Keeps deeply nested code and data from overflowing the native stack, which would abort the host.
//!
//! Recursion with a depth that a script controls goes through [`descend`] if it can report an error,
//! and through [`grow`] if it can't fail but is known to end.
//!
//! `WebAssembly` can't measure or move its stack, so both only call the function there. A host that
//! runs one thread on several stacks of its own is only covered as far as `stacker` can tell, which
//! remembers the limit of the first one.

/// Returned by [`descend`] when the nesting is too deep.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooDeep;

/// Calls `f`, on a new part of the stack if the current one is almost used up.
#[inline]
pub fn grow<R>(f: impl FnOnce() -> R) -> R {
    #[cfg(not(target_family = "wasm"))]
    if native::is_low() {
        return native::on_new_segment(native::SEGMENT, f);
    }
    f()
}

/// Whether the current part of the stack is almost used up, so that [`grow`] would add a new one.
///
/// Functions that run for every node check this first and call themselves again through [`grow`],
/// which costs less than a call through `grow` each time.
#[inline]
#[must_use]
pub fn is_low() -> bool {
    #[cfg(not(target_family = "wasm"))]
    return native::is_low();
    #[cfg(target_family = "wasm")]
    false
}

/// Calls `f`, or returns an error if the stack is almost used up.
///
/// The first time that happens it still continues on one spare part of the stack, so that
/// everything that fits without the check also works with it.
///
/// # Errors
///
/// Returns [`TooDeep`] if the spare part is also used up.
#[inline]
pub fn descend<R>(f: impl FnOnce() -> R) -> Result<R, TooDeep> {
    #[cfg(not(target_family = "wasm"))]
    if native::is_low() {
        return native::on_spare_segment(f);
    }
    Ok(f())
}

/// Calls `f` with at least `size` free bytes of stack, for code of a dependency that recurses to a
/// known depth but can't use the functions above.
pub fn with_room<R>(size: usize, f: impl FnOnce() -> R) -> R {
    #[cfg(not(target_family = "wasm"))]
    {
        // some is used before `f` runs
        let size = size.saturating_add(native::RESERVE);
        if stacker::remaining_stack().is_none_or(|remaining| remaining < size) {
            return native::on_new_segment(size, f);
        }
    }
    f()
}

#[cfg(not(target_family = "wasm"))]
mod native {
    use super::TooDeep;
    use std::cell::Cell;

    /// Has to be more than what is used between two checks. Frames are much bigger without optimizations.
    pub(super) const RESERVE: usize = if cfg!(debug_assertions) { 512 } else { 128 } * 1024;
    pub(super) const SEGMENT: usize = if cfg!(debug_assertions) { 8 } else { 2 } * 1024 * 1024;

    /// The part of the current stack that is known to be free to use.
    #[derive(Clone, Copy)]
    struct Known {
        limit: usize,
        size: usize,
    }

    const UNKNOWN: Known = Known { limit: 0, size: 0 };
    const UNCHECKED: Known = Known {
        limit: 0,
        size: usize::MAX,
    };

    thread_local! {
        static KNOWN: Cell<Known> = const { Cell::new(UNKNOWN) };
        static SPARE_USED: Cell<bool> = const { Cell::new(false) };
    }

    /// Puts the old value back even if the function panics.
    struct Restore<T: Copy + 'static>(&'static std::thread::LocalKey<Cell<T>>, T);

    impl<T: Copy + 'static> Drop for Restore<T> {
        fn drop(&mut self) {
            self.0.set(self.1);
        }
    }

    #[inline]
    pub(super) fn is_low() -> bool {
        let marker = 0_u8;
        let here = std::ptr::from_ref(&marker).addr();
        let known = KNOWN.get();
        // also measures again above the known part, as the host might have switched stacks
        here.wrapping_sub(known.limit) >= known.size && measure(here)
    }

    #[cold]
    #[inline(never)]
    fn measure(here: usize) -> bool {
        let Some(remaining) = stacker::remaining_stack() else {
            // the platform doesn't tell, but the limit of a new segment is known
            return true;
        };
        let size = remaining.saturating_sub(RESERVE);
        if size == 0 {
            // not stored, as the next check could be at the same address
            return true;
        }
        KNOWN.set(Known {
            limit: here - size,
            size: size + 1,
        });
        false
    }

    #[cold]
    #[inline(never)]
    pub(super) fn on_new_segment<R>(size: usize, f: impl FnOnce() -> R) -> R {
        let _known = Restore(&KNOWN, KNOWN.replace(UNKNOWN));
        stacker::grow(size, || {
            if stacker::remaining_stack().is_none() {
                // segments don't work here either, so there is nothing to check
                KNOWN.set(UNCHECKED);
            }
            f()
        })
    }

    #[cold]
    #[inline(never)]
    pub(super) fn on_spare_segment<R>(f: impl FnOnce() -> R) -> Result<R, TooDeep> {
        if SPARE_USED.get() {
            return Err(TooDeep);
        }
        let _used = Restore(&SPARE_USED, SPARE_USED.replace(true));
        // some frames are bigger because of the checks, which costs more on a bigger stack
        let size = SEGMENT.max(KNOWN.get().size / 4 * 3);
        Ok(on_new_segment(size, f))
    }
}
