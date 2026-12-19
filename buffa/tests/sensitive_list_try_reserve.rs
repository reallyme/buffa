//! Verify fallible reservation on `buffa::sensitive::List`: OOM handling,
//! amortized fallback, and pre-deallocation wiping of outgrown buffers.
#![cfg(feature = "zeroize")]

use buffa::sensitive::List;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicUsize, Ordering};

struct FaultInjectingObserver;

// Const thread-local cells allocate nothing and isolate fault injection and
// allocation counting from concurrent test-harness threads.
std::thread_local! {
    static MAX_ALLOC_BYTES: Cell<usize> = const { Cell::new(usize::MAX) };
    static ALLOC_COUNT: Cell<usize> = const { Cell::new(0) };
}
static WATCHED: AtomicPtr<u8> = AtomicPtr::new(std::ptr::null_mut());
static WATCHED_LEN: AtomicUsize = AtomicUsize::new(0);
static RELEASED: AtomicBool = AtomicBool::new(false);
static WIPED: AtomicBool = AtomicBool::new(false);

// SAFETY: every operation forwards valid layouts to `System` unless returning
// null on an intentional thread-local size-cap fault injection. The dealloc
// observer reads only an explicitly registered, fully initialized `[u8; 8]`
// array allocation while it is still live before freeing it.
unsafe impl GlobalAlloc for FaultInjectingObserver {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let cap = MAX_ALLOC_BYTES.try_with(Cell::get).unwrap_or(usize::MAX);
        if layout.size() > cap {
            return std::ptr::null_mut();
        }
        let _ = ALLOC_COUNT.try_with(|count| count.set(count.get().saturating_add(1)));
        // SAFETY: layout is supplied by the allocator caller.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        if WATCHED
            .compare_exchange(
                pointer,
                std::ptr::null_mut(),
                Ordering::SeqCst,
                Ordering::SeqCst,
            )
            .is_ok()
        {
            let length = WATCHED_LEN.load(Ordering::SeqCst);
            let wiped = length <= layout.size() && {
                // SAFETY: registered slice covers initialized `[u8; 8]`
                // storage in this live allocation prior to release.
                unsafe { std::slice::from_raw_parts(pointer, length) }
                    .iter()
                    .all(|byte| *byte == 0)
            };
            WIPED.store(wiped, Ordering::SeqCst);
            RELEASED.store(true, Ordering::SeqCst);
        }
        // SAFETY: original pointer and layout are forwarded unchanged.
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: FaultInjectingObserver = FaultInjectingObserver;

fn alloc_count() -> usize {
    ALLOC_COUNT.with(Cell::get)
}

fn watch(pointer: *mut u8, length: usize) {
    assert_ne!(length, 0);
    WATCHED_LEN.store(length, Ordering::SeqCst);
    RELEASED.store(false, Ordering::SeqCst);
    WIPED.store(false, Ordering::SeqCst);
    WATCHED.store(pointer, Ordering::SeqCst);
}

fn assert_released_and_wiped() {
    assert!(
        RELEASED.load(Ordering::SeqCst),
        "watched allocation was not released"
    );
    assert!(
        WIPED.load(Ordering::SeqCst),
        "released outgrown allocation retained non-zero bytes"
    );
}

struct AllocCapGuard(usize);
impl Drop for AllocCapGuard {
    fn drop(&mut self) {
        let _ = MAX_ALLOC_BYTES.try_with(|cap| cap.set(self.0));
    }
}

fn with_max_alloc_bytes<R>(limit: usize, f: impl FnOnce() -> R) -> R {
    let previous = MAX_ALLOC_BYTES.with(|cap| cap.replace(limit));
    let _guard = AllocCapGuard(previous);
    f()
}

// Keep a single test function so global watch state never races across
// parallel test threads.
#[test]
fn try_reserve_handles_oom_fallback_and_wipes_outgrown_allocations() {
    type Elem = [u8; 8];

    // 1. try_reserve_exact wipes the outgrown allocation, including both
    //    moved-out elements and non-zero spare slots, before releasing it.
    let mut raw = Vec::<Elem>::with_capacity(4);
    let initial_cap = raw.capacity();
    // Initialize every slot up to capacity so watching all `initial_cap * 8`
    // bytes is sound even if a regression fails to wipe spare capacity.
    for i in 0..initial_cap {
        raw.push([0xA5 ^ (i as u8); 8]);
    }
    raw.truncate(2);
    let mut values = List::from(raw);
    let old_ptr = values.as_ptr().cast_mut().cast::<u8>();
    let old_bytes = values.capacity().checked_mul(8).unwrap();
    watch(old_ptr, old_bytes);
    let extra = values.capacity() - values.len() + 2;
    values.try_reserve_exact(extra).unwrap();
    assert_released_and_wiped();
    assert_eq!(values.len(), 2);
    assert!(values.capacity() >= initial_cap + 2);
    assert_eq!(values[0], [0xA5; 8]);
    assert_eq!(values[1], [0xA5 ^ 1; 8]);

    // 2. Pushing within reserved capacity performs zero allocations.
    let allocs_before = alloc_count();
    let spare = values.capacity() - values.len();
    for _ in 0..spare {
        values.push([0x5A; 8]);
    }
    assert_eq!(alloc_count(), allocs_before);

    // 3. try_reserve wipes the outgrown allocation when doubling.
    let full_cap = values.capacity();
    watch(
        values.as_ptr().cast_mut().cast::<u8>(),
        full_cap.checked_mul(8).unwrap(),
    );
    values.try_reserve(1).unwrap();
    assert_released_and_wiped();
    assert!(values.capacity() >= full_cap.checked_mul(2).unwrap());

    // 4. OOM in try_reserve and try_reserve_exact returns Err without aborting,
    //    without releasing the existing buffer, and without altering elements.
    while values.len() < values.capacity() {
        values.push([0x77; 8]);
    }
    let stable_ptr = values.as_ptr();
    let stable_cap = values.capacity();
    let stable_len = values.len();
    watch(
        stable_ptr.cast_mut().cast::<u8>(),
        stable_cap.checked_mul(8).unwrap(),
    );
    let (res_amortized, res_exact) =
        with_max_alloc_bytes(stable_cap.checked_mul(8).unwrap(), || {
            (values.try_reserve(1), values.try_reserve_exact(1))
        });
    assert!(res_amortized.is_err());
    assert!(res_exact.is_err());
    assert!(
        !RELEASED.load(Ordering::SeqCst),
        "failed reservation must not release existing allocation"
    );
    assert_eq!(values.as_ptr(), stable_ptr);
    assert_eq!(values.capacity(), stable_cap);
    assert_eq!(values.len(), stable_len);
    assert_eq!(values[0], [0xA5; 8]);
    // Clear watch before continuing.
    WATCHED.store(std::ptr::null_mut(), Ordering::SeqCst);

    // 5. Amortized fallback: when `capacity * 2` exceeds the allocator limit
    //    but `len + 1` fits, `try_reserve(1)` succeeds with the exact fallback
    //    and still wipes the outgrown buffer.
    let needed_bytes = stable_len.checked_add(1).unwrap().checked_mul(8).unwrap();
    watch(
        stable_ptr.cast_mut().cast::<u8>(),
        stable_cap.checked_mul(8).unwrap(),
    );
    let fallback_result = with_max_alloc_bytes(needed_bytes, || values.try_reserve(1));
    fallback_result.unwrap();
    assert_released_and_wiped();
    assert!(values.capacity() > stable_len);
    assert_eq!(values.len(), stable_len);
    values.push([0x99; 8]);
    assert_eq!(values[stable_len], [0x99; 8]);

    // 6. Clone performs at most one allocation (zero for an empty list).
    let empty = List::<Elem>::default();
    let before_empty_clone = alloc_count();
    let cloned_empty = empty.clone();
    assert_eq!(alloc_count(), before_empty_clone);
    drop(cloned_empty);

    let before_clone = alloc_count();
    let cloned = values.clone();
    assert_eq!(alloc_count(), before_clone + 1);
    assert_eq!(cloned, values);
}
