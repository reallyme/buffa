#![no_main]

use buffa::bytes::Bytes;
use buffa::text::TextFormat;
use buffa::view::{MessageView, OwnedView, ViewLifetimeParametric};
use buffa::DecodeOptions;
use buffa_types::google::protobuf::{
    Any, AnyView, Api, ApiView, Duration, DurationView, FieldMask, FieldMaskView, Struct,
    StructView, Timestamp, TimestampView, Type, TypeView, Value, ValueView,
};
use libfuzzer_sys::fuzz_target;

fn fuzz_view<'a, V>(data: &'a [u8], opts: &DecodeOptions)
where
    V: MessageView<'a> + Default,
{
    if let Ok(view) = opts.decode_view::<V>(data) {
        let _ = view.to_owned_message();
    }
}

fn fuzz_owned_view<V>(bytes: Bytes, opts: &DecodeOptions)
where
    V: ViewLifetimeParametric,
{
    if let Ok(owned) = OwnedView::<V>::decode_with_options(bytes, opts) {
        let msg = owned.to_owned_message();
        let _ = OwnedView::<V>::try_from_owned(&msg, opts);
    }
}

fn fuzz_text<M: TextFormat + Default>(text: &str) {
    if let Ok(msg) = buffa::text::decode_from_str::<M>(text) {
        let _ = buffa::text::encode_to_string(&msg);
    }
}

fuzz_target!(|data: &[u8]| {
    let opts = DecodeOptions::new()
        .with_max_message_size(64 * 1024)
        .with_element_memory_limit(1024 * 1024);

    // Borrowed views and OwnedView roundtrips.
    fuzz_view::<TimestampView<'_>>(data, &opts);
    fuzz_view::<DurationView<'_>>(data, &opts);
    fuzz_view::<AnyView<'_>>(data, &opts);
    fuzz_view::<StructView<'_>>(data, &opts);
    fuzz_view::<ValueView<'_>>(data, &opts);
    fuzz_view::<FieldMaskView<'_>>(data, &opts);
    fuzz_view::<TypeView<'_>>(data, &opts);
    fuzz_view::<ApiView<'_>>(data, &opts);

    let bytes = Bytes::copy_from_slice(data);
    fuzz_owned_view::<StructView<'static>>(bytes.clone(), &opts);
    fuzz_owned_view::<ValueView<'static>>(bytes.clone(), &opts);
    fuzz_owned_view::<TypeView<'static>>(bytes.clone(), &opts);
    fuzz_owned_view::<ApiView<'static>>(bytes, &opts);

    // Textproto decode + encode on WKT and descriptor-rich messages.
    if let Ok(text) = core::str::from_utf8(data) {
        fuzz_text::<Timestamp>(text);
        fuzz_text::<Duration>(text);
        fuzz_text::<Any>(text);
        fuzz_text::<Struct>(text);
        fuzz_text::<Value>(text);
        fuzz_text::<FieldMask>(text);
        fuzz_text::<Type>(text);
        fuzz_text::<Api>(text);
    }
});
