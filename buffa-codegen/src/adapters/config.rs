//! Typed manifest for process-local adapters. No entry contains Rust source.

use std::io::Read;

use super::{AdapterError, ErrorReason};

// Serde's struct derive also accepts sequences by position. Manifest objects
// must be name-bound at every nesting level, including inside arrays. Passing
// the map directly preserves duplicate-key detection without a JSON value tree.
fn manifest_object<'de, T: serde::Deserialize<'de>, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<T, D::Error> {
    struct Object<T>(core::marker::PhantomData<T>);
    impl<'de, T: serde::Deserialize<'de>> serde::de::Visitor<'de> for Object<T> {
        type Value = T;

        fn expecting(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            f.write_str("a native adapter manifest object")
        }

        fn visit_map<A: serde::de::MapAccess<'de>>(self, map: A) -> Result<T, A::Error> {
            T::deserialize(serde::de::value::MapAccessDeserializer::new(map))
        }
    }
    deserializer.deserialize_map(Object(core::marker::PhantomData))
}

// Absence is distinct from a present null. A member excluded by the
// discriminator is invalid even if its value is null.
fn manifest_member<'de, T: serde::Deserialize<'de>, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

macro_rules! deserialize_manifest_object {
    ($ty:ident, { $($(#[$attr:meta])* $name:ident: $field:ty,)* }) => {
        impl<'de> ::serde::Deserialize<'de> for $ty {
            fn deserialize<D: ::serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                #[derive(::serde::Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Members { $($(#[$attr])* $name: $field,)* }
                let Members { $($name,)* } = manifest_object(deserializer)?;
                Ok($ty { $($name,)* })
            }
        }
    };
}

include!("generated/manifest.rs");
include!("generated/variants.rs");

/// Maximum encoded size of an adapter manifest (1 MiB).
pub const MAX_MANIFEST_BYTES: usize = 1024 * 1024;

impl AdapterConfig {
    /// Decode a bounded manifest without exposing input in diagnostics.
    ///
    /// # Errors
    /// Returns a fixed reason for oversized, malformed or unsupported input.
    pub fn from_json(bytes: &[u8]) -> Result<Self, AdapterError> {
        if bytes.len() > MAX_MANIFEST_BYTES {
            return Err(ErrorReason::ManifestTooLarge.into());
        }
        let config: Self =
            serde_json::from_slice(bytes).map_err(|_| ErrorReason::InvalidManifest)?;
        if config.version != MANIFEST_VERSION {
            return Err(ErrorReason::UnsupportedVersion.into());
        }
        Ok(config)
    }

    /// Read a manifest with the same bound as [`Self::from_json`].
    ///
    /// # Errors
    /// Returns a fixed I/O, size or manifest error, without retaining paths.
    pub fn read_json(path: impl AsRef<std::path::Path>) -> Result<Self, AdapterError> {
        let limit = MAX_MANIFEST_BYTES
            .checked_add(1)
            .and_then(|n| u64::try_from(n).ok())
            .ok_or(ErrorReason::ManifestTooLarge)?;
        let file = std::fs::File::open(path).map_err(|_| ErrorReason::ManifestIo)?;
        let mut bytes = Vec::new();
        file.take(limit)
            .read_to_end(&mut bytes)
            .map_err(|_| ErrorReason::ManifestIo)?;
        Self::from_json(&bytes)
    }
}
