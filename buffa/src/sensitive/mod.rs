// Modified by ReallyMe Technologies Limited.
//! Opt-in owned storage for sensitive protobuf messages.
//!
//! Collections wipe their values before releasing them. A list also wipes
//! outgrown allocations; a map keeps keys and values in stable wipe-owned
//! allocations so tree balancing only moves pointers.
//!
//! # Timing and equality
//!
//! `PartialEq` implementations on [`List`](crate::sensitive::List),
//! [`Map`](crate::sensitive::Map), [`RepeatedView`](crate::sensitive::RepeatedView),
//! [`MapView`](crate::sensitive::MapView), and generated guarded messages compare fields and elements
//! sequentially with short-circuiting and are **not** constant-time. For
//! security-sensitive equality checks (MACs, tokens, secrets), compare the
//! underlying byte slices directly using a constant-time primitive such as
//! `subtle::ConstantTimeEq`.

#[cfg(feature = "arbitrary")]
#[doc(hidden)]
pub mod arbitrary;
mod list;
mod map;
mod owned_view;
pub use alloc::collections::TryReserveError;
#[cfg(feature = "arbitrary")]
pub use arbitrary::GuardedArbitrary;
pub use list::{IterMut, List};
pub use map::{Map, MapKey};
pub use owned_view::{GuardedOwnedView, GuardedViewError};
pub use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

/// Fixed diagnostics used by generated guarded serde visitors.
#[cfg(feature = "json")]
#[doc(hidden)]
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum JsonErrorReason {
    /// A typed parser may reject a value before the redacting visitor runs.
    #[error("invalid value for guarded message")]
    InvalidMessage,
    /// Unknown field names can contain caller-provided private data.
    #[error("unknown field in guarded message")]
    UnknownField,
}

impl<T: Zeroize> Zeroize for crate::Inline<T> {
    fn zeroize(&mut self) {
        self.0.zeroize();
    }
}

impl<T: ZeroizeOnDrop> ZeroizeOnDrop for crate::Inline<T> {}

/// Volatile-wipe a `None` `Option<U>` slot in place without copying uninitialized
/// payload/padding bytes back via `write_volatile`.
pub(crate) fn wipe_none_option_slot<U>(slot: &mut Option<U>) {
    debug_assert!(slot.is_none());
    let pointer = slot as *mut Option<U>;
    // SAFETY: `slot` holds `None`, which has no live `U` or drop glue to leak.
    // Wiping via `[MaybeUninit<u8>]` avoids staging a zeroed `Option<U>` stack
    // temporary, and the subsequent non-volatile `ptr::write(pointer, None)`
    // restores the valid `None` discriminant without volatile-copying undef
    // payload/padding bytes back over the wiped storage.
    unsafe {
        core::slice::from_raw_parts_mut(
            pointer.cast::<core::mem::MaybeUninit<u8>>(),
            core::mem::size_of::<Option<U>>(),
        )
        .zeroize();
        core::ptr::write(pointer, None);
    }
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
}

impl<T: Default + Zeroize, P: crate::ProtoBox<T>> Zeroize for crate::MessageField<T, P> {
    /// Wipe the inner message value (via `DerefMut`), drop the pointer `P`
    /// (relying on `P`'s `Drop` for any pointer-level cleanup), and volatile-wipe
    /// the vacated `Option<P>` slot before restoring `None`.
    fn zeroize(&mut self) {
        if let Some(value) = self.as_option_mut() {
            value.zeroize();
        }
        let slot = self.inner_slot_mut();
        *slot = None;
        wipe_none_option_slot(slot);
    }
}

/// Wipe every element of `values`, drop them, then wipe the whole allocation.
///
/// The allocation guarantee applies when element cleanup and destruction return
/// normally. A panic in a consumer-provided implementation can interrupt it.
///
/// As of zeroize 1.9.1, `Vec::zeroize` invokes each element's cleanup before
/// dropping it, but does not wipe the slots the dropped elements vacate. Those
/// slots can still hold an enum discriminant, an inner buffer's pointer and
/// capacity, or padding. At length zero the entire allocation is `MaybeUninit`
/// storage, so wiping the spare capacity afterwards covers every vacated slot.
/// Under earlier zeroize releases the final pass is merely redundant. The
/// capacity is kept, so the buffer stays available for reuse. Only the current
/// allocation is covered: buffers an ordinary `Vec` released while growing
/// were never wiped.
#[doc(hidden)]
pub fn zeroize_vec<T: Zeroize>(values: &mut alloc::vec::Vec<T>) {
    values.zeroize();
    values.spare_capacity_mut().zeroize();
}

/// Wipe an optional value in place, drop it, and clear the slot to `None`.
///
/// Unlike `zeroize`'s blanket `Option<T>` implementation (which leaves
/// `Some(zeroed)` and retains any boxed payload allocation), this transitions
/// the slot to `None` and volatile-wipes the vacated `Option<T>` storage
/// (including the `Some` discriminant, inactive enum/oneof payload bytes, and
/// padding) before restoring `None`.
#[doc(hidden)]
pub fn zeroize_option<T: Zeroize>(slot: &mut Option<T>) {
    if let Some(value) = slot.as_mut() {
        value.zeroize();
    }
    // Drop the inner value while `slot` is still a valid `Option<T>`.
    *slot = None;
    wipe_none_option_slot(slot);
}

/// Overwrite a copyable value with its valid default using volatile stores.
/// Used by generated enums, whose valid default is not necessarily zero.
#[doc(hidden)]
pub fn reset_copy<T: Copy + Default>(value: &mut T) {
    // Construct first: even a panicking custom Default must leave the original
    // value valid. A typed assignment alone can leave inactive enum bytes behind.
    let replacement = T::default();
    let pointer = value as *mut T;
    // SAFETY: the exclusive slot is valid storage for `[MaybeUninit<u8>]`,
    // which permits zero bytes even when `T` does not. No `T` is accessed
    // between wiping the representation and restoring its valid default via
    // non-volatile `ptr::write` (which avoids volatile-copying undef padding or
    // inactive payload bytes back over the wiped storage). `Copy` has no
    // destructor or owned allocation that overwriting could leak.
    unsafe {
        core::slice::from_raw_parts_mut(
            pointer.cast::<core::mem::MaybeUninit<u8>>(),
            core::mem::size_of::<T>(),
        )
        .zeroize();
        core::ptr::write(pointer, replacement);
    }
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
}

impl<E: crate::Enumeration + Zeroize> Zeroize for crate::EnumValue<E> {
    fn zeroize(&mut self) {
        match self {
            Self::Unknown(number) => number.zeroize(),
            Self::Known(value) => value.zeroize(),
        }
        // Known discriminants belong to the public enum definition. Replacing
        // the whole representation also overwrites a previous identifying number.
        reset_copy(self);
    }
}

// Note: `zeroize` does not implement `ZeroizeOnDrop` for `Box<T>` (only
// `Box<[T]>`), so `P` cannot be bounded `ZeroizeOnDrop` here without excluding
// the built-in `Box<T>`. Generated cleanup messages additionally emit a
// compile-time `__requires_wipe_owner::<#ptr_ty>()` check for any custom
// `PointerRepr`. Calling `zeroize()` (as generated guarded messages do in
// `Drop`) also volatile-wipes the vacated `Option<P>` slot.
impl<T: Default + Zeroize + ZeroizeOnDrop, P: crate::ProtoBox<T>> ZeroizeOnDrop
    for crate::MessageField<T, P>
{
}

mod text;
#[cfg(feature = "json")]
pub(crate) use text::serialize_decimal;
pub use text::{FormatError, StackText};

pub(crate) mod view_storage;
#[doc(hidden)]
pub use view_storage::IntoIter as ViewIntoIter;

impl<T: Zeroize> Zeroize for crate::MessageFieldView<T> {
    fn zeroize(&mut self) {
        if let Some(value) = self.as_mut() {
            value.zeroize();
        }
        let slot = self.inner_slot_mut();
        *slot = None;
        wipe_none_option_slot(slot);
    }
}
#[doc(hidden)]
pub use crate::erasing::Erasing as Slot;

pub use crate::view::guarded::{MapView, RepeatedView};

#[cfg(test)]
mod tests {
    use super::reset_copy;
    #[test]
    fn copy_reset_restores_valid_niche_and_tagged_representations() {
        #[derive(Clone, Copy, Debug, PartialEq)]
        struct NonZero(core::num::NonZeroU32);
        impl Default for NonZero {
            fn default() -> Self {
                Self(core::num::NonZeroU32::new(7).unwrap())
            }
        }
        let mut value = NonZero(core::num::NonZeroU32::new(37).unwrap());
        reset_copy(&mut value);
        assert_eq!(value, NonZero::default());

        #[derive(Clone, Copy, Debug, Default, PartialEq)]
        enum Slot {
            #[default]
            Empty,
            Number([u64; 4]),
        }
        let mut value = Slot::Number([37; 4]);
        reset_copy(&mut value);
        assert_eq!(value, Slot::Empty);
        reset_copy(&mut value);
        assert_eq!(value, Slot::Empty);

        #[cfg(feature = "std")]
        {
            #[derive(Clone, Copy)]
            struct PanickingDefault(core::num::NonZeroU32);
            impl Default for PanickingDefault {
                fn default() -> Self {
                    panic!("test default failure");
                }
            }
            let mut value = PanickingDefault(core::num::NonZeroU32::new(37).unwrap());
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                reset_copy(&mut value);
            }));
            assert!(result.is_err());
            assert_eq!(value.0.get(), 37);
        }
    }

    #[test]
    fn zeroize_option_clears_presence_drops_payload_and_wipes_vacated_storage() {
        use super::{zeroize_option, Zeroize};
        use alloc::boxed::Box;
        use core::sync::atomic::{AtomicUsize, Ordering};

        static DROPS: AtomicUsize = AtomicUsize::new(0);
        #[derive(Debug, PartialEq)]
        struct BoxedSecret(Box<[u8; 16]>);
        impl Zeroize for BoxedSecret {
            fn zeroize(&mut self) {
                self.0.zeroize();
            }
        }
        impl Drop for BoxedSecret {
            fn drop(&mut self) {
                assert_eq!(*self.0, [0; 16]);
                DROPS.fetch_add(1, Ordering::SeqCst);
            }
        }

        let mut opt = Some(BoxedSecret(Box::new([0xA5; 16])));
        zeroize_option(&mut opt);
        assert_eq!(opt, None);
        assert_eq!(DROPS.load(Ordering::SeqCst), 1);

        // Idempotent on None and valid for niche-optimized Option<NonZeroU32>-like types.
        zeroize_option(&mut opt);
        assert_eq!(opt, None);
        assert_eq!(DROPS.load(Ordering::SeqCst), 1);

        #[derive(Debug, PartialEq)]
        enum Oneof {
            Num(u64),
            Tag(core::num::NonZeroU32),
        }
        impl Zeroize for Oneof {
            fn zeroize(&mut self) {
                match self {
                    Self::Num(v) => v.zeroize(),
                    Self::Tag(v) => *v = core::num::NonZeroU32::MIN,
                }
            }
        }
        let mut oneof = Some(Oneof::Num(0xDEAD_BEEF));
        zeroize_option(&mut oneof);
        assert_eq!(oneof, None);
        let mut niche = Some(Oneof::Tag(core::num::NonZeroU32::new(99).unwrap()));
        zeroize_option(&mut niche);
        assert_eq!(niche, None);
    }

    #[test]
    fn message_field_zeroize_clears_box_and_inline_slots() {
        use super::{Zeroize, ZeroizeOnDrop};
        use crate::{Inline, MessageField};

        #[derive(Default, PartialEq, Debug)]
        struct Secret(u64);
        impl Zeroize for Secret {
            fn zeroize(&mut self) {
                self.0.zeroize();
            }
        }
        impl ZeroizeOnDrop for Secret {}
        impl Drop for Secret {
            fn drop(&mut self) {
                self.zeroize();
            }
        }

        fn assert_wipe_owner<T: Zeroize + ZeroizeOnDrop>() {}
        assert_wipe_owner::<MessageField<Secret, alloc::boxed::Box<Secret>>>();
        assert_wipe_owner::<MessageField<Secret, Inline<Secret>>>();

        let mut boxed: MessageField<Secret> = MessageField::some(Secret(0xDEAD_BEEF));
        boxed.zeroize();
        assert!(boxed.is_unset());
        // Niche-optimized `Option<Box<Secret>>` is all-zero (`0usize`) when
        // `None`, with no uninitialized padding bytes.
        let boxed_bytes = unsafe {
            core::slice::from_raw_parts(
                (&raw const boxed).cast::<u8>(),
                core::mem::size_of_val(&boxed),
            )
        };
        assert!(
            boxed_bytes.iter().all(|&b| b == 0),
            "MessageField<Box<Secret>> should be all-zero after zeroize"
        );

        let mut inline: MessageField<Secret, Inline<Secret>> =
            MessageField::some(Secret(0xCAFE_BABE));
        inline.zeroize();
        assert!(inline.is_unset());

        // Empirical machine-memory probe (skipped under Miri because writing
        // `Option::<Inline<Secret>>::None` leaves inactive payload bytes
        // uninitialized in the Rust Abstract Machine). `black_box` prevents
        // LLVM from folding the read against `None`'s undef payload lanes.
        #[cfg(not(miri))]
        {
            let ptr = core::hint::black_box(&raw const inline);
            let bytes = unsafe {
                core::slice::from_raw_parts(
                    ptr.cast::<core::mem::MaybeUninit<u8>>(),
                    core::mem::size_of_val(&inline),
                )
            };
            let mut saw_dead = false;
            for window in bytes.windows(8) {
                let raw = [
                    unsafe { window[0].assume_init_read() },
                    unsafe { window[1].assume_init_read() },
                    unsafe { window[2].assume_init_read() },
                    unsafe { window[3].assume_init_read() },
                    unsafe { window[4].assume_init_read() },
                    unsafe { window[5].assume_init_read() },
                    unsafe { window[6].assume_init_read() },
                    unsafe { window[7].assume_init_read() },
                ];
                if u64::from_ne_bytes(raw) == 0xCAFE_BABE {
                    saw_dead = true;
                }
            }
            assert!(!saw_dead, "secret payload remained in MessageField<Inline>");
        }

        let mut view: crate::MessageFieldView<Secret> =
            crate::MessageFieldView::set(Secret(0x1122_3344_5566_7788));
        view.zeroize();
        assert!(!view.is_set());
    }
}
