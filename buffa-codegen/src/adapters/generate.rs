//! Validate the complete request before returning any native declarations.

use std::collections::{BTreeMap, BTreeSet};

use proc_macro2::{Ident, TokenStream};

use crate::generated::descriptor::field_descriptor_proto::{Label, Type};
use crate::generated::descriptor::{
    DescriptorProto, EnumDescriptorProto, FieldDescriptorProto, FileDescriptorProto,
};
use crate::{GeneratedFile, GeneratedFileKind};

use super::{config, AdapterConfig, AdapterError, BorrowedSource, ErrorReason, FieldSource};

mod closed;
mod payload;

use closed::closed;
use payload::payload_enum;

const MAX_FIELD_DEPTH: usize = 64;

struct Schema<'a> {
    enums: BTreeMap<String, (&'a EnumDescriptorProto, &'a str)>,
    messages: BTreeMap<String, (&'a DescriptorProto, &'a str)>,
    native_selectors: BTreeMap<String, BTreeSet<String>>,
}

impl<'a> Schema<'a> {
    fn new(files: &'a [FileDescriptorProto]) -> Result<Self, AdapterError> {
        let mut schema = Self {
            enums: BTreeMap::new(),
            messages: BTreeMap::new(),
            native_selectors: BTreeMap::new(),
        };
        for file in files {
            let file_name = file.name.as_deref().ok_or(ErrorReason::InvalidDescriptor)?;
            let package = file.package.as_deref().unwrap_or_default();
            let prefix = if package.is_empty() {
                String::new()
            } else {
                format!(".{package}")
            };
            schema.add_enums(&prefix, &file.enum_type, file_name)?;
            // An explicit stack also bounds traversal of adversarial hand-built
            // descriptors without relying on the thread's recursion limit.
            let mut pending: Vec<_> = file
                .message_type
                .iter()
                .map(|m| (prefix.clone(), m))
                .collect();
            while let Some((parent, message)) = pending.pop() {
                let name = message
                    .name
                    .as_deref()
                    .ok_or(ErrorReason::InvalidDescriptor)?;
                let fqn = format!("{parent}.{name}");
                if schema
                    .messages
                    .insert(fqn.clone(), (message, file_name))
                    .is_some()
                {
                    return Err(ErrorReason::InvalidDescriptor.into());
                }
                schema.add_enums(&fqn, &message.enum_type, file_name)?;
                pending.extend(message.nested_type.iter().map(|m| (fqn.clone(), m)));
            }
        }
        if schema
            .enums
            .keys()
            .any(|name| schema.messages.contains_key(name))
        {
            return Err(ErrorReason::InvalidDescriptor.into());
        }
        Ok(schema)
    }

    fn add_enums(
        &mut self,
        parent: &str,
        enums: &'a [EnumDescriptorProto],
        file: &'a str,
    ) -> Result<(), AdapterError> {
        for descriptor in enums {
            let name = descriptor
                .name
                .as_deref()
                .ok_or(ErrorReason::InvalidDescriptor)?;
            if self
                .enums
                .insert(format!("{parent}.{name}"), (descriptor, file))
                .is_some()
            {
                return Err(ErrorReason::InvalidDescriptor.into());
            }
        }
        Ok(())
    }

    fn enumeration(&self, name: &str) -> Result<&'a EnumDescriptorProto, AdapterError> {
        self.enums
            .get(name)
            .map(|(e, _)| *e)
            .ok_or_else(|| ErrorReason::MissingDescriptor.into())
    }

    fn message(&self, name: &str) -> Result<&'a DescriptorProto, AdapterError> {
        self.messages
            .get(name)
            .map(|(m, _)| *m)
            .ok_or_else(|| ErrorReason::MissingDescriptor.into())
    }

    fn in_scope(&self, name: &str, requested: &[String]) -> Result<(), AdapterError> {
        let file = self
            .enums
            .get(name)
            .map(|(_, f)| f)
            .or_else(|| self.messages.get(name).map(|(_, f)| f))
            .ok_or(ErrorReason::MissingDescriptor)?;
        if !requested.iter().any(|f| f == file) {
            return Err(ErrorReason::GenerationScope.into());
        }
        Ok(())
    }

    fn field(&self, source: &FieldSource) -> Result<&'a FieldDescriptorProto, AdapterError> {
        if source.path.is_empty() || source.path.len() > MAX_FIELD_DEPTH {
            return Err(ErrorReason::InvalidPayload.into());
        }
        let mut message = self.message(&source.message)?;
        let mut parts = source.path.iter().peekable();
        while let Some(part) = parts.next() {
            let field = unique_field(message, part)?;
            if field.label == Some(Label::LABEL_REPEATED) {
                return Err(ErrorReason::OwnershipMismatch.into());
            }
            if parts.peek().is_none() {
                return Ok(field);
            }
            if field.r#type != Some(Type::TYPE_MESSAGE) || field.proto3_optional == Some(true) {
                return Err(ErrorReason::InvalidPayload.into());
            }
            message = self.message(
                field
                    .type_name
                    .as_deref()
                    .ok_or(ErrorReason::InvalidDescriptor)?,
            )?;
        }
        Err(ErrorReason::InvalidPayload.into())
    }
}

fn unique_field<'a>(
    message: &'a DescriptorProto,
    name: &str,
) -> Result<&'a FieldDescriptorProto, AdapterError> {
    let mut fields = message
        .field
        .iter()
        .filter(|f| f.name.as_deref() == Some(name));
    let field = fields.next().ok_or(ErrorReason::MissingDescriptor)?;
    if fields.next().is_some() {
        return Err(ErrorReason::InvalidDescriptor.into());
    }
    Ok(field)
}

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
    if value.segments.is_empty()
        || value.segments.iter().any(|s| {
            let name = s.ident.to_string();
            !matches!(s.arguments, syn::PathArguments::None)
                || (crate::idents::is_rust_keyword(&name)
                    && !matches!(name.as_str(), "self" | "Self" | "super" | "crate"))
        })
    {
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
