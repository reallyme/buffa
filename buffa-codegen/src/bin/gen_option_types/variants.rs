//! A tagged variant authorizes exactly the fields named by its projection spec.

use super::{conversion, ident, referenced, ErrorReason, Record, Records};
use buffa_codegen::context::CodeGenContext;
use buffa_codegen::generated::descriptor::field_descriptor_proto::{Label, Type};
use buffa_codegen::generated::descriptor::{
    EnumDescriptorProto, FieldDescriptorProto, FileDescriptorProto,
};
use proc_macro2::{Ident, TokenStream};
use quote::quote;
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct VariantSpec {
    pub(super) wire_value: &'static str,
    pub(super) name: &'static str,
    pub(super) members: &'static [MemberSpec],
}

pub(super) struct MemberSpec {
    pub(super) field: &'static str,
    pub(super) rename: Option<&'static str>,
    pub(super) singular: bool,
    pub(super) missing_is_payload_error: bool,
}

impl MemberSpec {
    pub(super) const fn plain(field: &'static str) -> Self {
        Self {
            field,
            rename: None,
            singular: false,
            missing_is_payload_error: false,
        }
    }
}

struct Shape<'a> {
    discriminator: &'a EnumDescriptorProto,
    fields: BTreeMap<&'a str, &'a FieldDescriptorProto>,
}

fn shape<'a>(file: &'a FileDescriptorProto, record: &Record<'a>) -> Result<Shape<'a>, ErrorReason> {
    let mut discriminator = None;
    let mut fields = BTreeMap::new();
    for field in &record.descriptor.field {
        let name = field.name.as_deref().ok_or(ErrorReason::Manifest)?;
        if record.version.is_some()
            || field.default_value.is_some()
            || super::default_empty(record, field)?
        {
            return Err(ErrorReason::Manifest);
        }
        match (field.r#type, field.label) {
            (Some(Type::TYPE_ENUM), Some(Label::LABEL_REQUIRED)) if name == "kind" => {
                let key = field
                    .type_name
                    .as_deref()
                    .and_then(|s| s.strip_prefix(".buffa.ext."))
                    .ok_or(ErrorReason::Manifest)?;
                let mut enums = file
                    .enum_type
                    .iter()
                    .filter(|item| item.name.as_deref() == Some(key));
                discriminator = enums.next();
                if enums.next().is_some() {
                    return Err(ErrorReason::Manifest);
                }
            }
            (Some(Type::TYPE_MESSAGE), Some(Label::LABEL_REPEATED))
            | (Some(Type::TYPE_STRING), Some(Label::LABEL_OPTIONAL))
                if name != "kind" =>
            {
                fields.insert(name, field);
            }
            _ => return Err(ErrorReason::Manifest),
        }
    }
    Ok(Shape {
        discriminator: discriminator.ok_or(ErrorReason::Manifest)?,
        fields,
    })
}

#[derive(Default)]
struct Members {
    declarations: Vec<TokenStream>,
    input: Vec<(Ident, TokenStream)>,
    names: Vec<Ident>,
    conversions: Vec<TokenStream>,
    constraints: Vec<TokenStream>,
    manifest_constraints: Vec<TokenStream>,
}

fn members(
    fields: &BTreeMap<&str, &FieldDescriptorProto>,
    spec: &VariantSpec,
    records: &Records<'_>,
) -> Result<Members, ErrorReason> {
    let mut result = Members::default();
    let mut selected = BTreeSet::new();
    let mut names = BTreeSet::new();
    for member in spec.members {
        let field = fields.get(member.field).ok_or(ErrorReason::Manifest)?;
        let label = member.rename.unwrap_or(member.field);
        if !selected.insert(member.field) || !names.insert(label) || label == "kind" {
            return Err(ErrorReason::Manifest);
        }
        let name = ident(label)?;
        let src = ident(member.field)?;
        let singular = member.singular;
        if field.r#type != Some(Type::TYPE_STRING) && member.missing_is_payload_error {
            return Err(ErrorReason::Manifest);
        }
        let (ty, convert) = match field.r#type {
            Some(Type::TYPE_STRING) if !singular => {
                let missing = if member.missing_is_payload_error {
                    quote!(ErrorReason::InvalidPayload)
                } else {
                    quote!(ErrorReason::InvalidManifest)
                };
                (quote!(String), quote!(value.#src.clone().ok_or(#missing)?))
            }
            Some(Type::TYPE_MESSAGE) if singular => {
                let ty = referenced(field, records)?;
                result.constraints.push(quote!(value.#src.len() == 1));
                (
                    quote!(#ty),
                    quote!(#ty::try_from(value.#src.first().ok_or(ErrorReason::InvalidPayload)?)?),
                )
            }
            Some(Type::TYPE_MESSAGE) => {
                let ty = referenced(field, records)?;
                result.constraints.push(quote!(!value.#src.is_empty()));
                result.manifest_constraints.push(quote!(!#name.is_empty()));
                (
                    quote!(Vec<#ty>),
                    quote!(value.#src.iter().map(#ty::try_from).collect::<Result<_,_>>()?),
                )
            }
            _ => return Err(ErrorReason::Manifest),
        };
        result.declarations.push(quote!(#name: #ty));
        result.input.push((name.clone(), ty));
        result.conversions.push(quote!(#name: #convert));
        result.names.push(name);
    }
    for (key, field) in fields {
        if !selected.contains(key) {
            let src = ident(key)?;
            result
                .constraints
                .push(if field.label == Some(Label::LABEL_REPEATED) {
                    quote!(value.#src.is_empty())
                } else {
                    quote!(value.#src.is_none())
                });
        }
    }
    Ok(result)
}

pub(super) fn tagged(
    context: &CodeGenContext<'_>,
    file: &FileDescriptorProto,
    record: &Record<'_>,
    records: &Records<'_>,
    docs: &str,
) -> Result<TokenStream, ErrorReason> {
    let Shape {
        discriminator,
        fields,
    } = shape(file, record)?;
    let kind = ident(discriminator.name.as_deref().ok_or(ErrorReason::Manifest)?)?;
    let native = &record.native;
    let mut specs_by_value = BTreeMap::new();
    for spec in record.spec.variants {
        if specs_by_value.insert(spec.wire_value, spec).is_some() {
            return Err(ErrorReason::Manifest);
        }
    }
    let mut cases = Vec::new();
    let mut inputs = BTreeMap::<Ident, TokenStream>::new();
    let mut mappings = Vec::new();
    let mut wire = Vec::new();
    let mut numbers = BTreeSet::new();
    let mut variants = BTreeSet::new();
    let mut used = BTreeSet::new();
    // Proto2 uses the first declaration as its default. An omitted
    // discriminator must never select an operational variant.
    if discriminator.value.first().and_then(|v| v.number) != Some(0) {
        return Err(ErrorReason::Manifest);
    }
    for case in &discriminator.value {
        let case_name = case.name.as_deref().ok_or(ErrorReason::Manifest)?;
        let number = case.number.ok_or(ErrorReason::Manifest)?;
        if !numbers.insert(number) {
            return Err(ErrorReason::Manifest);
        }
        if number == 0 {
            if specs_by_value.contains_key(case_name) {
                return Err(ErrorReason::Manifest);
            }
            continue;
        }
        let spec = specs_by_value
            .remove(case_name)
            .ok_or(ErrorReason::Manifest)?;
        if !variants.insert(spec.name.to_owned()) {
            return Err(ErrorReason::Manifest);
        }
        let name = ident(spec.name)?;
        let value = ident(case_name)?;
        let comment = context
            .comment(&format!("buffa.ext.{kind}.{value}"))
            .ok_or(ErrorReason::MissingDocumentation)?;
        let Members {
            declarations,
            input,
            names,
            conversions,
            constraints,
            manifest_constraints,
        } = members(&fields, spec, records)?;
        used.extend(spec.members.iter().map(|m| m.field));
        // A slot shared by two variants must have the same representation.
        // Each arm below also checks absence of all other slots.
        for (field, ty) in input {
            if let Some(previous) = inputs.get(&field) {
                if previous.to_string() != ty.to_string() {
                    return Err(ErrorReason::Manifest);
                }
            }
            inputs.insert(field, ty);
        }
        let (variant, construction, conversion) = if names.is_empty() {
            (quote!(#name), quote!(Self::#name), quote!(Self::#name))
        } else {
            (
                quote!(#name { #(#declarations,)* }),
                quote!(Self::#name { #(#names,)* }),
                quote!(Self::#name { #(#conversions,)* }),
            )
        };
        cases.push(quote!(#[doc = #comment] #variant));
        let condition =
            (!manifest_constraints.is_empty()).then(|| quote!(if #(#manifest_constraints)&&*));
        mappings.push((spec.name.to_owned(), names, condition, construction));
        let guard = (!constraints.is_empty()).then(|| quote!(if #(#constraints)&&*));
        wire.push(quote!(::buffa_proto_options::#kind::#value #guard => Ok(#conversion)));
    }
    if !specs_by_value.is_empty()
        || !numbers.contains(&0)
        || cases.is_empty()
        || fields.is_empty()
        || used.len() != fields.len()
    {
        return Err(ErrorReason::Manifest);
    }
    // A typed string discriminator avoids Serde's ordinal enum decoding in
    // nested buffered input. No intermediate untyped JSON tree is needed.
    let slots = inputs.keys();
    let types = inputs.values();
    let values = inputs.keys();
    let arms = mappings.iter().map(|(kind, names, condition, result)| {
        let slots = inputs.keys().map(|slot| {
            if names.contains(slot) {
                quote!(Some(#slot))
            } else {
                quote!(None)
            }
        });
        quote!((#kind, #(#slots,)*) #condition => Ok(#result))
    });
    let invalid_field_arms = mappings.iter().map(|(kind, _, _, _)| {
        let msg = format!("invalid fields for `{kind}` manifest variant");
        quote!((#kind, ..) => Err(::serde::de::Error::custom(#msg)))
    });
    let expected_kinds = mappings
        .iter()
        .map(|(kind, _, _, _)| format!("`{kind}`"))
        .collect::<Vec<_>>()
        .join(", ");
    let unknown_kind_msg =
        format!("unknown manifest variant kind; expected one of {expected_kinds}");
    let implementation = conversion(
        record,
        quote! {
            match value.kind {
                #(#wire,)*
                _ => Err(ErrorReason::InvalidPayload.into()),
            }
        },
    );
    Ok(quote! {
        #[doc = #docs]
        #[derive(Debug, Clone)]
        pub enum #native { #(#cases,)* }
        impl<'de> ::serde::Deserialize<'de> for #native {
            fn deserialize<D: ::serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                #[derive(::serde::Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Input {
                    kind: String,
                    #(
                        #[serde(default, deserialize_with = "manifest_member")]
                        #slots: Option<#types>,
                    )*
                }
                let input = manifest_object::<Input, _>(deserializer)?;
                match (input.kind.as_str(), #(input.#values,)*) {
                    #(#arms,)*
                    #(#invalid_field_arms,)*
                    _ => Err(::serde::de::Error::custom(#unknown_kind_msg)),
                }
            }
        }
        #implementation
    })
}
