//! Compile the manifest projection from the same descriptor as the wire types.
//! Projection names must be explicit so a new proto cannot silently expose a Rust API.

use super::{ErrorReason, EXT_PROTO};
use buffa::ExtensionSet;
use buffa_codegen::context::CodeGenContext;
use buffa_codegen::generated::descriptor::field_descriptor_proto::{Label, Type};
use buffa_codegen::generated::descriptor::{
    DescriptorProto, FieldDescriptorProto, FileDescriptorProto, FileDescriptorSet,
};
use buffa_proto_options as pb;
use proc_macro2::{Ident, TokenStream};
use quote::quote;
use std::collections::{BTreeMap, BTreeSet};

#[path = "variants.rs"]
mod variants;

struct Record<'a> {
    descriptor: &'a DescriptorProto,
    wire: Ident,
    native: Ident,
    version: Option<u32>,
}

type Records<'a> = BTreeMap<String, Record<'a>>;

fn ident(value: &str) -> Result<Ident, ErrorReason> {
    // Keep delimiter groups out of the Rust parser, and check the keywords
    // of every edition supported by the generated code.
    if value
        .bytes()
        .any(|b| b.is_ascii() && !b.is_ascii_alphanumeric() && b != b'_')
        || buffa_codegen::idents::is_rust_keyword(value)
    {
        return Err(ErrorReason::Manifest);
    }
    let parsed = syn::parse_str::<Ident>(value).map_err(|_| ErrorReason::Manifest)?;
    if parsed != value {
        return Err(ErrorReason::Manifest);
    }
    Ok(parsed)
}

// The protobuf runtime skips fields encoded with the wrong wire type.
// Discarding a second, malformed occurrence would lose projection evidence.
fn check_wire(options: &impl ExtensionSet, number: u32) -> Result<(), ErrorReason> {
    if options.unknown_fields().iter().any(|field| {
        field.number == number && !matches!(field.data, buffa::UnknownFieldData::LengthDelimited(_))
    }) {
        return Err(ErrorReason::Manifest);
    }
    Ok(())
}

// Projection types share a module with the input visitor and conversions.
// Shadowing a helper, primitive or prelude name can change a generated type
// reference without changing the descriptor it is meant to represent.
const RESERVED_TYPES: &[&str] = &[
    "String",
    "Vec",
    "Result",
    "Option",
    "Some",
    "None",
    "Err",
    "Ok",
    "Members",
    "Input",
    "Object",
    "ErrorReason",
    "AdapterError",
    "TryFrom",
    "Read",
    "Self",
    "D",
    "T",
    "A",
    "MANIFEST_VERSION",
    "MAX_MANIFEST_BYTES",
    "u32",
    "bool",
    "i64",
    "serde",
    "core",
    "std",
    "buffa_proto_options",
];

fn records(file: &FileDescriptorProto) -> Result<Records<'_>, ErrorReason> {
    let mut result = BTreeMap::new();
    let mut names = BTreeSet::new();
    for message in &file.message_type {
        let Some(options) = message.options.as_option() else {
            continue;
        };
        check_wire(options, pb::MANIFEST_MESSAGE.number())?;
        if !options.has_extension(&pb::MANIFEST_MESSAGE) {
            continue;
        }
        let spec = options
            .extension(&pb::MANIFEST_MESSAGE)
            .ok_or(ErrorReason::Manifest)?;
        let name = message.name.as_deref().ok_or(ErrorReason::Manifest)?;
        let native = spec.manifest_type.as_deref().ok_or(ErrorReason::Manifest)?;
        let key = format!(".buffa.ext.{name}");
        if !spec.__buffa_unknown_fields.is_empty()
            || RESERVED_TYPES.contains(&native)
            || !names.insert(native.to_owned())
            || result.contains_key(&key)
            || message.field.is_empty()
            || !message.oneof_decl.is_empty()
            || !message.extension_range.is_empty()
        {
            return Err(ErrorReason::Manifest);
        }
        let mut fields = BTreeSet::new();
        let mut numbers = BTreeSet::new();
        for field in &message.field {
            let number = field.number.ok_or(ErrorReason::Manifest)?;
            if !fields.insert(field.name.as_deref().ok_or(ErrorReason::Manifest)?)
                || !numbers.insert(number)
                || number <= 0
                || field.oneof_index.is_some()
            {
                return Err(ErrorReason::Manifest);
            }
        }
        result.insert(
            key,
            Record {
                descriptor: message,
                wire: ident(name)?,
                native: ident(native)?,
                version: spec.manifest_version,
            },
        );
    }
    if result.values().filter(|r| r.version.is_some()).count() != 1 {
        return Err(ErrorReason::Manifest);
    }
    Ok(result)
}

fn default_empty(field: &FieldDescriptorProto) -> Result<bool, ErrorReason> {
    let Some(options) = field.options.as_option() else {
        return Ok(false);
    };
    check_wire(options, pb::MANIFEST_FIELD.number())?;
    if !options.has_extension(&pb::MANIFEST_FIELD) {
        return Ok(false);
    }
    let spec = options
        .extension(&pb::MANIFEST_FIELD)
        .ok_or(ErrorReason::Manifest)?;
    if !spec.__buffa_unknown_fields.is_empty() || field.label != Some(Label::LABEL_REPEATED) {
        return Err(ErrorReason::Manifest);
    }
    Ok(spec.manifest_default_empty.unwrap_or(false))
}

fn referenced<'a>(
    field: &FieldDescriptorProto,
    records: &'a Records<'_>,
) -> Result<&'a Ident, ErrorReason> {
    let key = field.type_name.as_deref().ok_or(ErrorReason::Manifest)?;
    records
        .get(key)
        .map(|record| &record.native)
        .ok_or(ErrorReason::Manifest)
}

struct Member {
    ty: TokenStream,
    convert: TokenStream,
    default: bool,
}

fn member(
    field: &FieldDescriptorProto,
    name: &Ident,
    records: &Records<'_>,
    version: Option<u32>,
) -> Result<Member, ErrorReason> {
    let mut default = default_empty(field)?;
    let kind = field.r#type.ok_or(ErrorReason::Manifest)?;
    let label = field.label.ok_or(ErrorReason::Manifest)?;
    let flag = (Type::TYPE_BOOL, Label::LABEL_OPTIONAL);
    if field.default_value.is_some() && (kind, label) != flag {
        return Err(ErrorReason::Manifest);
    }
    let (ty, convert) = match (kind, label) {
        (Type::TYPE_STRING, Label::LABEL_REQUIRED) => (quote!(String), quote!(value.#name.clone())),
        (Type::TYPE_STRING, Label::LABEL_REPEATED) => {
            (quote!(Vec<String>), quote!(value.#name.clone()))
        }
        (Type::TYPE_INT64, Label::LABEL_OPTIONAL) => (quote!(Option<i64>), quote!(value.#name)),
        (Type::TYPE_UINT32, Label::LABEL_REQUIRED) if version.is_some() && name == "version" => {
            (quote!(u32), quote!(value.#name))
        }
        (Type::TYPE_BOOL, Label::LABEL_OPTIONAL)
            if field.default_value.as_deref() == Some("false") =>
        {
            default = true;
            (quote!(bool), quote!(value.#name.unwrap_or(false)))
        }
        (Type::TYPE_MESSAGE, Label::LABEL_REQUIRED) => {
            let ty = referenced(field, records)?;
            (
                quote!(#ty),
                quote!(#ty::try_from(value.#name.as_option().ok_or(ErrorReason::InvalidManifest)?)?),
            )
        }
        (Type::TYPE_MESSAGE, Label::LABEL_OPTIONAL) => {
            let ty = referenced(field, records)?;
            (
                quote!(Option<#ty>),
                quote!(value.#name.as_option().map(#ty::try_from).transpose()?),
            )
        }
        (Type::TYPE_MESSAGE, Label::LABEL_REPEATED) => {
            let ty = referenced(field, records)?;
            (
                quote!(Vec<#ty>),
                quote!(value.#name.iter().map(#ty::try_from).collect::<Result<_, _>>()?),
            )
        }
        _ => return Err(ErrorReason::Manifest),
    };
    Ok(Member {
        ty,
        convert,
        default,
    })
}

fn conversion(record: &Record<'_>, body: TokenStream) -> TokenStream {
    let Record { native, wire, .. } = record;
    quote! {
        impl TryFrom<&::buffa_proto_options::#wire> for #native {
            type Error = AdapterError;
            fn try_from(value: &::buffa_proto_options::#wire) -> Result<Self, Self::Error> {
                if !value.__buffa_unknown_fields.is_empty() {
                    return Err(ErrorReason::InvalidManifest.into());
                }
                #body
            }
        }
    }
}

fn object(
    context: &CodeGenContext<'_>,
    key: &str,
    record: &Record<'_>,
    records: &Records<'_>,
    docs: &str,
) -> Result<TokenStream, ErrorReason> {
    let native = &record.native;
    let mut fields = Vec::new();
    let mut input = Vec::new();
    let mut members = Vec::new();
    for field in &record.descriptor.field {
        let name = field.name.as_deref().ok_or(ErrorReason::Manifest)?;
        let field_docs = context
            .comment(&format!("{key}.{name}"))
            .ok_or(ErrorReason::MissingDocumentation)?;
        let name = ident(name)?;
        let Member {
            ty,
            convert,
            default,
        } = member(field, &name, records, record.version)?;
        let attr = default.then(|| quote!(#[serde(default)]));
        fields.push(quote! { #[doc = #field_docs] pub #name: #ty });
        input.push(quote! { #attr #name: #ty });
        members.push(quote! { #name: #convert });
    }
    let version = if let Some(number) = record.version {
        if number == 0
            || !record.descriptor.field.iter().any(|field| {
                field.name.as_deref() == Some("version") && field.r#type == Some(Type::TYPE_UINT32)
            })
        {
            return Err(ErrorReason::Manifest);
        }
        Some(quote! { pub(super) const MANIFEST_VERSION: u32 = #number; })
    } else {
        None
    };
    let check = record.version.map(|_| {
        quote! {
            if value.version != MANIFEST_VERSION {
                return Err(ErrorReason::UnsupportedVersion.into());
            }
        }
    });
    let implementation = conversion(record, quote! { #check Ok(Self { #(#members,)* }) });
    Ok(quote! {
        #version
        #[doc = #docs]
        #[derive(Debug, Clone)]
        pub struct #native { #(#fields,)* }
        deserialize_manifest_object!(#native, { #(#input,)* });
        #implementation
    })
}

pub(super) struct Projection {
    pub(super) objects: String,
    pub(super) variants: String,
}

pub(super) fn generate(
    descriptors: &FileDescriptorSet,
    config: &buffa_codegen::CodeGenConfig,
) -> Result<Projection, ErrorReason> {
    let mut files = descriptors
        .file
        .iter()
        .filter(|f| f.name.as_deref() == Some(EXT_PROTO));
    let file = files.next().ok_or(ErrorReason::Descriptor)?;
    if files.next().is_some() || file.package.as_deref() != Some("buffa.ext") {
        return Err(ErrorReason::Descriptor);
    }
    let context = CodeGenContext::new(&descriptors.file, config, &[]);
    let records = records(file)?;
    let mut objects = TokenStream::new();
    let mut tagged = TokenStream::new();
    for (key, record) in &records {
        let fqn = key.trim_start_matches('.');
        let docs = context
            .comment(fqn)
            .ok_or(ErrorReason::MissingDocumentation)?;
        if record
            .descriptor
            .field
            .iter()
            .any(|field| field.r#type == Some(Type::TYPE_ENUM))
        {
            tagged.extend(variants::tagged(&context, file, record, &records, docs)?);
        } else {
            objects.extend(object(&context, fqn, record, &records, docs)?);
        }
    }
    Ok(Projection {
        objects: render(objects)?,
        variants: render(tagged)?,
    })
}

fn render(tokens: TokenStream) -> Result<String, ErrorReason> {
    if tokens.is_empty() {
        return Err(ErrorReason::Manifest);
    }
    let syntax = syn::parse2(tokens).map_err(|_| ErrorReason::Generation)?;
    let header = "// @generated by reallyme-buffa-codegen. DO NOT EDIT.\n// source: buffa/ext/options.proto\n\n";
    Ok([header, &prettyplease::unparse(&syntax)].concat())
}
