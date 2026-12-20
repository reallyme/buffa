//! The local adapter manifest has a stricter input grammar than ProtoJSON.

use buffa::{ExtensionSet, Message};
use buffa_codegen::adapters::{AdapterConfig, CapabilityPort, ErrorReason};
use buffa_codegen::generated::descriptor::field_descriptor_proto::Label;
use buffa_codegen::generated::descriptor::FileDescriptorSet;
use buffa_proto_options as pb;
use buffa_proto_options::NativeCapabilityPort;
use std::process::Command;

#[test]
fn port_literals_options_and_manifest_preserve_the_same_values() {
    let literal = CapabilityPort {
        name: "clock".into(),
        rust_trait: "crate::Clock".into(),
    };
    let mut option = NativeCapabilityPort {
        name: literal.name.clone(),
        rust_trait: literal.rust_trait.clone(),
        ..Default::default()
    };
    let from_options = CapabilityPort::try_from(&option).unwrap();
    let config = AdapterConfig::from_json(
        br#"{"version":1,"ports":[{"name":"clock","rust_trait":"crate::Clock"}]}"#,
    )
    .unwrap();
    let [from_manifest] = config.ports.as_slice() else {
        panic!("expected one port");
    };
    for port in [&from_options, from_manifest] {
        assert_eq!(port.name, literal.name);
        assert_eq!(port.rust_trait, literal.rust_trait);
    }

    option.__buffa_unknown_fields.push(buffa::UnknownField {
        number: 99,
        data: buffa::UnknownFieldData::Varint(1),
    });
    assert_eq!(
        CapabilityPort::try_from(&option).unwrap_err().reason,
        ErrorReason::InvalidManifest
    );
}

#[test]
fn port_manifest_rejects_protojson_aliases_defaults_and_unknown_members() {
    for input in [
        r#"{"name":"a","rustTrait":"crate::A"}"#,
        r#"{"name":"a"}"#,
        r#"{"rust_trait":"crate::A"}"#,
        r#"{"name":"a","rust_trait":"A","name":"b"}"#,
        r#"{"name":"a","rust_trait":"A","extra":true}"#,
        r#"{"name":"a","rust_trait":null}"#,
    ] {
        assert!(serde_json::from_str::<CapabilityPort>(input).is_err());
    }
}

#[test]
fn invalid_arguments_show_usage() {
    let result = Command::new(env!("CARGO_BIN_EXE_gen_option_types"))
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8(result.stderr)
        .unwrap()
        .contains("usage: gen_option_types"));
}

#[test]
fn oversized_descriptor_is_rejected_before_codegen() {
    let tmp = tempfile::tempdir().unwrap();
    let input = tmp.path().join("oversize.pb");
    let output = tmp.path().join("output");
    std::fs::File::create(&input)
        .unwrap()
        .set_len(64 * 1024 * 1024 + 1)
        .unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_gen_option_types"))
        .arg(input)
        .arg(&output)
        .arg("--adapter-manifest")
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8(result.stderr)
        .unwrap()
        .contains("invalid descriptor set"));
    assert!(!output.exists());
}

#[test]
fn manifest_regeneration_matches_the_checked_in_projection_and_fails_on_drift() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let tmp = tempfile::tempdir().unwrap();
    let input = tmp.path().join("options.pb");
    let manifest = tmp.path().join("generated/manifest.generated.rs");
    let status = Command::new(std::env::var_os("PROTOC").unwrap_or_else(|| "protoc".into()))
        .arg("--include_source_info")
        .arg("--include_imports")
        .arg("--descriptor_set_out")
        .arg(&input)
        .arg("-I")
        .arg(root.join("../buffa-proto-options/protos"))
        .arg("-I")
        .arg(root.join("../buffa-descriptor/protos"))
        .arg(buffa_proto_options::OPTIONS_PROTO_PATH)
        .status()
        .unwrap();
    assert!(status.success());
    let generate = |destination: &str| {
        Command::new(env!("CARGO_BIN_EXE_gen_option_types"))
            .arg(&input)
            .arg(tmp.path().join(destination))
            .arg("--adapter-manifest")
            .output()
            .unwrap()
    };
    let original = std::fs::read(&input).unwrap();
    assert!(!generate("options.pb").status.success());
    assert_eq!(std::fs::read(&input).unwrap(), original);
    assert!(generate("generated").status.success());
    assert!(!generate("generated").status.success());
    let expected = include_bytes!("../src/adapters/generated/manifest.rs");
    assert_eq!(std::fs::read(&manifest).unwrap(), expected.as_slice());
    let variants = tmp.path().join("generated/variants.generated.rs");
    assert_eq!(
        std::fs::read(variants).unwrap(),
        include_bytes!("../src/adapters/generated/variants.rs")
    );

    let descriptors = FileDescriptorSet::decode_from_slice(&original).unwrap();
    let wrong_wire = |number| buffa::UnknownField {
        number,
        data: buffa::UnknownFieldData::Varint(1),
    };
    let reject_change =
        |edit: &dyn Fn(&mut buffa_codegen::generated::descriptor::FileDescriptorProto)| {
            let mut altered = descriptors.clone();
            let file = altered
                .file
                .iter_mut()
                .find(|file| file.package.as_deref() == Some("buffa.ext"))
                .unwrap();
            edit(file);
            std::fs::write(&input, altered.try_encode_to_vec().unwrap()).unwrap();
            let result = generate("invalid");
            assert!(!result.status.success());
            assert!(String::from_utf8(result.stderr)
                .unwrap()
                .contains("unsupported native manifest declaration"));
            assert!(!tmp.path().join("invalid").exists());
        };
    for invalid_name in ["String", "gen", "r#name", "Rust()"] {
        reject_change(&|file| {
            let root = file
                .message_type
                .iter_mut()
                .find(|m| m.name.as_deref() == Some("NativeAdapters"))
                .unwrap();
            let options = root.options.as_option_mut().unwrap();
            let mut spec = options.extension(&pb::MANIFEST_MESSAGE).unwrap();
            spec.manifest_type = Some(invalid_name.into());
            options.set_extension(&pb::MANIFEST_MESSAGE, spec);
        });
    }
    reject_change(&|file| {
        let root = file
            .message_type
            .iter_mut()
            .find(|m| m.name.as_deref() == Some("NativeAdapters"))
            .unwrap();
        let options = root.options.as_option_mut().unwrap();
        options
            .__buffa_unknown_fields
            .push(wrong_wire(pb::MANIFEST_MESSAGE.number()));
    });
    reject_change(&|file| {
        let root = file
            .message_type
            .iter_mut()
            .find(|m| m.name.as_deref() == Some("NativeAdapters"))
            .unwrap();
        let options = root.field[1].options.as_option_mut().unwrap();
        options
            .__buffa_unknown_fields
            .push(wrong_wire(pb::MANIFEST_FIELD.number()));
    });
    reject_change(&|file| {
        let kind = file
            .enum_type
            .iter_mut()
            .find(|e| e.name.as_deref() == Some("NativePayloadKind"))
            .unwrap();
        let options = kind.value[1].options.as_option_mut().unwrap();
        options
            .__buffa_unknown_fields
            .push(wrong_wire(pb::MANIFEST_ENUM_VALUE.number()));
    });
    reject_change(&|file| {
        let kind = file
            .enum_type
            .iter_mut()
            .find(|e| e.name.as_deref() == Some("NativePayloadKind"))
            .unwrap();
        kind.value.swap(0, 1);
    });

    let mut descriptors = descriptors;
    let port = descriptors
        .file
        .iter_mut()
        .flat_map(|file| &mut file.message_type)
        .find(|message| message.name.as_deref() == Some("NativeCapabilityPort"))
        .unwrap();
    port.field[0].label = Some(Label::LABEL_OPTIONAL);
    std::fs::write(&input, descriptors.try_encode_to_vec().unwrap()).unwrap();
    let drift = generate("drift");
    assert!(!drift.status.success());
    assert!(!tmp.path().join("drift").exists());
    assert!(String::from_utf8(drift.stderr)
        .unwrap()
        .contains("unsupported native manifest declaration"));
    assert_eq!(std::fs::read(&manifest).unwrap(), expected.as_slice());
}

#[test]
fn only_named_objects_can_supply_manifest_records_at_any_depth() {
    use buffa_codegen::adapters::{BorrowedAdapter, ClosedSelector, SelectorVariant};
    for bytes in [
        r#"[1, [], [], [], []]"#,
        r#"{"version":1,"ports":[["clock","crate::Clock"]]}"#,
        r#"{"version":1,"version":1}"#,
        r#"{"version":1,"selectors":null}"#,
        r#"{"version":1,"future":false}"#,
    ] {
        assert_eq!(
            AdapterConfig::from_json(bytes.as_bytes())
                .unwrap_err()
                .reason,
            ErrorReason::InvalidManifest
        );
    }
    let minimal = AdapterConfig::from_json(br#"{"version":1}"#).unwrap();
    assert!(
        minimal.selectors.is_empty()
            && minimal.payloads.is_empty()
            && minimal.borrowed.is_empty()
            && minimal.ports.is_empty()
    );
    let variant: SelectorVariant = serde_json::from_str(r#"{"source":"A","name":"A"}"#).unwrap();
    assert!(variant.aliases.is_empty());
    assert_eq!(variant.identifier, None);
    let selector: ClosedSelector = serde_json::from_str(
        r#"{
        "file":"x.rs","name":"X","wire":{"source":".X","rust_type":"X"},
        "error":{"rust_type":"E","value":"E::X"},"variants":[]
    }"#,
    )
    .unwrap();
    assert!(!selector.non_exhaustive);
    assert!(selector.identifier_error.is_none());
    assert!(selector.normalizations.is_empty() && selector.legacy.is_empty());
    assert!(serde_json::from_str::<BorrowedAdapter>(
        r#"{
        "file":"b.rs","name":"B","source":{"kind":"Enum","source":".B"}
    }"#
    )
    .is_err());
}

#[test]
fn discriminator_fields_cannot_cross_variant_boundaries() {
    use buffa_codegen::adapters::{BorrowedSource, Payload, PayloadType};
    for text in [
        r#"{"kind":"Unit","field":null}"#,
        r#"{"kind":"Unit","kind":"Unit"}"#,
        r#"{"kind":"Port","port":"clock"}"#,
        r#"{"kind":"Tuple","fields":[]}"#,
        r#"{"kind":"Struct","name":"extra","fields":[]}"#,
        r#"{"kind":"Struct","fields":[]}"#,
        r#"{"kind":"Unspecified"}"#,
        r#"["Unit"]"#,
        r#"["Port","clock"]"#,
        r#"{"kind":0}"#,
        r#"{"kind":"Unit","name":null}"#,
        r#"{"kind":"Tuple","field":{"name":"x","source":{"message":".X","path":["x"]},"representation":{"kind":0}}}"#,
        r#"{"kind":"Tuple","field":{"name":"x","source":{"message":".X","path":["x"]},"representation":["Bytes"]}}"#,
    ] {
        assert!(serde_json::from_str::<Payload>(text).is_err(), "{text}");
    }
    assert!(serde_json::from_str::<PayloadType>(r#"{"kind":"Bytes","source":null}"#).is_err());
    assert!(serde_json::from_str::<BorrowedSource>(
        r#"{"kind":"Enum","source":".X","message":".Y"}"#
    )
    .is_err());
    let records = r#"{"kind":"Struct","fields":[{"name":"x","source":{"message":".X","path":["x"]},"representation":{"kind":"Bytes"}}]}"#;
    assert!(
        matches!(serde_json::from_str::<Payload>(records), Ok(Payload::Struct { fields }) if fields.len() == 1)
    );
    let payload: Payload = serde_json::from_str(r#"{"kind":"Port","name":"clock"}"#).unwrap();
    assert!(matches!(payload, Payload::Port { name } if name == "clock"));
}

#[test]
fn wire_conversions_require_exact_cardinality_and_reject_future_fields() {
    use buffa_codegen::adapters::Payload;
    use buffa_proto_options::{
        NativeAdapters, NativePayload, NativePayloadField, NativePayloadKind as Kind,
    };
    let mut payload = NativePayload {
        kind: Kind::NATIVE_PAYLOAD_PORT,
        port: Some("clock".into()),
        ..Default::default()
    };
    assert!(matches!(Payload::try_from(&payload), Ok(Payload::Port { name }) if name == "clock"));
    payload.fields.push(NativePayloadField::default());
    assert_eq!(
        Payload::try_from(&payload).unwrap_err().reason,
        ErrorReason::InvalidPayload
    );
    payload.port = None;
    payload.kind = Kind::NATIVE_PAYLOAD_TUPLE;
    payload.fields.push(NativePayloadField::default());
    assert_eq!(
        Payload::try_from(&payload).unwrap_err().reason,
        ErrorReason::InvalidPayload
    );
    payload.fields.clear();
    for kind in [
        Kind::NATIVE_PAYLOAD_TUPLE,
        Kind::NATIVE_PAYLOAD_STRUCT,
        Kind::NATIVE_PAYLOAD_UNSPECIFIED,
    ] {
        payload.kind = kind;
        assert_eq!(
            Payload::try_from(&payload).unwrap_err().reason,
            ErrorReason::InvalidPayload
        );
    }
    payload.kind = Kind::NATIVE_PAYLOAD_UNIT;
    payload.__buffa_unknown_fields.push(buffa::UnknownField {
        number: 111,
        data: buffa::UnknownFieldData::Varint(1),
    });
    assert_eq!(
        Payload::try_from(&payload).unwrap_err().reason,
        ErrorReason::InvalidManifest
    );
    for version in [0, 2, u32::MAX] {
        let config = NativeAdapters {
            version,
            ..Default::default()
        };
        assert_eq!(
            AdapterConfig::try_from(&config).unwrap_err().reason,
            ErrorReason::UnsupportedVersion
        );
    }
}

#[test]
fn nested_variant_names_are_strings_and_missing_member_errors_are_stable() {
    use buffa_codegen::adapters::{BorrowedSource, Payload, PayloadType};
    use buffa_proto_options::{
        NativeBorrowedSource, NativeBorrowedSourceKind as SourceKind, NativePayload,
        NativePayloadKind, NativePayloadType, NativePayloadTypeKind,
    };
    assert!(serde_json::from_str::<BorrowedSource>(r#"["Enum",".X"]"#).is_err());
    assert!(serde_json::from_str::<PayloadType>(r#"["Value",".X","X"]"#).is_err());
    let port = NativePayload {
        kind: NativePayloadKind::NATIVE_PAYLOAD_PORT,
        ..Default::default()
    };
    assert_eq!(
        Payload::try_from(&port).unwrap_err().reason,
        ErrorReason::InvalidPayload
    );
    let field = NativePayloadType {
        kind: NativePayloadTypeKind::NATIVE_PAYLOAD_TYPE_VALUE,
        ..Default::default()
    };
    assert_eq!(
        PayloadType::try_from(&field).unwrap_err().reason,
        ErrorReason::InvalidManifest
    );
    for kind in [
        SourceKind::NATIVE_BORROWED_SOURCE_ENUM,
        SourceKind::NATIVE_BORROWED_SOURCE_ONEOF,
    ] {
        let source = NativeBorrowedSource {
            kind,
            ..Default::default()
        };
        assert_eq!(
            BorrowedSource::try_from(&source).unwrap_err().reason,
            ErrorReason::InvalidManifest
        );
    }
}

#[test]
fn variant_input_is_order_independent_and_checks_each_nested_name() {
    use buffa_codegen::adapters::{Payload, PayloadType};
    let valid = r#"{
        "field":{"representation":{"rust_type":"X","kind":"Value","source":".X"},
                 "source":{"path":["x"],"message":".X"},"name":"x"},
        "kind":"Tuple"
    }"#;
    let Payload::Tuple { field } = serde_json::from_str(valid).unwrap() else {
        panic!()
    };
    assert!(
        matches!(field.representation, PayloadType::Value { source, rust_type } if source == ".X" && rust_type == "X")
    );
    for bad in [
        valid.replace(r#""name":"x""#, r#""name":"x","name":"y""#),
        valid.replace(r#""kind":"Value""#, r#""kind":1"#),
        valid.replace(r#""kind":"Tuple""#, r#""kind":"Tuple","fields":[]"#),
        valid.replace(r#""path":["x"]"#, r#""path":null"#),
    ] {
        assert!(serde_json::from_str::<Payload>(&bad).is_err());
    }
}
