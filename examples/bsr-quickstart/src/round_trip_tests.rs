use super::{
    decode_greeting, decode_json, encode_json, Greeting, QuickstartErrorReason, MAX_MESSAGE_BYTES,
};
use buffa::Message;

#[test]
fn published_runtime_preserves_the_greeting_wire_contract() {
    let greeting = Greeting {
        text: "hello".into(),
        ..Default::default()
    };
    let expected = [10_u8, 5, b'h', b'e', b'l', b'l', b'o'];
    assert_eq!(greeting.encode_to_vec(), expected);
    assert_eq!(decode_greeting(&expected), Ok(greeting));
}

#[test]
fn malformed_and_oversized_wire_inputs_have_typed_failures() {
    assert_eq!(
        decode_greeting(&[10, 2, b'a']),
        Err(QuickstartErrorReason::BinaryDecoding)
    );
    assert_eq!(
        decode_greeting(&[18, 1, 255]),
        Err(QuickstartErrorReason::BinaryDecoding)
    );
    let length = MAX_MESSAGE_BYTES
        .checked_add(1)
        .expect("fixed test bound fits usize");
    assert_eq!(
        decode_greeting(&vec![0; length]),
        Err(QuickstartErrorReason::BinaryDecoding)
    );
}

#[test]
fn protobuf_json_round_trips() {
    let greeting = Greeting {
        text: "hello".into(),
        ..Default::default()
    };
    let json = encode_json(&greeting).expect("valid greeting has a JSON representation");
    assert_eq!(decode_json(&json), Ok(greeting));
}

#[test]
fn malformed_and_oversized_json_have_typed_failures() {
    assert_eq!(decode_json("{"), Err(QuickstartErrorReason::JsonDecoding));
    let length = MAX_MESSAGE_BYTES
        .checked_add(1)
        .expect("fixed test bound fits usize");
    assert_eq!(
        decode_json(&" ".repeat(length)),
        Err(QuickstartErrorReason::JsonDecoding)
    );
}

#[test]
fn invalid_well_known_timestamp_cannot_be_exported_to_json() {
    let greeting = Greeting {
        at: buffa_types::google::protobuf::Timestamp {
            seconds: i64::MAX,
            ..Default::default()
        }
        .into(),
        ..Default::default()
    };
    assert_eq!(
        encode_json(&greeting),
        Err(QuickstartErrorReason::JsonEncoding)
    );
}

#[test]
fn complete_example_succeeds() {
    assert_eq!(super::main(), Ok(()));
}
