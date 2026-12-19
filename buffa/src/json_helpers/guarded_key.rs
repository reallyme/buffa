// Modified by ReallyMe Technologies Limited.
//! Parse borrowed protobuf map-key text without staging an ordinary String.
//! With the `zeroize` feature, an owned key token is wiped after parsing.
use core::{fmt, marker::PhantomData, str::FromStr};
use serde::{de::DeserializeSeed, Deserializer};

#[derive(Debug, thiserror::Error)]
enum ErrorReason {
    #[error("invalid protobuf map key")]
    Invalid,
}

/// Tiny fixed stack buffer for formatting scalar YAML map keys (integers up to
/// `i128::MIN`, 40 bytes) without heap allocation, wiped on drop under `zeroize`.
struct StackBuf {
    bytes: [u8; 48],
    len: usize,
}

impl StackBuf {
    const fn new() -> Self {
        Self {
            bytes: [0u8; 48],
            len: 0,
        }
    }

    fn as_str(&self) -> &str {
        // SAFETY: only `fmt::Write::write_str` writes UTF-8 into `bytes[..len]`.
        unsafe { core::str::from_utf8_unchecked(&self.bytes[..self.len]) }
    }
}

impl fmt::Write for StackBuf {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let end = self.len.checked_add(s.len()).ok_or(fmt::Error)?;
        if end > self.bytes.len() {
            return Err(fmt::Error);
        }
        self.bytes[self.len..end].copy_from_slice(s.as_bytes());
        self.len = end;
        Ok(())
    }
}

#[cfg(feature = "zeroize")]
impl Drop for StackBuf {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.bytes[..self.len]);
    }
}

pub(super) struct KeySeed<K>(pub(super) PhantomData<fn() -> K>);

impl<'de, K: FromStr> DeserializeSeed<'de> for KeySeed<K> {
    type Value = K;
    fn deserialize<D: Deserializer<'de>>(self, input: D) -> Result<K, D::Error> {
        struct Key<K>(PhantomData<fn() -> K>);
        impl<K: FromStr> Key<K> {
            fn parse_display<T: fmt::Display, E: serde::de::Error>(value: T) -> Result<K, E> {
                use fmt::Write as _;
                let mut buf = StackBuf::new();
                write!(buf, "{value}").map_err(|_| E::custom(ErrorReason::Invalid))?;
                K::from_str(buf.as_str()).map_err(|_| E::custom(ErrorReason::Invalid))
            }
        }
        impl<'de, K: FromStr> serde::de::Visitor<'de> for Key<K> {
            type Value = K;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a protobuf map key")
            }
            fn visit_str<E: serde::de::Error>(self, text: &str) -> Result<K, E> {
                if text == super::SERDE_JSON_NUMBER_KEY {
                    return Err(E::invalid_type(
                        serde::de::Unexpected::Other("number"),
                        &self,
                    ));
                }
                // Match the ordinary map helpers' FromStr grammar, including
                // signed zero, leading zeroes and an explicit positive sign.
                K::from_str(text).map_err(|_| E::custom(ErrorReason::Invalid))
            }
            // Without the `zeroize` feature, serde's default forwards an
            // owned token to `visit_str` and drops it.
            #[cfg(feature = "zeroize")]
            fn visit_string<E: serde::de::Error>(
                self,
                text: alloc::string::String,
            ) -> Result<K, E> {
                let text = zeroize::Zeroizing::new(text);
                self.visit_str(&text)
            }
            // Unquoted YAML scalar keys (`1: a`, `-2: b`, `true: c`) arrive as
            // native scalar visitor calls under `deserialize_any`; format on
            // the stack and parse via `K::from_str` with redacted errors.
            fn visit_bool<E: serde::de::Error>(self, value: bool) -> Result<K, E> {
                K::from_str(if value { "true" } else { "false" })
                    .map_err(|_| E::custom(ErrorReason::Invalid))
            }
            fn visit_i64<E: serde::de::Error>(self, value: i64) -> Result<K, E> {
                Self::parse_display(value)
            }
            fn visit_u64<E: serde::de::Error>(self, value: u64) -> Result<K, E> {
                Self::parse_display(value)
            }
            fn visit_i128<E: serde::de::Error>(self, value: i128) -> Result<K, E> {
                Self::parse_display(value)
            }
            fn visit_u128<E: serde::de::Error>(self, value: u128) -> Result<K, E> {
                Self::parse_display(value)
            }
            fn visit_enum<A: serde::de::EnumAccess<'de>>(
                self,
                tagged: A,
            ) -> Result<Self::Value, A::Error> {
                super::deserialize_tagged(self, tagged)
            }
            crate::reject_other_json_kinds!(f64, bytes, byte_buf, unit, seq, map);
        }
        if input.is_human_readable() {
            input.deserialize_any(Key::<K>(PhantomData))
        } else {
            input
                .deserialize_str(Key::<K>(PhantomData))
                .map_err(|_| <D::Error as serde::de::Error>::custom(ErrorReason::Invalid))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::{String, ToString};
    use serde::de::value::{
        BoolDeserializer, Error, F64Deserializer, I64Deserializer, StringDeserializer,
    };

    #[test]
    fn borrowed_and_owned_tokens_use_the_same_key_grammar() {
        for (text, number) in [("-0", 0), ("01", 1), ("+1", 1), ("-37", -37)] {
            let borrowed = KeySeed::<i32>(PhantomData)
                .deserialize(&mut serde_json::Deserializer::from_str(&alloc::format!(
                    "{text:?}"
                )))
                .unwrap();
            let owned = KeySeed::<i32>(PhantomData)
                .deserialize(StringDeserializer::<Error>::new(String::from(text)))
                .unwrap();
            assert_eq!((borrowed, owned), (number, number));
        }
        let error = KeySeed::<i32>(PhantomData)
            .deserialize(StringDeserializer::<Error>::new(String::from(
                "private-key",
            )))
            .unwrap_err();
        assert_eq!(error.to_string(), "invalid protobuf map key");

        // Unquoted integer and boolean scalar keys (as emitted by YAML) are
        // accepted when they parse into `K`.
        assert_eq!(
            KeySeed::<i32>(PhantomData)
                .deserialize(I64Deserializer::<Error>::new(-42))
                .unwrap(),
            -42
        );
        assert!(KeySeed::<bool>(PhantomData)
            .deserialize(BoolDeserializer::<Error>::new(true))
            .unwrap());

        // Out-of-range integers, wrong scalar kinds, and floats are rejected
        // without echoing the input value.
        let overflow_err = KeySeed::<i32>(PhantomData)
            .deserialize(I64Deserializer::<Error>::new(9_876_543_210))
            .unwrap_err()
            .to_string();
        assert_eq!(overflow_err, "invalid protobuf map key");
        assert!(!overflow_err.contains("9876543210"), "{overflow_err}");

        let bool_in_int_err = KeySeed::<i32>(PhantomData)
            .deserialize(BoolDeserializer::<Error>::new(true))
            .unwrap_err()
            .to_string();
        assert_eq!(bool_in_int_err, "invalid protobuf map key");

        let int_in_bool_err = KeySeed::<bool>(PhantomData)
            .deserialize(I64Deserializer::<Error>::new(987654321))
            .unwrap_err()
            .to_string();
        assert!(!int_in_bool_err.contains("987654321"), "{int_in_bool_err}");

        let float_err = KeySeed::<i32>(PhantomData)
            .deserialize(F64Deserializer::<Error>::new(12345.5))
            .unwrap_err()
            .to_string();
        assert!(!float_err.contains("12345"), "{float_err}");
    }
}
