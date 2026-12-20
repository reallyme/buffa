//! The local adapter manifest has a stricter input grammar than ProtoJSON.

use buffa::Message;
use buffa_codegen::adapters::{AdapterConfig, CapabilityPort, ErrorReason};
use buffa_codegen::generated::descriptor::field_descriptor_proto::Label;
use buffa_codegen::generated::descriptor::FileDescriptorSet;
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

    let mut descriptors =
        FileDescriptorSet::decode_from_slice(&std::fs::read(&input).unwrap()).unwrap();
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
