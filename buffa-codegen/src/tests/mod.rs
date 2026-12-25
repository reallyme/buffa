// Modified by ReallyMe Technologies Limited.
//! Unit tests for the codegen crate, organized by feature area.
//!
//! Shared descriptor-construction helpers live here; section-specific
//! helpers (proto2_file, json_config) live in their respective modules.

use crate::generated::descriptor::field_descriptor_proto::{Label, Type};
use crate::generated::descriptor::{
    DescriptorProto, EnumDescriptorProto, EnumValueDescriptorProto, FieldDescriptorProto,
    FileDescriptorProto, MessageOptions, OneofDescriptorProto,
};
use crate::*;

pub(super) fn proto3_file(name: &str) -> FileDescriptorProto {
    FileDescriptorProto {
        name: Some(name.to_string()),
        syntax: Some("proto3".to_string()),
        ..Default::default()
    }
}

pub(super) fn enum_value(name: &str, number: i32) -> EnumValueDescriptorProto {
    EnumValueDescriptorProto {
        name: Some(name.to_string()),
        number: Some(number),
        ..Default::default()
    }
}

pub(super) fn make_field(name: &str, number: i32, label: Label, ty: Type) -> FieldDescriptorProto {
    FieldDescriptorProto {
        name: Some(name.to_string()),
        number: Some(number),
        label: Some(label),
        r#type: Some(ty),
        ..Default::default()
    }
}

/// Concatenate all generated-file contents for snapshot-style assertions.
///
/// Each proto emits up to 5 content files + 1 `.mod.rs`; tests that
/// assert "the output contains substring X" don't care which file it
/// lands in.
pub(super) fn joined(files: &[GeneratedFile]) -> String {
    files
        .iter()
        .map(|f| f.content.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

mod comments;
mod custom_attributes;
mod debug_redact;
mod deprecation;
mod descriptor_text;
mod element_memory_limit;
mod excluded_refs;
mod feature_gating;
mod field_rule_warnings;
mod generation;
mod idiomatic_enums;
mod idiomatic_fields;
mod idiomatic_imports;
mod inferred_field_types;
mod json_codegen;
mod json_policy;
mod keyword_escaped_fields;
mod lifetime_anchor;
mod map_type;
mod naming;
mod owned_view_codegen;
mod plugin_response;
mod pointer_repr;
mod proto2;
mod reexports;
mod reflect_view;
mod repeated_type;
mod sensitive;
mod shared_corpus_context;
mod shared_pool;
mod size_arithmetic;
mod skip_debug;
mod table_codec;
mod view_codegen;

/// Wrap paths as `EnumType(Open)` feature overrides — the shape used by the
/// open-enum override tests.
pub(super) fn open_enum_overrides(paths: &[&str]) -> Vec<(String, FeatureOverride)> {
    paths
        .iter()
        .map(|p| {
            (
                (*p).to_string(),
                FeatureOverride::EnumType(EnumTypeOverride::Open),
            )
        })
        .collect()
}

#[test]
fn invalid_descriptor_identifiers_return_error_instead_of_panicking() {
    use crate::generated::descriptor::{
        EnumDescriptorProto, EnumValueDescriptorProto, MethodDescriptorProto, OneofDescriptorProto,
        ServiceDescriptorProto,
    };

    let config = CodeGenConfig::default();

    // Message name with hyphen (`a-b`) must return Err, not panic in syn::Ident::new.
    let mut bad_msg = proto3_file("bad_msg.proto");
    bad_msg.message_type.push(DescriptorProto {
        name: Some("a-b".to_string()),
        ..Default::default()
    });
    assert!(generate(&[bad_msg], &["bad_msg.proto".to_string()], &config).is_err());

    // Invalid field name.
    let mut bad_field = proto3_file("bad_field.proto");
    bad_field.message_type.push(DescriptorProto {
        name: Some("Good".to_string()),
        field: vec![make_field(
            "a-b",
            1,
            Label::LABEL_OPTIONAL,
            Type::TYPE_INT32,
        )],
        ..Default::default()
    });
    assert!(generate(&[bad_field], &["bad_field.proto".to_string()], &config).is_err());

    // Invalid enum name.
    let mut bad_enum = proto3_file("bad_enum.proto");
    bad_enum.enum_type.push(EnumDescriptorProto {
        name: Some("123Bad".to_string()),
        value: vec![EnumValueDescriptorProto {
            name: Some("OK".to_string()),
            number: Some(0),
            ..Default::default()
        }],
        ..Default::default()
    });
    assert!(generate(&[bad_enum], &["bad_enum.proto".to_string()], &config).is_err());

    // Invalid enum value name.
    let mut bad_eval = proto3_file("bad_eval.proto");
    bad_eval.enum_type.push(EnumDescriptorProto {
        name: Some("GoodEnum".to_string()),
        value: vec![EnumValueDescriptorProto {
            name: Some("BAD-VAL".to_string()),
            number: Some(0),
            ..Default::default()
        }],
        ..Default::default()
    });
    assert!(generate(&[bad_eval], &["bad_eval.proto".to_string()], &config).is_err());

    // Invalid oneof name.
    let mut bad_oneof = proto3_file("bad_oneof.proto");
    bad_oneof.message_type.push(DescriptorProto {
        name: Some("Good".to_string()),
        oneof_decl: vec![OneofDescriptorProto {
            name: Some("bad-oneof".to_string()),
            ..Default::default()
        }],
        ..Default::default()
    });
    assert!(generate(&[bad_oneof], &["bad_oneof.proto".to_string()], &config).is_err());

    // Invalid extension name.
    let mut bad_ext = proto3_file("bad_ext.proto");
    let mut ext = make_field("bad-ext", 100, Label::LABEL_OPTIONAL, Type::TYPE_INT32);
    ext.extendee = Some(".test.Good".to_string());
    bad_ext.extension.push(ext);
    assert!(generate(&[bad_ext], &["bad_ext.proto".to_string()], &config).is_err());

    // Invalid service / method name.
    let mut bad_svc = proto3_file("bad_svc.proto");
    bad_svc.service.push(ServiceDescriptorProto {
        name: Some("GoodSvc".to_string()),
        method: vec![MethodDescriptorProto {
            name: Some("bad-method".to_string()),
            ..Default::default()
        }],
        ..Default::default()
    });
    assert!(generate(&[bad_svc], &["bad_svc.proto".to_string()], &config).is_err());

    // Empty field name must return Err, not panic in syn::Ident::new.
    let mut empty_field = proto3_file("empty_field.proto");
    empty_field.message_type.push(DescriptorProto {
        name: Some("Good".to_string()),
        field: vec![make_field("", 1, Label::LABEL_OPTIONAL, Type::TYPE_INT32)],
        ..Default::default()
    });
    assert!(generate(&[empty_field], &["empty_field.proto".to_string()], &config).is_err());

    // Empty oneof name must return Err.
    let mut empty_oneof = proto3_file("empty_oneof.proto");
    empty_oneof.message_type.push(DescriptorProto {
        name: Some("Good".to_string()),
        oneof_decl: vec![OneofDescriptorProto {
            name: Some(String::new()),
            ..Default::default()
        }],
        ..Default::default()
    });
    assert!(generate(&[empty_oneof], &["empty_oneof.proto".to_string()], &config).is_err());

    // Protoc-valid underscore-digit names (`_1`, `_2`) on fields and oneofs
    // must generate valid Rust without panicking in syn::Ident::new.
    let mut underscore_digits = proto3_file("underscore_digits.proto");
    let mut oneof_member = make_field("_2", 1, Label::LABEL_OPTIONAL, Type::TYPE_INT32);
    oneof_member.oneof_index = Some(0);
    underscore_digits.message_type.push(DescriptorProto {
        name: Some("UnderDigits".to_string()),
        field: vec![
            oneof_member,
            make_field("_3", 2, Label::LABEL_OPTIONAL, Type::TYPE_STRING),
        ],
        oneof_decl: vec![OneofDescriptorProto {
            name: Some("_1".to_string()),
            ..Default::default()
        }],
        ..Default::default()
    });
    let files = generate(
        &[underscore_digits],
        &["underscore_digits.proto".to_string()],
        &config,
    )
    .expect("protoc-valid _1/_2/_3 identifiers must generate cleanly");
    assert!(!files.is_empty());
    let main_file = files
        .iter()
        .find(|f| f.name == "underscore_digits.rs")
        .expect("main file generated");
    assert!(
        main_file.content.contains("#[allow(non_snake_case)]"),
        "leading-underscore fields/oneofs must emit #[allow(non_snake_case)]"
    );
    for f in &files {
        syn::parse_file(&f.content)
            .unwrap_or_else(|e| panic!("generated Rust for `{}` must parse cleanly: {e}", f.name));
    }

    // Protoc-valid bare `_` on package, message, enum, enum value, and colliding
    // `_` / `__` fields must generate valid, non-colliding Rust without panicking.
    let mut bare_under_msg = proto3_file("bare_under_msg.proto");
    bare_under_msg.package = Some("_".to_string());
    bare_under_msg.message_type.push(DescriptorProto {
        name: Some("_".to_string()),
        field: vec![
            make_field("_", 1, Label::LABEL_OPTIONAL, Type::TYPE_INT32),
            make_field("__", 2, Label::LABEL_OPTIONAL, Type::TYPE_INT32),
        ],
        ..Default::default()
    });
    let under_msg_files = generate(
        &[bare_under_msg],
        &["bare_under_msg.proto".to_string()],
        &config,
    )
    .expect("bare `_` message and colliding `_`/`__` fields must generate cleanly");
    for f in &under_msg_files {
        syn::parse_file(&f.content)
            .unwrap_or_else(|e| panic!("generated Rust for `{}` must parse cleanly: {e}", f.name));
    }

    let mut bare_under_enum = proto3_file("bare_under_enum.proto");
    bare_under_enum.package = Some("_".to_string());
    bare_under_enum.enum_type.push(EnumDescriptorProto {
        name: Some("_".to_string()),
        value: vec![EnumValueDescriptorProto {
            name: Some("_".to_string()),
            number: Some(0),
            ..Default::default()
        }],
        ..Default::default()
    });
    let under_enum_files = generate(
        &[bare_under_enum],
        &["bare_under_enum.proto".to_string()],
        &config,
    )
    .expect("bare `_` enum and enum value must generate cleanly");
    for f in &under_enum_files {
        syn::parse_file(&f.content)
            .unwrap_or_else(|e| panic!("generated Rust for `{}` must parse cleanly: {e}", f.name));
    }

    // Extension whose message type is mapped via `extern_path` into
    // `buffa_types::sensitive::*` (directly OR transitively inside a wrapper
    // message) must be rejected with GuardedExtension.
    let mut ext_file = proto3_file("ext_sensitive.proto");
    ext_file.syntax = Some("proto2".to_string());
    ext_file.message_type.push(DescriptorProto {
        name: Some("Carrier".to_string()),
        extension_range: vec![
            crate::generated::descriptor::descriptor_proto::ExtensionRange {
                start: Some(100),
                end: Some(200),
                ..Default::default()
            },
        ],
        ..Default::default()
    });
    let mut ts_file = proto3_file("google/protobuf/timestamp.proto");
    ts_file.package = Some("google.protobuf".to_string());
    ts_file.message_type.push(DescriptorProto {
        name: Some("Timestamp".to_string()),
        ..Default::default()
    });
    let mut sens_ext = make_field("secret_ts", 101, Label::LABEL_OPTIONAL, Type::TYPE_MESSAGE);
    sens_ext.extendee = Some(".test.Carrier".to_string());
    sens_ext.type_name = Some(".google.protobuf.Timestamp".to_string());
    ext_file.extension.push(sens_ext);
    let mut ext_cfg = CodeGenConfig::default();
    ext_cfg.extern_paths.push((
        ".google.protobuf.Timestamp".to_string(),
        "::buffa_types::sensitive::Timestamp".to_string(),
    ));
    let err = generate(
        &[ts_file.clone(), ext_file],
        &["ext_sensitive.proto".to_string()],
        &ext_cfg,
    )
    .expect_err("extension targeting extern_path sensitive WKT must be rejected");
    assert!(
        matches!(
            err,
            CodeGenError::InvalidZeroizeConfiguration {
                reason: crate::ZeroizeConfigurationErrorReason::GuardedExtension,
                ..
            }
        ),
        "expected GuardedExtension error, got: {err:?}"
    );

    // Transitive: a message from an imported file holding an extern_path
    // sensitive WKT must also be rejected as an extension type with
    // GuardedExtension.
    let mut wrapper_file = proto3_file("wrapper.proto");
    wrapper_file.package = Some("wrapper".to_string());
    let mut ts_field = make_field("ts", 1, Label::LABEL_OPTIONAL, Type::TYPE_MESSAGE);
    ts_field.type_name = Some(".google.protobuf.Timestamp".to_string());
    wrapper_file.message_type.push(DescriptorProto {
        name: Some("Wrapper".to_string()),
        field: vec![ts_field],
        ..Default::default()
    });
    let mut trans_file = proto3_file("ext_sensitive_transitive.proto");
    trans_file.syntax = Some("proto2".to_string());
    trans_file.message_type.push(DescriptorProto {
        name: Some("Carrier".to_string()),
        extension_range: vec![
            crate::generated::descriptor::descriptor_proto::ExtensionRange {
                start: Some(100),
                end: Some(200),
                ..Default::default()
            },
        ],
        ..Default::default()
    });
    let mut trans_ext = make_field(
        "wrapped_secret",
        102,
        Label::LABEL_OPTIONAL,
        Type::TYPE_MESSAGE,
    );
    trans_ext.extendee = Some(".test.Carrier".to_string());
    trans_ext.type_name = Some(".wrapper.Wrapper".to_string());
    trans_file.extension.push(trans_ext);
    ext_cfg
        .extern_paths
        .push((".wrapper".to_string(), "::wrapper_pb".to_string()));
    let trans_err = generate(
        &[ts_file, wrapper_file, trans_file],
        &["ext_sensitive_transitive.proto".to_string()],
        &ext_cfg,
    )
    .expect_err("extension containing extern_path sensitive WKT transitively must be rejected");
    assert!(
        matches!(
            trans_err,
            CodeGenError::InvalidZeroizeConfiguration {
                reason: crate::ZeroizeConfigurationErrorReason::GuardedExtension,
                ..
            }
        ),
        "expected GuardedExtension error for transitive wrapper, got: {trans_err:?}"
    );
}
