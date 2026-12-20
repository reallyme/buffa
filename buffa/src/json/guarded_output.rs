// SPDX-FileCopyrightText: Copyright © 2026 ReallyMe Technologies Limited. All rights reserved
// SPDX-License-Identifier: Apache-2.0

use crate::sensitive::Zeroizing;
use core::borrow::Borrow;
use std::collections::BTreeMap;
use std::io::{self, Write};
use zeroize::Zeroize;

/// A failure to encode a bounded protobuf JSON document. No input data or
/// serializer diagnostics are retained in the error.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum JsonEncodeError {
    /// The encoded document exceeds the caller's output byte budget.
    #[error("protobuf JSON output limit exceeded")]
    LimitExceeded,
    /// The exact output allocation could not be reserved.
    #[error("protobuf JSON output reservation failed")]
    Allocation,
    /// The message could not be serialized.
    #[error("protobuf JSON serialization failed")]
    Serialization,
    /// The two serialization passes emitted different byte counts.
    #[error("inconsistent protobuf JSON output length")]
    InconsistentLength,
}

/// Bounded JSON output for JSON-capable protobuf messages.
///
/// The blanket implementation keeps the allocation and wiping guarantees
/// identical for binary and text consumers. Text output takes ownership of
/// the encoded allocation without copying it.
///
/// Requires the `json`, `std`, and `zeroize` crate features (`serde_json`'s
/// streaming writer requires `std`, so this API is unavailable on `no_std`).
pub trait GuardedJsonMessage: crate::Message + serde::Serialize {
    /// Encode as compact UTF-8 JSON with an inclusive byte limit, accounting
    /// for JSON escapes.
    ///
    /// Avoid growing the returned [`Zeroizing<Vec<u8>>`] (for example via
    /// `push` or `extend_from_slice`), as reallocating a `Vec` can free the
    /// prior plaintext buffer without wiping it.
    ///
    /// # Errors
    ///
    /// Returns the same failures as [`encode_guarded_json`].
    fn guarded_json_bytes(&self, max_bytes: usize) -> Result<Zeroizing<Vec<u8>>, JsonEncodeError>;

    /// Encode directly into a wiping compact UTF-8 JSON string without copying.
    ///
    /// Avoid growing the returned [`Zeroizing<String>`], as reallocating a
    /// `String` can free the prior plaintext buffer without wiping it.
    ///
    /// # Errors
    ///
    /// Returns a typed encoding error if the document cannot be encoded
    /// within the byte limit or if its bytes are not valid UTF-8.
    fn guarded_json_text(&self, max_bytes: usize) -> Result<Zeroizing<String>, JsonEncodeError>;
}

impl<M: crate::Message + serde::Serialize> GuardedJsonMessage for M {
    fn guarded_json_bytes(&self, max_bytes: usize) -> Result<Zeroizing<Vec<u8>>, JsonEncodeError> {
        encode_guarded_json(self, max_bytes)
    }

    fn guarded_json_text(&self, max_bytes: usize) -> Result<Zeroizing<String>, JsonEncodeError> {
        let mut bytes = self.guarded_json_bytes(max_bytes)?;
        String::from_utf8(core::mem::take(&mut *bytes))
            .map(Zeroizing::new)
            .map_err(|error| {
                error.into_bytes().zeroize();
                JsonEncodeError::Serialization
            })
    }
}

/// Encode a serializable protobuf message, view, or guarded container into a
/// compact UTF-8 JSON byte buffer that is wiped on drop.
///
/// The size pass retains no bytes. The second pass writes into an exact
/// slice so an allocation containing plaintext is never grown or retired
/// unwiped. Serialization must be deterministic across both passes.
/// The limit covers encoded bytes, including escapes, and is independent of
/// any allocations made internally by the value's serializer.
///
/// Avoid growing the returned [`Zeroizing<Vec<u8>>`] (for example via `push`
/// or `extend_from_slice`), as reallocating a `Vec` can free the prior
/// plaintext buffer without wiping it.
///
/// Requires the `json`, `std`, and `zeroize` crate features (`serde_json`'s
/// streaming writer requires `std`, so this API is unavailable on `no_std`).
///
/// # Errors
///
/// Returns a typed error on overflow, excess length, allocation failure,
/// serialization failure, or a change in length between passes.
pub fn encode_guarded_json<T: serde::Serialize + ?Sized>(
    value: &T,
    max_bytes: usize,
) -> Result<Zeroizing<Vec<u8>>, JsonEncodeError> {
    encode(value, max_bytes)
}

/// Encode an ordered slice of serializable protobuf messages or views as a
/// compact UTF-8 JSON array.
///
/// Accepts slices of owned messages (`&[M]`), borrowed references (`&[&M]`),
/// or message views (`&[MView<'_>]`).
///
/// Requires the `json`, `std`, and `zeroize` crate features.
///
/// # Errors
///
/// The same failures as [`encode_guarded_json`] apply to the entire array.
pub fn encode_guarded_json_array<T: serde::Serialize>(
    items: &[T],
    max_bytes: usize,
) -> Result<Zeroizing<Vec<u8>>, JsonEncodeError> {
    encode(items, max_bytes)
}

/// Encode an ordered map of string keys to serializable protobuf messages or
/// views in lexical key order as a compact UTF-8 JSON object.
///
/// Accepts any key type implementing [`Borrow<str>`] (such as `&str`, `String`,
/// `Cow<'_, str>`, or guarded string newtypes) and any serializable value
/// (`M`, `&M`, or views), avoiding cloning sensitive values.
///
/// Requires the `json`, `std`, and `zeroize` crate features.
///
/// # Errors
///
/// The byte budget includes escaped keys and delimiters. The same failures
/// as [`encode_guarded_json`] apply to the entire object.
pub fn encode_guarded_json_object<K, V>(
    entries: &BTreeMap<K, V>,
    max_bytes: usize,
) -> Result<Zeroizing<Vec<u8>>, JsonEncodeError>
where
    K: Borrow<str>,
    V: serde::Serialize,
{
    encode(&BorrowedStrMap(entries), max_bytes)
}

struct BorrowedStrMap<'a, K, V>(&'a BTreeMap<K, V>);

impl<K, V> serde::Serialize for BorrowedStrMap<'_, K, V>
where
    K: Borrow<str>,
    V: serde::Serialize,
{
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (k, v) in self.0 {
            map.serialize_entry(k.borrow(), v)?;
        }
        map.end()
    }
}

struct SizeWriter {
    size: usize,
    limit: usize,
    exceeded: bool,
}

impl Write for SizeWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.exceeded {
            return Err(io::ErrorKind::WriteZero.into());
        }
        let Some(next) = self
            .size
            .checked_add(bytes.len())
            .filter(|n| *n <= self.limit)
        else {
            self.exceeded = true;
            return Err(io::ErrorKind::WriteZero.into());
        };
        self.size = next;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct SliceWriter<'a> {
    remaining: &'a mut [u8],
    overrun: bool,
}

impl Write for SliceWriter<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.overrun {
            return Err(io::ErrorKind::WriteZero.into());
        }
        let Some((head, tail)) =
            core::mem::take(&mut self.remaining).split_at_mut_checked(bytes.len())
        else {
            self.overrun = true;
            return Err(io::ErrorKind::WriteZero.into());
        };
        head.copy_from_slice(bytes);
        self.remaining = tail;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn encode<T: serde::Serialize + ?Sized>(
    value: &T,
    limit: usize,
) -> Result<Zeroizing<Vec<u8>>, JsonEncodeError> {
    let mut count = SizeWriter {
        size: 0,
        limit,
        exceeded: false,
    };
    let result = serde_json::to_writer(&mut count, value);
    if count.exceeded {
        return Err(JsonEncodeError::LimitExceeded);
    }
    result.map_err(|_| JsonEncodeError::Serialization)?;
    let mut bytes = Zeroizing::new(Vec::new());
    bytes
        .try_reserve_exact(count.size)
        .map_err(|_| JsonEncodeError::Allocation)?;
    bytes.resize(count.size, 0);
    let mut writer = SliceWriter {
        remaining: bytes.as_mut_slice(),
        overrun: false,
    };
    let write_result = serde_json::to_writer(&mut writer, value);
    if writer.overrun {
        return Err(JsonEncodeError::InconsistentLength);
    }
    write_result.map_err(|_| JsonEncodeError::Serialization)?;
    if !writer.remaining.is_empty() {
        return Err(JsonEncodeError::InconsistentLength);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::ser::{Error, SerializeSeq};
    use std::cell::Cell;

    #[test]
    fn guarded_output_counts_escaped_bytes_and_overflow() {
        let value = "é\n\0\"\\";
        let expected = serde_json::to_vec(value).unwrap();
        let size = expected.len();
        assert_eq!(&*encode(value, size).unwrap(), &expected);
        for limit in 0..size {
            assert_eq!(
                encode(value, limit).unwrap_err(),
                JsonEncodeError::LimitExceeded
            );
        }
        let mut count = SizeWriter {
            size: usize::MAX,
            limit: usize::MAX,
            exceeded: false,
        };
        assert!(count.write_all(b"x").is_err());
        assert!(count.exceeded);
        // Once exceeded, subsequent smaller writes stay rejected immediately.
        let mut latched = SizeWriter {
            size: 0,
            limit: 4,
            exceeded: false,
        };
        assert!(latched.write(b"12345").is_err());
        assert!(latched.exceeded);
        assert!(latched.write(b"a").is_err());
        assert_eq!(latched.size, 0);
    }

    struct Changing<'a> {
        first: Cell<bool>,
        second: Option<&'a str>,
    }

    impl serde::Serialize for Changing<'_> {
        fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            let mut seq = serializer.serialize_seq(Some(2))?;
            seq.serialize_element("sensitive prefix")?;
            let value = if self.first.replace(false) {
                "initial"
            } else {
                self.second
                    .ok_or_else(|| S::Error::custom("private diagnostic"))?
            };
            seq.serialize_element(value)?;
            seq.end()
        }
    }

    #[test]
    fn guarded_output_rejects_partial_writes_and_changing_lengths() {
        let limited = Changing {
            first: Cell::new(true),
            second: None,
        };
        assert_eq!(
            encode(&limited, 20).unwrap_err(),
            JsonEncodeError::LimitExceeded
        );
        assert!(!limited.first.get());
        for second in [Some("x"), Some("substantially longer")] {
            let input = Changing {
                first: Cell::new(true),
                second,
            };
            assert_eq!(
                encode(&input, usize::MAX).unwrap_err(),
                JsonEncodeError::InconsistentLength
            );
        }
        for first in [false, true] {
            let input = Changing {
                first: Cell::new(first),
                second: None,
            };
            let error = encode(&input, usize::MAX).unwrap_err();
            assert_eq!(error, JsonEncodeError::Serialization);
            assert!(!error.to_string().contains("private"));
        }
    }

    #[test]
    fn slice_writer_latches_overrun_without_partial_copy() {
        let mut buf = [0u8; 4];
        let mut writer = SliceWriter {
            remaining: &mut buf,
            overrun: false,
        };
        assert_eq!(writer.write(b"ab").unwrap(), 2);
        // Writing 3 bytes into 2 remaining must fail without writing a prefix.
        assert!(writer.write(b"XYZ").is_err());
        assert!(writer.overrun);
        // Once latched, even a 0-byte or 1-byte write fails.
        assert!(writer.write(b"c").is_err());
        assert_eq!(buf, *b"ab\0\0");
    }

    #[test]
    fn guarded_output_accepts_owned_string_keys_and_borrowed_values() {
        let msg = "secret";
        let map = BTreeMap::from([(String::from("b"), &msg), (String::from("a"), &msg)]);
        let expected = serde_json::to_vec(&map).unwrap();
        let encoded = encode_guarded_json_object(&map, expected.len()).unwrap();
        assert_eq!(&*encoded, &expected);

        let refs = [&msg, &msg];
        let expected_arr = serde_json::to_vec(&refs).unwrap();
        assert_eq!(
            &*encode_guarded_json_array(&refs, expected_arr.len()).unwrap(),
            &expected_arr
        );
    }
}
