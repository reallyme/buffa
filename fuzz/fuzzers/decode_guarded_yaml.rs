#![no_main]

use buffa::sensitive::{GuardedOwnedView, Zeroize};
use buffa::{DecodeOptions, Message};
use buffa_types::sensitive;
use libfuzzer_sys::fuzz_target;

fn fuzz_wire<M, V>(data: &[u8], opts: &DecodeOptions)
where
    M: Message + Default + Zeroize,
    V: buffa::view::ViewLifetimeParametric<Owned = M>,
{
    if let Ok(mut msg) = opts.decode_from_slice::<M>(data) {
        if let Ok(encoded) = msg.try_encode_to_vec() {
            let _ = opts.decode_from_slice::<M>(&encoded);
        }
        let _ = GuardedOwnedView::<V>::from_owned(&msg, opts);
        msg.zeroize();
    }
    if let Ok(view) = GuardedOwnedView::<V>::decode(data, opts) {
        let _ = view.to_owned_message();
    }
}

fuzz_target!(|data: &[u8]| {
    let opts = DecodeOptions::new()
        .with_max_message_size(64 * 1024)
        .with_element_memory_limit(1024 * 1024);

    // Wire + GuardedOwnedView roundtrips on guarded WKTs.
    fuzz_wire::<sensitive::Timestamp, sensitive::TimestampView<'static>>(data, &opts);
    fuzz_wire::<sensitive::Duration, sensitive::DurationView<'static>>(data, &opts);
    fuzz_wire::<sensitive::Value, sensitive::ValueView<'static>>(data, &opts);
    fuzz_wire::<sensitive::Struct, sensitive::StructView<'static>>(data, &opts);
    fuzz_wire::<sensitive::ListValue, sensitive::ListValueView<'static>>(data, &opts);

    // JSON + YAML deserialization on guarded WKTs.
    if let Ok(text) = core::str::from_utf8(data) {
        if let Ok(v) = serde_json::from_str::<sensitive::Value>(text) {
            let _ = serde_json::to_string(&v);
        }
        if let Ok(s) = serde_json::from_str::<sensitive::Struct>(text) {
            let _ = serde_json::to_string(&s);
        }
        if let Ok(l) = serde_json::from_str::<sensitive::ListValue>(text) {
            let _ = serde_json::to_string(&l);
        }
        let _ = serde_json::from_str::<sensitive::Timestamp>(text);
        let _ = serde_json::from_str::<sensitive::Duration>(text);

        if let Ok(v) = buffa_yaml::from_str::<sensitive::Value>(text) {
            let _ = buffa_yaml::to_string(&v);
        }
        if let Ok(s) = buffa_yaml::from_str::<sensitive::Struct>(text) {
            let _ = buffa_yaml::to_string(&s);
        }
        let _ = buffa_yaml::from_str::<sensitive::Timestamp>(text);
        let _ = buffa_yaml::from_str::<sensitive::Duration>(text);
    }
});
