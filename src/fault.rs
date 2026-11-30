//! one-shot syscall failures and hooks scoped to the current test thread.

use std::cell::Cell;
use std::num::NonZeroUsize;

#[derive(Clone, Copy)]
enum Injection {
    Error(i32),
    Hook(fn()),
}

#[derive(Clone, Copy)]
struct Pending {
    call: &'static str,
    remaining: NonZeroUsize,
    injection: Injection,
}

thread_local! {
    static PENDING: Cell<Option<Pending>> = const { Cell::new(None) };
}

pub(crate) fn with_failure<T>(
    call: &'static str,
    nth: usize,
    code: i32,
    action: impl FnOnce() -> T,
) -> T {
    with_injection(call, nth, Injection::Error(code), action)
}

pub(crate) fn with_hook<T>(
    call: &'static str,
    nth: usize,
    hook: fn(),
    action: impl FnOnce() -> T,
) -> T {
    with_injection(call, nth, Injection::Hook(hook), action)
}

fn with_injection<T>(
    call: &'static str,
    nth: usize,
    injection: Injection,
    action: impl FnOnce() -> T,
) -> T {
    struct Clear;

    impl Drop for Clear {
        fn drop(&mut self) {
            PENDING.set(None);
        }
    }

    assert!(
        PENDING.get().is_none(),
        "a syscall injection is already armed"
    );
    PENDING.set(Some(Pending {
        call,
        remaining: NonZeroUsize::new(nth).expect("syscall numbers start at one"),
        injection,
    }));
    let _clear = Clear;
    let result = action();
    assert!(
        PENDING.get().is_none(),
        "did not reach call {nth} to {call}"
    );
    result
}

pub(crate) fn take(call: &str) -> Option<i32> {
    let mut pending = PENDING.get()?;
    if pending.call != call {
        return None;
    }
    if let Some(remaining) = NonZeroUsize::new(pending.remaining.get() - 1) {
        pending.remaining = remaining;
        PENDING.set(Some(pending));
        return None;
    }

    PENDING.set(None);
    match pending.injection {
        Injection::Error(code) => Some(code),
        Injection::Hook(hook) => {
            hook();
            None
        }
    }
}

#[test]
fn reaching_the_hook_does_not_replace_the_syscall_result() {
    thread_local! {
        static HITS: Cell<u8> = const { Cell::new(0) };
    }
    with_hook(
        "read",
        2,
        || HITS.set(HITS.get() + 1),
        || {
            assert_eq!(take("read"), None);
            assert_eq!(HITS.get(), 0);
            assert_eq!(take("read"), None);
            assert_eq!(take("read"), None);
            assert_eq!(HITS.get(), 1);
        },
    );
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
