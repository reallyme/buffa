//! YAML serialization and deserialization for buffa Protocol Buffers messages.
//!
//! This crate provides a thin carrier layer that routes buffa's existing
//! protobuf-JSON serde impls through [`serde_norway`] instead of
//! `serde_json`, giving you YAML I/O with the full protobuf JSON mapping —
//! `camelCase` and `snake_case` field names, quoted `int64`/`uint64`, base64
//! bytes, enum string names, and canonical well-known-type encodings.
//!
//! The serde impls these functions route through are the protobuf-JSON impls
//! emitted by buffa codegen, so message types must be generated with JSON
//! support enabled (`json = true`). Types generated without it do not
//! implement `Serialize`/`Deserialize` and will fail the trait bounds here.
//!
//! # Quick start
//!
//! ```
//! # fn main() -> Result<(), buffa_yaml::Error> {
//! let ts = buffa_types::Timestamp {
//!     seconds: 1_700_000_000,
//!     ..Default::default()
//! };
//! let yaml = buffa_yaml::to_string(&ts)?;
//! let decoded: buffa_types::Timestamp = buffa_yaml::from_str(&yaml)?;
//! assert_eq!(decoded, ts);
//! # Ok(())
//! # }
//! ```
//!
//! # Behavioral notes vs protoyaml-go
//!
//! This is Phase 1: "protobuf-JSON semantics on a YAML carrier." It does not
//! yet implement the lenience extensions (byte-size suffixes, Go durations,
//! field-number addressing) or snippet diagnostics. See the tracking issue for
//! the full delta table.
//!
//! Zero-copy views are supported on the encode side: [`to_string_view`] and
//! [`to_writer_view`] accept any generated `FooView<'_>` (and an
//! `OwnedView<V>` handle via `handle.reborrow()`), producing the same YAML as
//! the owned message. Decoding always targets owned message types — YAML
//! input cannot be borrowed from.
//!
//! The carrier (`serde_norway`) applies YAML 1.1 restricted scalar resolution
//! with the Norway-problem fix, so an unquoted `name: no` arrives as the
//! string `"no"`, not boolean `false`. Float specials follow the protobuf JSON
//! mapping on output (`NaN`/`Infinity`/`-Infinity` as quoted strings); on
//! input, both those strings and YAML-native `.nan`/`.inf` forms are accepted.
//!
//! Decoding follows the JSON kind of each scalar, as ProtoJSON does: quote a
//! number- or boolean-looking scalar (`"1.0"`, `"true"`) in a string value
//! position — including `optional`, repeated, map **value** and oneof string
//! fields as well as `Timestamp`, `Duration` and `FieldMask` values. Unquoted
//! YAML integer and boolean **keys** are accepted for typed integer/boolean
//! maps, `google.protobuf.Struct` keys, and message field names. An empty item
//! or map value (`- ` or `key:`) is null, so it is rejected where a repeated
//! element or map value is a string, a message with a oneof or extension range,
//! `Struct`, `ListValue`, `Empty` or `FieldMask`.
//!
//! # Security
//!
//! ## Anchor / alias expansion and resource limits
//!
//! The YAML carrier expands anchors and aliases during parsing, so a small,
//! deeply-aliased document can consume disproportionate memory and CPU
//! ("billion laughs"). Bound the size of untrusted input before passing it to
//! [`from_str`], [`from_slice`], or [`from_reader`].
//!
//! Because `buffa-yaml` drives buffa's generated `serde::Deserialize` impls,
//! [`buffa::json::JsonParseOptions::element_memory_limit`] (default 32 MiB)
//! and [`buffa::json::JsonParseOptions::recursion_limit`] (default 100) apply
//! directly to YAML decoding as well. [`from_str`], [`from_slice`], and
//! [`from_reader`] automatically install a shared document-wide scope when none
//! is active, bounding multi-level YAML alias expansion across the entire
//! message tree. Wrap untrusted parses in
//! [`buffa::json::with_json_parse_options`] to customize either limit. Note
//! that because [`Error`] unconditionally redacts inner decode errors (below),
//! YAML callers cannot distinguish resource-limit rejections from syntax errors
//! by inspecting error text.
//!
//! ## Unconditional decode error redaction
//!
//! All YAML parse and deserialization errors (every error where
//! [`Error::io_error_kind`] is `None`, plus any reader error to which the YAML
//! parser attached a document location) are **unconditionally redacted** across
//! [`Display`](std::fmt::Display), [`Debug`](std::fmt::Debug), and
//! [`Error::source`](std::error::Error::source), and the underlying
//! `serde_norway::Error` is dropped eagerly at construction time.
//!
//! **Rationale:** `serde_norway` prepends untrusted map keys (`Path::Map`) to
//! nested field errors and echoes scalar values on built-in YAML tags
//! (`!!int`, `!!bool`, etc.) before reaching a message's own serde impl.
//! Unconditional redaction ensures secrets or PII in YAML keys and values can
//! never leak into logs, error telemetry, or heap-retained error chains.
//!
//! **Diagnostic trade-off:** Non-sensitive YAML syntax details (such as the
//! offending token or expected field type) are intentionally omitted from the
//! formatted error string. Callers can still pinpoint the failure in the input
//! via [`Error::location`] (1-based line and column). Pure reader/writer I/O
//! failures without a YAML location retain their [`std::io::ErrorKind`] via
//! [`Error::io_error_kind`] and their underlying I/O message/source.

mod decode;
mod encode;
mod error;

pub use decode::{from_reader, from_slice, from_str};
pub use encode::{to_string, to_string_view, to_writer, to_writer_view};
pub use error::{Error, Location};

#[cfg(test)]
mod tests {
    use super::*;

    // ── helpers ───────────────────────────────────────────────────────────────

    fn round_trip<M>(msg: &M) -> M
    where
        M: buffa::Message + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug,
    {
        let yaml = to_string(msg).expect("to_string");
        from_str(&yaml).expect("from_str")
    }

    // ── well-known types ──────────────────────────────────────────────────────

    #[test]
    fn wkt_empty_round_trip() {
        let msg = buffa_types::Empty::default();
        assert_eq!(round_trip(&msg), msg);
    }

    #[test]
    fn wkt_timestamp_round_trip() {
        use buffa_types::Timestamp;
        let ts = Timestamp {
            seconds: 1_700_000_000,
            nanos: 123_000_000,
            ..Default::default()
        };
        let yaml = to_string(&ts).expect("to_string");
        assert!(
            yaml.contains("2023-") || yaml.contains("1700"),
            "timestamp yaml: {yaml}"
        );
        let decoded: Timestamp = from_str(&yaml).expect("from_str");
        assert_eq!(decoded.seconds, ts.seconds);
        assert_eq!(decoded.nanos, ts.nanos);
    }

    #[test]
    fn wkt_duration_round_trip() {
        use buffa_types::Duration;
        let dur = Duration {
            seconds: 90,
            nanos: 500_000_000,
            ..Default::default()
        };
        assert_eq!(round_trip(&dur), dur);
    }

    #[test]
    fn wkt_field_mask_round_trip() {
        use buffa_types::FieldMask;
        let fm = FieldMask {
            paths: vec!["foo.bar".into(), "baz".into()],
            ..Default::default()
        };
        assert_eq!(round_trip(&fm), fm);
    }

    #[test]
    fn wkt_value_null_round_trip() {
        use buffa_types::google::protobuf::__buffa::oneof::value::Kind;
        use buffa_types::Value;
        let val = Value {
            kind: Some(Kind::NullValue(Default::default())),
            ..Default::default()
        };
        assert_eq!(round_trip(&val), val);
    }

    #[test]
    fn wkt_value_bool_round_trip() {
        use buffa_types::google::protobuf::__buffa::oneof::value::Kind;
        use buffa_types::Value;
        let val = Value {
            kind: Some(Kind::BoolValue(true)),
            ..Default::default()
        };
        assert_eq!(round_trip(&val), val);
    }

    #[test]
    fn wkt_value_number_round_trip() {
        use buffa_types::google::protobuf::__buffa::oneof::value::Kind;
        use buffa_types::Value;
        let val = Value {
            kind: Some(Kind::NumberValue(1.5)),
            ..Default::default()
        };
        let decoded: Value = round_trip(&val);
        if let Some(Kind::NumberValue(n)) = decoded.kind {
            assert!((n - 1.5).abs() < 1e-10);
        } else {
            panic!("expected NumberValue, got {:?}", decoded.kind);
        }
    }

    #[test]
    fn wkt_value_string_round_trip() {
        use buffa_types::google::protobuf::__buffa::oneof::value::Kind;
        use buffa_types::Value;
        let val = Value {
            kind: Some(Kind::StringValue("hello yaml".into())),
            ..Default::default()
        };
        assert_eq!(round_trip(&val), val);
    }

    #[test]
    fn wkt_list_value_round_trip() {
        use buffa_types::google::protobuf::__buffa::oneof::value::Kind;
        use buffa_types::{ListValue, Value};
        let lv = ListValue {
            values: vec![
                Value {
                    kind: Some(Kind::NumberValue(1.0)),
                    ..Default::default()
                },
                Value {
                    kind: Some(Kind::StringValue("two".into())),
                    ..Default::default()
                },
                Value {
                    kind: Some(Kind::BoolValue(false)),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        assert_eq!(round_trip(&lv), lv);
    }

    #[test]
    fn wkt_struct_round_trip() {
        use buffa_types::google::protobuf::__buffa::oneof::value::Kind;
        use buffa_types::{Struct, Value};
        let mut s = Struct::default();
        s.fields.insert(
            "key".into(),
            Value {
                kind: Some(Kind::NumberValue(42.0)),
                ..Default::default()
            },
        );
        assert_eq!(round_trip(&s), s);
    }

    // ── scalar edge cases ─────────────────────────────────────────────────────

    #[test]
    fn int64_quoted_string_precision() {
        use buffa_test::json_types::Scalar;
        let large = i64::MAX;
        let msg = Scalar {
            int64_val: large,
            ..Default::default()
        };
        let yaml = to_string(&msg).expect("to_string");
        // int64 must be serialized as a quoted string per proto JSON spec so
        // that the value is not lost as a YAML float. The carrier may use
        // single or double quotes — both are valid YAML string scalars.
        let quoted = yaml.contains(&format!("'{large}'")) || yaml.contains(&format!("\"{large}\""));
        assert!(quoted, "int64 not quoted in yaml: {yaml}");
        let decoded: Scalar = from_str(&yaml).expect("from_str");
        assert_eq!(decoded.int64_val, large);
    }

    #[test]
    fn uint64_quoted_string_precision() {
        use buffa_test::json_types::Scalar;
        let large = u64::MAX;
        let msg = Scalar {
            uint64_val: large,
            ..Default::default()
        };
        let yaml = to_string(&msg).expect("to_string");
        let quoted = yaml.contains(&format!("'{large}'")) || yaml.contains(&format!("\"{large}\""));
        assert!(quoted, "uint64 not quoted in yaml: {yaml}");
        let decoded: Scalar = from_str(&yaml).expect("from_str");
        assert_eq!(decoded.uint64_val, large);
    }

    #[test]
    fn double_nan_round_trip() {
        use buffa_test::json_types::Scalar;
        let msg = Scalar {
            double_val: f64::NAN,
            ..Default::default()
        };
        let yaml = to_string(&msg).expect("to_string");
        let decoded: Scalar = from_str(&yaml).expect("from_str");
        assert!(decoded.double_val.is_nan());
    }

    #[test]
    fn double_inf_round_trip() {
        use buffa_test::json_types::Scalar;
        let msg = Scalar {
            double_val: f64::INFINITY,
            ..Default::default()
        };
        let yaml = to_string(&msg).expect("to_string");
        let decoded: Scalar = from_str(&yaml).expect("from_str");
        assert!(decoded.double_val.is_infinite() && decoded.double_val.is_sign_positive());
    }

    #[test]
    fn bytes_base64_round_trip() {
        use buffa_test::json_types::Scalar;
        let msg = Scalar {
            bytes_val: vec![0xDE, 0xAD, 0xBE, 0xEF],
            ..Default::default()
        };
        assert_eq!(round_trip(&msg).bytes_val, msg.bytes_val);
    }

    // ── oneof field naming ────────────────────────────────────────────────────

    #[test]
    fn oneof_round_trip() {
        use buffa_test::json_types::{__buffa::oneof::with_oneof::Value as OneofValue, WithOneof};
        let msg = WithOneof {
            value: Some(OneofValue::Text("oneof yaml".into())),
            ..Default::default()
        };
        assert_eq!(round_trip(&msg), msg);
    }

    #[test]
    fn empty_ignores_tagged_and_structural_keys() {
        for input in [
            "? !Tag label\n: value\n",
            "? [one, two]\n: value\n",
            "1: value\n",
        ] {
            let _: buffa_types::Empty = from_str(input).unwrap();
        }
    }

    #[test]
    fn empty_document_decodes_as_default_for_object_and_list_types() {
        // `WithOneof` (a custom `Deserialize`), `Struct`, `ListValue` and
        // `Empty` read every JSON kind so that a wrong kind is rejected
        // without echoing it. An empty YAML document still decodes as the
        // default, as it does for a message with a derived `Deserialize`
        // such as `Scalar`.
        use buffa_test::json_types::{Scalar, WithOneof};
        assert_eq!(from_str::<WithOneof>("").unwrap(), WithOneof::default());
        assert_eq!(from_str::<Scalar>("").unwrap(), Scalar::default());
        assert_eq!(
            from_str::<buffa_types::Struct>("").unwrap(),
            buffa_types::Struct::default()
        );
        assert_eq!(
            from_str::<buffa_types::ListValue>("").unwrap(),
            buffa_types::ListValue::default()
        );
        assert_eq!(
            from_str::<buffa_types::Empty>("").unwrap(),
            buffa_types::Empty::default()
        );
    }

    #[test]
    fn empty_items_are_null_in_kind_checked_positions() {
        // An empty item reaches `deserialize_any` as null. Types that read
        // every JSON kind reject it as an element, as ProtoJSON rejects a
        // `null` element; a typed request used to read it as empty.
        assert!(serde_norway::from_str::<Vec<buffa_types::Struct>>("- \n").is_err());
        assert!(serde_norway::from_str::<Vec<buffa_types::FieldMask>>("- \n").is_err());
        assert!(serde_norway::from_str::<Vec<buffa_test::json_types::WithOneof>>("- \n").is_err());
        // A number-looking scalar in a string position must be quoted.
        assert!(from_str::<buffa_types::FieldMask>("1.0\n").is_err());
        assert_eq!(
            from_str::<buffa_types::FieldMask>("\"fooBar\"\n")
                .unwrap()
                .paths,
            ["foo_bar"]
        );
    }

    // ── maps ──────────────────────────────────────────────────────────────────

    #[test]
    fn map_string_string_round_trip() {
        use buffa_test::json_types::WithMap;
        let mut msg = WithMap::default();
        msg.labels.insert("env".into(), "prod".into());
        msg.labels.insert("region".into(), "us-east".into());
        assert_eq!(round_trip(&msg).labels, msg.labels);
    }

    #[test]
    fn map_string_int_round_trip() {
        use buffa_test::json_types::WithMap;
        let mut msg = WithMap::default();
        msg.counts.insert("hits".into(), 42);
        msg.counts.insert("misses".into(), 7);
        assert_eq!(round_trip(&msg).counts, msg.counts);
    }

    #[test]
    fn non_string_map_keys_round_trip_for_owned_messages_and_views() {
        use buffa::{Message as _, MessageView as _};
        use buffa_test::view_json::{WithMaps, WithMapsView};

        let msg = WithMaps {
            by_id: [(i32::MIN, "min".into()), (i32::MAX, "max".into())]
                .into_iter()
                .collect(),
            by_i64: [(i64::MIN, "min".into()), (i64::MAX, "max".into())]
                .into_iter()
                .collect(),
            by_u64: [(0, "zero".into()), (u64::MAX, "max".into())]
                .into_iter()
                .collect(),
            by_bool: [(false, "off".into()), (true, "on".into())]
                .into_iter()
                .collect(),
            ..Default::default()
        };

        let yaml = to_string(&msg).expect("to_string");
        let decoded: WithMaps = from_str(&yaml).expect("from_str owned message");
        assert_eq!(decoded, msg);

        let bytes = msg.encode_to_vec();
        let view = WithMapsView::decode_view(&bytes).expect("decode_view");
        let view_yaml = to_string_view(&view).expect("to_string_view");
        let decoded_from_view: WithMaps = from_str(&view_yaml).expect("from_str view");
        assert_eq!(decoded_from_view, msg);

        // Unquoted YAML integer and boolean map keys must be accepted (0.1.3 parity).
        let unquoted_yaml = "\
byId:
  1: one
  -42: neg
byI64:
  -9223372036854775808: min
byU64:
  0: zero
  18446744073709551615: max
byBool:
  true: yes_val
  false: no_val
";
        let decoded_unquoted: WithMaps =
            from_str(unquoted_yaml).expect("unquoted YAML int/bool map keys must decode");
        assert_eq!(
            decoded_unquoted.by_id.get(&1).map(String::as_str),
            Some("one")
        );
        assert_eq!(
            decoded_unquoted.by_id.get(&-42).map(String::as_str),
            Some("neg")
        );
        assert_eq!(
            decoded_unquoted.by_i64.get(&i64::MIN).map(String::as_str),
            Some("min")
        );
        assert_eq!(
            decoded_unquoted.by_u64.get(&u64::MAX).map(String::as_str),
            Some("max")
        );
        assert_eq!(
            decoded_unquoted.by_bool.get(&true).map(String::as_str),
            Some("yes_val")
        );
        assert_eq!(
            decoded_unquoted.by_bool.get(&false).map(String::as_str),
            Some("no_val")
        );

        // Invalid unquoted keys (overflow, wrong scalar kind) fail with redacted errors.
        let bad_yaml = "byId:\n  9876543210000: secret_val\n";
        let err = from_str::<WithMaps>(bad_yaml).expect_err("overflow int32 key must fail");
        assert!(!err.to_string().contains("9876543210000"), "{err}");
        assert!(!format!("{err:?}").contains("9876543210000"), "{err:?}");
        assert!(std::error::Error::source(&err).is_none());

        // Unquoted integer and boolean keys in `google.protobuf.Struct` must be
        // accepted as string keys (0.1.3 parity).
        let st: buffa_types::google::protobuf::Struct =
            from_str("{1: a, true: b}").expect("unquoted scalar keys in Struct must decode");
        assert_eq!(st.fields.len(), 2);
        assert!(st.fields.contains_key("1"));
        assert!(st.fields.contains_key("true"));

        // Unknown unquoted integer/boolean keys in a message with a oneof must
        // be accepted and ignored under lenient parsing (0.1.3 parity).
        use buffa_test::json_types::{__buffa::oneof::with_oneof::Value as OneofValue, WithOneof};
        let oneof_msg: WithOneof = from_str("text: hello\n404: ignored\ntrue: also_ignored\n")
            .expect("unknown unquoted YAML scalar keys in message with oneof must decode");
        assert_eq!(oneof_msg.value, Some(OneofValue::Text("hello".into())));

        // Non-forwarding DOM deserializers (like `serde_norway::Value::Number`
        // passed directly to `StringKeySeed` or `FieldKeySeed`) must redact
        // rejected key values instead of echoing them.
        use serde::de::DeserializeSeed as _;
        let secret_key = serde_norway::Value::Number(serde_norway::Number::from(987_654_321_u64));
        let err1 = buffa::json_helpers::StringKeySeed
            .deserialize(secret_key.clone())
            .expect_err("Value::Number must be rejected by StringKeySeed")
            .to_string();
        assert!(
            !err1.contains("987654321"),
            "StringKeySeed echoed non-forwarding key: {err1}"
        );
        let err2 = buffa::json_helpers::FieldKeySeed(|_: &str| 0u8)
            .deserialize(secret_key)
            .expect_err("Value::Number must be rejected by FieldKeySeed")
            .to_string();
        assert!(
            !err2.contains("987654321"),
            "FieldKeySeed echoed non-forwarding key: {err2}"
        );
    }

    // ── from_slice / to_writer ────────────────────────────────────────────────

    #[test]
    fn from_slice_mirrors_from_str() {
        use buffa_test::json_types::Scalar;
        let msg = Scalar {
            int32_val: 99,
            bool_val: true,
            ..Default::default()
        };
        let yaml_str = to_string(&msg).expect("to_string");
        let decoded_str: Scalar = from_str(&yaml_str).expect("from_str");
        let decoded_slice: Scalar = from_slice(yaml_str.as_bytes()).expect("from_slice");
        assert_eq!(decoded_str, decoded_slice);
    }

    #[test]
    fn to_writer_mirrors_to_string() {
        use buffa_test::json_types::Scalar;
        let msg = Scalar {
            int32_val: 7,
            string_val: "writer".into(),
            ..Default::default()
        };
        let expected = to_string(&msg).expect("to_string");
        let mut buf = Vec::new();
        to_writer(&mut buf, &msg).expect("to_writer");
        assert_eq!(String::from_utf8(buf).expect("utf8"), expected);
    }

    #[test]
    fn from_reader_mirrors_from_str() {
        use buffa_test::json_types::Scalar;
        let msg = Scalar {
            int32_val: 42,
            ..Default::default()
        };
        let yaml_str = to_string(&msg).expect("to_string");
        let decoded_reader: Scalar = from_reader(yaml_str.as_bytes()).expect("from_reader");
        assert_eq!(decoded_reader.int32_val, 42);
    }

    // ── zero-copy views ───────────────────────────────────────────────────────

    #[test]
    fn view_to_string_matches_owned() {
        use buffa::{Message as _, MessageView as _};
        use buffa_test::view_json::{Scalars, ScalarsView};
        let msg = Scalars {
            i32: -5,
            i64: 1 << 40,
            u64: u64::MAX,
            f64: 2.5,
            b: true,
            s: "no".into(),
            by: vec![0xDE, 0xAD],
            ..Default::default()
        };
        let bytes = msg.encode_to_vec();
        let view = ScalarsView::decode_view(&bytes).expect("decode_view");
        let from_view = to_string_view(&view).expect("to_string_view");
        let from_owned = to_string(&msg).expect("to_string");
        assert_eq!(from_view, from_owned);
        // And the view's YAML decodes back to the original owned message.
        let decoded: Scalars = from_str(&from_view).expect("from_str");
        assert_eq!(decoded, msg);
    }

    #[test]
    fn view_to_string_wkt_fields() {
        use buffa::{Message as _, MessageView as _};
        use buffa_test::view_json::{WithWkt, WithWktView};
        let msg = WithWkt {
            ts: Some(buffa_types::Timestamp {
                seconds: 1_700_000_000,
                nanos: 5,
                ..Default::default()
            })
            .into(),
            dur: Some(buffa_types::Duration {
                seconds: 90,
                ..Default::default()
            })
            .into(),
            count: Some(buffa_types::google::protobuf::Int64Value {
                value: i64::MAX,
                ..Default::default()
            })
            .into(),
            label: Some(buffa_types::google::protobuf::StringValue {
                value: "hello".into(),
                ..Default::default()
            })
            .into(),
            ..Default::default()
        };
        let bytes = msg.encode_to_vec();
        let view = WithWktView::decode_view(&bytes).expect("decode_view");
        let from_view = to_string_view(&view).expect("to_string_view");
        assert_eq!(from_view, to_string(&msg).expect("to_string"));
        let decoded: WithWkt = from_str(&from_view).expect("from_str");
        assert_eq!(decoded, msg);
    }

    #[test]
    fn owned_view_handle_via_reborrow() {
        use buffa::OwnedView;
        use buffa_test::view_json::{Scalars, ScalarsView};
        let msg = Scalars {
            i64: -1,
            s: "owned view".into(),
            ..Default::default()
        };
        let handle: OwnedView<ScalarsView<'static>> =
            OwnedView::from_owned(&msg).expect("from_owned");
        let yaml = to_string_view(handle.reborrow()).expect("to_string_view");
        assert_eq!(yaml, to_string(&msg).expect("to_string"));
    }

    #[test]
    fn to_writer_view_mirrors_to_string_view() {
        use buffa::{Message as _, MessageView as _};
        use buffa_test::view_json::{Scalars, ScalarsView};
        let msg = Scalars {
            u32: 7,
            ..Default::default()
        };
        let bytes = msg.encode_to_vec();
        let view = ScalarsView::decode_view(&bytes).expect("decode_view");
        let expected = to_string_view(&view).expect("to_string_view");
        let mut buf = Vec::new();
        to_writer_view(&mut buf, &view).expect("to_writer_view");
        assert_eq!(String::from_utf8(buf).expect("utf8"), expected);
    }

    // ── YAML-specific scalar resolution ──────────────────────────────────────

    #[test]
    fn yaml_carrier_scalar_resolution() {
        // Exercises serde_norway's scalar resolution for YAML-specific inputs:
        //   - "no" should arrive as a string, not bool false (Norway fix)
        //   - 0x1F should arrive as integer 31 (hex literal)
        //   - ~ should arrive as null / default
        // We use the plain Scalar message and check what survives a full round-trip.
        use buffa_test::json_types::Scalar;

        // Hex integer literals are accepted by the YAML carrier and resolve to
        // their decimal equivalents.
        let yaml = "int32Val: 0x1F\n";
        let decoded: Scalar = from_str(yaml).expect("hex int literal");
        assert_eq!(decoded.int32_val, 0x1F);

        // Null (~) produces the default value for the field.
        let yaml_null = "int32Val: ~\n";
        let decoded_null: Scalar = from_str(yaml_null).expect("null field");
        assert_eq!(decoded_null.int32_val, 0);

        // The Norway problem: an *unquoted* `no` must arrive as the string
        // "no", not be resolved to boolean false.
        let yaml_no = "stringVal: no\n";
        let decoded_no: Scalar = from_str(yaml_no).expect("unquoted 'no'");
        assert_eq!(decoded_no.string_val, "no");

        // And the serializer must emit a form that survives the round trip
        // (i.e. quote the string so a YAML 1.1 reader can't see a bool).
        let msg = Scalar {
            string_val: "no".into(),
            ..Default::default()
        };
        let yaml_out = to_string(&msg).expect("to_string");
        let round: Scalar = from_str(&yaml_out).expect("round trip");
        assert_eq!(round.string_val, "no");
    }

    #[test]
    fn yaml_native_float_specials_accepted() {
        // The protobuf JSON mapping spells float specials as quoted strings,
        // but the YAML carrier also resolves native `.nan` / `.inf` scalars to
        // f64 values, which buffa's float deserialization accepts.
        use buffa_test::json_types::Scalar;
        let decoded: Scalar = from_str("doubleVal: .nan\n").expect(".nan");
        assert!(decoded.double_val.is_nan());
        let decoded: Scalar = from_str("doubleVal: .inf\n").expect(".inf");
        assert_eq!(decoded.double_val, f64::INFINITY);
        let decoded: Scalar = from_str("doubleVal: -.inf\n").expect("-.inf");
        assert_eq!(decoded.double_val, f64::NEG_INFINITY);
    }

    // ── error location ────────────────────────────────────────────────────────

    #[test]
    fn error_exposes_location() {
        use buffa_test::json_types::Scalar;
        // Feed deliberately malformed YAML (invalid indented mapping value).
        let bad_yaml = "int32Val: [\n  - broken";
        let err = from_str::<Scalar>(bad_yaml).expect_err("should fail");
        // The exact line/col may vary with the carrier, but a parse error in
        // the input must produce *a* location with 1-based coordinates.
        let loc = err.location().expect("parse error should carry a location");
        assert!(loc.line >= 1, "line is 1-based: {loc:?}");
        assert!(loc.column >= 1, "column is 1-based: {loc:?}");
    }

    #[test]
    fn malformed_yaml_error_has_no_source() {
        use buffa_test::json_types::Scalar;
        let err = from_str::<Scalar>("int32Val: [\n  - broken").expect_err("should fail");
        // The message is already the carrier's, so the carrier is not repeated
        // as a source.
        assert!(std::error::Error::source(&err).is_none());
    }

    /// An I/O error payload that has a source, [`IoRoot`].
    #[derive(Debug)]
    struct IoFailed(IoRoot);

    #[derive(Debug)]
    struct IoRoot;

    impl std::fmt::Display for IoFailed {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("i/o failed")
        }
    }

    impl std::error::Error for IoFailed {
        fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
            Some(&self.0)
        }
    }

    impl std::fmt::Display for IoRoot {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("disk unplugged")
        }
    }

    impl std::error::Error for IoRoot {}

    /// Fails every read and write with an [`IoFailed`] payload.
    struct FailingIo;

    impl std::io::Read for FailingIo {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other(IoFailed(IoRoot)))
        }
    }

    impl std::io::Write for FailingIo {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other(IoFailed(IoRoot)))
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[track_caller]
    fn assert_forwards_io_source(err: &Error) {
        assert_eq!(err.to_string(), "i/o failed");
        let source = std::error::Error::source(err).expect("the payload's source is forwarded");
        assert!(source.is::<IoRoot>(), "got: {source}");
    }

    #[test]
    fn reader_error_forwards_its_source() {
        use buffa_test::json_types::Scalar;
        let err = from_reader::<_, Scalar>(FailingIo).expect_err("should fail");
        assert_forwards_io_source(&err);
    }

    #[test]
    fn writer_error_forwards_its_source() {
        use buffa_test::json_types::Scalar;
        let msg = Scalar {
            int32_val: 7,
            ..Default::default()
        };
        let err = to_writer(FailingIo, &msg).expect_err("should fail");
        assert_forwards_io_source(&err);
    }

    #[test]
    fn decode_errors_redact_yaml_keys_and_builtin_tag_values() {
        use buffa_test::json_types::{Scalar, WithMap};
        // Built-in YAML tags echo scalar values inside serde_norway before
        // buffa's visitor runs; Display and Debug must not leak them.
        let tag_err = from_str::<Scalar>("boolVal: !!bool sk_live_SECRET_TAG\n")
            .expect_err("invalid !!bool scalar must fail");
        assert!(
            !tag_err.to_string().contains("sk_live_SECRET_TAG"),
            "Display leaked tag value: {tag_err}"
        );
        assert!(
            !format!("{tag_err:?}").contains("sk_live_SECRET_TAG"),
            "Debug leaked tag value: {tag_err:?}"
        );
        assert!(tag_err.location().is_some());

        // serde_norway prepends map keys (`Path::Map { key }`) to nested
        // value errors; neither Display nor Debug may leak untrusted map keys.
        let map_err = from_str::<WithMap>("counts:\n  secret_map_key_99: [not_an_int]\n")
            .expect_err("invalid map value must fail");
        assert!(
            !map_err.to_string().contains("secret_map_key_99"),
            "Display leaked map key: {map_err}"
        );
        assert!(
            !format!("{map_err:?}").contains("secret_map_key_99"),
            "Debug leaked map key: {map_err:?}"
        );
        assert!(map_err.location().is_some());
        assert!(std::error::Error::source(&map_err).is_none());

        // A reader that delivers a map key then fails with an I/O error must
        // preserve `io_error_kind` without leaking the prior YAML key in
        // Display, Debug, or Error::source().
        struct PartialThenIoErr {
            chunk: &'static [u8],
            sent: bool,
        }
        impl std::io::Read for PartialThenIoErr {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                if !self.sent {
                    self.sent = true;
                    let n = self.chunk.len().min(buf.len());
                    buf[..n].copy_from_slice(&self.chunk[..n]);
                    return Ok(n);
                }
                Err(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "transport dropped",
                ))
            }
        }
        let io_err = from_reader::<_, WithMap>(PartialThenIoErr {
            chunk: b"counts:\n  secret_mid_stream_key: ",
            sent: false,
        })
        .expect_err("mid-stream I/O error must fail");
        assert_eq!(io_err.io_error_kind(), Some(std::io::ErrorKind::BrokenPipe));
        assert!(
            !io_err.to_string().contains("secret_mid_stream_key"),
            "Display leaked mid-stream key: {io_err}"
        );
        assert!(
            !format!("{io_err:?}").contains("secret_mid_stream_key"),
            "Debug leaked mid-stream key: {io_err:?}"
        );
        if let Some(src) = std::error::Error::source(&io_err) {
            assert!(
                !src.to_string().contains("secret_mid_stream_key"),
                "source leaked mid-stream key: {src}"
            );
        }
    }
}

#[cfg(test)]
mod cleanup_input_defaults {
    #[test]
    fn empty_documents_apply_caller_defaults_under_cleanup() {
        let ordinary: buffa_test::cleanup_input::Plain = super::from_str("").unwrap();
        let guarded: buffa_test::cleanup_input::Guarded = super::from_str("").unwrap();
        assert_eq!(ordinary.count, 17);
        assert_eq!(guarded.count, ordinary.count);
        assert_eq!(guarded.skipped_default, ordinary.skipped_default);
    }

    #[test]
    fn yaml_enforces_recursion_and_element_memory_limits_with_redaction() {
        use buffa::json::{with_json_parse_options, JsonParseOptions};

        // Deeply nested YAML sequences hit buffa's recursion limit (default 100)
        // rather than overflowing the stack.
        let deep = format!("{}secret_leaf{}", "[".repeat(120), "]".repeat(120));
        let err = super::from_str::<buffa_types::Value>(&deep)
            .expect_err("120-deep YAML Value must exceed recursion limit");
        assert!(!err.to_string().contains("secret_leaf"), "{err}");
        assert!(!format!("{err:?}").contains("secret_leaf"), "{err:?}");

        // Scoped element_memory_limit applies through YAML deserialization too.
        let yaml_list = "- secret_one\n- secret_two\n- secret_three\n- secret_four\n";
        let opts = JsonParseOptions::new()
            .element_memory_limit(core::mem::size_of::<buffa_types::Value>() * 2);
        let err = with_json_parse_options(&opts, || {
            super::from_str::<buffa_types::ListValue>(yaml_list)
        })
        .expect_err("YAML ListValue must exceed configured element_memory_limit");
        assert!(!err.to_string().contains("secret_"), "{err}");
        assert!(!format!("{err:?}").contains("secret_"), "{err:?}");

        // Deeply nested YAML Struct maps also hit buffa's recursion limit
        // (default 100) without leaking keys or values.
        let deep_map = format!("{}\"secret_leaf\"{}", "{k: ".repeat(110), "}".repeat(110));
        let err = super::from_str::<buffa_types::Struct>(&deep_map)
            .expect_err("110-deep YAML Struct must hit recursion limit");
        assert!(!err.to_string().contains("secret_leaf"), "{err}");
        assert!(!format!("{err:?}").contains("secret_leaf"), "{err:?}");

        // 3-level YAML alias bomb (~5 KB expanding to 10M Value nodes if
        // unbounded) must be rejected cleanly under the default 32 MiB shared
        // element-memory budget without wrapping in `with_json_parse_options`.
        let mut bomb = String::from("a: &a [");
        for i in 0..1000 {
            if i > 0 {
                bomb.push(',');
            }
            bomb.push('1');
        }
        bomb.push_str("]\nb: &b [");
        for i in 0..100 {
            if i > 0 {
                bomb.push(',');
            }
            bomb.push_str("*a");
        }
        bomb.push_str("]\nc: [");
        for i in 0..100 {
            if i > 0 {
                bomb.push(',');
            }
            bomb.push_str("*b");
        }
        bomb.push_str("]\n");
        let err = super::from_str::<buffa_types::Struct>(&bomb)
            .expect_err("YAML alias bomb must hit default shared element_memory_limit");
        assert!(!err.to_string().contains("*a"), "{err}");

        // Deeply nested `serde_norway::Value::Tagged` must hit recursion_limit
        // inside `deserialize_tagged` rather than overflowing the stack.
        let mut tagged = serde_norway::Value::String(String::from("secret_tagged"));
        for _ in 0..120 {
            tagged = serde_norway::Value::Tagged(Box::new(serde_norway::value::TaggedValue {
                tag: serde_norway::value::Tag::new("T"),
                value: tagged,
            }));
        }
        let err = <buffa_types::Value as serde::Deserialize>::deserialize(tagged)
            .expect_err("120-deep TaggedValue must hit recursion limit");
        assert!(
            err.to_string().contains("recursion limit"),
            "expected recursion limit error, got: {err}"
        );
    }
}
