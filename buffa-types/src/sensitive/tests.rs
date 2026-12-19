// Modified by ReallyMe Technologies Limited.
use super::*;
#[cfg(feature = "json")]
use alloc::string::ToString;
use buffa::{DecodeOptions, LazyMessageView, Message, MessageView};
use zeroize::Zeroize;

#[test]
fn temporal_wire_is_compatible_and_storage_can_be_erased() {
    let mut value = Timestamp {
        seconds: 1_700_000_123,
        nanos: 123_000_000,
    };
    let native = crate::google::protobuf::Timestamp {
        seconds: value.seconds,
        nanos: value.nanos,
        ..Default::default()
    };
    assert_eq!(value.encode_to_vec(), native.encode_to_vec());
    assert_eq!(
        Timestamp::decode_from_slice(&native.encode_to_vec()).unwrap(),
        value
    );
    value.zeroize();
    assert_eq!(value, Timestamp::default());
    assert!(DecodeOptions::new()
        .reject_unknown_fields()
        .decode_from_slice::<Timestamp>(&[0xa0, 6, 1])
        .is_err());
}

#[cfg(feature = "json")]
#[test]
fn guarded_dynamic_trees_preserve_json_and_wire_values() {
    let source = r#"{"private":[1.25,null,true,"private-string",{"nested":2.5}]}"#;
    let value: Value = serde_json::from_str(source).unwrap();
    let native = crate::google::protobuf::Value::decode_from_slice(&value.encode_to_vec()).unwrap();
    assert_eq!(
        serde_json::to_value(&native).unwrap(),
        serde_json::from_str::<serde_json::Value>(source).unwrap()
    );
    let wire = value.encode_to_bytes();
    assert_eq!(Value::decode_from_slice(&wire).unwrap(), value);
    let view = ValueView::decode_view(&wire).unwrap();
    let lazy = ValueLazyView::decode_lazy(&wire).unwrap();
    let owned = buffa::OwnedView::<ValueView<'static>>::decode(wire.clone()).unwrap();
    for json in [
        serde_json::to_string(&value).unwrap(),
        serde_json::to_string(&view).unwrap(),
        serde_json::to_string(&lazy).unwrap(),
        serde_json::to_string(&owned).unwrap(),
    ] {
        assert_eq!(serde_json::from_str::<Value>(&json).unwrap(), value);
    }
    for debug in [
        alloc::format!("{value:?}"),
        alloc::format!("{view:?}"),
        alloc::format!("{lazy:?}"),
        alloc::format!("{owned:?}"),
    ] {
        assert!(!debug.contains("private-string"));
        assert!(!debug.contains("1.25"));
    }
    let mut copy = value.clone();
    copy.clear();
    assert_eq!(copy, Value::default());
}

#[cfg(feature = "json")]
#[test]
fn unset_dynamic_values_fail_export_in_every_view_family() {
    let missing = Value::default();
    assert!(serde_json::to_string(&missing).is_err());
    assert!(serde_json::to_string(&crate::google::protobuf::Value::default()).is_err());
    assert!(serde_json::to_string(&ValueView::decode_view(&[]).unwrap()).is_err());
    assert!(serde_json::to_string(&ValueLazyView::decode_lazy(&[]).unwrap()).is_err());
    assert!(serde_json::to_string(
        &buffa::OwnedView::<ValueView<'static>>::decode(buffa::bytes::Bytes::new()).unwrap()
    )
    .is_err());
    assert_eq!(serde_json::to_string(&Value::null()).unwrap(), "null");
    let mut object = Struct::default();
    object.insert("field", Value::default());
    assert!(serde_json::to_string(&object).is_err());
    let mut list = ListValue::default();
    list.push(Value::default());
    assert!(serde_json::to_string(&list).is_err());
}

#[cfg(feature = "json")]
#[test]
fn null_value_collection_elements_are_retained_as_numeric_zero() {
    type Null = buffa::EnumValue<crate::google::protobuf::NullValue>;
    let values: buffa::sensitive::List<Null> = buffa::json_helpers::enum_list::open::deserialize(
        &mut serde_json::Deserializer::from_str("[null,null]"),
    )
    .unwrap();
    assert_eq!(values.len(), 2);
    assert!(values.iter().all(|value| value.to_i32() == 0));
    let ordinary: Vec<Null> = buffa::json_helpers::repeated_enum::deserialize(
        &mut serde_json::Deserializer::from_str("[null,0,99]"),
    )
    .unwrap();
    assert_eq!(
        serde_json::to_value(buffa::json_helpers::EnumSeqJson(&ordinary)).unwrap(),
        serde_json::json!([null, null, 99])
    );
    let closed: Vec<crate::google::protobuf::NullValue> =
        buffa::json_helpers::repeated_closed_enum::deserialize(
            &mut serde_json::Deserializer::from_str("[null,0]"),
        )
        .unwrap();
    let encoded = serde_json::to_value(buffa::json_helpers::ClosedEnumSeqJson(&closed)).unwrap();
    assert_eq!(encoded, serde_json::json!([null, null]));
    let scalar: Null = 0.into();
    assert_eq!(
        serde_json::to_value(scalar).unwrap(),
        serde_json::json!("NULL_VALUE")
    );
    let streamed: Vec<crate::google::protobuf::NullValue> =
        buffa::json_helpers::enum_list::closed::deserialize(
            &mut serde_json::Deserializer::from_str("[null,0]"),
        )
        .unwrap();
    assert_eq!(streamed, closed);
    let values: buffa::sensitive::Map<i32, Null> =
        buffa::json_helpers::guarded_enum::map_open::deserialize(
            &mut serde_json::Deserializer::from_str(r#"{"01":null}"#),
        )
        .unwrap();
    assert_eq!(values.get(&1).unwrap().to_i32(), 0);
}

#[cfg(feature = "json")]
#[test]
fn temporal_json_is_canonical_and_rejects_invalid_values() {
    for source in [
        r#""1970-01-01T00:00:00Z""#,
        r#""2026-01-02T03:04:05.123456789Z""#,
        r#""0001-01-01T00:00:00Z""#,
        r#""9999-12-31T23:59:59.999999999Z""#,
    ] {
        let value: Timestamp = serde_json::from_str(source).unwrap();
        assert_eq!(serde_json::to_string(&value).unwrap(), source);
    }
    for source in [r#""0s""#, r#""-0.001s""#, r#""315576000000.999999999s""#] {
        let value: Duration = serde_json::from_str(source).unwrap();
        assert_eq!(serde_json::to_string(&value).unwrap(), source);
    }
    for source in [
        r#""private-invalid-timestamp""#,
        r#""2026-99-99T00:00:00Z""#,
    ] {
        let error = serde_json::from_str::<Timestamp>(source)
            .unwrap_err()
            .to_string();
        assert!(!error.contains("private-invalid"));
    }
    assert!(serde_json::to_string(&Timestamp {
        seconds: i64::MAX,
        nanos: 0
    })
    .is_err());
    assert!(serde_json::to_string(&Duration {
        seconds: 1,
        nanos: -1
    })
    .is_err());
    assert!(serde_json::to_string(&Value::number(f64::NAN)).is_err());
    assert!(serde_json::from_str::<Value>(r#"[1.25,2.5,"unterminated]"#).is_err());
    let nested = alloc::format!("{}0{}", "[".repeat(160), "]".repeat(160));
    assert!(serde_json::from_str::<Value>(&nested).is_err());
}

#[cfg(feature = "json")]
#[test]
fn guarded_json_rejections_never_echo_the_rejected_token() {
    use alloc::string::String;
    use serde::de::value::{
        BytesDeserializer, Error, I128Deserializer, StringDeserializer, U128Deserializer,
    };
    const MARKERS: [&str; 6] = [
        "123456789",
        "1.5e",
        "true",
        "private-token",
        "340282366920938463463374607431768211455",
        "170141183460469231731687303715884105728",
    ];
    fn check(label: &str, error: Option<String>) {
        let error = error.unwrap_or_else(|| panic!("{label} was accepted"));
        for marker in MARKERS {
            assert!(!error.contains(marker), "{label} echoed {marker}: {error}");
        }
    }
    // Every probe a guarded entry point does not accept must be rejected
    // without its value; `accepted` names the JSON probes it takes.
    macro_rules! assert_rejections_redacted {
        ($ty:ty, $accepted:expr) => {{
            let accepted: &[&str] = &$accepted;
            for source in [
                "123456789",
                "-1.5e300",
                "true",
                r#""private-token""#,
                "[]",
                "{}",
            ] {
                if !accepted.contains(&source) {
                    let error = serde_json::from_str::<$ty>(source).err();
                    check(source, error.map(|error| error.to_string()));
                }
            }
            if !accepted.contains(&r#""private-token""#) {
                let input = StringDeserializer::<Error>::new(String::from("private-token"));
                let error = <$ty as serde::Deserialize>::deserialize(input).err();
                check("owned string", error.map(|error| error.to_string()));
            }
            let input = BytesDeserializer::<Error>::new(b"private-token");
            let error = <$ty as serde::Deserialize>::deserialize(input).err();
            check("bytes", error.map(|error| error.to_string()));
            let input = U128Deserializer::<Error>::new(u128::MAX);
            let error = <$ty as serde::Deserialize>::deserialize(input).err();
            check("u128", error.map(|error| error.to_string()));
            let input = I128Deserializer::<Error>::new(i128::MIN);
            let error = <$ty as serde::Deserialize>::deserialize(input).err();
            check("i128", error.map(|error| error.to_string()));
        }};
    }
    assert_rejections_redacted!(SecretString, [r#""private-token""#]);
    assert_rejections_redacted!(Timestamp, []);
    assert_rejections_redacted!(Duration, []);
    assert_rejections_redacted!(Struct, ["{}"]);
    assert_rejections_redacted!(ListValue, ["[]"]);
    assert_rejections_redacted!(
        Value,
        [
            "123456789",
            "-1.5e300",
            "true",
            r#""private-token""#,
            "[]",
            "{}"
        ]
    );

    // Accepted inputs are unchanged, including owned strings.
    let text: SecretString = serde_json::from_str(r#""kept""#).unwrap();
    assert_eq!(&*text, "kept");
    let owned = StringDeserializer::<Error>::new(String::from("owned"));
    assert_eq!(
        &*<SecretString as serde::Deserialize>::deserialize(owned).unwrap(),
        "owned"
    );
    let time: Timestamp = serde_json::from_str(r#""1970-01-01T00:00:01Z""#).unwrap();
    assert_eq!(time.seconds, 1);
}

#[test]
fn list_value_try_reserve_forwards_to_guarded_list() {
    let mut list = ListValue::default();
    assert_eq!(list.values.capacity(), 0);
    list.try_reserve_exact(2).unwrap();
    let cap = list.values.capacity();
    assert!(cap >= 2);
    list.push(1.0);
    list.push("secret");
    assert_eq!(list.values.len(), 2);

    list.try_reserve(4).unwrap();
    assert!(list.values.capacity() >= 6);
    assert!(list.try_reserve(usize::MAX).is_err());
    assert!(list.try_reserve_exact(usize::MAX).is_err());
    assert_eq!(list.values.len(), 2);
}

#[test]
fn value_zeroize_clears_kind_discriminant_to_none() {
    use buffa::sensitive::Zeroize;
    let mut text = Value::from("secret");
    assert!(text.kind.is_some());
    text.zeroize();
    assert!(text.kind.is_none());

    let mut nested = Struct::default();
    nested.insert("k", "v");
    let mut boxed = Value::from(nested);
    boxed.zeroize();
    assert!(boxed.kind.is_none());
}

#[cfg(feature = "json")]
#[test]
fn guarded_wkts_support_yaml_empty_documents_and_tagged_values() {
    use serde::Deserialize;

    struct EmptyDocument;
    impl<'de> serde::Deserializer<'de> for EmptyDocument {
        type Error = serde::de::value::Error;
        fn deserialize_any<V: serde::de::Visitor<'de>>(
            self,
            visitor: V,
        ) -> Result<V::Value, Self::Error> {
            visitor.visit_none()
        }
        serde::forward_to_deserialize_any! {
            bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
            bytes byte_buf option unit unit_struct newtype_struct seq tuple
            tuple_struct map struct enum identifier ignored_any
        }
    }

    assert_eq!(
        Struct::deserialize(EmptyDocument).unwrap(),
        Struct::default()
    );
    assert_eq!(
        ListValue::deserialize(EmptyDocument).unwrap(),
        ListValue::default()
    );
    assert_eq!(Value::deserialize(EmptyDocument).unwrap(), Value::null());

    struct Tagged<D>(D);
    struct Access<D>(D);
    impl<'de, D: serde::Deserializer<'de>> serde::Deserializer<'de> for Tagged<D> {
        type Error = D::Error;
        fn deserialize_any<V: serde::de::Visitor<'de>>(
            self,
            visitor: V,
        ) -> Result<V::Value, Self::Error> {
            visitor.visit_enum(Access(self.0))
        }
        serde::forward_to_deserialize_any! {
            bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
            bytes byte_buf option unit unit_struct newtype_struct seq tuple
            tuple_struct map struct enum identifier ignored_any
        }
    }
    impl<'de, D: serde::Deserializer<'de>> serde::de::EnumAccess<'de> for Access<D> {
        type Error = D::Error;
        type Variant = Self;
        fn variant_seed<V: serde::de::DeserializeSeed<'de>>(
            self,
            seed: V,
        ) -> Result<(V::Value, Self::Variant), Self::Error> {
            let tag =
                seed.deserialize(serde::de::value::StrDeserializer::<D::Error>::new("tag"))?;
            Ok((tag, self))
        }
    }
    impl<'de, D: serde::Deserializer<'de>> serde::de::VariantAccess<'de> for Access<D> {
        type Error = D::Error;
        fn unit_variant(self) -> Result<(), Self::Error> {
            Err(serde::de::Error::custom("unexpected unit variant"))
        }
        fn newtype_variant_seed<T: serde::de::DeserializeSeed<'de>>(
            self,
            seed: T,
        ) -> Result<T::Value, Self::Error> {
            seed.deserialize(self.0)
        }
        fn tuple_variant<V: serde::de::Visitor<'de>>(
            self,
            _: usize,
            _: V,
        ) -> Result<V::Value, Self::Error> {
            Err(serde::de::Error::custom("unexpected tuple variant"))
        }
        fn struct_variant<V: serde::de::Visitor<'de>>(
            self,
            _: &'static [&'static str],
            _: V,
        ) -> Result<V::Value, Self::Error> {
            Err(serde::de::Error::custom("unexpected struct variant"))
        }
    }

    use serde::de::value::{Error, StrDeserializer};
    let secret = SecretString::deserialize(Tagged(StrDeserializer::<Error>::new("hi"))).unwrap();
    assert_eq!(&*secret, "hi");
    let ts = Timestamp::deserialize(Tagged(StrDeserializer::<Error>::new(
        "1970-01-01T00:00:02Z",
    )))
    .unwrap();
    assert_eq!(ts.seconds, 2);
    let dur = Duration::deserialize(Tagged(StrDeserializer::<Error>::new("1.5s"))).unwrap();
    assert_eq!((dur.seconds, dur.nanos), (1, 500_000_000));
    let val = Value::deserialize(Tagged(StrDeserializer::<Error>::new("tagged"))).unwrap();
    assert_eq!(val, Value::from("tagged"));
}
