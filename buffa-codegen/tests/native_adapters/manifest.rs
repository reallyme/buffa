//! Bound manifest input before validating native metadata.

use buffa_codegen::adapters::{
    AdapterConfig, ErrorReason, Payload, PayloadType, MAX_MANIFEST_BYTES,
};

#[test]
fn malformed_and_oversized_manifests_have_fixed_errors() {
    for bytes in [
        b"{}".as_slice(),
        b"{\"version\":1,\"version\":1}".as_slice(),
        b"{\"version\":1,\"unknown\":true}".as_slice(),
        b"{\"version\":1,\"selectors\":null}".as_slice(),
    ] {
        assert_eq!(
            AdapterConfig::from_json(bytes).unwrap_err().reason,
            ErrorReason::InvalidManifest
        );
    }
    // Members-free variants still reject extra members, as the protobuf
    // option front end does.
    let borrowed = |unit: &str, bytes: &str| {
        format!(
            r#"{{"version":1,"borrowed":[{{"file":"b.rs","name":"B",
            "source":{{"kind":"Enum","source":".p.E"}},"variants":[
            {{"name":"U","cases":["A"],"payload":{unit}}},
            {{"name":"T","cases":["B"],"payload":{{"kind":"Tuple","field":{{"name":"d",
            "source":{{"message":".p.M","path":["d"]}},"representation":{bytes}}}}}}}]}}]}}"#
        )
    };
    let unit = r#"{"kind":"Unit"}"#;
    let bytes = r#"{"kind":"Bytes"}"#;
    let field = format!(
        r#"{{"name":"d","source":{{"message":".p.M","path":["d"]}},"representation":{bytes}}}"#
    );
    for json in [
        borrowed(r#"{"kind":"Unit","x":1}"#, bytes),
        borrowed(&format!(r#"{{"kind":"Unit","fields":[{field}]}}"#), bytes),
        borrowed(r#"{"kind":"Unit","port":"p"}"#, bytes),
        borrowed(
            unit,
            r#"{"kind":"Bytes","source":".p.E","rust_type":"crate::E"}"#,
        ),
        borrowed(unit, r#"{"kind":"Bytes","x":1}"#),
        borrowed(r#"{"kind":"Unit","kind":"Unit"}"#, bytes),
        borrowed(unit, r#"{"kind":"Bytes","kind":"Bytes"}"#),
    ] {
        assert_eq!(
            AdapterConfig::from_json(json.as_bytes())
                .unwrap_err()
                .reason,
            ErrorReason::InvalidManifest,
            "{json}"
        );
    }
    let config = AdapterConfig::from_json(borrowed(unit, bytes).as_bytes()).unwrap();
    let variants = &config.borrowed[0].variants;
    assert!(matches!(variants[0].payload, Payload::Unit));
    assert!(matches!(
        &variants[1].payload,
        Payload::Tuple { field } if matches!(field.representation, PayloadType::Bytes)
    ));
    assert_eq!(
        AdapterConfig::from_json(b"{\"version\":2}")
            .unwrap_err()
            .reason,
        ErrorReason::UnsupportedVersion
    );
    let nested = format!(
        "{{\"version\":1,\"borrowed\":{}0{}}}",
        "[".repeat(256),
        "]".repeat(256)
    );
    assert_eq!(
        AdapterConfig::from_json(nested.as_bytes())
            .unwrap_err()
            .reason,
        ErrorReason::InvalidManifest
    );
    assert_eq!(
        AdapterConfig::from_json(&vec![b' '; MAX_MANIFEST_BYTES + 1])
            .unwrap_err()
            .reason,
        ErrorReason::ManifestTooLarge
    );
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), vec![b' '; MAX_MANIFEST_BYTES + 1]).unwrap();
    assert_eq!(
        AdapterConfig::read_json(file.path()).unwrap_err().reason,
        ErrorReason::ManifestTooLarge
    );
    assert_eq!(
        AdapterConfig::read_json(file.path().join("absent"))
            .unwrap_err()
            .reason,
        ErrorReason::ManifestIo
    );
}
