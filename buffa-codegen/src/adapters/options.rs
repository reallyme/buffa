//! Convert typed descriptor options into the same validated Rust configuration.

use buffa::ExtensionSet;
use buffa_proto_options as pb;

use crate::generated::descriptor::FileDescriptorProto;

use super::*;

// Unknown metadata fails closed: accepting a future ownership or projection
// rule while ignoring its new fields would silently change the native API.
macro_rules! known {
    ($value:expr) => {
        if !$value.__buffa_unknown_fields.is_empty() {
            return Err(ErrorReason::InvalidManifest.into());
        }
    };
}

/// Combine the `(buffa.ext.file).adapters` options of the requested files.
///
/// Returns `None` when no requested file declares them, so the caller can
/// decide whether an explicit configuration makes them optional.
pub(crate) fn descriptor_options(
    files: &[FileDescriptorProto],
    requested: &[String],
) -> Result<Option<AdapterConfig>, AdapterError> {
    let mut combined = AdapterConfig {
        version: config::MANIFEST_VERSION,
        selectors: Vec::new(),
        payloads: Vec::new(),
        borrowed: Vec::new(),
        ports: Vec::new(),
    };
    let mut found = false;
    for file in files
        .iter()
        .filter(|f| f.name.as_ref().is_some_and(|n| requested.contains(n)))
    {
        let Some(options) = file.options.as_option() else {
            continue;
        };
        if options.unknown_fields().iter().any(|field| {
            field.number == pb::FILE.number()
                && !matches!(field.data, buffa::UnknownFieldData::LengthDelimited(_))
        }) {
            return Err(ErrorReason::InvalidManifest.into());
        }
        if !options.has_extension(&pb::FILE) {
            continue;
        }
        // The extension is statically paired with FileOptions; no dynamic
        // extendee is accepted. A present but undecodable value is an error.
        let options = options
            .extension(&pb::FILE)
            .ok_or(ErrorReason::InvalidManifest)?;
        known!(options);
        let Some(native) = options.adapters.as_option() else {
            continue;
        };
        let config = AdapterConfig::try_from(native)?;
        found = true;
        combined.selectors.extend(config.selectors);
        combined.payloads.extend(config.payloads);
        combined.borrowed.extend(config.borrowed);
        combined.ports.extend(config.ports);
    }
    Ok(found.then_some(combined))
}
