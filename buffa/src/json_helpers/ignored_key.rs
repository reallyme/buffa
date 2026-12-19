//! Classify an ignored object key without retaining or copying its text.

use serde::de::{
    Deserialize, Deserializer, EnumAccess, MapAccess, SeqAccess, VariantAccess, Visitor,
};

/// An ignored key, retaining only whether it is Serde JSON's number token.
/// Shared by typed and reflective Empty codecs to avoid copying unknown keys.
#[doc(hidden)]
pub enum IgnoredObjectKey {
    /// Serde JSON's synthetic number-token spelling.
    NumberToken,
    /// Any other key, discarded without retaining its payload.
    Other,
}

impl<'de> Deserialize<'de> for IgnoredObjectKey {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Key;
        impl<'de> Visitor<'de> for Key {
            type Value = IgnoredObjectKey;
            fn expecting(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                f.write_str("an ignored object key")
            }
            fn visit_str<E>(self, value: &str) -> Result<Self::Value, E> {
                Ok(if value == super::SERDE_JSON_NUMBER_KEY {
                    IgnoredObjectKey::NumberToken
                } else {
                    IgnoredObjectKey::Other
                })
            }
            #[cfg(feature = "zeroize")]
            fn visit_string<E>(self, value: alloc::string::String) -> Result<Self::Value, E> {
                let kind = if value == super::SERDE_JSON_NUMBER_KEY {
                    IgnoredObjectKey::NumberToken
                } else {
                    IgnoredObjectKey::Other
                };
                super::discard_rejected_text(value);
                Ok(kind)
            }
            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(IgnoredObjectKey::Other)
            }
            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(IgnoredObjectKey::Other)
            }
            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(IgnoredObjectKey::Other)
            }
            fn visit_i128<E>(self, _: i128) -> Result<Self::Value, E> {
                Ok(IgnoredObjectKey::Other)
            }
            fn visit_u128<E>(self, _: u128) -> Result<Self::Value, E> {
                Ok(IgnoredObjectKey::Other)
            }
            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok(IgnoredObjectKey::Other)
            }
            fn visit_bytes<E>(self, _: &[u8]) -> Result<Self::Value, E> {
                Ok(IgnoredObjectKey::Other)
            }
            #[cfg(feature = "zeroize")]
            fn visit_byte_buf<E>(self, value: alloc::vec::Vec<u8>) -> Result<Self::Value, E> {
                super::discard_rejected_bytes(value);
                Ok(IgnoredObjectKey::Other)
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(IgnoredObjectKey::Other)
            }
            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(IgnoredObjectKey::Other)
            }
            fn visit_some<D2: Deserializer<'de>>(self, d: D2) -> Result<Self::Value, D2::Error> {
                let _depth = crate::json::enter_recursion()?;
                d.deserialize_ignored_any(self)
            }
            fn visit_newtype_struct<D2: Deserializer<'de>>(
                self,
                d: D2,
            ) -> Result<Self::Value, D2::Error> {
                let _depth = crate::json::enter_recursion()?;
                d.deserialize_ignored_any(self)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let _depth = crate::json::enter_recursion()?;
                while seq.next_element::<IgnoredObjectKey>()?.is_some() {}
                Ok(IgnoredObjectKey::Other)
            }
            fn visit_enum<A: EnumAccess<'de>>(self, data: A) -> Result<Self::Value, A::Error> {
                let _depth = crate::json::enter_recursion()?;
                let (_, variant) = data.variant::<IgnoredObjectKey>()?;
                variant.newtype_variant::<IgnoredObjectKey>()?;
                Ok(IgnoredObjectKey::Other)
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let _depth = crate::json::enter_recursion()?;
                while map
                    .next_entry::<IgnoredObjectKey, IgnoredObjectKey>()?
                    .is_some()
                {}
                Ok(IgnoredObjectKey::Other)
            }
        }
        // Always drive `deserialize_ignored_any` regardless of `zeroize` so
        // enabling `zeroize` stays strictly additive: `serde_json` skips
        // unknown values in place without allocating strings/bytes and accepts
        // the exact same grammar (`1e999`, lone surrogates, deep nesting),
        // while deserializers that forward `deserialize_ignored_any` to
        // `deserialize_any` (such as YAML) still hit `visit_string` /
        // `visit_byte_buf` and wipe owned buffers under `zeroize`.
        d.deserialize_ignored_any(Key)
    }
}

/// Discards any serde value without retaining it, wiping owned `String` and
/// `Vec<u8>` buffers delivered by the deserializer when `zeroize` is enabled.
///
/// Used by lenient guarded message deserializers to skip unknown field values
/// and by [`super::deserialize_tagged`] to discard carrier tags without leaving
/// owned copies in freed memory.
#[doc(hidden)]
pub struct IgnoredValue;

impl<'de> Deserialize<'de> for IgnoredValue {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Vis;
        impl<'de> Visitor<'de> for Vis {
            type Value = IgnoredValue;
            fn expecting(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                f.write_str("any ignored value")
            }
            fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
                Ok(IgnoredValue)
            }
            #[cfg(feature = "zeroize")]
            fn visit_string<E>(self, value: alloc::string::String) -> Result<Self::Value, E> {
                super::discard_rejected_text(value);
                Ok(IgnoredValue)
            }
            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(IgnoredValue)
            }
            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(IgnoredValue)
            }
            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(IgnoredValue)
            }
            fn visit_i128<E>(self, _: i128) -> Result<Self::Value, E> {
                Ok(IgnoredValue)
            }
            fn visit_u128<E>(self, _: u128) -> Result<Self::Value, E> {
                Ok(IgnoredValue)
            }
            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok(IgnoredValue)
            }
            fn visit_bytes<E>(self, _: &[u8]) -> Result<Self::Value, E> {
                Ok(IgnoredValue)
            }
            #[cfg(feature = "zeroize")]
            fn visit_byte_buf<E>(self, value: alloc::vec::Vec<u8>) -> Result<Self::Value, E> {
                super::discard_rejected_bytes(value);
                Ok(IgnoredValue)
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(IgnoredValue)
            }
            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(IgnoredValue)
            }
            fn visit_some<D2: Deserializer<'de>>(self, d: D2) -> Result<Self::Value, D2::Error> {
                let _depth = crate::json::enter_recursion()?;
                d.deserialize_ignored_any(self)
            }
            fn visit_newtype_struct<D2: Deserializer<'de>>(
                self,
                d: D2,
            ) -> Result<Self::Value, D2::Error> {
                let _depth = crate::json::enter_recursion()?;
                d.deserialize_ignored_any(self)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let _depth = crate::json::enter_recursion()?;
                while seq.next_element::<IgnoredValue>()?.is_some() {}
                Ok(IgnoredValue)
            }
            fn visit_enum<A: EnumAccess<'de>>(self, data: A) -> Result<Self::Value, A::Error> {
                let _depth = crate::json::enter_recursion()?;
                let (_, variant) = data.variant::<IgnoredValue>()?;
                variant.newtype_variant::<IgnoredValue>()?;
                Ok(IgnoredValue)
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let _depth = crate::json::enter_recursion()?;
                while map.next_entry::<IgnoredValue, IgnoredValue>()?.is_some() {}
                Ok(IgnoredValue)
            }
        }
        // Always drive `deserialize_ignored_any` regardless of `zeroize` so
        // enabling `zeroize` stays strictly additive and never changes which
        // unknown JSON fields are accepted (e.g. `1e999`, lone surrogates,
        // deep nesting) while still wiping any owned `String`/`Vec<u8>`
        // delivered by forwarding deserializers (e.g. YAML).
        d.deserialize_ignored_any(Vis)
    }
}

#[cfg(test)]
mod tests {
    use super::IgnoredValue;
    use serde::de::IgnoredAny;

    #[test]
    fn ignored_value_matches_ignored_any_grammar_under_zeroize() {
        let deep_array = alloc::format!("{}1{}", "[".repeat(200), "]".repeat(200));
        let cases = [
            "1e999",
            r#""\uD800""#,
            deep_array.as_str(),
            r#"{"a":1,"b":[true,null,"ok"]}"#,
        ];
        for json in cases {
            let expected = serde_json::from_str::<IgnoredAny>(json).is_ok();
            let actual = serde_json::from_str::<IgnoredValue>(json).is_ok();
            assert_eq!(
                actual, expected,
                "IgnoredValue diverged from IgnoredAny on {json}"
            );
        }
    }
}
