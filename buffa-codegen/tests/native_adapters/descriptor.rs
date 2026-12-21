//! Check the direct API's descriptor boundary independently of protoc.

use super::{descriptors, generate_adapters, manifest, reject, ErrorReason, FIXTURE};
use buffa_codegen::generated::descriptor::field_descriptor_proto::Label;
use buffa_codegen::generated::descriptor::{FileDescriptorProto, FileDescriptorSet};

fn fixture(files: &mut FileDescriptorSet) -> &mut FileDescriptorProto {
    files
        .file
        .iter_mut()
        .find(|file| file.name.as_deref() == Some(FIXTURE))
        .unwrap()
}

fn rejected(files: &FileDescriptorSet) -> ErrorReason {
    generate_adapters(&files.file, &[FIXTURE.into()], &manifest())
        .unwrap_err()
        .reason
}

#[test]
fn legacy_conversions_require_their_own_source_but_fields_can_be_imported() {
    let mut files = descriptors().clone();
    let file = fixture(&mut files);
    let mut imported = FileDescriptorProto {
        name: Some("imported.proto".into()),
        package: file.package.clone(),
        ..Default::default()
    };
    let index = file
        .message_type
        .iter()
        .position(|m| m.name.as_deref() == Some("CoseOpaqueBytes"))
        .unwrap();
    imported.message_type.push(file.message_type.remove(index));
    file.dependency.push("imported.proto".into());
    files.file.push(imported);
    let expected = generate_adapters(&descriptors().file, &[FIXTURE.into()], &manifest()).unwrap();
    let check = |files: &FileDescriptorSet, requested: &[String]| {
        let actual = generate_adapters(&files.file, requested, &manifest()).unwrap();
        assert_eq!(actual.len(), expected.len());
        for (actual, expected) in actual.iter().zip(&expected) {
            assert_eq!(actual.name, expected.name);
            assert_eq!(actual.content, expected.content);
        }
    };
    check(&files, &[FIXTURE.into()]);
    let file = fixture(&mut files);
    let index = file
        .enum_type
        .iter()
        .position(|e| e.name.as_deref() == Some("CoseEc2PointEncoding"))
        .unwrap();
    let legacy = file.enum_type.remove(index);
    files.file.last_mut().unwrap().enum_type.push(legacy);
    assert_eq!(rejected(&files), ErrorReason::GenerationScope);
    check(&files, &[FIXTURE.into(), "imported.proto".into()]);

    files.file.last_mut().unwrap().name = Some(FIXTURE.into());
    assert_eq!(rejected(&files), ErrorReason::InvalidDescriptor);
}

#[test]
fn invalid_and_ambiguous_payload_tags_cannot_define_native_cases() {
    for message in ["CoseSigningInput", "CoseEcdsaPrehash"] {
        for number in [
            None,
            Some(-1),
            Some(0),
            Some(2),
            Some(19_000),
            Some(19_999),
            Some(1 << 29),
        ] {
            let mut files = descriptors().clone();
            let payload = fixture(&mut files)
                .message_type
                .iter_mut()
                .find(|m| m.name.as_deref() == Some(message))
                .unwrap();
            payload.field[0].number = number;
            assert_eq!(rejected(&files), ErrorReason::InvalidDescriptor);
        }
    }
    let mut files = descriptors().clone();
    let payload = fixture(&mut files)
        .message_type
        .iter_mut()
        .find(|m| m.name.as_deref() == Some("CoseEcdsaPrehash"))
        .unwrap();
    payload.field[0].label = None;
    assert_eq!(rejected(&files), ErrorReason::InvalidDescriptor);

    for label in [
        None,
        Some(Label::LABEL_REQUIRED),
        Some(Label::LABEL_REPEATED),
    ] {
        let mut files = descriptors().clone();
        let input = fixture(&mut files)
            .message_type
            .iter_mut()
            .find(|m| m.name.as_deref() == Some("CoseSigningInput"))
            .unwrap();
        input.field[0].label = label;
        assert_eq!(rejected(&files), ErrorReason::InvalidDescriptor);
    }
}

#[test]
fn module_keywords_are_only_legal_in_a_rust_path_prefix() {
    for path in [
        "Self",
        "Self::Wire",
        "::crate::Wire",
        "wire::self::Wire",
        "wire::Self::Wire",
        "crate::super::Wire",
        "self::crate::Wire",
        "super",
        "crate",
        "self",
    ] {
        reject(
            |config| config.selectors[0].wire.rust_type = path.into(),
            ErrorReason::InvalidRustPath,
        );
    }
    reject(
        |config| config.ports[0].rust_trait = "Self::Port".into(),
        ErrorReason::InvalidRustPath,
    );
    reject(
        |config| config.selectors[0].error.value = "Self".into(),
        ErrorReason::InvalidRustPath,
    );
    let mut config = manifest();
    config.selectors[0].error.value = "Self::INVALID".into();
    generate_adapters(&descriptors().file, &[FIXTURE.into()], &config).unwrap();
    for path in [
        "::wire::Wire",
        "self::super::Wire",
        "super::super::Wire",
        "crate::r#gen::Wire",
    ] {
        let mut config = manifest();
        config.selectors[0].wire.rust_type = path.into();
        generate_adapters(&descriptors().file, &[FIXTURE.into()], &config).unwrap();
    }
}

#[test]
fn a_required_struct_cannot_combine_exclusive_nested_alternatives() {
    use buffa_codegen::generated::descriptor::OneofDescriptorProto;
    let mut files = descriptors().clone();
    let nested = fixture(&mut files)
        .message_type
        .iter_mut()
        .find(|m| m.name.as_deref() == Some("CoseEcdsaPrehash"))
        .unwrap();
    nested.oneof_decl.push(OneofDescriptorProto {
        name: Some("selection".into()),
        ..Default::default()
    });
    for field in &mut nested.field {
        field.oneof_index = Some(0);
    }
    assert_eq!(rejected(&files), ErrorReason::InvalidPayload);
    for index in [-1, 1] {
        let nested = fixture(&mut files)
            .message_type
            .iter_mut()
            .find(|m| m.name.as_deref() == Some("CoseEcdsaPrehash"))
            .unwrap();
        nested.field[0].oneof_index = Some(index);
        assert_eq!(rejected(&files), ErrorReason::InvalidDescriptor);
    }
}

#[test]
fn symbolic_field_types_are_permitted_outside_the_projection() {
    let mut files = descriptors().clone();
    let guarded = fixture(&mut files)
        .message_type
        .iter_mut()
        .find(|m| m.name.as_deref() == Some("GuardedRecord"))
        .unwrap();
    guarded.field[0].r#type = None;
    guarded.field[0].type_name = Some(".nativecompat.CoseOpaqueBytes".into());
    generate_adapters(&files.file, &[FIXTURE.into()], &manifest()).unwrap();

    let input = fixture(&mut files)
        .message_type
        .iter_mut()
        .find(|m| m.name.as_deref() == Some("CoseSigningInput"))
        .unwrap();
    input.field[0].r#type = None;
    assert_eq!(rejected(&files), ErrorReason::UncoveredField);
}

#[test]
fn malformed_descriptor_package_message_and_enum_names_are_rejected() {
    for bad_pkg in [".pkg", "pkg.", "a..b"] {
        let mut files = descriptors().clone();
        fixture(&mut files).package = Some(bad_pkg.into());
        assert_eq!(rejected(&files), ErrorReason::InvalidDescriptor);
    }
    for bad_name in ["", "a.b"] {
        let mut files = descriptors().clone();
        fixture(&mut files).message_type[0].name = Some(bad_name.into());
        assert_eq!(rejected(&files), ErrorReason::InvalidDescriptor);

        let mut files = descriptors().clone();
        fixture(&mut files).enum_type[0].name = Some(bad_name.into());
        assert_eq!(rejected(&files), ErrorReason::InvalidDescriptor);
    }
}
