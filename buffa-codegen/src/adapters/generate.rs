//! Validate the complete request before returning any native declarations.

use std::collections::{BTreeMap, BTreeSet};

use proc_macro2::{Ident, TokenStream};

use crate::generated::descriptor::{EnumDescriptorProto, FileDescriptorProto};
use crate::{GeneratedFile, GeneratedFileKind};

use super::{config, AdapterConfig, AdapterError, BorrowedSource, ErrorReason};

mod closed;
mod payload;
mod schema;

use closed::closed;
use payload::payload_enum;
use schema::Schema;

fn ident(name: &str) -> Result<Ident, AdapterError> {
    // Reject structural syntax before tokenization: a deeply nested token
    // group must never reach a general Rust parser through a name string.
    if !name
        .bytes()
        .all(|b| !b.is_ascii() || b.is_ascii_alphanumeric() || b == b'_')
    {
        return Err(ErrorReason::InvalidIdentifier.into());
    }
    // syn's identifier parser does not track every newer edition keyword.
    // Native declarations must remain usable by consumers on those editions.
    if name.starts_with("r#") || crate::idents::is_rust_keyword(name) {
        return Err(ErrorReason::InvalidIdentifier.into());
    }
    let value: Ident = syn::parse_str(name).map_err(|_| ErrorReason::InvalidIdentifier)?;
    if matches!(
        name,
        "self" | "Self" | "super" | "crate" | "_" | "r#self" | "r#Self" | "r#super" | "r#crate"
    ) {
        return Err(ErrorReason::InvalidIdentifier.into());
    }
    Ok(value)
}

fn path(name: &str) -> Result<syn::Path, AdapterError> {
    let value = impl_path(name)?;
    // An external binding must identify the same type in a declaration
    // and in each direction of a conversion. Self changes between impls.
    if value.segments.first().is_some_and(|s| s.ident == "Self") {
        return Err(ErrorReason::InvalidRustPath.into());
    }
    Ok(value)
}

fn impl_path(name: &str) -> Result<syn::Path, AdapterError> {
    // Only module-path syntax reaches syn. In particular, nested generics or
    // token groups cannot exhaust the parser's stack before being rejected.
    if !name.bytes().all(|b| {
        !b.is_ascii()
            || b.is_ascii_alphanumeric()
            || b.is_ascii_whitespace()
            || matches!(b, b'_' | b':' | b'#')
    }) {
        return Err(ErrorReason::InvalidRustPath.into());
    }
    let value: syn::Path = syn::parse_str(name).map_err(|_| ErrorReason::InvalidRustPath)?;
    // syn accepts path-position keywords outside their legal prefix.
    // Rust allows `self::super` and chains of `super`, but a module, a
    // global root, `Self` or `crate` ends that prefix.
    let mut parent_allowed = value.leading_colon.is_none();
    for (index, segment) in value.segments.iter().enumerate() {
        let first = index == 0 && value.leading_colon.is_none();
        let name = segment.ident.to_string();
        let valid = match name.as_str() {
            "self" | "Self" | "crate" => first,
            "super" => parent_allowed,
            _ => !crate::idents::is_rust_keyword(&name),
        };
        if !valid || !matches!(segment.arguments, syn::PathArguments::None) {
            return Err(ErrorReason::InvalidRustPath.into());
        }
        parent_allowed = matches!(name.as_str(), "self" | "super");
    }
    if parent_allowed || value.is_ident("crate") || value.is_ident("Self") {
        return Err(ErrorReason::InvalidRustPath.into());
    }
    Ok(value)
}

/// Generate standalone native adapter files, validating complete coverage first.
///
/// Outputs have [`GeneratedFileKind::Adapter`] and are intentionally excluded
/// from the portable module tree. Include each in its native API module. This
/// function neither reads files nor changes descriptors or portable generation.
///
/// # Errors
/// Returns a fixed [`ErrorReason`] for invalid metadata, incomplete coverage,
/// incompatible ownership, ambiguous aliases or sources outside the request.
pub fn generate_adapters(
    files: &[FileDescriptorProto],
    requested: &[String],
    config: &AdapterConfig,
) -> Result<Vec<GeneratedFile>, AdapterError> {
    if config.version != config::MANIFEST_VERSION {
        return Err(ErrorReason::UnsupportedVersion.into());
    }
    let mut schema = Schema::new(files)?;
    for selector in &config.selectors {
        schema
            .native_selectors
            .entry(selector.wire.source.clone())
            .or_default()
            .insert(selector.name.clone());
    }
    let mut names = BTreeSet::new();
    let mut ports = BTreeMap::new();
    for port in &config.ports {
        ident(&port.name)?;
        if ports
            .insert(port.name.as_str(), path(&port.rust_trait)?)
            .is_some()
        {
            return Err(ErrorReason::DuplicateName.into());
        }
    }
    let mut output = BTreeMap::new();
    let mut emit = |file: &str, name: &str, tokens: TokenStream| -> Result<(), AdapterError> {
        ident(name)?;
        if !names.insert(name.to_owned()) {
            return Err(ErrorReason::DuplicateName.into());
        }
        let stem = file.strip_suffix(".rs").ok_or(ErrorReason::InvalidOutput)?;
        if stem.is_empty()
            || stem.eq_ignore_ascii_case("mod")
            || !stem.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || is_reserved_windows_file_stem(stem)
        {
            return Err(ErrorReason::InvalidOutput.into());
        }
        let syntax = syn::parse2::<syn::File>(tokens).map_err(|_| ErrorReason::InvalidSyntax)?;
        let content = format!(
            "{}{}",
            crate::GENERATED_HEADER,
            prettyplease::unparse(&syntax)
        );
        let generated = GeneratedFile {
            name: file.to_owned(),
            package: String::new(),
            content,
            kind: GeneratedFileKind::Adapter,
        };
        // Files may be written on a case-insensitive filesystem even when
        // generation runs on a case-sensitive build host.
        if output
            .insert(file.to_ascii_lowercase(), generated)
            .is_some()
        {
            return Err(ErrorReason::DuplicateOutput.into());
        }
        Ok(())
    };
    for selector in &config.selectors {
        schema.in_scope(&selector.wire.source, requested)?;
        // Legacy inputs emit conversion impls too. Imported types remain
        // available for inspecting payload fields, not for adding new APIs.
        for legacy in &selector.legacy {
            schema.in_scope(&legacy.wire.source, requested)?;
        }
        emit(&selector.file, &selector.name, closed(&schema, selector)?)?;
    }
    for selector in &config.payloads {
        schema.in_scope(&selector.source, requested)?;
        let cases = enum_cases(schema.enumeration(&selector.source)?)?;
        let tokens = payload_enum(
            &schema,
            &ports,
            &selector.name,
            &selector.variants,
            &cases,
            false,
            None,
        )?;
        emit(&selector.file, &selector.name, tokens)?;
    }
    for adapter in &config.borrowed {
        let (cases, oneof) = match &adapter.source {
            BorrowedSource::Enum { source } => {
                schema.in_scope(source, requested)?;
                (enum_cases(schema.enumeration(source)?)?, None)
            }
            BorrowedSource::Oneof { message, name } => {
                schema.in_scope(message, requested)?;
                let descriptor = schema.message(message)?;
                let mut declarations = descriptor
                    .oneof_decl
                    .iter()
                    .enumerate()
                    .filter(|(_, o)| o.name.as_deref() == Some(name));
                let (index, _) = declarations.next().ok_or(ErrorReason::MissingDescriptor)?;
                if declarations.next().is_some() {
                    return Err(ErrorReason::InvalidDescriptor.into());
                }
                let index = i32::try_from(index).map_err(|_| ErrorReason::InvalidDescriptor)?;
                let mut cases = BTreeMap::new();
                for field in &descriptor.field {
                    if field.oneof_index != Some(index) || field.proto3_optional == Some(true) {
                        return Err(ErrorReason::UncoveredField.into());
                    }
                    let name = field
                        .name
                        .as_deref()
                        .ok_or(ErrorReason::InvalidDescriptor)?;
                    if cases
                        .insert(
                            name.to_owned(),
                            field.number.ok_or(ErrorReason::InvalidDescriptor)?,
                        )
                        .is_some()
                    {
                        return Err(ErrorReason::InvalidDescriptor.into());
                    }
                }
                if cases.is_empty() {
                    return Err(ErrorReason::InvalidDescriptor.into());
                }
                (cases, Some(message.as_str()))
            }
        };
        let tokens = payload_enum(
            &schema,
            &ports,
            &adapter.name,
            &adapter.variants,
            &cases,
            true,
            oneof,
        )?;
        emit(&adapter.file, &adapter.name, tokens)?;
    }
    Ok(output.into_values().collect())
}

fn enum_values(descriptor: &EnumDescriptorProto) -> Result<BTreeMap<String, i32>, AdapterError> {
    let mut values = BTreeMap::new();
    for value in &descriptor.value {
        let name = value
            .name
            .as_deref()
            .ok_or(ErrorReason::InvalidDescriptor)?;
        let number = value.number.ok_or(ErrorReason::InvalidDescriptor)?;
        let mut bytes = name.bytes();
        if !bytes
            .next()
            .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
            || !bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return Err(ErrorReason::InvalidDescriptor.into());
        }
        if values.insert(name.to_owned(), number).is_some() {
            return Err(ErrorReason::InvalidDescriptor.into());
        }
    }
    // Unspecified is a numeric boundary, not a unique spelling: protobuf
    // enums may legally declare several names for zero with allow_alias.
    if !values.values().any(|&number| number == 0) {
        return Err(ErrorReason::InvalidDescriptor.into());
    }
    Ok(values)
}

fn enum_cases(descriptor: &EnumDescriptorProto) -> Result<BTreeMap<String, i32>, AdapterError> {
    let mut cases = enum_values(descriptor)?;
    cases.retain(|_, n| *n != 0);
    if cases.is_empty() {
        return Err(ErrorReason::InvalidDescriptor.into());
    }
    Ok(cases)
}

fn claim<'a>(
    values: &'a BTreeMap<String, i32>,
    claimed: &mut BTreeSet<String>,
    source: &str,
) -> Result<&'a i32, AdapterError> {
    let number = values.get(source).ok_or(ErrorReason::UnknownCase)?;
    if *number == 0 {
        return Err(ErrorReason::UnspecifiedCase.into());
    }
    if !claimed.insert(source.to_owned()) {
        return Err(ErrorReason::DuplicateCase.into());
    }
    Ok(number)
}

/// These names resolve to devices on Windows even with an `.rs` extension.
/// Apply the restriction on every host so generated files remain portable.
fn is_reserved_windows_file_stem(stem: &str) -> bool {
    if ["CON", "PRN", "AUX", "NUL"]
        .iter()
        .any(|reserved| stem.eq_ignore_ascii_case(reserved))
    {
        return true;
    }
    let Some((&number, prefix)) = stem.as_bytes().split_last() else {
        return false;
    };
    (b'1'..=b'9').contains(&number)
        && (prefix.eq_ignore_ascii_case(b"COM") || prefix.eq_ignore_ascii_case(b"LPT"))
}
