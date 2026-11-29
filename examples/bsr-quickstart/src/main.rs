//! Published ReallyMe Buffa types generated with local Buf plugins.
//!
//! Run `./generate.sh` after editing the schema, then `cargo run`.

mod gen;

use buffa::{DecodeOptions, Message, MessageView};
use gen::example::v1::{
    greeting::{Recipient, RecipientView},
    Greeting, GreetingView, Mood,
};

const MAX_MESSAGE_BYTES: usize = 4096;
const RECURSION_LIMIT: u32 = 16;
const SAMPLE_UNIX_SECONDS: i64 = 1_700_000_000;

#[derive(Debug, Eq, PartialEq, thiserror::Error)]
enum QuickstartErrorReason {
    #[error("binary greeting is invalid or exceeds its limits")]
    BinaryDecoding,
    #[error("borrowed greeting is invalid")]
    ViewDecoding,
    #[error("greeting cannot be represented as protobuf JSON")]
    JsonEncoding,
    #[error("protobuf JSON greeting is invalid or exceeds its limits")]
    JsonDecoding,
    #[error("round-trip values differ")]
    RoundTripMismatch,
}

fn decode_greeting(input: &[u8]) -> Result<Greeting, QuickstartErrorReason> {
    DecodeOptions::new()
        .with_max_message_size(MAX_MESSAGE_BYTES)
        .with_recursion_limit(RECURSION_LIMIT)
        .decode_from_slice(input)
        .map_err(|_| QuickstartErrorReason::BinaryDecoding)
}

fn encode_json(greeting: &Greeting) -> Result<String, QuickstartErrorReason> {
    serde_json::to_string_pretty(greeting).map_err(|_| QuickstartErrorReason::JsonEncoding)
}

fn decode_json(input: &str) -> Result<Greeting, QuickstartErrorReason> {
    if input.len() > MAX_MESSAGE_BYTES {
        return Err(QuickstartErrorReason::JsonDecoding);
    }
    serde_json::from_str(input).map_err(|_| QuickstartErrorReason::JsonDecoding)
}

fn main() -> Result<(), QuickstartErrorReason> {
    let greeting = Greeting {
        text: "Hello from buffa!".into(),
        at: buffa_types::google::protobuf::Timestamp {
            seconds: SAMPLE_UNIX_SECONDS,
            nanos: 0,
            ..Default::default()
        }
        .into(),
        mood: Mood::MOOD_FRIENDLY.into(),
        recipient: Some(Recipient::Name("Buf".into())),
        tags: vec!["example".into(), "local".into()],
        ..Default::default()
    };

    let wire = greeting.encode_to_vec();
    let decoded = decode_greeting(&wire)?;
    if decoded != greeting {
        return Err(QuickstartErrorReason::RoundTripMismatch);
    }
    println!("encoded {} bytes", wire.len());

    // The owned decoder validates the complete tree before its bytes are viewed.
    let view = GreetingView::decode_view(&wire).map_err(|_| QuickstartErrorReason::ViewDecoding)?;
    println!("view text = {:?}", view.text);
    println!("view tags = {:?}", view.tags.iter().collect::<Vec<_>>());
    match view.recipient {
        Some(RecipientView::Name(name)) => println!("view recipient = name {name:?}"),
        Some(RecipientView::Everyone(true)) => println!("view recipient = everyone"),
        _ => println!("view recipient = unset"),
    }

    let json = encode_json(&greeting)?;
    let from_json = decode_json(&json)?;
    if from_json != greeting {
        return Err(QuickstartErrorReason::RoundTripMismatch);
    }
    println!("{json}");
    Ok(())
}

#[cfg(test)]
#[path = "round_trip_tests.rs"]
mod round_trip_tests;
