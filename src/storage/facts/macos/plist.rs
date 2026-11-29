//! typed access to read-only Core Foundation property lists.

use std::ffi::c_void;
use std::marker::PhantomData;
use std::ptr::{self, NonNull};

type Cf = *const c_void;
const UTF8: u32 = 0x0800_0100;
const MAX_STRING: usize = 64 * 1024;

#[repr(C)]
struct CfRange {
    location: isize,
    length: isize,
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFDataCreate(allocator: Cf, bytes: *const u8, length: isize) -> Cf;
    fn CFPropertyListCreateWithData(
        allocator: Cf,
        data: Cf,
        options: usize,
        format: *mut isize,
        error: *mut Cf,
    ) -> Cf;
    fn CFRelease(object: Cf);
    fn CFGetTypeID(object: Cf) -> usize;
    fn CFDictionaryGetTypeID() -> usize;
    fn CFDictionaryGetValue(dictionary: Cf, key: Cf) -> Cf;
    fn CFBooleanGetTypeID() -> usize;
    fn CFBooleanGetValue(value: Cf) -> u8;
    fn CFArrayGetTypeID() -> usize;
    fn CFArrayGetCount(array: Cf) -> isize;
    fn CFArrayGetValueAtIndex(array: Cf, index: isize) -> Cf;
    fn CFStringGetTypeID() -> usize;
    fn CFStringCreateWithBytes(
        allocator: Cf,
        bytes: *const u8,
        length: isize,
        encoding: u32,
        external: u8,
    ) -> Cf;
    fn CFStringGetLength(value: Cf) -> isize;
    fn CFStringGetMaximumSizeForEncoding(length: isize, encoding: u32) -> isize;
    fn CFStringGetBytes(
        value: Cf,
        range: CfRange,
        encoding: u32,
        loss_byte: u8,
        external: u8,
        buffer: *mut u8,
        capacity: isize,
        used: *mut isize,
    ) -> isize;
}

struct Owned(NonNull<c_void>);

impl Owned {
    /// takes the ownership returned by a create-rule function.
    fn new(object: Cf) -> Option<Self> {
        Some(Self(NonNull::new(object.cast_mut())?))
    }

    fn raw(&self) -> Cf {
        self.0.as_ptr()
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // safety: this is the owned reference, released once.
        unsafe { CFRelease(self.raw()) };
    }
}

pub(super) struct Plist(Owned);

impl Plist {
    pub(super) fn parse(bytes: &[u8]) -> Option<Self> {
        let length = isize::try_from(bytes.len()).ok()?;
        // safety: the data constructor copies exactly length bytes from the live slice.
        let data = Owned::new(unsafe { CFDataCreate(ptr::null(), bytes.as_ptr(), length) })?;
        // safety: data is a live CFData. the parser returns an owned immutable list,
        // with optional format and error outputs omitted.
        let list = unsafe {
            CFPropertyListCreateWithData(
                ptr::null(),
                data.raw(),
                0,
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        Some(Self(Owned::new(list)?))
    }

    pub(super) fn root(&self) -> Value<'_> {
        Value {
            handle: self.0.0,
            _owner: PhantomData,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Value<'a> {
    handle: NonNull<c_void>,
    _owner: PhantomData<&'a Plist>,
}

impl<'a> Value<'a> {
    fn borrowed(object: Cf) -> Option<Self> {
        Some(Self {
            handle: NonNull::new(object.cast_mut())?,
            _owner: PhantomData,
        })
    }

    fn raw(self) -> Cf {
        self.handle.as_ptr()
    }

    pub(super) fn get(self, key: &str) -> Option<Self> {
        let length = isize::try_from(key.len()).ok()?;
        // safety: value is a live CF object. only call the dictionary accessor after checking
        // its type. the key constructor reads length bytes from a live UTF-8 slice.
        unsafe {
            if CFGetTypeID(self.raw()) != CFDictionaryGetTypeID() {
                return None;
            }
            let key = Owned::new(CFStringCreateWithBytes(
                ptr::null(),
                key.as_ptr(),
                length,
                UTF8,
                0,
            ))?;
            Self::borrowed(CFDictionaryGetValue(self.raw(), key.raw()))
        }
    }

    pub(super) fn boolean(self) -> Option<bool> {
        // safety: the handle stays alive with its plist and is checked before reading a boolean.
        unsafe {
            (CFGetTypeID(self.raw()) == CFBooleanGetTypeID())
                .then(|| CFBooleanGetValue(self.raw()) != 0)
        }
    }

    pub(super) fn len(self) -> Option<isize> {
        // safety: the handle stays alive with its plist and is checked before reading an array.
        unsafe {
            (CFGetTypeID(self.raw()) == CFArrayGetTypeID()).then(|| CFArrayGetCount(self.raw()))
        }
    }

    pub(super) fn at(self, index: isize) -> Option<Self> {
        if !(0..self.len()?).contains(&index) {
            return None;
        }
        // safety: len checked the array type and the index is in bounds.
        Self::borrowed(unsafe { CFArrayGetValueAtIndex(self.raw(), index) })
    }

    pub(super) fn string(self) -> Option<String> {
        // safety: the owner keeps the value alive, its type is checked, and the range covers
        // the string. the buffer and used count are writable for the declared sizes.
        unsafe {
            if CFGetTypeID(self.raw()) != CFStringGetTypeID() {
                return None;
            }
            let length = CFStringGetLength(self.raw());
            let max = CFStringGetMaximumSizeForEncoding(length, UTF8);
            let len = usize::try_from(max).ok()?.checked_add(1)?;
            if len > MAX_STRING {
                return None;
            }
            let mut bytes = vec![0u8; len];
            let mut used = 0;
            let converted = CFStringGetBytes(
                self.raw(),
                CfRange {
                    location: 0,
                    length,
                },
                UTF8,
                0,
                0,
                bytes.as_mut_ptr(),
                max,
                &mut used,
            );
            if converted != length || !(0..=max).contains(&used) {
                return None;
            }
            bytes.truncate(used as usize);
            if bytes.contains(&0) {
                return None;
            }
            String::from_utf8(bytes).ok()
        }
    }
}

#[cfg(test)]
#[test]
fn strings_preserve_utf8_and_reject_embedded_nuls() {
    for (input, expected) in [
        ("café", Some("café")),
        ("", Some("")),
        ("disk3s5\0suffix", None),
    ] {
        // safety: the constructor copies exactly the bytes in input.
        let raw = unsafe {
            CFStringCreateWithBytes(ptr::null(), input.as_ptr(), input.len() as isize, UTF8, 0)
        };
        let owner = Plist(Owned::new(raw).unwrap());
        assert_eq!(owner.root().string().as_deref(), expected);
    }
}
