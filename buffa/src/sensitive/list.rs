// Modified by ReallyMe Technologies Limited.
use super::{Zeroize, ZeroizeOnDrop};
use alloc::{collections::TryReserveError, vec::Vec};
use core::{fmt, ops::Deref};

/// A repeated collection that wipes live elements, spare capacity and outgrown buffers.
///
/// Mutable access is limited to individual elements: mutable slice methods can
/// allocate temporary copies outside this collection's cleanup owner.
/// Advisory packed-decode capacity hints via [`ProtoList::reserve`](crate::ProtoList::reserve)
/// are intentionally a no-op to avoid preallocating from an attacker-influenced
/// upper bound; growth still wipes prior buffers. [`Self::push`] (and `Clone` /
/// `FromIterator`) follows the infallible allocation contract of
/// [`ProtoList`](crate::ProtoList): capacity overflow or reservation failure
/// invokes the global allocation-failure handler. `List` deliberately omits
/// inherent `reserve` / `reserve_exact` methods; callers that must preallocate
/// or avoid aborting on allocation failure should call [`Self::try_reserve`] or
/// [`Self::try_reserve_exact`] before [`Self::push`].
///
/// ```
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let mut values = buffa::sensitive::List::default();
/// values.try_reserve(1)?;
/// values.push(42u64);
/// assert_eq!(&*values, &[42]);
/// # Ok(())
/// # }
/// ```
///
/// Its serde `Deserialize` asks a human-readable deserializer for any kind, so
/// a mismatched token is rejected by kind without echoing its value. Formats
/// that coerce scalars only on a typed request, such as YAML, therefore no
/// longer coerce here; other deserializers keep the typed request.
///
/// ```compile_fail
/// let mut values: buffa::sensitive::List<u64> = [3, 1, 2].into_iter().collect();
/// values.sort();
/// ```
///
/// ```compile_fail
/// let mut values: buffa::sensitive::List<u64> = [3, 1, 2].into_iter().collect();
/// values.iter_mut().into_slice().sort();
/// ```
pub struct List<T: Zeroize>(Vec<T>);
impl<T: Zeroize> List<T> {
    /// Reserve capacity for at least `additional` more elements, wiping any
    /// outgrown allocation before releasing it.
    ///
    /// May reserve more space than requested to avoid frequent reallocations
    /// and buffer wipes on repeated insertions. Does nothing if the current
    /// capacity is already sufficient. If reservation fails, the list and its
    /// existing allocation are left unchanged and no elements are copied.
    ///
    /// Once `try_reserve(n)` returns `Ok(())`, up to `n` subsequent
    /// [`Self::push`] calls will neither reallocate nor invoke the global
    /// allocation-failure handler. Note that `List` intentionally omits an
    /// inherent `reserve` method, and [`ProtoList::reserve`](crate::ProtoList::reserve)
    /// is a no-op; use this method or [`Self::try_reserve_exact`] to
    /// preallocate.
    ///
    /// # Errors
    ///
    /// Returns [`TryReserveError`] if the required capacity overflows or the
    /// allocator cannot satisfy the request.
    pub fn try_reserve(&mut self, additional: usize) -> Result<(), TryReserveError> {
        self.try_grow(additional, true)
    }

    /// Reserve the minimum capacity for at least `additional` more elements,
    /// wiping any outgrown allocation before releasing it.
    ///
    /// Unlike [`Self::try_reserve`], this does not deliberately over-allocate
    /// for future growth. Note that the allocator may still give the collection
    /// more space than requested. Does nothing if the current capacity is
    /// already sufficient. If reservation fails, the list and its existing
    /// allocation are left unchanged and no elements are copied.
    ///
    /// Once `try_reserve_exact(n)` returns `Ok(())`, up to `n` subsequent
    /// [`Self::push`] calls will neither reallocate nor invoke the global
    /// allocation-failure handler. Note that `List` intentionally omits an
    /// inherent `reserve_exact` method, and
    /// [`ProtoList::reserve`](crate::ProtoList::reserve) is a no-op.
    ///
    /// # Errors
    ///
    /// Returns [`TryReserveError`] if the required capacity overflows or the
    /// allocator cannot satisfy the request.
    pub fn try_reserve_exact(&mut self, additional: usize) -> Result<(), TryReserveError> {
        self.try_grow(additional, false)
    }

    fn try_grow(&mut self, additional: usize, amortized: bool) -> Result<(), TryReserveError> {
        let Some(needed) = self.0.len().checked_add(additional) else {
            // `len + additional` overflows `usize`, so `additional > capacity - len`
            // holds for both non-ZST and ZST elements (whose capacity is `usize::MAX`).
            // Delegating to `Vec::try_reserve_exact` constructs the standard
            // capacity-overflow error without touching the allocator or mutating `self.0`.
            return self.0.try_reserve_exact(additional);
        };
        if needed <= self.0.capacity() {
            return Ok(());
        }
        let mut next = Vec::new();
        if amortized {
            let target = self
                .0
                .capacity()
                .checked_mul(2)
                .unwrap_or(needed)
                .max(needed);
            if let Err(err) = next.try_reserve_exact(target) {
                if target == needed {
                    return Err(err);
                }
                next.try_reserve_exact(needed)?;
            }
        } else {
            next.try_reserve_exact(needed)?;
        }
        next.append(&mut self.0);
        let mut previous = core::mem::replace(&mut self.0, next);
        // The elements were moved into `next`, leaving every slot in `previous`
        // as spare capacity; wipe all vacated bytes before releasing it.
        previous.spare_capacity_mut().zeroize();
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn grow_one(&mut self) {
        if self.try_reserve(1).is_err() {
            let layout = self
                .0
                .len()
                .checked_add(1)
                .and_then(|needed| alloc::alloc::Layout::array::<T>(needed).ok())
                .unwrap_or_else(alloc::alloc::Layout::new::<T>);
            alloc::alloc::handle_alloc_error(layout);
        }
    }

    /// Append an element without releasing an unwiped old allocation.
    ///
    /// Follows [`ProtoList`](crate::ProtoList)'s infallible contract: if growth
    /// is needed and fails, invokes the global allocation-failure handler. To
    /// handle allocation failure fallibly, call [`Self::try_reserve`] or
    /// [`Self::try_reserve_exact`] first.
    #[inline]
    pub fn push(&mut self, value: T) {
        if self.0.len() == self.0.capacity() {
            self.grow_one();
        }
        self.0.push(value);
    }
    /// The element capacity currently owned by the collection.
    pub fn capacity(&self) -> usize {
        self.0.capacity()
    }
    /// Mutably borrow one element without exposing a mutable slice.
    pub fn get_mut(&mut self, index: usize) -> Option<&mut T> {
        self.0.get_mut(index)
    }
    /// Mutably borrow elements without exposing slice allocation methods.
    pub fn iter_mut(&mut self) -> IterMut<'_, T> {
        IterMut(self.0.iter_mut())
    }
    /// Erase all elements and spare capacity, leaving the list empty.
    pub fn clear(&mut self) {
        // Element slots vacated by the destructors (discriminants, inactive
        // payload bytes, buffer headers, padding) are wiped once every
        // destructor has run.
        super::zeroize_vec(&mut self.0);
    }
}
impl<T: Zeroize> Default for List<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}
impl<T: Zeroize> Zeroize for List<T> {
    fn zeroize(&mut self) {
        self.clear();
    }
}
impl<T: Zeroize> Drop for List<T> {
    fn drop(&mut self) {
        self.zeroize();
    }
}
impl<T: Zeroize> ZeroizeOnDrop for List<T> {}
impl<T: Zeroize + Clone> Clone for List<T> {
    fn clone(&self) -> Self {
        let mut list = Self::default();
        if list.try_reserve_exact(self.len()).is_err() {
            let layout = alloc::alloc::Layout::array::<T>(self.len())
                .unwrap_or_else(|_| alloc::alloc::Layout::new::<T>());
            alloc::alloc::handle_alloc_error(layout);
        }
        for value in self {
            // Capacity is already reserved for `self.len()` elements.
            list.0.push(value.clone());
        }
        list
    }
}
impl<T: Zeroize + PartialEq> PartialEq for List<T> {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}
impl<T: Zeroize + Eq> Eq for List<T> {}
impl<T: Zeroize> fmt::Debug for List<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("List([REDACTED])")
    }
}
impl<T: Zeroize> Deref for List<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        &self.0
    }
}
impl<T: Zeroize> From<Vec<T>> for List<T> {
    fn from(value: Vec<T>) -> Self {
        Self(value)
    }
}
impl<T: Zeroize> FromIterator<T> for List<T> {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
        let mut list = Self::default();
        for value in iter {
            list.push(value);
        }
        list
    }
}
impl<T: Zeroize + Clone + PartialEq + Send + Sync> crate::ProtoList<T> for List<T> {
    fn push(&mut self, value: T) {
        self.push(value);
    }
    fn clear(&mut self) {
        self.clear();
    }
    fn erase_element(elem: &mut T) {
        elem.zeroize();
    }
}
#[cfg(feature = "json")]
impl<T: Zeroize + serde::Serialize> serde::Serialize for List<T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serde::Serialize::serialize(&*self.0, serializer)
    }
}
#[cfg(feature = "json")]
impl<'de, T: Zeroize + serde::Deserialize<'de>> serde::Deserialize<'de> for List<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V<T>(core::marker::PhantomData<T>);
        impl<'de, T: Zeroize + serde::Deserialize<'de>> serde::de::Visitor<'de> for V<T> {
            type Value = List<T>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an array")
            }
            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(List::default())
            }
            fn visit_enum<A: serde::de::EnumAccess<'de>>(
                self,
                tagged: A,
            ) -> Result<Self::Value, A::Error> {
                crate::json_helpers::deserialize_tagged(self, tagged)
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<Self::Value, A::Error> {
                let _depth = crate::json::enter_recursion()?;
                let mut local_used = 0usize;
                let elem_size = core::mem::size_of::<T>().max(1);
                let mut list = List::default();
                while let Some(value) = seq.next_element::<T>()? {
                    let value = crate::erasing::Erasing::new(value, zeroize::Zeroize::zeroize);
                    crate::json::charge_element_memory(&mut local_used, elem_size)?;
                    list.push(value.into_inner());
                }
                Ok(list)
            }
            crate::reject_other_json_kinds!(
                bool, i64, u64, i128, u128, f64, str, string, bytes, byte_buf, unit, map
            );
        }
        // A typed request lets a self-describing parser report a mismatched
        // token, value included, without consulting the visitor. Non-human-
        // readable formats (such as CBOR) may also echo tokens on error, so
        // replace carrier errors with a fixed diagnostic.
        if deserializer.is_human_readable() {
            deserializer.deserialize_any(V(core::marker::PhantomData))
        } else {
            deserializer
                .deserialize_seq(V(core::marker::PhantomData))
                .map_err(|_| <D::Error as serde::de::Error>::custom("expected an array"))
        }
    }
}

impl<'a, T: Zeroize> IntoIterator for &'a List<T> {
    type Item = &'a T;
    type IntoIter = core::slice::Iter<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}
impl<'a, T: Zeroize> IntoIterator for &'a mut List<T> {
    type Item = &'a mut T;
    type IntoIter = IterMut<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}

/// Mutable element borrows that cannot be converted into a mutable slice.
pub struct IterMut<'a, T>(core::slice::IterMut<'a, T>);
impl<'a, T> Iterator for IterMut<'a, T> {
    type Item = &'a mut T;
    fn next(&mut self) -> Option<Self::Item> {
        self.0.next()
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.0.size_hint()
    }
}
impl<T> DoubleEndedIterator for IterMut<'_, T> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.0.next_back()
    }
}
impl<T> ExactSizeIterator for IterMut<'_, T> {}
impl<T> core::iter::FusedIterator for IterMut<'_, T> {}
impl<T> fmt::Debug for IterMut<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("IterMut([REDACTED])")
    }
}

impl<T: Zeroize> IntoIterator for List<T> {
    type Item = T;
    type IntoIter = super::ViewIntoIter<T>;
    fn into_iter(mut self) -> Self::IntoIter {
        Self::IntoIter::with_cleanup(core::mem::take(&mut self.0), T::zeroize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn growth_clone_and_clear_keep_values_owned() {
        let mut values = List::default();
        for n in 0..100u64 {
            values.push(n);
        }
        assert_eq!(values.len(), 100);
        let mut cloned = values.clone();
        *cloned.get_mut(0).unwrap() = 42;
        assert_eq!(values[0], 0);
        assert_eq!(cloned[0], 42);
        values.clear();
        assert!(values.is_empty());
        values.push(7);
        assert_eq!(&*values, &[7]);
    }

    #[test]
    fn mutable_iteration_keeps_elements_in_their_cleanup_owner() {
        let mut values: List<u64> = [1, 2, 3].into_iter().collect();
        assert!(values.get_mut(3).is_none());
        let mut iter = values.iter_mut();
        assert_eq!(iter.len(), 3);
        *iter.next().unwrap() = 7;
        *iter.next_back().unwrap() = 9;
        assert_eq!(iter.len(), 1);
        assert_eq!(alloc::format!("{iter:?}"), "IterMut([REDACTED])");
        for value in &mut values {
            *value += 1;
        }
        assert_eq!(&*values, &[8, 3, 10]);
    }

    #[test]
    fn unconsumed_elements_are_zeroized_even_without_their_own_drop() {
        use alloc::rc::Rc;
        use core::cell::Cell;
        struct Counted(Rc<Cell<usize>>);
        impl Zeroize for Counted {
            fn zeroize(&mut self) {
                self.0.set(self.0.get() + 1);
            }
        }
        let erased = Rc::new(Cell::new(0));
        let mut values = List::default();
        values.push(Counted(erased.clone()));
        values.push(Counted(erased.clone()));
        let mut iter = values.into_iter();
        let mut transferred = iter.next().unwrap();
        assert_eq!(erased.get(), 0);
        drop(iter);
        assert_eq!(erased.get(), 1);
        transferred.zeroize();
        assert_eq!(erased.get(), 2);
    }
    #[cfg(feature = "json")]
    #[test]
    fn native_serde_rejects_later_invalid_elements() {
        let values: List<u64> = serde_json::from_str("[1,2,3]").unwrap();
        assert_eq!(&*values, &[1, 2, 3]);
        assert_eq!(serde_json::to_string(&values).unwrap(), "[1,2,3]");
        assert!(serde_json::from_str::<List<u64>>("[1,2,[]]").is_err());
    }

    #[test]
    fn empty_list_erases_the_allocation_it_still_owns() {
        let mut allocation = Vec::with_capacity(32);
        let capacity = allocation.capacity();
        allocation.resize(capacity, 0xA5_u8);
        allocation.clear();
        let mut values = List::from(allocation);

        values.clear();

        assert!(values.is_empty());
        assert_eq!(values.capacity(), capacity);
        // SAFETY: every byte was initialized before Vec::clear, which keeps
        // the allocation. List::clear also retains it; u8 has no padding or
        // invalid representations. The fresh pointer borrows that live owner.
        let bytes = unsafe { core::slice::from_raw_parts(values.0.as_ptr(), capacity) };
        assert!(bytes.iter().all(|byte| *byte == 0));
    }

    #[test]
    fn clearing_preserves_valid_elements_until_their_destructors_finish() {
        use core::num::NonZeroU64;
        use core::sync::atomic::{AtomicUsize, Ordering};

        static DROPS: AtomicUsize = AtomicUsize::new(0);
        #[repr(transparent)]
        struct Element(NonZeroU64);
        impl Zeroize for Element {
            fn zeroize(&mut self) {
                self.0 = NonZeroU64::MIN;
            }
        }
        impl Drop for Element {
            fn drop(&mut self) {
                // The backing allocation may be zeroed only after this valid
                // typed value has finished its lifetime.
                assert_eq!(self.0, NonZeroU64::MIN);
                DROPS.fetch_add(1, Ordering::SeqCst);
            }
        }

        let mut expected_drops = 0_usize;
        for explicit_clear in [false, true] {
            let mut allocation = Vec::with_capacity(4);
            let capacity = allocation.capacity();
            allocation.resize_with(capacity, || Element(NonZeroU64::MAX));
            let mut values = List::from(allocation);
            if explicit_clear {
                values.clear();
                assert!(values.is_empty());
                assert_eq!(values.capacity(), capacity);
                let byte_len = capacity
                    .checked_mul(core::mem::size_of::<Element>())
                    .unwrap();
                // SAFETY: repr(transparent) over NonZeroU64 has no padding;
                // all capacity slots were initialized. Cleanup and Drop leave
                // initialized bytes, even before the final wipe. At length zero
                // we inspect only bytes in the still-owned allocation, never an
                // invalid all-zero Element or released memory.
                let bytes = unsafe {
                    core::slice::from_raw_parts(values.0.as_ptr().cast::<u8>(), byte_len)
                };
                assert!(bytes.iter().all(|byte| *byte == 0));
            }
            drop(values);
            expected_drops = expected_drops.checked_add(capacity).unwrap();
            assert_eq!(DROPS.load(Ordering::SeqCst), expected_drops);
        }
    }

    #[test]
    fn zero_sized_elements_are_cleaned_and_dropped_once() {
        use core::sync::atomic::{AtomicUsize, Ordering};

        static CLEANUPS: AtomicUsize = AtomicUsize::new(0);
        static DROPS: AtomicUsize = AtomicUsize::new(0);
        struct Element;
        impl Zeroize for Element {
            fn zeroize(&mut self) {
                CLEANUPS.fetch_add(1, Ordering::SeqCst);
            }
        }
        impl Drop for Element {
            fn drop(&mut self) {
                DROPS.fetch_add(1, Ordering::SeqCst);
            }
        }

        let mut values = List::default();
        for _ in 0..3 {
            values.push(Element);
        }
        assert_eq!(values.capacity(), usize::MAX);
        values.clear();
        assert!(values.is_empty());
        assert_eq!(CLEANUPS.load(Ordering::SeqCst), 3);
        assert_eq!(DROPS.load(Ordering::SeqCst), 3);
        drop(values);
        assert_eq!(CLEANUPS.load(Ordering::SeqCst), 3);
        assert_eq!(DROPS.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn try_reserve_and_try_reserve_exact_grow_and_preserve_elements() {
        let mut values = List::<u64>::default();
        assert_eq!(values.capacity(), 0);

        // Reserving zero is a no-op and does not allocate.
        values.try_reserve(0).unwrap();
        values.try_reserve_exact(0).unwrap();
        assert_eq!(values.capacity(), 0);

        // Exact reservation allocates at least the requested capacity.
        values.try_reserve_exact(3).unwrap();
        assert!(values.capacity() >= 3);
        let ptr = values.as_ptr();
        let cap = values.capacity();
        for n in 0..cap {
            values.push(n as u64);
        }
        assert_eq!(values.as_ptr(), ptr);
        assert_eq!(values.capacity(), cap);

        // Requesting capacity already available does not reallocate.
        values.try_reserve(0).unwrap();
        values.try_reserve_exact(0).unwrap();
        assert_eq!(values.as_ptr(), ptr);

        // Amortized growth doubles existing capacity when `additional` is small.
        values.try_reserve(1).unwrap();
        assert!(values.capacity() >= cap.checked_mul(2).unwrap());
        assert_eq!(values.len(), cap);
        assert_eq!(values[0], 0);
        let ptr_after_grow = values.as_ptr();
        values.push(40);
        assert_eq!(values.as_ptr(), ptr_after_grow);
        assert_eq!(values[cap], 40);

        // Exact reservation when growing beyond existing capacity.
        let need = values.capacity() - values.len() + 5;
        let expected_min = values.len() + need;
        values.try_reserve_exact(need).unwrap();
        assert!(values.capacity() >= expected_min);
        assert_eq!(values[0], 0);
        assert_eq!(values[cap], 40);
    }

    #[test]
    fn try_reserve_rejects_capacity_overflow_without_mutating_list() {
        let mut values: List<u64> = [1, 2, 3].into_iter().collect();
        let ptr = values.as_ptr();
        let cap = values.capacity();

        // Overflow `len + additional` in `usize`.
        assert!(values.try_reserve(usize::MAX).is_err());
        assert!(values.try_reserve_exact(usize::MAX).is_err());

        // Overflow `isize::MAX` byte allocation limit without overflowing `usize`.
        let too_many = (isize::MAX as usize) / core::mem::size_of::<u64>() + 1;
        assert!(values.try_reserve(too_many).is_err());
        assert!(values.try_reserve_exact(too_many).is_err());

        // Original elements and backing allocation must be untouched.
        assert_eq!(&*values, &[1, 2, 3]);
        assert_eq!(values.as_ptr(), ptr);
        assert_eq!(values.capacity(), cap);
    }

    #[test]
    fn try_reserve_handles_zero_sized_elements() {
        struct Zst;
        impl Zeroize for Zst {
            fn zeroize(&mut self) {}
        }

        let mut values = List::<Zst>::default();
        values.try_reserve(0).unwrap();
        values.try_reserve_exact(1024).unwrap();
        values.push(Zst);
        values.try_reserve(usize::MAX - 1).unwrap();
        assert!(values.try_reserve(usize::MAX).is_err());
        assert!(values.try_reserve_exact(usize::MAX).is_err());
        assert_eq!(values.len(), 1);
    }

    #[test]
    fn clone_preallocates_without_oversized_growth() {
        let empty = List::<u64>::default();
        let empty_clone = empty.clone();
        assert_eq!(empty_clone.capacity(), 0);

        let mut values = List::<u64>::default();
        for n in 0..17u64 {
            values.push(n);
        }
        let cloned = values.clone();
        assert_eq!(cloned, values);
        assert!(cloned.capacity() >= 17);
    }
}
