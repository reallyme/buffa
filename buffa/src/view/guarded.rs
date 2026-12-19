// Modified by ReallyMe Technologies Limited.
//! View containers that own cleanup, without changing ordinary view drop checking.
use crate::sensitive::{view_storage, Zeroize, ZeroizeOnDrop};
use alloc::vec::Vec;
use core::ops::Deref;

/// A decoded repeated view that wipes live and outgrown collection storage.
/// Borrowed elements retain their caller-owned input lifetime.
#[derive(PartialEq, Eq)]
pub struct RepeatedView<'a, T>(super::RepeatedView<'a, T>);
impl<'a, T> RepeatedView<'a, T> {
    /// Adopt an existing allocation without shrinking it.
    #[must_use]
    pub fn new(values: Vec<T>) -> Self {
        Self(super::RepeatedView::new(values))
    }
    /// Append while wiping an allocation before replacing it.
    pub fn push(&mut self, value: T) {
        view_storage::reserve(&mut self.0.elements, 1);
        self.0.elements.push(value);
    }
    /// Reserve without releasing an unwiped old buffer.
    pub fn reserve(&mut self, additional: usize) {
        view_storage::reserve(&mut self.0.elements, additional);
    }
    /// Borrow the decoded elements.
    pub fn iter(&self) -> core::slice::Iter<'_, T> {
        self.0.iter()
    }
}
impl<T> Default for RepeatedView<'_, T> {
    fn default() -> Self {
        Self(super::RepeatedView::default())
    }
}
impl<T> Deref for RepeatedView<'_, T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        &self.0
    }
}
impl<T> Zeroize for RepeatedView<'_, T> {
    fn zeroize(&mut self) {
        view_storage::clear(&mut self.0.elements);
    }
}
impl<T> Drop for RepeatedView<'_, T> {
    fn drop(&mut self) {
        self.zeroize();
    }
}
impl<T> ZeroizeOnDrop for RepeatedView<'_, T> {}
impl<T: Clone> Clone for RepeatedView<'_, T> {
    fn clone(&self) -> Self {
        let mut out = Self::default();
        out.reserve(self.0.elements.len());
        for value in &self.0.elements {
            out.0.elements.push(value.clone());
        }
        out
    }
}
impl<T> core::fmt::Debug for RepeatedView<'_, T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("RepeatedView([REDACTED])")
    }
}
impl<T> From<Vec<T>> for RepeatedView<'_, T> {
    fn from(values: Vec<T>) -> Self {
        Self::new(values)
    }
}
impl<T> FromIterator<T> for RepeatedView<'_, T> {
    fn from_iter<I: IntoIterator<Item = T>>(source: I) -> Self {
        let mut out = Self::default();
        for value in source {
            out.push(value);
        }
        out
    }
}
impl<T> IntoIterator for RepeatedView<'_, T> {
    type Item = T;
    type IntoIter = crate::sensitive::ViewIntoIter<T>;
    fn into_iter(mut self) -> Self::IntoIter {
        Self::IntoIter::new(core::mem::take(&mut self.0.elements))
    }
}
impl<'b, T> IntoIterator for &'b RepeatedView<'_, T> {
    type Item = &'b T;
    type IntoIter = core::slice::Iter<'b, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

/// A decoded map view that wipes owned entry storage on growth and drop.
/// Lookup and duplicate-key handling match the ordinary map view.
#[derive(PartialEq, Eq)]
pub struct MapView<'a, K, V>(super::MapView<'a, K, V>);
impl<'a, K, V> MapView<'a, K, V> {
    /// Adopt an existing allocation without shrinking it.
    #[must_use]
    pub fn new(entries: Vec<(K, V)>) -> Self {
        Self(super::MapView::new(entries))
    }
    /// Append a wire entry, retaining last-occurrence lookup semantics.
    pub fn push(&mut self, key: K, value: V) {
        view_storage::reserve(&mut self.0.entries, 1);
        self.0.entries.push((key, value));
    }
    /// Returns the number of entries (including duplicates).
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }
    /// Returns `true` if there are no entries.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    /// Iterate over all entries in wire order.
    pub fn iter(&self) -> core::slice::Iter<'_, (K, V)> {
        self.0.iter()
    }
    /// Iterate over all keys in wire order.
    pub fn keys(&self) -> impl Iterator<Item = &K> {
        self.0.keys()
    }
    /// Iterate over all values in wire order.
    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.0.values()
    }
    /// Look up a value by key, returning the last occurrence (last-write-wins).
    #[must_use]
    pub fn get<Q>(&self, key: &Q) -> Option<&V>
    where
        K: core::borrow::Borrow<Q>,
        Q: PartialEq + ?Sized,
    {
        self.0.get(key)
    }
    /// Returns `true` if an entry with the given key exists.
    #[must_use]
    pub fn contains_key<Q>(&self, key: &Q) -> bool
    where
        K: core::borrow::Borrow<Q>,
        Q: PartialEq + ?Sized,
    {
        self.0.contains_key(key)
    }
    /// Iterate over key-value pairs with duplicate keys removed (last-write-wins),
    /// wiping the temporary deduplication index buffer as it is consumed and dropped.
    ///
    /// # Panics
    ///
    /// Only if `K`'s [`Ord`] is not a total order, in which case the
    /// underlying `sort_unstable_by` may panic.
    #[must_use = "the deduplication runs when this is called; dropping the iterator wastes it"]
    pub fn iter_unique(&self) -> impl ExactSizeIterator<Item = &(K, V)>
    where
        K: Ord,
    {
        let entries = &self.0.entries;
        crate::sensitive::ViewIntoIter::new(super::last_occurrence_indices(entries))
            .map(move |i| &entries[i])
    }
    /// Count of distinct keys (`iter_unique().len()`), wiping the temporary
    /// deduplication index buffer before releasing it.
    ///
    /// # Panics
    ///
    /// As [`iter_unique`](Self::iter_unique).
    #[must_use]
    pub fn len_unique(&self) -> usize
    where
        K: Ord,
    {
        crate::sensitive::ViewIntoIter::new(super::last_occurrence_indices(&self.0.entries)).len()
    }
}
impl<K, V> Default for MapView<'_, K, V> {
    fn default() -> Self {
        Self(super::MapView::default())
    }
}
impl<K, V> Zeroize for MapView<'_, K, V> {
    fn zeroize(&mut self) {
        view_storage::clear(&mut self.0.entries);
    }
}
impl<K, V> Drop for MapView<'_, K, V> {
    fn drop(&mut self) {
        self.zeroize();
    }
}
impl<K, V> ZeroizeOnDrop for MapView<'_, K, V> {}
impl<K: Clone, V: Clone> Clone for MapView<'_, K, V> {
    fn clone(&self) -> Self {
        let mut out = Self::default();
        view_storage::reserve(&mut out.0.entries, self.0.entries.len());
        for (key, value) in &self.0.entries {
            out.0.entries.push((key.clone(), value.clone()));
        }
        out
    }
}
impl<K, V> core::fmt::Debug for MapView<'_, K, V> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("MapView([REDACTED])")
    }
}
impl<K, V> From<Vec<(K, V)>> for MapView<'_, K, V> {
    fn from(entries: Vec<(K, V)>) -> Self {
        Self::new(entries)
    }
}
impl<K, V> FromIterator<(K, V)> for MapView<'_, K, V> {
    fn from_iter<I: IntoIterator<Item = (K, V)>>(source: I) -> Self {
        let mut out = Self::default();
        for (key, value) in source {
            out.push(key, value);
        }
        out
    }
}
impl<K, V> IntoIterator for MapView<'_, K, V> {
    type Item = (K, V);
    type IntoIter = crate::sensitive::ViewIntoIter<(K, V)>;
    fn into_iter(mut self) -> Self::IntoIter {
        Self::IntoIter::new(core::mem::take(&mut self.0.entries))
    }
}
impl<'b, K, V> IntoIterator for &'b MapView<'_, K, V> {
    type Item = &'b (K, V);
    type IntoIter = core::slice::Iter<'b, (K, V)>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

#[cfg(all(test, feature = "std"))]
mod tests {
    use super::*;
    use core::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn clone_drops_and_wipes_partial_elements_when_element_clone_panics() {
        static DROPS: AtomicUsize = AtomicUsize::new(0);
        struct PanicOnSecond {
            panic: bool,
        }
        impl Clone for PanicOnSecond {
            fn clone(&self) -> Self {
                assert!(!self.panic, "boom");
                Self { panic: false }
            }
        }
        impl Drop for PanicOnSecond {
            fn drop(&mut self) {
                DROPS.fetch_add(1, Ordering::SeqCst);
            }
        }

        let mut rep = RepeatedView::default();
        rep.push(PanicOnSecond { panic: false });
        rep.push(PanicOnSecond { panic: true });
        DROPS.store(0, Ordering::SeqCst);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| rep.clone()));
        assert!(result.is_err());
        assert_eq!(DROPS.load(Ordering::SeqCst), 1);

        let mut map = MapView::default();
        map.push("a", PanicOnSecond { panic: false });
        map.push("b", PanicOnSecond { panic: true });
        DROPS.store(0, Ordering::SeqCst);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| map.clone()));
        assert!(result.is_err());
        assert_eq!(DROPS.load(Ordering::SeqCst), 1);
    }
}
