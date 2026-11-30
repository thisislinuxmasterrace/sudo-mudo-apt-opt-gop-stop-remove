//! one-shot syscall failures scoped to the current test thread.

use std::cell::Cell;
use std::num::NonZeroUsize;

#[derive(Clone, Copy)]
struct Fault {
    call: &'static str,
    remaining: NonZeroUsize,
    code: i32,
}

thread_local! {
    static FAULT: Cell<Option<Fault>> = const { Cell::new(None) };
}

pub(crate) fn with_failure<T>(
    call: &'static str,
    nth: usize,
    code: i32,
    action: impl FnOnce() -> T,
) -> T {
    struct Clear;

    impl Drop for Clear {
        fn drop(&mut self) {
            FAULT.set(None);
        }
    }

    assert!(FAULT.get().is_none(), "a syscall failure is already armed");
    FAULT.set(Some(Fault {
        call,
        remaining: NonZeroUsize::new(nth).expect("syscall numbers start at one"),
        code,
    }));
    let _clear = Clear;
    let result = action();
    assert!(FAULT.get().is_none(), "did not reach call {nth} to {call}");
    result
}

pub(crate) fn take(call: &str) -> Option<i32> {
    let mut fault = FAULT.get()?;
    if fault.call != call {
        return None;
    }
    if let Some(remaining) = NonZeroUsize::new(fault.remaining.get() - 1) {
        fault.remaining = remaining;
        FAULT.set(Some(fault));
        None
    } else {
        FAULT.set(None);
        Some(fault.code)
    }
}

#[test]
fn only_the_configured_call_number_fails_on_the_current_thread() {
    with_failure("read", 2, 5, || {
        assert_eq!(take("read"), None);
        assert_eq!(take("write"), None);
        std::thread::spawn(|| assert_eq!(take("read"), None))
            .join()
            .unwrap();
        assert_eq!(take("read"), Some(5));
        assert_eq!(take("read"), None);
    });
}
