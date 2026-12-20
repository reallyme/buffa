//! Check ownership and coverage before projecting descriptor paths into native payloads.

use super::{claim, ident, path, Schema, MAX_FIELD_DEPTH};
use crate::adapters::{
    AdapterError, ErrorReason, FieldSource, Payload, PayloadField, PayloadType, PayloadVariant,
};
use crate::generated::descriptor::field_descriptor_proto::{Label, Type};
use proc_macro2::TokenStream;
use quote::quote;
use std::collections::{BTreeMap, BTreeSet};

fn payload_type(
    schema: &Schema<'_>,
    field: &PayloadField,
    borrowed: bool,
) -> Result<TokenStream, AdapterError> {
    ident(&field.name)?;
    let descriptor = schema.field(&field.source)?;
    match &field.representation {
        PayloadType::Bytes => {
            if !borrowed {
                return Err(ErrorReason::OwnershipMismatch.into());
            }
            if descriptor.r#type != Some(Type::TYPE_BYTES) {
                return Err(ErrorReason::InvalidPayload.into());
            }
            Ok(quote! { &'a [::core::primitive::u8] })
        }
        PayloadType::Value { source, rust_type } => {
            if !matches!(
                descriptor.r#type,
                Some(Type::TYPE_ENUM | Type::TYPE_MESSAGE)
            ) || descriptor.type_name.as_deref() != Some(source)
            {
                return Err(ErrorReason::InvalidPayload.into());
            }
            match descriptor.r#type {
                Some(Type::TYPE_ENUM) => {
                    schema.enumeration(source)?;
                }
                Some(Type::TYPE_MESSAGE) => {
                    // A Copy compatibility value can aggregate closed selectors,
                    // but cannot smuggle byte owners or collections into a borrow.
                    let message = schema.message(source)?;
                    if message.field.is_empty()
                        || message.field.iter().any(|field| {
                            field.r#type != Some(Type::TYPE_ENUM)
                                || field.label == Some(Label::LABEL_REPEATED)
                                || !field
                                    .type_name
                                    .as_ref()
                                    .is_some_and(|name| schema.native_selectors.contains_key(name))
                        })
                    {
                        return Err(ErrorReason::OwnershipMismatch.into());
                    }
                }
                _ => return Err(ErrorReason::InvalidPayload.into()),
            }
            let value = path(rust_type)?;
            if descriptor.r#type == Some(Type::TYPE_ENUM) {
                let native = value
                    .segments
                    .last()
                    .ok_or(ErrorReason::InvalidRustPath)?
                    .ident
                    .to_string();
                if !schema
                    .native_selectors
                    .get(source)
                    .is_some_and(|names| names.contains(&native))
                {
                    return Err(ErrorReason::InvalidPayload.into());
                }
            }
            Ok(quote! { #value })
        }
    }
}

fn payload_fields(payload: &Payload) -> &[PayloadField] {
    match payload {
        Payload::Tuple { field } => std::slice::from_ref(field),
        Payload::Struct { fields } => fields,
        Payload::Unit | Payload::Port { .. } => &[],
    }
}

pub(super) fn payload_enum(
    schema: &Schema<'_>,
    ports: &BTreeMap<&str, syn::Path>,
    name: &str,
    variants: &[PayloadVariant],
    cases: &BTreeMap<String, i32>,
    borrowed: bool,
    oneof: Option<&str>,
) -> Result<TokenStream, AdapterError> {
    let name = ident(name)?;
    let mut claimed = BTreeSet::new();
    let mut names = BTreeSet::new();
    let mut declarations = Vec::new();
    let mut has_borrow = false;
    let mut numeric_targets = BTreeMap::new();
    let mut copy_checks = Vec::new();
    for variant in variants {
        let native = ident(&variant.name)?;
        if !names.insert(variant.name.clone()) {
            return Err(ErrorReason::DuplicateName.into());
        }
        if variant.cases.is_empty() {
            return Err(ErrorReason::UncoveredCase.into());
        }
        for case in &variant.cases {
            let number = claim(cases, &mut claimed, case)?;
            if let Some(previous) = numeric_targets.insert(number, &variant.name) {
                if previous != &variant.name {
                    return Err(ErrorReason::InvalidNormalization.into());
                }
            }
        }
        let fields = payload_fields(&variant.payload);
        let mut field_names = BTreeSet::new();
        let mut sources = BTreeSet::new();
        for field in fields {
            if !field_names.insert(&field.name) {
                return Err(ErrorReason::DuplicateName.into());
            }
            let key = (&field.source.message, &field.source.path);
            if !sources.insert(key) {
                return Err(ErrorReason::DuplicateCase.into());
            }
            if fields.iter().any(|other| {
                other.source.message == field.source.message
                    && other.source.path != field.source.path
                    && other.source.path.starts_with(&field.source.path)
            }) {
                return Err(ErrorReason::DuplicateCase.into());
            }
            if matches!(field.representation, PayloadType::Value { .. }) {
                let ty = payload_type(schema, field, borrowed)?;
                copy_checks.push(quote! { __assert_copy::<#ty>(); });
            }
            if let Some(root) = oneof {
                if field.source.message != root
                    || !field
                        .source
                        .path
                        .first()
                        .is_some_and(|p| variant.cases.contains(p))
                {
                    return Err(ErrorReason::UnexpectedField.into());
                }
            }
        }
        if let Some(root) = oneof {
            if variant.cases.len() != 1 {
                return Err(ErrorReason::InvalidPayload.into());
            }
            for case in &variant.cases {
                complete_payload(schema, root, std::slice::from_ref(case), fields)?;
            }
        }
        let payload = match &variant.payload {
            Payload::Unit => TokenStream::new(),
            Payload::Tuple { field } => {
                has_borrow |= matches!(field.representation, PayloadType::Bytes);
                let ty = payload_type(schema, field, borrowed)?;
                quote! { (#ty) }
            }
            Payload::Struct { fields } => {
                if fields.is_empty() {
                    return Err(ErrorReason::InvalidPayload.into());
                }
                let mut members = Vec::new();
                for field in fields {
                    has_borrow |= matches!(field.representation, PayloadType::Bytes);
                    let field_name = ident(&field.name)?;
                    let ty = payload_type(schema, field, borrowed)?;
                    members.push(quote! { #[doc = "Projected canonical descriptor field."] #field_name: #ty, });
                }
                quote! { { #(#members)* } }
            }
            Payload::Port { name } => {
                if !borrowed || oneof.is_some() {
                    return Err(ErrorReason::OwnershipMismatch.into());
                }
                let port = ports
                    .get(name.as_str())
                    .ok_or(ErrorReason::InvalidPayload)?;
                has_borrow = true;
                quote! { (&'a dyn #port) }
            }
        };
        declarations
            .push(quote! { #[doc = "Descriptor-defined native alternative."] #native #payload, });
    }
    if claimed.len() != cases.len() {
        return Err(ErrorReason::UncoveredCase.into());
    }
    if borrowed && !has_borrow {
        return Err(ErrorReason::OwnershipMismatch.into());
    }
    let lifetime = borrowed.then(|| quote! { <'a> });
    // Borrowed bytes and capabilities must not inherit diagnostics or an owning
    // cleanup implementation. Copy payload selectors cannot hide an owner.
    let derives =
        (!borrowed).then(|| quote! { #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)] });
    let copy_guard = (!copy_checks.is_empty()).then(|| {
        quote! {
            const _: fn() = || {
                fn __assert_copy<T: ::core::marker::Copy>() {}
                #(#copy_checks)*
            };
        }
    });
    Ok(quote! {
        #[doc = "Process-local adapter generated from authoritative descriptors."]
        #derives
        pub enum #name #lifetime { #(#declarations)* }
        #copy_guard
    })
}

fn complete_payload(
    schema: &Schema<'_>,
    root: &str,
    prefix: &[String],
    fields: &[PayloadField],
) -> Result<(), AdapterError> {
    let mut pending = vec![prefix.to_vec()];
    while let Some(current) = pending.pop() {
        if current.len() > MAX_FIELD_DEPTH {
            return Err(ErrorReason::InvalidPayload.into());
        }
        if fields
            .iter()
            .any(|f| f.source.message == root && f.source.path == current)
        {
            continue;
        }
        let field = schema.field(&FieldSource {
            message: root.to_owned(),
            path: current.clone(),
        })?;
        let descendants = fields
            .iter()
            .any(|f| f.source.message == root && f.source.path.starts_with(&current));
        if field.r#type != Some(Type::TYPE_MESSAGE) || !descendants {
            return Err(ErrorReason::UncoveredField.into());
        }
        let child = schema.message(
            field
                .type_name
                .as_deref()
                .ok_or(ErrorReason::InvalidDescriptor)?,
        )?;
        if child.field.is_empty() {
            return Err(ErrorReason::UncoveredField.into());
        }
        for member in &child.field {
            let mut next = current.clone();
            next.push(member.name.clone().ok_or(ErrorReason::InvalidDescriptor)?);
            pending.push(next);
        }
    }
    // A parent and its descendant cannot both be claimed as distinct payloads.
    for field in fields {
        if fields.iter().any(|other| {
            other.source.path != field.source.path
                && other.source.path.starts_with(&field.source.path)
        }) {
            return Err(ErrorReason::DuplicateCase.into());
        }
    }
    Ok(())
}
