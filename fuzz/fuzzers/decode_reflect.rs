#![no_main]

use std::sync::{Arc, OnceLock};

use buffa::DecodeOptions;
use buffa_descriptor::generated::descriptor::{
    DescriptorProto, FieldDescriptorProto, FileDescriptorProto, FileDescriptorSet,
};
use buffa_descriptor::reflect::{DynamicMessage, DynamicMessageSeed};
use buffa_descriptor::DescriptorPool;
use libfuzzer_sys::fuzz_target;

fn sample_pool() -> &'static Arc<DescriptorPool> {
    static POOL: OnceLock<Arc<DescriptorPool>> = OnceLock::new();
    POOL.get_or_init(|| {
        use buffa_descriptor::generated::descriptor::field_descriptor_proto::{Label, Type};
        // Minimal self-recursive message + map + scalar fields for reflective fuzzing.
        let mut fds = FileDescriptorSet::default();
        fds.file.push(FileDescriptorProto {
            name: Some("fuzz_reflect.proto".into()),
            package: Some("fuzz".into()),
            syntax: Some("proto3".into()),
            message_type: vec![DescriptorProto {
                name: Some("Node".into()),
                field: vec![
                    FieldDescriptorProto {
                        name: Some("id".into()),
                        number: Some(1),
                        label: Some(Label::LABEL_OPTIONAL),
                        r#type: Some(Type::TYPE_INT64),
                        json_name: Some("id".into()),
                        ..Default::default()
                    },
                    FieldDescriptorProto {
                        name: Some("text".into()),
                        number: Some(2),
                        label: Some(Label::LABEL_OPTIONAL),
                        r#type: Some(Type::TYPE_STRING),
                        json_name: Some("text".into()),
                        ..Default::default()
                    },
                    FieldDescriptorProto {
                        name: Some("raw".into()),
                        number: Some(3),
                        label: Some(Label::LABEL_OPTIONAL),
                        r#type: Some(Type::TYPE_BYTES),
                        json_name: Some("raw".into()),
                        ..Default::default()
                    },
                    FieldDescriptorProto {
                        name: Some("child".into()),
                        number: Some(4),
                        label: Some(Label::LABEL_OPTIONAL),
                        r#type: Some(Type::TYPE_MESSAGE),
                        type_name: Some(".fuzz.Node".into()),
                        json_name: Some("child".into()),
                        ..Default::default()
                    },
                    FieldDescriptorProto {
                        name: Some("children".into()),
                        number: Some(5),
                        label: Some(Label::LABEL_REPEATED),
                        r#type: Some(Type::TYPE_MESSAGE),
                        type_name: Some(".fuzz.Node".into()),
                        json_name: Some("children".into()),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            }],
            ..Default::default()
        });
        Arc::new(DescriptorPool::new(fds).expect("static fuzz pool must be valid"))
    })
}

fuzz_target!(|data: &[u8]| {
    let pool = sample_pool();
    let midx = pool
        .message_index("fuzz.Node")
        .expect("fuzz.Node must exist in static pool");
    let opts = DecodeOptions::new()
        .with_max_message_size(64 * 1024)
        .with_element_memory_limit(1024 * 1024);

    // 1. DynamicMessage binary decode + re-encode + JSON export.
    if let Ok(msg) = DynamicMessage::decode_with_options(Arc::clone(pool), midx, data, &opts) {
        if let Ok(wire) = msg.try_encode_to_vec() {
            let _ = DynamicMessage::decode_with_options(Arc::clone(pool), midx, &wire, &opts);
        }
        let _ = msg.to_json();
    }

    // 2. DynamicMessage JSON parse + re-serialize + binary encode.
    if let Ok(text) = core::str::from_utf8(data) {
        let seed = DynamicMessageSeed::new(Arc::clone(pool), midx)
            .with_element_memory_limit(1024 * 1024);
        if let Ok(msg) = seed.parse_json(text) {
            let _ = msg.to_json();
            let _ = msg.try_encode_to_vec();
        }
    }

    // 3. Untrusted FileDescriptorSet loading.
    let _ = DescriptorPool::decode(data);
});
