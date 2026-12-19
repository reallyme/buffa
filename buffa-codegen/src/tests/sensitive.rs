// Modified by ReallyMe Technologies Limited.
use super::*;

fn descriptor() -> FileDescriptorProto {
    let mut file = proto3_file("cleanup.proto");
    file.package = Some("cleanup".into());
    file.message_type.push(DescriptorProto {
        name: Some("Record".into()),
        field: vec![
            make_field("handle", 1, Label::LABEL_OPTIONAL, Type::TYPE_UINT64),
            make_field("values", 2, Label::LABEL_REPEATED, Type::TYPE_FLOAT),
        ],
        ..Default::default()
    });
    file
}

#[test]
fn cleanup_is_opt_in_and_selects_guarded_collections() {
    let file = descriptor();
    let mut config = CodeGenConfig::default();
    let plain = joined(
        &generate(
            core::slice::from_ref(&file),
            &["cleanup.proto".into()],
            &config,
        )
        .unwrap(),
    );
    assert!(!plain.contains("impl ::core::ops::Drop"));
    config.preserve_unknown_fields = false;
    config.zeroize_messages = vec![".cleanup".into()];
    config.generate_json = true;
    let guarded = joined(&generate(&[file], &["cleanup.proto".into()], &config).unwrap());
    assert!(guarded.contains("impl ::core::ops::Drop for Record"));
    assert!(guarded.contains("::buffa::sensitive::List<f32>"));
    assert!(guarded.contains("__requires_wipe_owner"));
    assert!(!guarded.contains("..Default::default()"));
}

#[test]
fn cleanup_rejects_unknown_storage_plain_buffers_and_unmatched_rules() {
    let mut config = CodeGenConfig {
        generate_zeroize: true,
        ..Default::default()
    };
    assert!(matches!(
        generate(&[descriptor()], &["cleanup.proto".into()], &config),
        Err(CodeGenError::InvalidZeroizeConfiguration {
            reason: ZeroizeConfigurationErrorReason::UnknownFieldStorage,
            ..
        })
    ));
    config.preserve_unknown_fields = false;
    let mut file = descriptor();
    file.message_type[0].field.push(make_field(
        "secret",
        3,
        Label::LABEL_OPTIONAL,
        Type::TYPE_STRING,
    ));
    assert!(matches!(
        generate(
            core::slice::from_ref(&file),
            &["cleanup.proto".into()],
            &config
        ),
        Err(CodeGenError::InvalidZeroizeConfiguration {
            reason: ZeroizeConfigurationErrorReason::BufferRepresentation,
            ..
        })
    ));
    config.string_fields = vec![(
        ".cleanup".into(),
        StringRepr::Custom("crate::SecretString".into()),
    )];
    config.generate_json = true;
    assert!(matches!(
        generate(
            core::slice::from_ref(&file),
            &["cleanup.proto".into()],
            &config
        ),
        Err(CodeGenError::InvalidZeroizeConfiguration {
            reason: ZeroizeConfigurationErrorReason::JsonPolicy,
            ..
        })
    ));
    config.json_policy_types = vec!["crate::SecretString".into()];
    assert!(generate(&[file], &["cleanup.proto".into()], &config).is_ok());
    config.generate_zeroize = false;
    config.json_policy_types.clear();
    config.zeroize_messages = vec![".cleanup.Misspelled".into()];
    assert!(matches!(
        generate(&[descriptor()], &["cleanup.proto".into()], &config),
        Err(CodeGenError::ZeroizeRuleMatchedNothing { .. })
    ));
}

#[test]
fn cleanup_arbitrary_constructs_an_owner_and_bounds_recursion() {
    let config = CodeGenConfig {
        generate_zeroize: true,
        preserve_unknown_fields: false,
        generate_arbitrary: true,
        ..Default::default()
    };
    let code = joined(&generate(&[descriptor()], &["cleanup.proto".into()], &config).unwrap());
    assert!(code.contains("GuardedArbitrary<'a> for Record"));
    assert!(code.contains("__remaining_depth"));
    assert!(code.contains("checked_sub(1)"));
    assert!(code.contains("let mut __owned = Self::default()"));
    assert!(!code.contains("derive(::arbitrary::Arbitrary)"));
}

#[test]
fn directory_scoping_is_explicit_and_retains_selector_diagnostics() {
    let mut config = CodeGenConfig {
        preserve_unknown_fields: false,
        zeroize_messages: vec![".cleanup".into(), ".another_directory".into()],
        deny_view_json: vec![".another_directory".into()],
        ..Default::default()
    };
    assert!(matches!(
        generate(&[descriptor()], &["cleanup.proto".into()], &config),
        Err(CodeGenError::ZeroizeRuleMatchedNothing { .. })
    ));
    config.allow_unmatched_message_rules = true;
    let (_, warnings) =
        generate_with_diagnostics(&[descriptor()], &["cleanup.proto".into()], &config).unwrap();
    assert!(warnings
        .iter()
        .any(|warning| matches!(warning, CodeGenWarning::ZeroizeRuleMatchedNothing { .. })));
    assert!(warnings
        .iter()
        .any(|warning| matches!(warning, CodeGenWarning::ViewJsonRuleMatchedNothing { .. })));
}

#[test]
fn ordinary_reflection_cannot_snapshot_a_guarded_descendant() {
    let mut file = descriptor();
    let mut child = make_field("record", 1, Label::LABEL_OPTIONAL, Type::TYPE_MESSAGE);
    child.type_name = Some(".cleanup.Record".into());
    file.message_type.push(DescriptorProto {
        name: Some("Container".into()),
        field: vec![child],
        ..Default::default()
    });
    let config = CodeGenConfig {
        preserve_unknown_fields: false,
        zeroize_messages: vec![".cleanup.Record".into()],
        generate_reflection: true,
        ..Default::default()
    };
    assert!(matches!(
        generate(&[file], &["cleanup.proto".into()], &config),
        Err(CodeGenError::InvalidZeroizeConfiguration {
            reason: ZeroizeConfigurationErrorReason::ReflectionParent,
            ..
        })
    ));
}

#[test]
fn view_export_denial_propagates_across_cycles_and_imported_messages() {
    let mut main = proto3_file("parent.proto");
    main.package = Some("parent".into());
    let mut a_child = make_field("b", 1, Label::LABEL_OPTIONAL, Type::TYPE_MESSAGE);
    a_child.type_name = Some(".parent.B".into());
    a_child.oneof_index = Some(0);
    let mut b_child = make_field("a", 1, Label::LABEL_OPTIONAL, Type::TYPE_MESSAGE);
    b_child.type_name = Some(".parent.A".into());
    let mut secret = make_field("secret", 2, Label::LABEL_OPTIONAL, Type::TYPE_MESSAGE);
    secret.type_name = Some(".foreign.Private".into());
    main.message_type = vec![
        DescriptorProto {
            name: Some("A".into()),
            field: vec![a_child],
            oneof_decl: vec![OneofDescriptorProto {
                name: Some("choice".into()),
                ..Default::default()
            }],
            ..Default::default()
        },
        DescriptorProto {
            name: Some("B".into()),
            field: vec![b_child, secret],
            ..Default::default()
        },
        DescriptorProto {
            name: Some("Public".into()),
            ..Default::default()
        },
    ];
    let mut foreign = proto3_file("foreign.proto");
    foreign.package = Some("foreign".into());
    foreign.message_type.push(DescriptorProto {
        name: Some("Private".into()),
        ..Default::default()
    });
    let files = [main, foreign];
    let mut config = CodeGenConfig {
        generate_json: true,
        deny_view_json: vec![".foreign.Private".into()],
        ..Default::default()
    };
    let ctx = crate::context::CodeGenContext::new(&files, &config, &[]);
    assert!(ctx.denies_view_json("parent.A"));
    assert!(ctx.denies_view_json(".parent.B"));
    assert!(!ctx.denies_view_json("parent.Public"));
    assert!(generate(&files, &["parent.proto".into()], &config).is_ok());
    config.deny_view_json = vec![".foreign.Typo".into()];
    assert!(matches!(
        generate(&files, &["parent.proto".into()], &config),
        Err(CodeGenError::ViewJsonRuleMatchedNothing { .. })
    ));
}

#[test]
fn security_selectors_reject_empty_paths_even_for_scoped_requests() {
    for view_rule in [false, true] {
        let mut config = CodeGenConfig {
            allow_unmatched_message_rules: true,
            ..Default::default()
        };
        if view_rule {
            config.deny_view_json.push(String::new());
        } else {
            config.zeroize_messages.push(String::new());
        }
        let result = generate(&[descriptor()], &["cleanup.proto".into()], &config);
        if view_rule {
            assert!(matches!(
                result,
                Err(CodeGenError::ViewJsonRuleMatchedNothing { .. })
            ));
        } else {
            assert!(matches!(
                result,
                Err(CodeGenError::ZeroizeRuleMatchedNothing { .. })
            ));
        }
    }
}

#[test]
fn inactive_view_export_restrictions_warn_instead_of_disappearing() {
    for (json, views) in [(false, true), (true, false), (false, false)] {
        let config = CodeGenConfig {
            generate_json: json,
            generate_views: views,
            deny_view_json: vec![".cleanup.Record".into()],
            ..Default::default()
        };
        let (_, warnings) =
            generate_with_diagnostics(&[descriptor()], &["cleanup.proto".into()], &config).unwrap();
        assert!(warnings
            .iter()
            .any(|warning| matches!(warning, CodeGenWarning::ViewJsonRulesRequireJsonAndViews)));
    }
}

#[test]
fn ordinary_collections_cannot_relocate_a_guarded_descendant() {
    // message Secret { uint64 pin = 1; }
    // message Envelope { repeated Secret items = 1; map<int64, Secret> by_id = 2; }
    let mut file = proto3_file("partial.proto");
    file.package = Some("p".into());
    file.message_type.push(DescriptorProto {
        name: Some("Secret".into()),
        field: vec![make_field(
            "pin",
            1,
            Label::LABEL_OPTIONAL,
            Type::TYPE_UINT64,
        )],
        ..Default::default()
    });
    let mut items = make_field("items", 1, Label::LABEL_REPEATED, Type::TYPE_MESSAGE);
    items.type_name = Some(".p.Secret".into());
    let mut by_id = make_field("by_id", 2, Label::LABEL_REPEATED, Type::TYPE_MESSAGE);
    by_id.type_name = Some(".p.Envelope.ByIdEntry".into());
    let mut value = make_field("value", 2, Label::LABEL_OPTIONAL, Type::TYPE_MESSAGE);
    value.type_name = Some(".p.Secret".into());
    file.message_type.push(DescriptorProto {
        name: Some("Envelope".into()),
        field: vec![items, by_id],
        nested_type: vec![DescriptorProto {
            name: Some("ByIdEntry".into()),
            field: vec![
                make_field("key", 1, Label::LABEL_OPTIONAL, Type::TYPE_INT64),
                value,
            ],
            options: (MessageOptions {
                map_entry: Some(true),
                ..Default::default()
            })
            .into(),
            ..Default::default()
        }],
        ..Default::default()
    });
    let mut config = CodeGenConfig {
        preserve_unknown_fields: false,
        zeroize_messages: vec![".p.Secret".into()],
        generate_reflection: false,
        ..Default::default()
    };
    let error = generate(
        core::slice::from_ref(&file),
        &["partial.proto".into()],
        &config,
    )
    .unwrap_err();
    assert!(
        matches!(
            &error,
            CodeGenError::InvalidZeroizeConfiguration {
                message,
                reason: ZeroizeConfigurationErrorReason::ContainingMessage,
            } if message.as_str() == "p.Envelope"
        ),
        "{error:?}"
    );

    // Selecting the container too gives it wipe-owning collections.
    config.zeroize_messages.push(".p.Envelope".into());
    let generated = joined(
        &generate(
            core::slice::from_ref(&file),
            &["partial.proto".into()],
            &config,
        )
        .unwrap(),
    );
    assert!(generated.contains("::buffa::sensitive::List<Secret>"));
    assert!(generated.contains("::buffa::sensitive::Map<i64, Secret>"));

    // An explicit rule cannot put a plain standard collection back: it would
    // relocate the guarded elements just the same.
    for (repeated, map) in [
        (Some(RepeatedRepr::Vec), None),
        (
            Some(RepeatedRepr::Custom("::buffa::alloc::vec::Vec<*>".into())),
            None,
        ),
        (Some(RepeatedRepr::Custom("Vec<*>".into())), None),
        (
            Some(RepeatedRepr::Custom("::r#alloc::r#vec::r#Vec<*>".into())),
            None,
        ),
        (
            Some(RepeatedRepr::Custom("std::prelude::v1::Vec<*>".into())),
            None,
        ),
        (
            Some(RepeatedRepr::Custom(
                "std::prelude::rust_2015::Vec<*>".into(),
            )),
            None,
        ),
        (
            Some(RepeatedRepr::Custom(
                "std::prelude::rust_2018::Vec<*>".into(),
            )),
            None,
        ),
        (
            Some(RepeatedRepr::Custom(
                "std::prelude::rust_2021::Vec<*>".into(),
            )),
            None,
        ),
        (
            Some(RepeatedRepr::Custom(
                "((::std::prelude::rust_2024::r#Vec::<*>))".into(),
            )),
            None,
        ),
        (Some(RepeatedRepr::Custom("(Vec<*>)".into())), None),
        (
            Some(RepeatedRepr::Custom("((::alloc::vec::Vec<*>))".into())),
            None,
        ),
        (Some(RepeatedRepr::Custom("r#Vec<*>".into())), None),
        (
            Some(RepeatedRepr::Custom("(::std::vec::r#Vec::<*>)".into())),
            None,
        ),
        (
            Some(RepeatedRepr::Custom("(::buffa::alloc::vec::Vec<*>)".into())),
            None,
        ),
        (None, Some(MapRepr::HashMap)),
        (None, Some(MapRepr::BTreeMap)),
    ] {
        let mut config = config.clone();
        config.repeated_fields = repeated
            .into_iter()
            .map(|repr| (".p.Envelope.items".to_owned(), repr))
            .collect();
        config.map_fields = map
            .into_iter()
            .map(|repr| (".p.Envelope.by_id".to_owned(), repr))
            .collect();
        let error = generate(
            core::slice::from_ref(&file),
            &["partial.proto".into()],
            &config,
        )
        .unwrap_err();
        assert!(
            matches!(
                &error,
                CodeGenError::InvalidZeroizeConfiguration {
                    reason: ZeroizeConfigurationErrorReason::CollectionRepresentation,
                    ..
                }
            ),
            "{error:?}"
        );
    }
}

#[test]
fn cleanup_rejects_unsupported_caller_input_attributes_with_fixed_reasons() {
    for attribute in [
        "#[serde(deserialize_with = \"private_decoder\")]",
        "#[serde(alias = \"private_alias\")]",
        "#[serde(with = \"private_decoder\")]",
        "#[serde(flatten)]",
        "#[cfg_attr(any(), serde(alias = \"private_alias\"))]",
    ] {
        let config = CodeGenConfig {
            generate_json: true,
            generate_zeroize: true,
            preserve_unknown_fields: false,
            field_attributes: vec![(".cleanup.Record.handle".into(), attribute.into())],
            ..Default::default()
        };
        let error = generate(&[descriptor()], &["cleanup.proto".into()], &config).unwrap_err();
        assert!(matches!(
            error,
            CodeGenError::CleanupJsonAttribute(CleanupJsonAttributeErrorReason::Unsupported)
        ));
        assert!(!error.to_string().contains("private_"));
    }
    let config = CodeGenConfig {
        generate_json: true,
        generate_zeroize: true,
        preserve_unknown_fields: false,
        message_attributes: vec![(".cleanup.Record".into(), "#[serde(default)]".into())],
        ..Default::default()
    };
    assert!(matches!(
        generate(&[descriptor()], &["cleanup.proto".into()], &config),
        Err(CodeGenError::CleanupJsonAttribute(
            CleanupJsonAttributeErrorReason::Unsupported
        ))
    ));
}

#[test]
fn cleanup_oneof_attribute_checks_use_the_emitted_attribute_paths() {
    let mut file = descriptor();
    file.message_type[0].oneof_decl.push(OneofDescriptorProto {
        name: Some("choice".into()),
        ..Default::default()
    });
    let mut member = make_field("member", 3, Label::LABEL_OPTIONAL, Type::TYPE_INT32);
    member.oneof_index = Some(0);
    file.message_type[0].field.push(member);
    for target in 0..4 {
        let mut config = CodeGenConfig {
            generate_json: true,
            generate_zeroize: true,
            preserve_unknown_fields: false,
            ..Default::default()
        };
        let rule = (
            ".cleanup.Record.choice".into(),
            "#[cfg_attr(any(), serde(skip_deserializing))]".into(),
        );
        match target {
            0 => config
                .field_attributes
                .push((".cleanup.Record.choice.member".into(), rule.1)),
            1 => config.type_attributes.push(rule),
            2 => config.oneof_attributes.push(rule),
            _ => config.oneof_struct_field_attributes.push(rule),
        }
        assert!(matches!(
            generate(
                core::slice::from_ref(&file),
                &["cleanup.proto".into()],
                &config
            ),
            Err(CodeGenError::CleanupJsonAttribute(
                CleanupJsonAttributeErrorReason::Unsupported
            ))
        ));
    }
}

#[test]
fn cleanup_rejects_malformed_inner_serde_syntax_before_legacy_defaults() {
    let config = CodeGenConfig {
        generate_json: true,
        generate_zeroize: true,
        preserve_unknown_fields: false,
        field_attributes: vec![(
            ".cleanup.Record.handle".into(),
            "#[serde(default = \"private_path\" \"extra\")]".into(),
        )],
        ..Default::default()
    };
    let error = generate(&[descriptor()], &["cleanup.proto".into()], &config).unwrap_err();
    assert!(matches!(
        error,
        CodeGenError::CleanupJsonAttribute(CleanupJsonAttributeErrorReason::InvalidSyntax)
    ));
    assert!(!error.to_string().contains("private_path"));
}

#[test]
fn cleanup_rejects_disguised_std_vec_and_guards_custom_pointer_repr() {
    // Disguised std::vec::Vec aliases via ToOwned::Owned, alloc::prelude, or raw idents.
    for template in [
        "<[*] as ::alloc::borrow::ToOwned>::Owned",
        "<[*] as std::borrow::ToOwned>::Owned",
        "<([*]) as ToOwned>::Owned",
        "<::alloc::vec::Vec<*> as ::alloc::borrow::ToOwned>::Owned",
        "::alloc::prelude::v1::Vec<*>",
        "prelude::rust_2021::Vec<*>",
        "r#Vec<*>",
    ] {
        let config = CodeGenConfig {
            generate_zeroize: true,
            preserve_unknown_fields: false,
            repeated_fields: vec![(
                ".cleanup.Record.values".into(),
                RepeatedRepr::Custom(template.into()),
            )],
            ..Default::default()
        };
        assert!(
            matches!(
                generate(&[descriptor()], &["cleanup.proto".into()], &config),
                Err(CodeGenError::InvalidZeroizeConfiguration {
                    reason: ZeroizeConfigurationErrorReason::CollectionRepresentation,
                    ..
                })
            ),
            "expected CollectionRepresentation for {template}"
        );
    }

    // Custom PointerRepr on singular and oneof message fields emits a
    // `__requires_wipe_owner` guard for the pointer type itself.
    let mut file = descriptor();
    file.message_type.push(DescriptorProto {
        name: Some("Child".into()),
        field: vec![make_field("n", 1, Label::LABEL_OPTIONAL, Type::TYPE_INT32)],
        ..Default::default()
    });
    let mut singular = make_field("child", 3, Label::LABEL_OPTIONAL, Type::TYPE_MESSAGE);
    singular.type_name = Some(".cleanup.Child".into());
    file.message_type[0].field.push(singular);
    file.message_type[0].oneof_decl.push(OneofDescriptorProto {
        name: Some("choice".into()),
        ..Default::default()
    });
    let mut oneof_child = make_field("alt", 4, Label::LABEL_OPTIONAL, Type::TYPE_MESSAGE);
    oneof_child.type_name = Some(".cleanup.Child".into());
    oneof_child.oneof_index = Some(0);
    file.message_type[0].field.push(oneof_child);

    let config = CodeGenConfig {
        generate_zeroize: true,
        preserve_unknown_fields: false,
        pointer_fields: vec![
            (
                ".cleanup.Record.child".into(),
                PointerRepr::Custom("crate::MyBox<*>".into()),
            ),
            (
                ".cleanup.Record.choice.alt".into(),
                PointerRepr::Custom("crate::OneofBox<*>".into()),
            ),
        ],
        ..Default::default()
    };
    let code = joined(&generate(&[file], &["cleanup.proto".into()], &config).unwrap());
    assert!(
        code.contains("__requires_wipe_owner::<crate::MyBox<Child>>()"),
        "{code}"
    );
    assert!(
        code.contains("__requires_wipe_owner::<crate::OneofBox<Child>>()"),
        "{code}"
    );
}

#[test]
fn guarded_inspect_oneofs_use_declared_defaults_and_scope_element_impls() {
    let mut file = FileDescriptorProto {
        name: Some("inspect_oneof.proto".into()),
        package: Some("inspect_oneof".into()),
        syntax: Some("proto2".into()),
        ..Default::default()
    };

    // Guarded message with proto2 oneof members carrying declared defaults,
    // plus a repeated custom string and map<custom_string, int32>.
    let mut oneof_str = make_field("label", 1, Label::LABEL_OPTIONAL, Type::TYPE_STRING);
    oneof_str.default_value = Some("fallback".into());
    oneof_str.oneof_index = Some(0);
    let mut oneof_int = make_field("count", 2, Label::LABEL_OPTIONAL, Type::TYPE_INT32);
    oneof_int.default_value = Some("42".into());
    oneof_int.oneof_index = Some(0);
    let guarded_rep = make_field("tags", 3, Label::LABEL_REPEATED, Type::TYPE_STRING);

    // Unguarded sibling message using a foreign custom string type.
    let unguarded_rep = make_field("foreign_tags", 1, Label::LABEL_REPEATED, Type::TYPE_STRING);

    file.message_type = vec![
        DescriptorProto {
            name: Some("Guarded".into()),
            field: vec![oneof_str, oneof_int, guarded_rep],
            oneof_decl: vec![OneofDescriptorProto {
                name: Some("choice".into()),
                ..Default::default()
            }],
            ..Default::default()
        },
        DescriptorProto {
            name: Some("Plain".into()),
            field: vec![unguarded_rep],
            ..Default::default()
        },
    ];

    let config = CodeGenConfig {
        preserve_unknown_fields: false,
        generate_views: true,
        generate_reflection: true,
        generate_json: true,
        zeroize_messages: vec![".inspect_oneof.Guarded".into()],
        deny_view_json: vec![".inspect_oneof.Guarded".into()],
        string_fields: vec![
            (
                ".inspect_oneof.Guarded".into(),
                StringRepr::Custom("crate::LocalSecret".into()),
            ),
            (
                ".inspect_oneof.Plain".into(),
                StringRepr::Custom("::foreign::RemoteStr".into()),
            ),
        ],
        json_policy_types: vec!["crate::LocalSecret".into()],
        ..Default::default()
    };

    let code = joined(&generate(&[file], &["inspect_oneof.proto".into()], &config).unwrap());
    let compact: String = code.split_whitespace().collect();
    // 8b: Unset oneof arms in InspectMessage and InspectView return declared defaults.
    assert!(
        compact
            .matches("InspectValueRef::String(\"fallback\",)")
            .count()
            == 2
            || compact
                .matches("InspectValueRef::String(\"fallback\")")
                .count()
                == 2,
        "missing declared string oneof default in owned + view:\n{code}"
    );
    assert_eq!(
        compact.matches("InspectValueRef::I32(42i32)").count(),
        2,
        "missing declared i32 oneof default in owned + view:\n{code}"
    );
    // 8c: InspectElement is emitted for the guarded message's type only, never
    // for the unguarded message's foreign type.
    assert!(
        code.contains("impl ::buffa_descriptor::reflect::InspectElement for crate::LocalSecret"),
        "missing InspectElement for guarded type:\n{code}"
    );
    assert!(
        !code.contains("InspectElement for ::foreign::RemoteStr"),
        "unexpected InspectElement for unguarded foreign type:\n{code}"
    );
    // 8a: Denied view serialize and view to_owned_message qualify Err/None.
    assert!(
        compact.contains("::core::result::Result::Err(<__S::Erroras::serde::ser::Error>::custom("),
        "missing qualified Result::Err in denied_view_serialize:\n{code}"
    );
    assert!(
        compact.contains("self.to_owned_from_source(::core::option::Option::None)"),
        "missing qualified Option::None in to_owned_message:\n{code}"
    );
}

#[test]
fn guarded_views_zeroize_required_bits_and_guarded_json_uses_field_key_seed() {
    use crate::generated::descriptor::FieldOptions;

    let mut file = FileDescriptorProto {
        name: Some("guarded_extras.proto".into()),
        package: Some("guarded_extras".into()),
        syntax: Some("proto2".into()),
        ..Default::default()
    };
    let req = make_field("token", 1, Label::LABEL_REQUIRED, Type::TYPE_INT32);
    let mut dep_oneof = make_field("legacy", 2, Label::LABEL_OPTIONAL, Type::TYPE_INT32);
    dep_oneof.oneof_index = Some(0);
    dep_oneof.options = buffa::MessageField::some(FieldOptions {
        deprecated: Some(true),
        ..Default::default()
    });
    file.message_type.push(DescriptorProto {
        name: Some("Envelope".into()),
        field: vec![req, dep_oneof],
        oneof_decl: vec![OneofDescriptorProto {
            name: Some("choice".into()),
            ..Default::default()
        }],
        ..Default::default()
    });

    let config = CodeGenConfig {
        preserve_unknown_fields: false,
        generate_views: true,
        generate_json: true,
        generate_text: true,
        generate_arbitrary: true,
        zeroize_messages: vec![".guarded_extras.Envelope".into()],
        ..Default::default()
    };

    // Public CodeGenContext queries work for downstream service generators.
    let ctx = crate::context::CodeGenContext::for_generate(
        core::slice::from_ref(&file),
        &["guarded_extras.proto".into()],
        &config,
    );
    assert!(ctx.zeroizes_message("guarded_extras.Envelope"));
    assert!(ctx.borrowed_views_only(".guarded_extras.Envelope"));
    assert!(!ctx.denies_view_json("guarded_extras.Envelope"));

    let code = joined(&generate(&[file], &["guarded_extras.proto".into()], &config).unwrap());
    // Low 3: Hidden required-seen bitmask is zeroized on guarded views.
    assert!(
        code.contains("::buffa::sensitive::Zeroize::zeroize(&mut self.__buffa_required_seen_0)"),
        "missing __buffa_required_seen_0 zeroize:\n{code}"
    );
    // Low 4: Guarded JSON Deserialize classifies keys via FieldKeySeed (no StringKeySeed).
    assert!(
        code.contains("::buffa::json_helpers::FieldKeySeed("),
        "missing FieldKeySeed in guarded Deserialize:\n{code}"
    );
    assert!(
        !code.contains("StringKeySeed"),
        "unexpected StringKeySeed in guarded message:\n{code}"
    );
    // Low 6b: Deprecated oneof variants get #[allow(deprecated)] on owned + view Zeroize and GuardedArbitrary.
    let compact: String = code.split_whitespace().collect();
    assert_eq!(
        compact
            .matches("#[allow(deprecated)]impl::buffa::sensitive::ZeroizeforChoice")
            .count(),
        2,
        "missing #[allow(deprecated)] on owned and view oneof Zeroize:\n{code}"
    );
    assert!(
        compact.contains(
            "#[cfg(feature=\"arbitrary\")]#[allow(deprecated)]impl<'a>::buffa::sensitive::GuardedArbitrary<'a>forChoice"
        ),
        "missing #[allow(deprecated)] on GuardedArbitrary:\n{code}"
    );
}

#[test]
fn guarded_views_reset_borrowed_slices_and_omit_any_entries_and_reject_guarded_extensions() {
    let mut file = FileDescriptorProto {
        name: Some("guarded_pass_c.proto".into()),
        package: Some("guarded_pass_c".into()),
        syntax: Some("proto2".into()),
        ..Default::default()
    };
    let s_field = make_field("label", 1, Label::LABEL_OPTIONAL, Type::TYPE_STRING);
    let b_field = make_field("raw", 2, Label::LABEL_REQUIRED, Type::TYPE_BYTES);
    let mut oneof_s = make_field("secret_text", 3, Label::LABEL_OPTIONAL, Type::TYPE_STRING);
    oneof_s.oneof_index = Some(0);
    file.message_type.push(DescriptorProto {
        name: Some("Secret".into()),
        field: vec![s_field, b_field, oneof_s],
        oneof_decl: vec![OneofDescriptorProto {
            name: Some("payload".into()),
            ..Default::default()
        }],
        ..Default::default()
    });
    // Bare (non-leading-dot) type_name reference to Secret from a parent message.
    let mut child_ref = make_field("secret", 1, Label::LABEL_OPTIONAL, Type::TYPE_MESSAGE);
    child_ref.type_name = Some("guarded_pass_c.Secret".into());
    file.message_type.push(DescriptorProto {
        name: Some("Wrapper".into()),
        field: vec![child_ref],
        ..Default::default()
    });

    let config = CodeGenConfig {
        preserve_unknown_fields: false,
        generate_views: true,
        generate_json: true,
        generate_text: true,
        zeroize_messages: vec![".guarded_pass_c.Secret".into()],
        string_fields: vec![(
            ".guarded_pass_c".into(),
            StringRepr::Custom("crate::SecretString".into()),
        )],
        bytes_fields: vec![(
            ".guarded_pass_c".into(),
            BytesRepr::Custom("crate::SecretBytes".into()),
        )],
        json_policy_types: vec!["crate::SecretString".into(), "crate::SecretBytes".into()],
        ..Default::default()
    };
    // First: Wrapper references Secret via bare (non-leading-dot) type_name;
    // leaving Wrapper out of zeroize_messages must be rejected with ContainingMessage.
    let err_missing_wrapper = generate(
        core::slice::from_ref(&file),
        &["guarded_pass_c.proto".into()],
        &config,
    )
    .expect_err("wrapper referencing guarded child via bare type_name must be caught");
    assert!(
        matches!(
            err_missing_wrapper,
            CodeGenError::InvalidZeroizeConfiguration {
                reason: ZeroizeConfigurationErrorReason::ContainingMessage,
                ..
            }
        ),
        "expected ContainingMessage error, got: {err_missing_wrapper}"
    );

    // Restore leading dot for full codegen, and include Wrapper in zeroize_messages.
    file.message_type[1].field[0].type_name = Some(".guarded_pass_c.Secret".into());
    let mut full_config = config.clone();
    full_config
        .zeroize_messages
        .push(".guarded_pass_c.Wrapper".into());
    let code = joined(
        &generate(
            core::slice::from_ref(&file),
            &["guarded_pass_c.proto".into()],
            &full_config,
        )
        .unwrap(),
    );
    // Borrowed &str and &[u8] slices on guarded views are reset in Zeroize::zeroize.
    assert!(
        code.contains("::buffa::sensitive::reset_copy(&mut self.label)"),
        "missing reset_copy for optional &str view field:\n{code}"
    );
    assert!(
        code.contains("::buffa::sensitive::reset_copy(&mut self.raw)"),
        "missing reset_copy for required &[u8] view field:\n{code}"
    );
    assert!(
        code.contains("::buffa::sensitive::reset_copy(value)"),
        "missing reset_copy for oneof &str view variant:\n{code}"
    );
    // Guarded messages omit Any registry entries.
    assert!(
        !code.contains("__SECRET_JSON_ANY") && !code.contains("__SECRET_TEXT_ANY"),
        "guarded message must not emit Any registry entries:\n{code}"
    );
    assert!(
        !code.contains("__WRAPPER_JSON_ANY") && !code.contains("__WRAPPER_TEXT_ANY"),
        "wrapper referencing guarded child must not emit Any registry entries:\n{code}"
    );

    // An extension carrying a guarded message type must be rejected.
    let mut ext_file = file;
    ext_file.message_type.push(DescriptorProto {
        name: Some("Carrier".into()),
        extension_range: vec![
            crate::generated::descriptor::descriptor_proto::ExtensionRange {
                start: Some(100),
                end: Some(200),
                ..Default::default()
            },
        ],
        ..Default::default()
    });
    let mut ext = make_field("secret_ext", 100, Label::LABEL_OPTIONAL, Type::TYPE_MESSAGE);
    ext.extendee = Some(".guarded_pass_c.Carrier".into());
    ext.type_name = Some(".guarded_pass_c.Secret".into());
    ext_file.extension.push(ext);
    let err = generate(&[ext_file], &["guarded_pass_c.proto".into()], &full_config)
        .expect_err("extension of guarded message must fail codegen");
    assert!(
        matches!(
            err,
            CodeGenError::InvalidZeroizeConfiguration {
                reason: ZeroizeConfigurationErrorReason::GuardedExtension,
                ..
            }
        ),
        "expected GuardedExtension error, got: {err}"
    );
}
