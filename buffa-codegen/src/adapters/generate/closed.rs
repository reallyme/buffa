//! Close a wire enum over its accepted, normalized and rejected selector values.

use super::{claim, enum_values, ident, impl_path, path, Schema};
use crate::adapters::{
    AdapterError, ClosedSelector, ErrorMapping, ErrorReason, LegacySelector, Normalization,
    WireEnum,
};
use proc_macro2::{Ident, TokenStream};
use quote::quote;
use std::collections::{BTreeMap, BTreeSet};

fn error(mapping: &ErrorMapping) -> Result<(syn::Path, syn::Path), AdapterError> {
    Ok((path(&mapping.rust_type)?, impl_path(&mapping.value)?))
}

struct InputMapping<'a> {
    wire: &'a WireEnum,
    error: &'a ErrorMapping,
    canonical: &'a [(String, String)],
    normalized: &'a [Normalization],
    rejected: &'a [String],
}

fn conversion(
    schema: &Schema<'_>,
    variants: &BTreeMap<String, Ident>,
    native: &Ident,
    mapping: InputMapping<'_>,
) -> Result<TokenStream, AdapterError> {
    let InputMapping {
        wire,
        error: error_mapping,
        canonical,
        normalized,
        rejected,
    } = mapping;
    let values = enum_values(schema.enumeration(&wire.source)?)?;
    let wire_type = path(&wire.rust_type)?;
    let (error_type, error_value) = error(error_mapping)?;
    let mut claimed = BTreeSet::new();
    let mut accepted = BTreeMap::new();
    for (source, target) in canonical
        .iter()
        .map(|(s, t)| (s, t))
        .chain(normalized.iter().map(|n| (&n.source, &n.target)))
    {
        let number = *claim(&values, &mut claimed, source)?;
        let variant = variants
            .get(target)
            .ok_or(ErrorReason::InvalidNormalization)?;
        if let Some(previous) = accepted.insert(number, variant) {
            if previous != variant {
                return Err(ErrorReason::InvalidNormalization.into());
            }
        }
    }
    for source in rejected {
        let number = claim(&values, &mut claimed, source)?;
        if accepted.contains_key(number) {
            return Err(ErrorReason::InvalidNormalization.into());
        }
    }
    if values
        .iter()
        .any(|(name, &n)| n != 0 && !claimed.contains(name))
    {
        return Err(ErrorReason::UncoveredCase.into());
    }
    let arms = accepted
        .iter()
        .map(|(number, variant)| quote! { #number => ::core::result::Result::Ok(Self::#variant), });
    // The public Unknown variant can be constructed with a recognized number.
    // Preserve the known-value boundary before applying numeric normalizations.
    Ok(quote! {
        impl ::core::convert::TryFrom<::buffa::EnumValue<#wire_type>> for #native {
            type Error = #error_type;
            fn try_from(value: ::buffa::EnumValue<#wire_type>) -> ::core::result::Result<Self, #error_type> {
                if value.is_unknown() {
                    return ::core::result::Result::Err(::core::convert::Into::into(#error_value));
                }
                match value.to_i32() {
                    #(#arms)*
                    _ => ::core::result::Result::Err(::core::convert::Into::into(#error_value)),
                }
            }
        }
    })
}

pub(super) fn closed(
    schema: &Schema<'_>,
    selector: &ClosedSelector,
) -> Result<TokenStream, AdapterError> {
    let name = ident(&selector.name)?;
    if selector.variants.is_empty() {
        return Err(ErrorReason::UncoveredCase.into());
    }
    let mut variants = BTreeMap::new();
    let mut occupied = BTreeSet::from([
        String::from("ALL"),
        String::from("identifier"),
        String::from("from_identifier"),
    ]);
    let mut declarations = Vec::new();
    let mut aliases = Vec::new();
    let mut canonical = Vec::new();
    let mut reverse = Vec::new();
    let mut ordered = Vec::new();
    let wire = path(&selector.wire.rust_type)?;
    let mut canonical_numbers = BTreeSet::new();
    let values = enum_values(schema.enumeration(&selector.wire.source)?)?;
    for variant in &selector.variants {
        let native = ident(&variant.name)?;
        if !occupied.insert(variant.name.clone()) {
            return Err(ErrorReason::DuplicateName.into());
        }
        let number = values
            .get(&variant.source)
            .ok_or(ErrorReason::UnknownCase)?;
        if !canonical_numbers.insert(number) {
            return Err(ErrorReason::InvalidNormalization.into());
        }
        // Wire values follow the portable generator's keyword escaping; the
        // explicitly named native API uses the stricter identifier validator.
        let source = crate::idents::make_field_ident(&variant.source);
        variants.insert(variant.name.clone(), native.clone());
        canonical.push((variant.source.clone(), variant.name.clone()));
        ordered.push(native.clone());
        declarations.push(quote! { #[doc = "Canonical descriptor selector."] #native, });
        reverse.push(quote! { #name::#native => Self::#source, });
        for alias in &variant.aliases {
            let alias_ident = ident(alias)?;
            if !occupied.insert(alias.clone()) {
                return Err(ErrorReason::DuplicateName.into());
            }
            aliases.push(quote! {
                #[doc = "Compatibility spelling of the canonical selector."]
                #[allow(non_upper_case_globals)]
                pub const #alias_ident: Self = Self::#native;
            });
        }
    }
    let conversion = conversion(
        schema,
        &variants,
        &name,
        InputMapping {
            wire: &selector.wire,
            error: &selector.error,
            canonical: &canonical,
            normalized: &selector.normalizations,
            rejected: &selector.rejected,
        },
    )?;
    let mut legacy = Vec::new();
    let mut legacy_types = BTreeSet::from([quote!(#wire).to_string()]);
    for source in &selector.legacy {
        // Distinct paths prevent duplicate impls within one declaration. Rust
        // additionally checks whether application aliases name the same type.
        let legacy_path = path(&source.wire.rust_type)?;
        if !legacy_types.insert(quote!(#legacy_path).to_string()) {
            return Err(ErrorReason::InvalidNormalization.into());
        }
        legacy.push(conversion_for_legacy(
            schema,
            source,
            &selector.error,
            &variants,
            &name,
        )?);
    }
    let identities = identities(selector, &ordered)?;
    let non_exhaustive = selector
        .non_exhaustive
        .then(|| quote! { #[non_exhaustive] });
    Ok(quote! {
        #[doc = "Closed native selector generated from authoritative descriptors."]
        #non_exhaustive
        #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
        pub enum #name { #(#declarations)* }
        #conversion
        #(#legacy)*
        #[allow(deprecated)]
        impl ::core::convert::From<#name> for #wire {
            fn from(value: #name) -> Self { match value { #(#reverse)* } }
        }
        impl #name {
            #[doc = "Complete canonical selector set in manifest order."]
            pub const ALL: &'static [Self] = &[#(Self::#ordered),*];
            #(#aliases)*
        }
        #identities
    })
}

fn conversion_for_legacy(
    schema: &Schema<'_>,
    legacy: &LegacySelector,
    error: &ErrorMapping,
    variants: &BTreeMap<String, Ident>,
    name: &Ident,
) -> Result<TokenStream, AdapterError> {
    conversion(
        schema,
        variants,
        name,
        InputMapping {
            wire: &legacy.wire,
            error,
            canonical: &[],
            normalized: &legacy.normalizations,
            rejected: &legacy.rejected,
        },
    )
}

fn identities(selector: &ClosedSelector, variants: &[Ident]) -> Result<TokenStream, AdapterError> {
    let count = selector
        .variants
        .iter()
        .filter(|v| v.identifier.is_some())
        .count();
    let Some(mapping) = &selector.identifier_error else {
        if count != 0 {
            return Err(ErrorReason::InvalidIdentifiers.into());
        }
        return Ok(TokenStream::new());
    };
    if count != variants.len() {
        return Err(ErrorReason::InvalidIdentifiers.into());
    }
    let (error_type, error_value) = error(mapping)?;
    let name = ident(&selector.name)?;
    let numbers: Vec<_> = selector
        .variants
        .iter()
        .filter_map(|v| v.identifier)
        .collect();
    if numbers.iter().collect::<BTreeSet<_>>().len() != numbers.len() {
        return Err(ErrorReason::InvalidIdentifiers.into());
    }
    Ok(quote! {
        impl #name {
            #[doc = "Exact external protocol identity, distinct from the protobuf number."]
            #[must_use]
            pub const fn identifier(self) -> ::core::primitive::i64 { match self { #(Self::#variants => #numbers,)* } }
            #[doc = "Resolve an exact external identity without policy substitution."]
            #[doc = ""]
            #[doc = "# Errors"]
            #[doc = "Returns the configured fixed domain error for an unsupported identity."]
            pub fn from_identifier(value: ::core::primitive::i64) -> ::core::result::Result<Self, #error_type> {
                match value {
                    #(#numbers => ::core::result::Result::Ok(Self::#variants),)*
                    _ => ::core::result::Result::Err(::core::convert::Into::into(#error_value)),
                }
            }
        }
    })
}
