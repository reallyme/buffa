//! Compatibility, fail-closed metadata and downstream compilation checks.

#[path = "native_adapters/descriptor.rs"]
mod descriptor;
#[path = "native_adapters/downstream.rs"]
mod downstream;
#[path = "native_adapters/manifest.rs"]
mod manifest_input;

use std::process::Command;
use std::sync::OnceLock;

use buffa::{ExtensionSet, Message};
use buffa_codegen::adapters::*;
use buffa_codegen::generated::descriptor::FileDescriptorSet;
use buffa_codegen::{CodeGenConfig, GeneratedFileKind};

const FIXTURE: &str = "native_adapters.proto";
const ALIASES: &str = "native_adapter_aliases.proto";
const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/..");

fn descriptors() -> &'static FileDescriptorSet {
    static DESCRIPTORS: OnceLock<FileDescriptorSet> = OnceLock::new();
    DESCRIPTORS.get_or_init(|| read_descriptors(FIXTURE))
}

fn alias_descriptors() -> &'static FileDescriptorSet {
    static DESCRIPTORS: OnceLock<FileDescriptorSet> = OnceLock::new();
    DESCRIPTORS.get_or_init(|| read_descriptors(ALIASES))
}

fn read_descriptors(fixture: &str) -> FileDescriptorSet {
    let temp = tempfile::NamedTempFile::new().unwrap();
    let output = Command::new(std::env::var_os("PROTOC").unwrap_or_else(|| "protoc".into()))
        .arg("--include_imports")
        .arg(format!("--descriptor_set_out={}", temp.path().display()))
        .args(["-I", concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures")])
        .args([
            "-I",
            concat!(env!("CARGO_MANIFEST_DIR"), "/../buffa-proto-options/protos"),
        ])
        .args([
            "-I",
            concat!(env!("CARGO_MANIFEST_DIR"), "/../buffa-descriptor/protos"),
        ])
        .arg(fixture)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    FileDescriptorSet::decode_from_slice(&std::fs::read(temp.path()).unwrap()).unwrap()
}

fn alias_manifest() -> AdapterConfig {
    AdapterConfig::from_json(include_bytes!("fixtures/native_adapter_aliases.json")).unwrap()
}

#[test]
fn zero_aliases_are_supported_for_every_enum_adapter_shape() {
    let generated = generate_adapters(
        &alias_descriptors().file,
        &[ALIASES.into()],
        &alias_manifest(),
    )
    .unwrap();
    assert_eq!(generated.len(), 3);
}

#[test]
fn enum_payload_paths_retain_the_declared_selector_name() {
    let mut config = alias_manifest();
    let Payload::Tuple { field } = &mut config.payloads[0].variants[1].payload else {
        panic!("the alias fixture must contain an enum payload");
    };
    let PayloadType::Value { rust_type, .. } = &mut field.representation else {
        panic!("the alias fixture must use a value representation");
    };
    *rust_type = "super::RenamedSelector".into();
    assert_eq!(
        generate_adapters(&alias_descriptors().file, &[ALIASES.into()], &config)
            .unwrap_err()
            .reason,
        ErrorReason::InvalidPayload
    );
}

#[test]
fn zero_aliases_do_not_relax_nonzero_mapping_validation() {
    let descriptors = &alias_descriptors().file;
    let requested = [ALIASES.into()];
    let mut missing_zero = descriptors.clone();
    missing_zero[0].enum_type[0]
        .value
        .retain(|value| value.number != Some(0));
    assert_eq!(
        generate_adapters(&missing_zero, &requested, &alias_manifest())
            .unwrap_err()
            .reason,
        ErrorReason::InvalidDescriptor
    );
    let mut duplicate_name = descriptors.clone();
    let duplicate = duplicate_name[0].enum_type[0].value[0].clone();
    duplicate_name[0].enum_type[0].value.push(duplicate);
    assert_eq!(
        generate_adapters(&duplicate_name, &requested, &alias_manifest())
            .unwrap_err()
            .reason,
        ErrorReason::InvalidDescriptor
    );
    let mut conflicting_alias = alias_manifest();
    conflicting_alias.selectors[0].normalizations[0].target = "Ready".into();
    assert_eq!(
        generate_adapters(descriptors, &requested, &conflicting_alias)
            .unwrap_err()
            .reason,
        ErrorReason::InvalidNormalization
    );
    let mut conflicting_legacy_alias = alias_manifest();
    conflicting_legacy_alias.selectors[0].legacy[0].normalizations[1].target = "Ready".into();
    assert_eq!(
        generate_adapters(descriptors, &requested, &conflicting_legacy_alias)
            .unwrap_err()
            .reason,
        ErrorReason::InvalidNormalization
    );
    for zero in ["C_ALIAS_UNSPECIFIED", "C_ALIAS_NONE"] {
        let mut explicit_zero = alias_manifest();
        explicit_zero.selectors[0]
            .normalizations
            .push(Normalization {
                source: zero.into(),
                target: "Error".into(),
            });
        assert_eq!(
            generate_adapters(descriptors, &requested, &explicit_zero)
                .unwrap_err()
                .reason,
            ErrorReason::UnspecifiedCase
        );
    }
    for zero in ["M_ALIAS_UNSPECIFIED", "M_ALIAS_NONE"] {
        // Payload adapters expose only nonzero cases, so either spelling of
        // zero stays outside their accepted metadata rather than becoming a case.
        let mut explicit_zero = alias_manifest();
        explicit_zero.payloads[0].variants[0]
            .cases
            .push(zero.into());
        assert_eq!(
            generate_adapters(descriptors, &requested, &explicit_zero)
                .unwrap_err()
                .reason,
            ErrorReason::UnknownCase
        );
        let mut explicit_zero = alias_manifest();
        explicit_zero.borrowed[0].variants[0]
            .cases
            .push(zero.into());
        assert_eq!(
            generate_adapters(descriptors, &requested, &explicit_zero)
                .unwrap_err()
                .reason,
            ErrorReason::UnknownCase
        );
    }
}

fn manifest() -> AdapterConfig {
    AdapterConfig::from_json(include_bytes!("fixtures/native_adapters.json")).unwrap()
}

fn keyword_manifest() -> AdapterConfig {
    AdapterConfig::from_json(
        br#"{
        "version":1,
        "selectors":[{
            "file":"keyword_adapter.rs", "name":"KeywordNative",
            "wire":{"source":".nativecompat.KeywordWire","rust_type":"crate::wire::KeywordWire"},
            "error":{"rust_type":"crate::ContractError","value":"crate::ContractError::Invalid"},
            "variants":[{"source":"type","name":"Type"},{"source":"self","name":"Current"}]
        }]
    }"#,
    )
    .unwrap()
}

fn primitive_manifest() -> AdapterConfig {
    let mut selector = keyword_manifest().selectors.remove(0);
    selector.file = "primitive_i64.rs".into();
    selector.name = "i64".into();
    for (index, variant) in selector.variants.iter_mut().enumerate() {
        variant.identifier = Some(i64::try_from(index).unwrap().checked_add(1).unwrap());
    }
    selector.identifier_error = Some(selector.error.clone());
    let mut borrowed = manifest().borrowed.remove(0);
    borrowed.file = "primitive_u8.rs".into();
    borrowed.name = "u8".into();
    AdapterConfig {
        version: 1,
        selectors: vec![selector],
        payloads: vec![],
        borrowed: vec![borrowed],
        ports: vec![],
    }
}

#[test]
fn native_names_and_paths_reject_reserved_keywords_across_editions() {
    reject(
        |c| c.selectors[0].name = "gen".into(),
        ErrorReason::InvalidIdentifier,
    );
    reject(
        |c| c.selectors[1].variants[0].name = "gen".into(),
        ErrorReason::InvalidIdentifier,
    );
    reject(
        |c| c.ports[0].name = "gen".into(),
        ErrorReason::InvalidIdentifier,
    );
    reject(
        |c| {
            let Payload::Struct { fields } = &mut c.borrowed[4].variants[1].payload else {
                panic!("expected structured signing input");
            };
            fields[0].name = "gen".into();
        },
        ErrorReason::InvalidIdentifier,
    );
    reject(
        |c| c.selectors[0].wire.rust_type = "crate::gen::Wire".into(),
        ErrorReason::InvalidRustPath,
    );
}

#[test]
fn legal_keyword_wire_values_use_portable_identifier_escaping() {
    let files =
        generate_adapters(&descriptors().file, &[FIXTURE.into()], &keyword_manifest()).unwrap();
    assert!(files[0].content.contains("Self::r#type"));
    assert!(files[0].content.contains("Self::self_"));
}

fn reject(change: impl FnOnce(&mut AdapterConfig), expected: ErrorReason) {
    let mut config = manifest();
    change(&mut config);
    let error = generate_adapters(&descriptors().file, &[FIXTURE.into()], &config).unwrap_err();
    assert_eq!(error.reason, expected);
    assert_eq!(
        error.to_string(),
        format!("adapter generation failed: {expected:?}")
    );
}

#[test]
fn schema_options_and_typed_manifest_generate_the_same_24_adapters() {
    let config = manifest();
    assert_eq!(
        (
            config.selectors.len(),
            config.payloads.len(),
            config.borrowed.len()
        ),
        (17, 2, 5)
    );
    let expected = generate_adapters(&descriptors().file, &[FIXTURE.into()], &config).unwrap();
    let mut codegen = CodeGenConfig::default();
    codegen.generate_adapters = true;
    let generated =
        buffa_codegen::generate(&descriptors().file, &[FIXTURE.into()], &codegen).unwrap();
    let actual: Vec<_> = generated
        .iter()
        .filter(|f| f.kind == GeneratedFileKind::Adapter)
        .collect();
    assert_eq!(actual.len(), 24);
    for (expected, actual) in expected.iter().zip(actual) {
        assert_eq!(
            (&expected.name, &expected.content),
            (&actual.name, &actual.content)
        );
        syn::parse_file(&actual.content).unwrap();
    }
    let again = generate_adapters(&descriptors().file, &[FIXTURE.into()], &config).unwrap();
    assert_eq!(
        expected.iter().map(|f| &f.content).collect::<Vec<_>>(),
        again.iter().map(|f| &f.content).collect::<Vec<_>>()
    );
}

#[test]
fn opting_in_does_not_change_portable_generation_or_wire_json_names() {
    let plain = buffa_codegen::generate(
        &descriptors().file,
        &[FIXTURE.into()],
        &CodeGenConfig::default(),
    )
    .unwrap();
    assert!(plain.iter().all(|f| f.kind != GeneratedFileKind::Adapter));
    let mut codegen = CodeGenConfig::default();
    codegen.adapters = Some(manifest());
    let native = buffa_codegen::generate(&descriptors().file, &[FIXTURE.into()], &codegen).unwrap();
    let portable: Vec<_> = native
        .iter()
        .filter(|f| f.kind != GeneratedFileKind::Adapter)
        .collect();
    assert_eq!(plain.len(), portable.len());
    for (plain, actual) in plain.iter().zip(portable) {
        assert_eq!(
            (&plain.name, &plain.content),
            (&actual.name, &actual.content)
        );
        assert!(!actual.content.contains("include!(\"signing_input.rs\")"));
    }
}

#[test]
fn selector_metadata_cannot_silently_drop_or_reinterpret_cases() {
    reject(
        |c| {
            c.selectors[0].variants.pop();
        },
        ErrorReason::UncoveredCase,
    );
    reject(
        |c| {
            let variant = c.selectors[0].variants[0].clone();
            c.selectors[0].variants.push(variant);
        },
        ErrorReason::DuplicateName,
    );
    reject(
        |c| {
            let variant = c.selectors[0].variants[0].clone();
            c.selectors[0].normalizations.push(Normalization {
                source: variant.source,
                target: variant.name,
            });
        },
        ErrorReason::DuplicateCase,
    );
    reject(
        |c| {
            c.selectors[0].normalizations[0].target = "Absent".into();
        },
        ErrorReason::InvalidNormalization,
    );
    reject(
        |c| {
            c.selectors[0].variants[0].source = "COSE_SIGNATURE_ALGORITHM_UNSPECIFIED".into();
        },
        ErrorReason::UnspecifiedCase,
    );
    reject(
        |c| {
            c.selectors[0].variants[0].source = "NOT_A_SCHEMA_CASE".into();
        },
        ErrorReason::UnknownCase,
    );
    reject(
        |c| {
            c.selectors[0].variants[1].identifier = c.selectors[0].variants[0].identifier;
        },
        ErrorReason::InvalidIdentifiers,
    );
    reject(
        |c| {
            c.selectors[0].variants[0].identifier = None;
        },
        ErrorReason::InvalidIdentifiers,
    );
    reject(
        |c| {
            c.selectors[0].identifier_error = None;
        },
        ErrorReason::InvalidIdentifiers,
    );
    reject(
        |c| {
            c.selectors
                .iter_mut()
                .find(|s| !s.legacy.is_empty())
                .unwrap()
                .legacy[0]
                .normalizations
                .pop();
        },
        ErrorReason::UncoveredCase,
    );
    reject(
        |c| {
            c.selectors[0].wire.source = ".absent.Enum".into();
        },
        ErrorReason::MissingDescriptor,
    );
}

#[test]
fn native_names_paths_and_outputs_are_validated_without_source_injection() {
    reject(
        |c| c.selectors[0].name = "(".repeat(4096),
        ErrorReason::InvalidIdentifier,
    );
    reject(
        |c| c.selectors[0].wire.rust_type = format!("{}u8{}", "T<".repeat(4096), ">".repeat(4096)),
        ErrorReason::InvalidRustPath,
    );
    reject(
        |c| c.selectors[0].file = "mod.rs".into(),
        ErrorReason::InvalidOutput,
    );
    reject(
        |c| {
            c.selectors[0].file = format!(
                "{}.rs",
                c.selectors[1]
                    .file
                    .strip_suffix(".rs")
                    .unwrap()
                    .to_ascii_uppercase()
            )
        },
        ErrorReason::DuplicateOutput,
    );
    reject(
        |c| c.selectors[0].name = "self".into(),
        ErrorReason::InvalidIdentifier,
    );
    reject(
        |c| c.selectors[0].file = "../escape.rs".into(),
        ErrorReason::InvalidOutput,
    );
    reject(
        |c| c.selectors[0].file = "a/b.rs".into(),
        ErrorReason::InvalidOutput,
    );
    reject(
        |c| c.selectors[0].file = c.selectors[1].file.clone(),
        ErrorReason::DuplicateOutput,
    );
    reject(
        |c| c.selectors[0].wire.rust_type = "crate::Wire<u8>".into(),
        ErrorReason::InvalidRustPath,
    );
    reject(
        |c| c.selectors[0].error.value = "{ unreachable!() }".into(),
        ErrorReason::InvalidRustPath,
    );
    reject(
        |c| c.selectors[0].variants[0].aliases.push("ALL".into()),
        ErrorReason::DuplicateName,
    );
    reject(
        |c| c.ports.push(c.ports[0].clone()),
        ErrorReason::DuplicateName,
    );
    let error = generate_adapters(&descriptors().file, &[], &manifest()).unwrap_err();
    assert_eq!(error.reason, ErrorReason::GenerationScope);
}

#[test]
fn payloads_and_borrows_reject_incomplete_or_incompatible_metadata() {
    reject(
        |c| {
            let Payload::Tuple { field } = &mut c.borrowed[0].variants[1].payload else {
                panic!()
            };
            field.source.path = vec!["nested".into(); 65];
        },
        ErrorReason::InvalidPayload,
    );
    reject(
        |c| {
            c.payloads[0].variants.pop();
        },
        ErrorReason::UncoveredCase,
    );
    reject(
        |c| {
            c.borrowed[0].variants.pop();
        },
        ErrorReason::UncoveredCase,
    );
    reject(
        |c| {
            let case = c.borrowed[0].variants[0].cases[0].clone();
            c.borrowed[0].variants[1].cases.push(case);
        },
        ErrorReason::DuplicateCase,
    );
    reject(
        |c| {
            let Payload::Tuple { field } = &mut c.borrowed[0].variants[1].payload else {
                panic!()
            };
            field.source.path = vec!["absent".into()];
        },
        ErrorReason::MissingDescriptor,
    );
    reject(
        |c| {
            let Payload::Tuple { field } = &mut c.payloads[0].variants[0].payload else {
                panic!()
            };
            field.representation = PayloadType::Bytes;
        },
        ErrorReason::OwnershipMismatch,
    );
    reject(
        |c| {
            c.borrowed[3].variants[0].payload = Payload::Port {
                name: "absent".into(),
            }
        },
        ErrorReason::InvalidPayload,
    );
    reject(
        |c| {
            let Payload::Struct { fields } = &mut c.borrowed[4].variants[1].payload else {
                panic!()
            };
            fields.pop();
        },
        ErrorReason::UncoveredField,
    );
    reject(
        |c| {
            let Payload::Struct { fields } = &mut c.borrowed[4].variants[1].payload else {
                panic!()
            };
            fields[1].source.path = vec!["message".into(), "encoded".into()];
        },
        ErrorReason::UnexpectedField,
    );
}

#[test]
fn descriptor_growth_cannot_silently_drop_a_case_or_payload_field() {
    use buffa_codegen::generated::descriptor::field_descriptor_proto::{Label, Type};
    use buffa_codegen::generated::descriptor::{EnumValueDescriptorProto, FieldDescriptorProto};
    let mut files = descriptors().file.clone();
    let file = files
        .iter_mut()
        .find(|f| f.name.as_deref() == Some(FIXTURE))
        .unwrap();
    file.enum_type
        .iter_mut()
        .find(|e| e.name.as_deref() == Some("CoseContentMode"))
        .unwrap()
        .value
        .push(EnumValueDescriptorProto {
            name: Some("COSE_CONTENT_MODE_FUTURE".into()),
            number: Some(99),
            ..Default::default()
        });
    assert_eq!(
        generate_adapters(&files, &[FIXTURE.into()], &manifest())
            .unwrap_err()
            .reason,
        ErrorReason::UncoveredCase
    );

    let mut files = descriptors().file.clone();
    let file = files
        .iter_mut()
        .find(|f| f.name.as_deref() == Some(FIXTURE))
        .unwrap();
    file.message_type
        .iter_mut()
        .find(|m| m.name.as_deref() == Some("CoseEcdsaPrehash"))
        .unwrap()
        .field
        .push(FieldDescriptorProto {
            name: Some("context".into()),
            number: Some(99),
            label: Some(Label::LABEL_OPTIONAL),
            r#type: Some(Type::TYPE_BYTES),
            ..Default::default()
        });
    assert_eq!(
        generate_adapters(&files, &[FIXTURE.into()], &manifest())
            .unwrap_err()
            .reason,
        ErrorReason::UncoveredField
    );
}

#[test]
fn schema_options_fail_closed_on_unknown_or_malformed_metadata() {
    let mut files = descriptors().file.clone();
    let file = files
        .iter_mut()
        .find(|f| f.name.as_deref() == Some(FIXTURE))
        .unwrap();
    let options = file.options.as_option_mut().unwrap();
    let mut native = options.extension(&buffa_proto_options::FILE).unwrap();
    native.adapters.as_option_mut().unwrap().selectors[0]
        .__buffa_unknown_fields
        .push(buffa::UnknownField {
            number: 999,
            data: buffa::UnknownFieldData::Varint(1),
        });
    options.set_extension(&buffa_proto_options::FILE, native);
    let mut config = CodeGenConfig::default();
    // Disabled metadata has no effect, even if a future rule is unrecognized.
    assert!(buffa_codegen::generate(&files, &[FIXTURE.into()], &config).is_ok());
    config.generate_adapters = true;
    assert!(matches!(
        buffa_codegen::generate(&files, &[FIXTURE.into()], &config),
        Err(buffa_codegen::CodeGenError::Adapter(AdapterError {
            reason: ErrorReason::InvalidManifest
        }))
    ));

    let mut mixed = descriptors().file.clone();
    mixed
        .iter_mut()
        .find(|f| f.name.as_deref() == Some(FIXTURE))
        .unwrap()
        .options
        .as_option_mut()
        .unwrap()
        .__buffa_unknown_fields
        .push(buffa::UnknownField {
            number: buffa_proto_options::FILE.number(),
            data: buffa::UnknownFieldData::Varint(1),
        });
    assert!(matches!(
        buffa_codegen::generate(&mixed, &[FIXTURE.into()], &config),
        Err(buffa_codegen::CodeGenError::Adapter(AdapterError {
            reason: ErrorReason::InvalidManifest
        }))
    ));

    let mut files = descriptors().file.clone();
    let options = files
        .iter_mut()
        .find(|f| f.name.as_deref() == Some(FIXTURE))
        .unwrap()
        .options
        .as_option_mut()
        .unwrap();
    options.clear_extension(&buffa_proto_options::FILE);
    options.__buffa_unknown_fields.push(buffa::UnknownField {
        number: buffa_proto_options::FILE.number(),
        data: buffa::UnknownFieldData::LengthDelimited(vec![0xff]),
    });
    assert!(matches!(
        buffa_codegen::generate(&files, &[FIXTURE.into()], &config),
        Err(buffa_codegen::CodeGenError::Adapter(AdapterError {
            reason: ErrorReason::InvalidManifest
        }))
    ));
}

#[test]
fn schema_options_are_optional_alongside_an_explicit_config() {
    let mut files = descriptors().file.clone();
    files
        .iter_mut()
        .find(|f| f.name.as_deref() == Some(FIXTURE))
        .unwrap()
        .options
        .as_option_mut()
        .unwrap()
        .clear_extension(&buffa_proto_options::FILE);
    let mut config = CodeGenConfig::default();
    config.adapters = Some(manifest());
    let explicit = buffa_codegen::generate(&files, &[FIXTURE.into()], &config).unwrap();
    config.generate_adapters = true;
    let combined = buffa_codegen::generate(&files, &[FIXTURE.into()], &config).unwrap();
    assert_eq!(
        explicit
            .iter()
            .map(|f| (&f.name, &f.content, f.kind))
            .collect::<Vec<_>>(),
        combined
            .iter()
            .map(|f| (&f.name, &f.content, f.kind))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        combined
            .iter()
            .filter(|f| f.kind == GeneratedFileKind::Adapter)
            .count(),
        24
    );

    // Enabled schema options with neither source declaring adapters fail.
    config.adapters = None;
    assert!(matches!(
        buffa_codegen::generate(&files, &[FIXTURE.into()], &config),
        Err(buffa_codegen::CodeGenError::Adapter(AdapterError {
            reason: ErrorReason::MissingSchemaAdapters
        }))
    ));
}

#[test]
fn portable_and_native_output_collisions_are_rejected() {
    let mut config = CodeGenConfig::default();
    let mut native = manifest();
    native.selectors[0].file = "nativecompat.rs".into();
    config.adapters = Some(native);
    config.file_per_package = true;
    assert!(matches!(
        buffa_codegen::generate(&descriptors().file, &[FIXTURE.into()], &config),
        Err(buffa_codegen::CodeGenError::Adapter(AdapterError {
            reason: ErrorReason::DuplicateOutput
        }))
    ));
}

#[test]
fn adapter_output_names_reject_windows_device_stems() {
    for stem in ["CON", "PRN", "AUX", "NUL"] {
        for name in [
            format!("{stem}.rs"),
            format!("{}.rs", stem.to_ascii_lowercase()),
        ] {
            reject(
                |config| config.selectors[0].file = name,
                ErrorReason::InvalidOutput,
            );
        }
    }
    for prefix in ["COM", "LPT"] {
        for number in 1..=9 {
            reject(
                |config| config.selectors[0].file = format!("{prefix}{number}.rs"),
                ErrorReason::InvalidOutput,
            );
        }
    }
    reject(
        |config| config.payloads[0].file = "NuL.rs".into(),
        ErrorReason::InvalidOutput,
    );
    reject(
        |config| config.borrowed[0].file = "lPt9.rs".into(),
        ErrorReason::InvalidOutput,
    );
    // Non-ASCII legacy device digits already fail the portable ASCII rule.
    reject(
        |config| config.selectors[0].file = "COM¹.rs".into(),
        ErrorReason::InvalidOutput,
    );
}

#[test]
fn adapter_output_names_keep_ordinary_stems_containing_device_names() {
    for name in [
        "console.rs",
        "null.rs",
        "nul_output.rs",
        "_CON.rs",
        "COM10.rs",
        "LPT10.rs",
    ] {
        let mut config = manifest();
        config.selectors[0].file = name.into();
        let output = generate_adapters(&descriptors().file, &[FIXTURE.into()], &config).unwrap();
        assert_eq!(output.len(), 24);
        assert!(output.iter().any(|file| file.name == name));
    }
}
