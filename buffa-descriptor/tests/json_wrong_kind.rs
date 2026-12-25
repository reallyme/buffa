//! Wrong-kind JSON input at each position the reflective codec parses is
//! rejected without echoing the input in the error.

#![cfg(all(feature = "reflect", feature = "json"))]

use std::sync::Arc;

use buffa_descriptor::reflect::{DynamicMessage, MapValue, ReflectMessageMut, Value};
use buffa_descriptor::{DescriptorPool, DynamicMessageSeed};
use serde::de::{DeserializeSeed, IntoDeserializer};

/// `json_wrong_kind_test.proto` and the well-known type files it imports.
/// Regenerate with:
/// `protoc --descriptor_set_out=buffa-descriptor/tests/protos/json_wrong_kind_test.fds
/// --include_imports -I buffa-types/protos -I buffa-descriptor/tests/protos
/// json_wrong_kind_test.proto`
const FDS_BYTES: &[u8] = include_bytes!("protos/json_wrong_kind_test.fds");

/// Text that would appear in a diagnostic that echoes one of the inputs.
const MARKERS: [&str; 5] = [
    "123456789",
    "1.5e",
    "true",
    "marker",
    "340282366920938463463374607431768211455",
];

const INT: &str = "123456789";
const FLOAT: &str = "-1.5e300";
const BOOL: &str = "true";
const STR: &str = r#""marker-secret""#;
const SEQ: &str = "[]";
const MAP: &str = "{}";

fn pool() -> Arc<DescriptorPool> {
    Arc::new(DescriptorPool::decode(FDS_BYTES).expect("pool builds from protoc FDS"))
}

fn assert_redacted(input: &str, text: &str) {
    for marker in MARKERS {
        assert!(
            !text.contains(marker),
            "error for {input} echoes {marker:?}: {text}"
        );
    }
}

#[test]
fn field_errors_omit_wrong_kind_input() {
    let pool = pool();
    let idx = pool.message_index("reflect.wrongkind.Fields").unwrap();
    let not_string: &[&str] = &[INT, FLOAT, BOOL, SEQ, MAP];
    let not_bool: &[&str] = &[INT, FLOAT, STR, SEQ, MAP];
    let not_object: &[&str] = &[INT, FLOAT, BOOL, STR, SEQ];
    let not_array: &[&str] = &[INT, FLOAT, BOOL, STR, MAP];
    let cases: &[(&str, &[&str])] = &[
        ("flag", not_bool),
        ("maybeFlag", not_bool),
        ("text", not_string),
        ("texts", not_array),
        ("flags", not_object),
        ("child", not_object),
        ("timestamp", not_string),
        ("duration", not_string),
        ("fieldMask", not_string),
        ("struct", not_object),
        ("list", not_array),
        ("empty", not_object),
    ];
    let mut inputs = Vec::new();
    for (field, kinds) in cases {
        for kind in *kinds {
            inputs.push(format!(r#"{{"{field}":{kind}}}"#));
        }
    }
    // Repeated elements, map values, nested fields and the top level.
    inputs.extend(
        [
            r#"{"texts":[true]}"#,
            r#"{"flags":{"k":"marker-secret"}}"#,
            r#"{"child":{"text":123456789}}"#,
        ]
        .map(String::from),
    );
    inputs.extend(not_object.iter().map(|kind| String::from(*kind)));

    for input in inputs {
        let err = DynamicMessage::from_json(Arc::clone(&pool), idx, &input).err();
        let text = err.map_or_else(|| panic!("{input} decoded"), |e| e.to_string());
        assert_redacted(&input, &text);
    }
}

#[test]
fn u128_input_is_not_echoed() {
    let pool = pool();
    for name in [
        "reflect.wrongkind.Fields",
        "google.protobuf.Timestamp",
        "google.protobuf.Duration",
        "google.protobuf.FieldMask",
        "google.protobuf.Struct",
        "google.protobuf.ListValue",
        "google.protobuf.Empty",
        "google.protobuf.Value",
    ] {
        let idx = pool.message_index(name).unwrap();
        let de = IntoDeserializer::<serde::de::value::Error>::into_deserializer(u128::MAX);
        let result = DynamicMessageSeed::new(Arc::clone(&pool), idx).deserialize(de);
        if name == "google.protobuf.Value"
            && "1.00".parse::<serde_json::Number>().unwrap().to_string() == "1.00"
        {
            // A buffered wide number is valid for Value's double arm.
            let expected = u128::MAX.to_string().parse::<f64>().unwrap();
            assert_eq!(
                serde_json::to_value(result.unwrap()).unwrap().as_f64(),
                Some(expected)
            );
            continue;
        }
        let err = result.err();
        let text = err.map_or_else(|| panic!("{name} decoded"), |e| e.to_string());
        assert_redacted(name, &text);
    }
}

#[test]
fn object_forms_reject_the_number_token_key() {
    // `serde_json`'s `arbitrary_precision` feature hands a number to an
    // object visitor under this key; it is rejected as a number even when
    // unknown fields are ignored.
    let pool = pool();
    let token = r#"{"$serde_json::private::Number":"1.5"}"#;
    for name in ["reflect.wrongkind.Fields", "google.protobuf.Empty"] {
        let idx = pool.message_index(name).unwrap();
        let mut de = serde_json::Deserializer::from_str(token);
        let err = DynamicMessageSeed::new(Arc::clone(&pool), idx)
            .ignore_unknown_fields(true)
            .deserialize(&mut de)
            .unwrap_err();
        assert!(
            err.to_string().starts_with("invalid type: number"),
            "{name}: {err}"
        );
    }
}

/// A deserializer for an empty document, as YAML reports one: every request
/// is answered with `visit_none`.
struct EmptyDocument;

impl<'de> serde::Deserializer<'de> for EmptyDocument {
    type Error = serde::de::value::Error;

    fn deserialize_any<V: serde::de::Visitor<'de>>(self, v: V) -> Result<V::Value, Self::Error> {
        v.visit_none()
    }
    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
        bytes byte_buf option unit unit_struct newtype_struct seq tuple
        tuple_struct map struct enum identifier ignored_any
    }
}

#[test]
fn empty_document_preserves_the_typed_empty_container_shape() {
    let pool = pool();
    for name in [
        "reflect.wrongkind.Fields",
        "google.protobuf.Struct",
        "google.protobuf.ListValue",
        "google.protobuf.Empty",
    ] {
        let idx = pool.message_index(name).unwrap();
        let msg = DynamicMessageSeed::new(Arc::clone(&pool), idx)
            .deserialize(EmptyDocument)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let mut expected = DynamicMessage::new(Arc::clone(&pool), idx);
        // The original typed WKT visitors materialized field 1 for empty
        // containers. An absent document must retain that observable shape.
        match name {
            "google.protobuf.Struct" => {
                expected
                    .try_set(
                        pool.message(idx).field(1).unwrap(),
                        Value::Map(MapValue::from_entries(Vec::new())),
                    )
                    .unwrap();
            }
            "google.protobuf.ListValue" => {
                expected
                    .try_set(pool.message(idx).field(1).unwrap(), Value::List(Vec::new()))
                    .unwrap();
            }
            _ => {}
        }
        assert_eq!(msg, expected, "{name}");
    }
}

#[test]
fn any_errors_omit_wrong_kind_and_unregistered_type_url() {
    let any_fds: &[u8] = include_bytes!("protos/json_any_test.fds");
    let pool = Arc::new(DescriptorPool::decode(any_fds).expect("any pool decodes"));
    let idx = pool.message_index("google.protobuf.Any").unwrap();

    // Non-object JSON inputs and out-of-range u128 must not echo values.
    for input in [INT, FLOAT, BOOL, STR, SEQ] {
        let err = DynamicMessage::from_json(Arc::clone(&pool), idx, input)
            .unwrap_err()
            .to_string();
        assert_redacted(input, &err);
    }
    let de = IntoDeserializer::<serde::de::value::Error>::into_deserializer(u128::MAX);
    let err = DynamicMessageSeed::new(Arc::clone(&pool), idx)
        .deserialize(de)
        .unwrap_err()
        .to_string();
    assert_redacted("google.protobuf.Any", &err);

    // Serializing an Any with an unregistered type_url must not echo the URL.
    let mut msg = DynamicMessage::new(Arc::clone(&pool), idx);
    msg.try_set(
        pool.message(idx).field(1).unwrap(),
        Value::String("type.googleapis.com/secret.Marker".into()),
    )
    .unwrap();
    let err = msg.to_json().unwrap_err().to_string();
    assert!(
        !err.contains("secret.Marker"),
        "Any serialize error echoed type_url: {err}"
    );
}

#[test]
fn reflective_objects_and_maps_omit_non_string_keys() {
    use serde::de::value::{Error, MapDeserializer};

    let pool = pool();
    for name in [
        "reflect.wrongkind.Fields",
        "google.protobuf.Empty",
        "google.protobuf.Struct",
    ] {
        let idx = pool.message_index(name).unwrap();
        let de = MapDeserializer::<_, Error>::new([(123456789_i64, 1_i32)].into_iter());
        let err = DynamicMessageSeed::new(Arc::clone(&pool), idx)
            .deserialize(de)
            .unwrap_err()
            .to_string();
        assert_redacted(name, &err);
    }
}
