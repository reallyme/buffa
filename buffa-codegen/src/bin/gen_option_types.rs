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

use buffa_codegen::generated::descriptor::FileDescriptorSet;

#[path = "../header.rs"]
mod header;
#[path = "gen_option_types/manifest.rs"]
mod manifest;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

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

// This bootstrap input contains only options.proto and descriptor.proto.
// Bound the bytes before decoding, even if the file grows after opening.
const MAX_DESCRIPTOR_BYTES: usize = 64 * 1024 * 1024;

fn read_descriptor(path: &Path) -> Result<Vec<u8>, ErrorReason> {
    let mut input = fs::File::open(path).map_err(|_| ErrorReason::File)?;
    let metadata = input.metadata().map_err(|_| ErrorReason::File)?;
    let size = usize::try_from(metadata.len()).map_err(|_| ErrorReason::Descriptor)?;
    if !metadata.is_file() || size > MAX_DESCRIPTOR_BYTES {
        return Err(ErrorReason::Descriptor);
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(size)
        .map_err(|_| ErrorReason::Descriptor)?;
    bytes.resize(size, 0);
    input
        .read_exact(&mut bytes)
        .map_err(|_| ErrorReason::File)?;
    let mut trailing = Vec::new();
    input
        .by_ref()
        .take(1)
        .read_to_end(&mut trailing)
        .map_err(|_| ErrorReason::File)?;
    if !trailing.is_empty() {
        return Err(ErrorReason::Descriptor);
    }
    Ok(bytes)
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
    let descriptor_bytes = read_descriptor(&input)?;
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
        .then(|| manifest::generate(&descriptor_set, &config))
        .transpose()?;
    for warning in &warnings {
        eprintln!("warning: buffa: {warning}");
    }
    if let Some(projection) = manifest {
        // A fresh staging directory rules out aliases to the input,
        // existing outputs and symlinks from a previous generation.
        fs::create_dir(&out_dir).map_err(|_| ErrorReason::OutputDirectory)?;
        fs::write(out_dir.join("manifest.generated.rs"), projection.objects)
            .map_err(|_| ErrorReason::File)?;
        fs::write(out_dir.join("variants.generated.rs"), projection.variants)
            .map_err(|_| ErrorReason::File)?;
    } else {
        fs::create_dir_all(&out_dir).map_err(|_| ErrorReason::File)?;
    }
    for file in &generated {
        fs::write(out_dir.join(&file.name), &file.content).map_err(|_| ErrorReason::File)?;
    }
    Ok(())
}
