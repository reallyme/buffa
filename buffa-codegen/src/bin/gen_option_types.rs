//! One-shot tool to generate the Rust types for `buffa/ext/options.proto`.
//!
//! `buffa-proto-options` ships this output checked in
//! (`buffa-proto-options/src/generated/`), so that `buffa-codegen` can depend
//! on `buffa-proto-options` without first having to generate it.
//!
//! Run `task gen-option-types` (`scripts/gen-option-types.sh`) from the
//! workspace root. The script builds the descriptor set and passes it here:
//!
//! ```text
//!   gen_option_types <descriptor_set.pb> <output_dir> [--adapter-manifest]
//! ```
//!
//! `--adapter-manifest` requires protoc's `--include_source_info` and a
//! new output directory. The regeneration script installs the resulting
//! files only after both representations have been generated successfully.

use buffa_codegen::context::CodeGenContext;
use buffa_codegen::generated::descriptor::field_descriptor_proto::{Label, Type};
use buffa_codegen::generated::descriptor::{DescriptorProto, FileDescriptorSet};
use proc_macro2::TokenStream;
use quote::quote;
use std::fs;
use std::path::PathBuf;

const EXT_PROTO: &str = "buffa/ext/options.proto";

#[derive(thiserror::Error)]
enum ErrorReason {
    #[error("usage: gen_option_types <descriptor_set.pb> <output_dir> [--adapter-manifest]")]
    Arguments,
    #[error("could not read or write generation files")]
    File,
    #[error("invalid descriptor set or tooling limits")]
    Descriptor,
    #[error("adapter generation requires documented fields and protoc --include_source_info")]
    MissingDocumentation,
    #[error("adapter generation requires a new output directory")]
    OutputDirectory,
    #[error("unsupported native manifest declaration")]
    Manifest,
    #[error("could not generate option types")]
    Generation,
}

// Result-returning binaries use Debug when reporting errors. Keep CLI
// diagnostics fixed and actionable without exposing raw I/O errors.
impl std::fmt::Debug for ErrorReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(self, f)
    }
}

// These projections deliberately have no ProtoJSON defaults, field aliases
// or unknown-field storage. Selecting a message does not opt future messages
// into the public API, and a shape change must be reviewed before generation.
const MANIFEST_RECORDS: [&str; 4] = [
    "NativeErrorMapping",
    "NativeWireEnum",
    "NativeNormalization",
    "NativeCapabilityPort",
];

fn manifest_record(
    context: &CodeGenContext<'_>,
    message: &DescriptorProto,
) -> Result<TokenStream, ErrorReason> {
    let source = message.name.as_deref().ok_or(ErrorReason::Manifest)?;
    let name = source.strip_prefix("Native").ok_or(ErrorReason::Manifest)?;
    let native = syn::parse_str::<syn::Ident>(name).map_err(|_| ErrorReason::Manifest)?;
    let wire = syn::parse_str::<syn::Ident>(source).map_err(|_| ErrorReason::Manifest)?;
    let fqn = format!("buffa.ext.{source}");
    let docs = context
        .comment(&fqn)
        .ok_or(ErrorReason::MissingDocumentation)?;
    let mut fields = Vec::new();
    let mut names = std::collections::BTreeSet::new();
    let mut members = Vec::new();
    if message.field.is_empty()
        || !message.oneof_decl.is_empty()
        || !message.extension_range.is_empty()
    {
        return Err(ErrorReason::Manifest);
    }
    for field in &message.field {
        let name = field.name.as_deref().ok_or(ErrorReason::Manifest)?;
        if field.r#type != Some(Type::TYPE_STRING)
            || field.label != Some(Label::LABEL_REQUIRED)
            || field.default_value.is_some()
            || field.oneof_index.is_some()
            || !names.insert(name)
        {
            return Err(ErrorReason::Manifest);
        }
        let ident = syn::parse_str::<syn::Ident>(name).map_err(|_| ErrorReason::Manifest)?;
        let field_docs = context
            .comment(&format!("{fqn}.{name}"))
            .ok_or(ErrorReason::MissingDocumentation)?;
        fields.push(quote! { #[doc = #field_docs] pub #ident: ::std::string::String });
        members.push(quote! { #ident: value.#ident.clone() });
    }
    Ok(quote! {
        #[doc = #docs]
        #[derive(Debug, Clone, ::serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        pub struct #native { #(#fields,)* }

        impl TryFrom<&::buffa_proto_options::#wire> for #native {
            type Error = AdapterError;
            fn try_from(value: &::buffa_proto_options::#wire) -> Result<Self, Self::Error> {
                if !value.__buffa_unknown_fields.is_empty() {
                    return Err(ErrorReason::InvalidManifest.into());
                }
                Ok(Self { #(#members,)* })
            }
        }
    })
}

fn adapter_manifest(
    descriptors: &FileDescriptorSet,
    config: &buffa_codegen::CodeGenConfig,
) -> Result<String, ErrorReason> {
    let mut files = descriptors
        .file
        .iter()
        .filter(|f| f.name.as_deref() == Some(EXT_PROTO));
    let options = files.next().ok_or(ErrorReason::Descriptor)?;
    if files.next().is_some() || options.package.as_deref() != Some("buffa.ext") {
        return Err(ErrorReason::Descriptor);
    }
    let context = CodeGenContext::new(&descriptors.file, config, &[]);
    let mut tokens = TokenStream::new();
    for name in MANIFEST_RECORDS {
        let mut declarations = options
            .message_type
            .iter()
            .filter(|m| m.name.as_deref() == Some(name));
        let message = declarations.next().ok_or(ErrorReason::Manifest)?;
        if declarations.next().is_some() {
            return Err(ErrorReason::Manifest);
        }
        tokens.extend(manifest_record(&context, message)?);
    }
    let file = syn::parse2(tokens).map_err(|_| ErrorReason::Generation)?;
    let header = "// @generated by reallyme-buffa-codegen. DO NOT EDIT.\n// source: buffa/ext/options.proto\n\n";
    Ok([header, &prettyplease::unparse(&file)].concat())
}

fn main() -> Result<(), ErrorReason> {
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let input = args.next().ok_or(ErrorReason::Arguments)?;
    let out_dir = args.next().ok_or(ErrorReason::Arguments)?;
    let with_manifest = match args.next() {
        None => false,
        Some(flag) if flag.as_os_str() == "--adapter-manifest" => true,
        Some(_) => return Err(ErrorReason::Arguments),
    };
    if args.next().is_some() {
        return Err(ErrorReason::Arguments);
    }
    let descriptor_bytes = fs::read(input).map_err(|_| ErrorReason::File)?;
    let descriptor_set = buffa_codegen::tooling_decode_options()
        .map_err(|_| ErrorReason::Descriptor)?
        .decode_from_slice::<FileDescriptorSet>(&descriptor_bytes)
        .map_err(|_| ErrorReason::Descriptor)?;

    // Every impl kind is generated and gated on a `buffa-proto-options` crate
    // feature (`views` / `json` / `text` / `arbitrary` / `reflect`): a
    // consumer that reads options through the binary codec compiles only
    // that, and the others enable what they use.
    //
    // Unknown fields stay preserved (the default), so an options message
    // written against a newer options.proto survives a decode and re-encode
    // by this version.
    let mut config = buffa_codegen::CodeGenConfig::default();
    config.generate_views = true;
    config.generate_json = true;
    config.generate_text = true;
    config.generate_arbitrary = true;
    config.generate_reflection = true;
    config.generate_reflection_vtable = true;
    config.gate_impls_on_crate_features = true;

    let (generated, warnings) = buffa_codegen::generate_with_diagnostics(
        &descriptor_set.file,
        &[EXT_PROTO.to_string()],
        &config,
    )
    .map_err(|_| ErrorReason::Generation)?;
    let manifest = with_manifest
        .then(|| adapter_manifest(&descriptor_set, &config))
        .transpose()?;
    for warning in &warnings {
        eprintln!("warning: buffa: {warning}");
    }
    if let Some(text) = manifest {
        // A fresh staging directory rules out aliases to the input,
        // existing outputs and symlinks from a previous generation.
        fs::create_dir(&out_dir).map_err(|_| ErrorReason::OutputDirectory)?;
        fs::write(out_dir.join("manifest.generated.rs"), text).map_err(|_| ErrorReason::File)?;
    } else {
        fs::create_dir_all(&out_dir).map_err(|_| ErrorReason::File)?;
    }
    for file in &generated {
        fs::write(out_dir.join(&file.name), &file.content).map_err(|_| ErrorReason::File)?;
    }
    Ok(())
}
