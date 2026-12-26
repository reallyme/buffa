# ReallyMe Buffa changelog

This is the release history of the fork maintained by ReallyMe Technologies Limited.
Upstream release history remains in [CHANGELOG.md](CHANGELOG.md).

Versioning is independent of upstream. Compatible updates increment the patch version; breaking changes increment the minor version while the major version is zero.

Release 0.1.3 is an explicit exception to patch compatibility: it raises the MSRV to Rust 1.100, changes external integration lines, and removes ordinary owned-view wrappers for messages that opt into cleanup. Its Breaking changes section records the required migration.

Releases 0.1.6 and 0.1.7 also include compatibility exceptions. Review their migration notes before updating generated code.

## [0.1.7] - 2026-12-25

This release integrates upstream Buffa 0.10.0 at `bf467e179bb722669e35b3a8d207e0d32c7f16e0` through ReallyMe commit `42873a9ea409c9b0366a80e47280f685521419fa`. Update the runtime and generators together and regenerate all bindings. Rust 1.100 remains the minimum supported version.

### Compatibility and migration

This patch includes changes to decoding behavior. Review these before upgrading applications that validate untrusted messages.

- A known field with an unexpected wire type now follows unknown-field handling. Its previous or default value remains, and the input can be discarded if preservation is disabled. To reject mismatches in generated messages and views, set `buffa_build::Config::new().reject_wire_type_mismatch(true)` or pass `reject_wire_type_mismatch=true` to the plugin. This selects the unrolled codec. The setting does not cover extensions, well-known types or `DynamicMessage`.
- Generated JSON parsing and text format limit nested `Any` and extension expansions to ten levels. JSON output also charges nested messages decoded from stored payloads. Without `std`, JSON output shares a limit of 100 across threads. Deep output can still exhaust a small stack.
- Text output for an editions `DELIMITED` field whose type is declared outside the enclosing message now uses the field name. The default parser rejects the old type name. Generate with `.text_accept_delimited_type_names(true)` or `text_accept_delimited_type_names=true` to read legacy text while writing the new spelling.
- JSON arrays and maps of open enums reject null elements. Deprecated oneof members can trigger new compiler warnings. Consumers that deny warnings can use `.deprecated_markers(false)` while migrating.
- Serde input for ordinary messages again accepts complete positional structs from binary formats such as Postcard. Skipped defaults, oneofs, extensions and cleanup-enabled messages have no general positional round-trip guarantee. Human-readable oneof input checks the value kind and may be incompatible with carriers that accept only typed map requests.

### Security and reliability

- Clear partially populated guarded destinations after failed in-place JSON deserialization. Keep eager validation for cleanup-enabled oneof fields in lazy views and reject duplicate JSON fields, including a repeated key with a null value.
- Account for boxed message allocations and text extension records. Reject group extension payloads that exceed decoding limits through the fallible setter.
- Check `DynamicMessage::has_undecoded_fields()` before trusting a reflected snapshot. Fields that could not be decoded can remain in unknown storage.
- Build release artifacts from committed files without checkout attribute transformations. The manual publication and attestation checks remain in place.

[0.1.7]: https://github.com/reallyme/buffa/releases/tag/reallyme-v0.1.7

## [0.1.6] - 2026-12-21

### Added

- Add bounded two-pass guarded JSON encoding helpers (`buffa::json::{encode_guarded_json, encode_guarded_json_array, encode_guarded_json_object, GuardedJsonMessage, JsonEncodeError, Zeroizing}` under `json` + `std` + `zeroize`) that serialize messages, views, slices, and `Borrow<str>`-keyed `BTreeMap`s into exact-capacity wiping buffers without reallocating plaintext.

### Changed

- Update the `bsr-quickstart` example and CI consumer check to use the published ReallyMe Buffa 0.1.5 runtimes and local generators.

- Native adapter manifest records and `TryFrom` conversions are now projected directly from `buffa/ext/options.proto` descriptors and require named JSON objects with PascalCase string `"kind"` discriminators at every level; `Struct` payloads require at least one field (empty `fields` in JSON fails at parse time with `ErrorReason::InvalidManifest`). Adapter validation is also tightened: `ClosedSelector.legacy` wire enum sources must be in the requested file set (`ErrorReason::GenerationScope`), Rust paths reject `Self::...` and misplaced `self`/`super`/`crate` segments (`ErrorReason::InvalidRustPath`), and in-memory descriptors with invalid package/message/enum names, duplicate or invalid field numbers, invalid oneof indices or labels, or mutually exclusive nested oneof payload fields are rejected.

### Fixed

- Replace panicking slice indexing (`&buf.chunk()[..len]`, `&[][..]`, `&self.<bytes>[..]`, `&#literal[..]`, and `&buf.chunk()[..entry_len]`) in generated binary/view/reflection code and `buffa::map_codec` with single-lookup checked `.get(..len)` and `.as_slice()` / `AsRef::<[u8]>::as_ref`, eliminating redundant `Buf::chunk()` calls and `clippy::indexing_slicing` findings in downstream generated code.

- Initialize `no_std` global JSON parse options atomically via `OnceBox::get_or_init` in `buffa::json::set_global_json_parse_options` (avoiding concurrent initialization races and spurious allocations on idempotent re-initialization), and fix broken intra-doc links in single-feature rustdoc builds (`json` without `text`, `text` without `json`, and `no_std`).

[0.1.6]: https://github.com/reallyme/buffa/releases/tag/reallyme-v0.1.6

## [0.1.5] - 2026-12-19

### Changed

- Update the `bsr-quickstart` example and CI consumer check to use the published ReallyMe Buffa 0.1.4 runtimes and local generators.

### Security

- Enforce `element_memory_limit`, `recursion_limit`, and `max_message_size` on generated-message JSON and YAML decoding (upstream #330 / PR #876), with full adversarial hardening: add `element_memory_limit` (default `DEFAULT_ELEMENT_MEMORY_LIMIT`, 32 MiB), `recursion_limit` (default `RECURSION_LIMIT`, 100), and public `buffa::json::{is_element_memory_limit_error, is_recursion_limit_error}` classifiers; add `DecodeOptions::decode_json_from_slice` and `DecodeOptions::decode_json_from_str` (on `std` with `json`); route built-in repeated/map JSON deserialization through budgeted `repeated_null_as_default` and `map_null_as_default` (keeping custom serde envelopes on `null_as_default` / `null_as_default_nested` and preserving non-self-describing binary serde formats and YAML tagged values); install a shared element-memory scope across `buffa-yaml` entry points to block YAML alias bombs; bound recursion across tagged values, buffered objects/sequences, `IgnoredValue`/`IgnoredObjectKey`, container helpers, extensions, and `Any` unpacking; charge `MapStorage::ENTRY_FOOTPRINT` (including `sensitive::Map` per-entry heap `Box` overhead) and `size_of::<T>().max(1)` for ZST elements; reject `$serde_json::private::Number` sentinel map keys under `serde_json/arbitrary_precision`; volatile-wipe `serde_json::Value` slots and guard temporary JSON/extension/`Any`/`Struct`/`ListValue` buffers with RAII zeroize guards under `zeroize`; and add `ProtoList::erase_element` so rejected in-flight elements are zeroized on budget errors.

[0.1.5]: https://github.com/reallyme/buffa/releases/tag/reallyme-v0.1.5

## [0.1.4] - 2026-12-19

### Breaking changes

- Security-driven compatibility changes in 0.1.4 (exception to patch compatibility, documented alongside each fix below): `buffa::sensitive::MapView` no longer implements `Deref<Target = buffa::view::MapView>` (use its safe inherent read-only methods); guarded messages are omitted from `Any` type-registry registration (so all-guarded packages such as `buffa_types::sensitive` no longer emit `register_types`, and proto2 extensions of guarded or `extern_path`-mapped `buffa_types::sensitive::*` messages are rejected at codegen); `DynamicMessage` now charges nested `BTreeMap` leaves (~748 bytes on 64-bit targets) against `element_memory_limit` (default 32 MiB now admits ~41,000 non-empty nested messages instead of ~524,000; raise via `DecodeOptions::with_element_memory_limit` or `DynamicMessageSeed::with_element_memory_limit` for larger trusted inputs); and guarded reflective builds that reference custom representation types from a shared external crate should pass `custom_type_impls=false` (`emit_custom_type_impls(false)`) to avoid orphan `InspectElement` / `ReflectMapKey` impls.

### Added

- Add `try_reserve` and `try_reserve_exact` to `buffa::sensitive::List<T>` (re-exporting `TryReserveError` from `buffa::sensitive`) and forwarding methods on `buffa_types::sensitive::ListValue`, allowing callers to preallocate guarded collections fallibly without invoking the global allocation-failure handler while continuing to wipe outgrown buffers before release.

- Expose `CodeGenContext::zeroizes_message`, `CodeGenContext::borrowed_views_only`, and `CodeGenContext::denies_view_json` on `reallyme-buffa-codegen` so downstream generators such as Connect RPC codegen can query Buffa's exact zeroization and view-policy rules without duplicating configuration matching.

- Add `OwnedView::try_from_owned(msg, opts)` to construct an `OwnedView` under explicit `DecodeOptions` (enforcing `max_message_size` before allocating and sharing its implementation with `OwnedView::from_owned`), and add `EncodeError::InvalidGroup(DecodeError)` so `GroupCodec::try_encode` and `try_encode_one` enforce `RECURSION_LIMIT` and report group re-decode failures accurately instead of misreporting them as `MessageTooLarge`.

### Changed

- Use the published ReallyMe Buffa 0.1.3 runtimes and local generators in the quickstart example; require Rust 1.100.0.

- Advance upstream base to `54a5a07e0f3e68fbc2e4907fe5fffb62f3a78a1b` (`buffa-build: don't watch generated files in OUT_DIR`, upstream #852), avoiding unnecessary build-script reruns when proto or descriptor-set inputs live inside `OUT_DIR`.

### Fixed

- Add YAML empty-document and tagged-value parity across JSON helpers and guarded well-known types (while rejecting `!Tag null` on non-null scalar paths); qualify `Option::{Some,None}` and `Result::Err` constructors in generated code; honor oneof inspect defaults and scope `InspectElement` matching; add `#[allow(deprecated)]` on guarded oneof `Zeroize` and `GuardedArbitrary` impls; avoid double UTF-8 validation in `SecretString::decode_length_delimited` and duplicate `value.zeroize()` calls in `buffa_types::google::protobuf::Struct::zeroize`; preserve multi-line headers in `shared_descriptor_pool`; remove an unreachable branch in reflective `EmptyVisitor::visit_map`; and trim whitespace around `adapter_manifest` values in `protoc-gen-buffa`.

- Restore unquoted YAML integer and boolean map keys in `guarded_key::KeySeed` and reflective `DynamicMessage` decoding; eliminate the duplicate `count_varints` scan in generated view packed-varint decoding, count completed varints for contiguous packed enum and custom-list decoding, and cap fragmented packed-varint initial reservations to `len.min(256)`; rename generated serde local helpers `_V` and `_S` to `__BuffaVisitor` and `__BuffaSeed` to avoid collisions with messages named `_V` or `_S`; guard zero-length `Buf::chunk()` loops in docs, examples, and test helpers; remove the unused `+ Default` bound on `guarded_enum::map_closed::deserialize`; add `#[must_use]` and `# Panics` docs on `buffa::sensitive::MapView` (and `#[must_use]` on `buffa::sensitive::RepeatedView::new`); update `buffa::json` docs on open-enum `null` handling and document prominently that `buffa-yaml` redacts decode errors by default and that guarded `PartialEq` is not constant-time; and note that codegen's automatic `InspectElement` / `ReflectMapKey` impls for custom representations in guarded reflective builds require `custom_type_impls=false` (`emit_custom_type_impls(false)`) when those types are defined in an external shared crate.

### Security

- Harden JSON and YAML value redaction and secret wiping across runtime helpers, well-known types, reflective codecs, and generated decoders: redact `bytes_key_bytes_val_map` values and wipe partially decoded base64 buffers on failure; redact `Any` non-object inputs, serialization callback errors, and unregistered type URLs as well as out-of-range buffered 128-bit integers; route nullable policy, enum, `MessageField`, and `buffered::opt_value` helpers through `NullableDeserializeSeed`; redact non-string map and object keys across runtime, generated, and reflective decoders while avoiding temporary key `String` allocations for base64, `FromStr`, and guarded message field keys; and wipe owned `String` and `Vec<u8>` tokens in `bytes::deserialize`, `IgnoredObjectKey`, and discarded unknown field values or carrier tags (`IgnoredValue`) when `zeroize` is enabled.

- Harden zeroization, cleanup validation, and allocation safety for guarded messages and views: `zeroize_option`, `MessageField::zeroize`, `MessageFieldView::zeroize`, and generated guarded message `Zeroize` impls (including oneof `Option` fields) now wipe underlying storage, drop boxed payloads, and transition the discriminant to `None` (including both `buffa_types::google::protobuf::Value::zeroize()` and `buffa_types::sensitive::Value::zeroize()`, which now leave `kind` as `None`); guarded views clear hidden `__buffa_required_seen_*` presence bitmasks on `zeroize()`; `sensitive::RepeatedView` and `sensitive::MapView` use panic-safe manual `Clone` impls that wipe partially cloned elements; guarded textproto map decoding uses `sensitive::Slot`; `sensitive::StructView` returns a serialization error instead of aborting on OOM; and codegen cleanup validation is hardened for `#[cfg]` paths, `Vec` aliases, custom pointer types, and non-list `#[serde]` attributes.

- Harden runtime zeroization, panic-safety, and resource bounds across wire encoding, decoding, views, and textproto: wipe scratch buffers and guard against panics in `EncodeSink` (`__write_pre_sized`, `write_contiguous`, `write_to_new_vec`), `table::bridge::write_dyn`, `DecodeOptions::decode_reader` / `decode_length_delimited_reader`, `GroupCodec` temporary wire buffers, and `text::{string,decoder}` intermediates under `zeroize`; **breaking**: remove `Deref<Target = buffa::view::MapView>` from `buffa::sensitive::MapView` in favor of safe inherent read-only methods (preventing unguarded `iter_unique()` / `len_unique()` index allocations and unredacted `Debug` / unwiped `Clone` escapes); add panic-safe drop guards and spare-capacity wiping in `sensitive::view_storage::IntoIter::drop` and `Erasing::drop` plus exact-fit fallback in `view_storage::reserve`; wipe vacated `Option` slots in `MessageField::take`; enforce the 2 GiB wire limit in `GuardedOwnedView::from_owned`; reset borrowed `&str`/`&[u8]` slices on guarded view `Zeroize`, **breaking**: omit `Any` registry entries for guarded messages (so all-guarded packages such as `buffa_types::sensitive` no longer emit `register_types` — remove any `register_types` calls on those packages), reject proto2 extensions carrying guarded message types with `ZeroizeConfigurationErrorReason::GuardedExtension`, and route guarded view `to_owned_message` and textproto string/bytes decoding through `ProtoString::from_wire` / `ProtoBytes::from_wire`; bound `TextEncoder::write_extension_fields` recursion depth at `MAX_ANY_EXPANSION_DEPTH`; charge `UnknownField` allocations in `type_registry::{message_merge_text, group_merge_text}`; eliminate `.expect(...)` panics in `GroupCodec::try_encode` / `try_encode_one`; and cap `extend_packed_*` reservations by `count_varints`.

- Validate `FileDescriptorProto.name` and `FileDescriptorProto.package` in `buffa-codegen` (and `FileDescriptorProto.package` in `protoc-gen-buffa-packaging`) against path traversal, backslash separators, control characters (including newline comment breakout in `// source:` headers), and invalid package identifier segments that could inject Rust code into generated module trees; enforce relative traversal-free output paths (including descriptor sidecars), refuse symlink ancestors or overwriting existing symlinks, and persist updated files atomically via same-directory temporary files in `buffa-build`; and reject literal `true`/`false` values on `deny_unknown_json_fields_in` in `protoc-gen-buffa`.

- Harden JSON, YAML, and CBOR error redaction, buffered-value wiping, and well-known-type parity: redact `buffa-yaml` deserialization `Display` and `Debug` errors (preserving `Location` and I/O errors, and dropping the raw `serde_norway::Error` eagerly) so untrusted YAML map keys and built-in tag scalar values cannot leak; redact non-human-readable (`!is_human_readable()`) carrier type errors for guarded messages, `buffa::sensitive::{List, Map}`, `buffa_types::sensitive::{SecretString, Timestamp, Duration, Struct}`, `guarded_key::KeySeed`, and `policy::Base64Keys`; stop echoing extension names on registry misses and harden `deserialize_extensions`; redact `KeyVariantAccess::unit_variant` failures and wipe owned `String`/`Vec<u8>` keys in `map_key::KeyVisitor` under `zeroize`; replace remaining `serde::de::IgnoredAny` uses with `IgnoredValue` and recursively wipe buffered `serde_json::Value` trees (including nested containers, duplicate keys, and spare capacity) and `FieldMask` intermediates under `zeroize`; stringify keys via `DisplayKey` in `guarded_enum::{map_open, map_closed}` and align `google.protobuf.NullValue` handling across `guarded_enum::{map_open, map_closed}` and `map_closed_enum`; omit `seconds`/`nanos` values from `Timestamp`/`Duration` serialization errors; reject duplicate `@type` keys, non-finite `Value` numbers, and `$serde_json::private::Number` sentinel keys across `Any`, `Struct`, and `Value`; and add `visit_enum` tag-unwrapping parity across scalar, enum, and reflective visitors.

- Close stack-exhaustion, quadratic-CPU, memory-budget, and secret-retention gaps across runtime, reflection, YAML, and codegen: enforce a unified cumulative nesting depth budget across `Any` hops, JSON and textproto message extensions, and reflective `DynamicMessage` JSON deserialization (with staged lossless fallback to `type_url`/`value` for over-deep `Any` textproto hops and clean termination at the cap for textproto extensions); defer `DynamicMessage` map normalization to top-level merge to eliminate quadratic CPU time on repeated singular sub-message merges; charge singular sub-messages and nested `DynamicMessage` field-map leaves (wire and reflective JSON, including `ListValue`/`Struct`/`Value`/`FieldMask`/`Any` WKTs) against `DecodeOptions::with_element_memory_limit` across `DynamicMessage`, generated owned/view decoders, and table decoders (**behavioral note**: because each non-empty nested `DynamicMessage` allocates a ~748-byte `BTreeMap` leaf on 64-bit targets, the default 32 MiB reflective budget now admits ~41,000 non-empty nested messages instead of ~524,000 — callers decoding larger trusted reflective payloads should raise the limit via `DecodeOptions::with_element_memory_limit` or `DynamicMessageSeed::with_element_memory_limit`); wipe boxed payloads before freeing in `MessageField::{take, into_option, unwrap, expect, ok_or, ok_or_else, map}` under `zeroize`; reject guarded and `extern_path`-mapped `buffa_types::sensitive::*` extension declarations; make `read_to_end_guarded` return `io::ErrorKind::OutOfMemory` on allocation failure instead of aborting while using a 256-byte fast-path chunk that wipes only touched bytes; keep unknown JSON field acceptance identical with and without `zeroize` in `IgnoredValue` (noting that deserializing from an already-materialized `serde_json::Value` DOM cannot wipe unknown strings inside the DOM); preserve 0.1.3 YAML unquoted integer/boolean key acceptance across typed maps, `google.protobuf.Struct`, and message field keys; set `0o644` permissions on Unix (or preserve existing `mode & 0o777` permissions) on files written by `buffa-build` instead of `0o600`; tighten `GroupCodec` nesting validation to `RECURSION_LIMIT - 1` inner levels so encoded groups always decode back; validate all descriptor identifiers (including empty names) and handle protoc-valid `_1`-style identifiers in `buffa-codegen` without panicking; redact carrier errors consistently across all `KeyVariantAccess` shapes (`unit`, `newtype`, `tuple`, `struct`) and redact `buffa-yaml` decode errors whenever a YAML source location is attached even alongside a reader I/O error; and use format-neutral diagnostics for guarded message errors (`invalid value for guarded message`, `unknown field in guarded message`) and duplicate object keys.

[0.1.4]: https://github.com/reallyme/buffa/releases/tag/reallyme-v0.1.4

## [0.1.3] - 2026-11-18

### Breaking changes

- Upgrade dependencies, including the public foldhash 0.2, hashbrown 0.17 and jiff 1.0 integrations. Downstream code naming those external types must use these compatibility lines.

- Require Rust 1.100 for every feature, pin development and release tooling to Rust 1.100.0, and verify Cargo lockfile format 4 during package validation.

- Messages selected for cleanup (`generate_zeroize(true)` / `zeroize=true`, or `zeroize_in`), and the messages that contain them in the same generation step, no longer get a generated `FooOwnedView` wrapper or `HasMessageView` impl, as if they were also listed in `borrowed_views_only_in`. The wrapper's `from_owned` encoded the guarded message into ordinary, clonable `Bytes` that were never wiped. This also removes `TimestampOwnedView`, `DurationOwnedView`, `ValueOwnedView`, `StructOwnedView` and `ListValueOwnedView` from `buffa_types::sensitive`. To migrate, replace `FooOwnedView::decode(bytes)` with `buffa::sensitive::GuardedOwnedView::<FooView<'static>>::decode(&bytes, &options)` (or `from_owned(&message, &options)`), which returns `GuardedViewError`, and read fields through `owner.view().field`; the guarded owner is not `Clone`, does not hand out `Bytes`, and implements no JSON itself, so serialize `owner.view()` instead. Code that deliberately accepts unwiped backing storage can still use `buffa::OwnedView::<FooView<'static>>`. Generic code bounded on `HasMessageView`, such as RPC transport glue, no longer accepts these messages. A message whose guarded child is only selected in another generation step, or is an imported guarded type such as `buffa_types::sensitive::Timestamp`, keeps its wrapper unless you also select it with `borrowed_views_only_in`.

### Added

- Add opt-in, descriptor-checked native adapter generation through typed protobuf options, Rust configuration and bounded manifests. Closed selectors reject unspecified and unknown values, preserve explicit normalization and external registrations, and provide checked conversions. Payload selectors and borrowed byte/capability adapters preserve native signatures without changing portable generation.

- `DecodeOptions::clears_on_merge_error` reports whether `clear_on_merge_error` is set. The additive `with_clear_on_merge_error(bool)` setter can enable or disable the policy, including on a cloned configuration. Documentation distinguishes logical clearing, memory wiping, and input-buffer consumption.

- `buffa_codegen::plugin_response_metadata()` returns a `CodeGeneratorResponse` carrying buffa's supported plugin features and the `EDITION_PROTO2` to `EDITION_2024` edition range. Plugins built on buffa-codegen can merge it into each success and error response with `..plugin_response_metadata()`; both generator binaries build their responses from it.

- **`json_helpers::bytes::decode_into` and `bytes::max_decoded_len`** decode a base64 string once into a buffer the caller provides, without allocating and accepting exactly what `bytes::deserialize` accepts, so a `ProtoBytesJson` policy can keep decoded bytes only in storage it wipes. A failure reports a fixed message ("invalid base64" or "base64 output buffer too small") and never quotes a symbol or offset from the input.

### Changed

- Remove unused pbjson-types from the Prost benchmark and stop forcing the optional chrono feature through buffa-test. The buffa-types Chrono conversion API and its explicit-feature test coverage remain available.

- **`DecodeContext` records where the message being decoded ends.** The default `Message::merge_to_limit`, `Message::merge_length_delimited` and the length-delimited decode entry points record it through the new `DecodeContext::with_message_end`, whose argument is the number of bytes that follow the message (the same `limit` that `merge_to_limit` takes), not the message's length. Hand-written code that decodes a different buffer, such as a copy or a decompressed payload, with a context it was given must call `with_message_end(0)` for a buffer that holds exactly the message, or start that buffer with `Message::merge`; otherwise a valid nested field near its end can be rejected with `DecodeError::UnexpectedEof`. A `merge_to_limit` override should record its `limit` the same way. A direct `merge_to_limit` caller can now get `UnexpectedEof` where it previously got `Ok` with the buffer past its limit.

- **`json_helpers::bytes` streams base64 output and decodes URL-safe input once.** `bytes::serialize` writes the encoding through `Serializer::collect_str` instead of building a heap `String` of the encoded length first; the output is unchanged for `serde_json` and for any serializer whose `collect_str` matches its `serialize_str`. Decoding picks the standard or URL-safe alphabet from the first symbol only one of them has and decodes once, where URL-safe input was previously decoded with the standard alphabet first and then decoded again. Accepted inputs and decoded bytes are unchanged; the error text for invalid input that contains `-` or `_` can differ.

- **`buffa-yaml` decodes string and container positions by the kind of the YAML scalar.** Following the wrong-kind diagnostics change, these positions now read the input kind as ProtoJSON does. A YAML number or bool is no longer read as text in an `optional`, repeated, map or oneof string position or as a `Timestamp`, `Duration` or `FieldMask`, matching singular string fields; quote such scalars (`"1.0"`). An empty item or map value (`-` followed by a space, or `key:`) is now null, so it is rejected as a repeated string, a `FieldMask`, `Struct`, `ListValue` or `Empty`, or a message with a custom `Deserialize` (a oneof or extension range) in an element or map-value position, where it previously decoded as an empty value. An empty or comment-only YAML document still decodes as the default message, `Struct`, `ListValue` or `Empty`, through generated types and through `DynamicMessageSeed`. Explicit empty documents (`---`) are rejected at structural roots.

- Execute guarded cleanup regression tests in actual wasm32-unknown-unknown modules on Node.js, in debug and optimized release builds. A pre-release allocation observer and deliberate residue controls cover vector slots, guarded collection growth and iteration, sensitive WKT strings and replacement, and map decode-error cleanup without changing application APIs.

- Clarify the ordinary Struct cleanup guarantee and the compatibility decision to retain its public HashMap field. Add pre-deallocation regression observations for current key and nested String buffers, including spare capacity, with ordinary destruction as a negative control. Vacated table storage and previously released ordinary allocations remain outside the guarantee; secret-bearing trees require guarded ownership from ingestion. No runtime API or cleanup behavior changes.

- Serialize guarded dynamic WKT views without constructing another owned payload tree. Preserve sorted object keys, last-duplicate semantics, representation JSON policies, diagnostics, and partial output on failure. Lazy lists validate all deferred wire children before writing and re-decode one child at a time to preserve error priority without retaining an aggregate decoded tree. Focused compatibility and allocation regressions cover eager, lazy, and owned view export.

- Advance compatible dependency patches for bytes 1.12.2, Jiff 1.0.1, smallvec 1.16.6, zeroize 1.9.2 and the regex family across workspace and standalone lockfiles. Remove the unused normal fuzz dependency on the build-time generator, retaining its build dependency. Keep feature selections, the 0.1.3 crate family and Rust 1.100 support unchanged; retain the explicit full-capacity vector cleanup around the upgraded zeroization backend.

### Fixed

- `buffa_descriptor::reflect::DynamicMessage::merge_with_options` now honours `DecodeOptions::clear_on_merge_error`. Previously the option was silently ignored, so a failed merge, including an input over the size limit, left old and partially merged fields behind; the message is now reset to empty and keeps its descriptor. The dropped values are not wiped. `DynamicMessage::merge` always uses the default options, so it never clears.

- `DecodeOptions::reject_unknown_fields()` now reaches `DynamicMessage` map entries: an unknown field inside a map entry, and an unknown closed-enum map value that a later known value replaces, are rejected as the generated decoders reject them. Under the default options these entries still decode, and an entry that ends with an unknown closed-enum value is still preserved as an unknown field.

- A crate that hand-wrote `impl ReflectElement` or `impl InspectElement` for an enum it generates must remove that impl, since codegen now emits it (a duplicate fails with E0119). Generated enums get `ReflectElement` whenever reflection is on, and `InspectElement` whenever a cleanup generation has reflection on, whatever the enum's openness and the reflection mode. A generation that reaches an enum through `extern_path` and resolves it as closed, while its owner opened it with an `open_enums_in` rule or uses bridge reflection, types repeated and map-value fields as the bare enum and previously failed to compile. Regenerate the crate that owns the enum with this release. If you cannot regenerate the owning crate, add an `open_enums_in` rule for the enum to the referencing generation, so that its fields use `EnumValue<E>`; this also keeps unknown enum values instead of treating them as unknown fields.

- `protoc-gen-reallyme-buffa-packaging` error responses now carry the advertised edition range as well as the supported features, so Buf reports the plugin's own configuration error instead of a protocol error about missing edition metadata.

- A custom bytes, string or repeated field type that is not a Rust type path, such as `_`, `()`, `[u8; 4]`, `&'static [u8]`, `impl Trait`, is now rejected at generation time with `CodeGenError::InvalidTypePath`, which the plugin returns in its response. Previously it was spliced into the generated struct and failed only when the consumer crate compiled. Associated-type projections such as `<A as Trait>::B` and parenthesized type paths remain supported, including equivalent spelling normalization for JSON policies. Name any other type through a type alias.

- The warning for a custom field-type rule that matched no field reads the same from the plugin and from `buffa-build`: it names the rule's kind and the option names instead of the internal `CodeGenConfig` list, and says that only the files of the current run are checked. For a rule that names an extension field it now says that custom field-type rules do not apply to extensions, which keep their default Rust type, through the new `names_extension` field of `CodeGenWarning::FieldTypeRuleMatchedNothing`.

- **A custom bytes or string field, sub-message or map entry whose declared length runs past the message that holds it is now rejected with `DecodeError::UnexpectedEof` before it is decoded.** Previously the length was checked only against the rest of the input, so a `decode_length_delimited` override (including the guarded `SecretString` and the guarded WKTs) could be handed the parent's following fields or later frames of a stream, a failed merge could keep those bytes in the field, and `max_message_size` did not bound the window. Generated code now decodes custom string and bytes fields through the new `decode_string_to_ctx` and `decode_bytes_to_ctx`; code generated by an earlier release keeps the old bound for those fields until it is regenerated, so regenerate all schemas with this release.

- **The `ProtoBytesJson` docs no longer suggest that `json_helpers::bytes::deserialize` keeps decoded bytes under the policy's control.** It decodes into a `Vec<u8>` that buffa allocates, drops a partly decoded buffer without wiping it on invalid input, and its error text can quote a symbol and offset from the input. A policy whose `deserialize_json` calls `bytes::deserialize` and that must wipe its plaintext should switch to a visitor that decodes with the new `bytes::decode_into` into storage it wipes, as the guarded fixture in `buffa-test` does. The docs now also list the copies no policy controls: the caller's serializer output, `serde_json`'s scratch buffer for escaped strings and `from_reader`, and `google.protobuf.Any` buffering through `serde_json::Value`.

- **A `json_policy_type` from another crate now works in `repeated` fields and `map` values, and separate generation runs no longer emit conflicting impls for it.** Generated code implemented `ProtoElemJson` for every listed policy type used as a `repeated` element or `map` value, which the orphan rule rejects (E0117) for a type defined in another crate, and which two runs into one crate (buf's per-directory strategy, or several `compile()` calls) each emitted (E0119); the only way out was `custom_type_impls=false` with a hand-written `ProtoElemJson` in the type's own crate. Those fields now go through new hidden buffa with-modules that wrap the element in a buffa-owned adapter and call the policy directly, so no JSON trait impl is generated or needed for a listed type. A guarded message's `sensitive::List`, `sensitive::Map` or custom collection still receives each decoded element directly, and a map key whose value fails is still erased. Vtable reflection, or reflection with message cleanup, still emits per-element impls, so there the type must stay crate-local or be supplied with `custom_type_impls=false`. A hand-written `ProtoElemJson` for a listed type is no longer called by generated code and can be removed; if it did not delegate to the type's policy, those fields' JSON now follows the policy. Errors for these fields no longer quote the input: a bad integer or `bool` map key reports `invalid protobuf map key`, and a bad base64 map key `invalid base64`.

- **The `ProtoStringJson` docs now state that a policy used for `map` keys must round-trip, and so be injective.** Runtime behaviour is unchanged: a key policy that maps two keys to one string has always produced a JSON object with a repeated key, whose import keeps only the last entry and silently loses the others, and a key that does not round-trip comes back altered or fails to import. Buffa does not check either property, so review any key policy that normalizes text (for example by changing case). The contract also states more precisely that a deserialized value must carry no state beyond the bytes or text it represents.

- **The JSON policy docs no longer claim that a policy governs every JSON use of a type, and codegen now warns that reflection bypasses policies.** A `ProtoBytesJson` / `ProtoStringJson` policy is consulted only by the generated serde impls. `DynamicMessage::try_from_message` works on any generated message, with or without generated reflection and including messages in the cleanup profile, and `DynamicMessage` JSON (like `to_dynamic` on a reflected message) prints a policy field as standard base64 or a plain string without calling the policy, so a policy that refuses export does not stop it and its import checks do not run; binary encoding and text format never call it either. A policy is therefore not a confidentiality boundary: keep reflective JSON, text and binary output of these messages away from sinks that must not see the values. The trait docs, `json_policy_type` docs, the guide and `docs/guarded-fields.md` now say so, and generating policy fields while JSON and reflection are both enabled produces `CodeGenWarning::JsonPolicyReflectionBypass`, naming the selected policy types in sorted, deduplicated order, printed by `buffa-build` as a `cargo:warning` and by the plugin on stderr. `buffa-build` and the plugin always print it, once per generation run that selects policy fields; unused rules do not warn. It is a reminder rather than a check: without reflection there is no warning, but the bypass remains.

- Preserve supported caller Serde defaults and input skips, including conditional attributes, when messages opt into cleanup. Reject unsupported input customizations with a fixed typed configuration error. Wipe transferred numeric JSON strings before release on both successful conversion and rejection without copying borrowed input.

- Reject ordinary repeated enum null elements in both JSON modes across Vec, custom and guarded collections. Preserve the explicit NullValue exception for older generated consumers using the updated canonical WKT provider through a defaulted Enumeration marker. Repeated NullValue output changes from the old enum-name spelling to canonical null in owned and borrowed JSON; nonzero unknown numbers remain numeric. Scalar, optional, map and non-human-readable serialization retain their existing behavior. External NullValue providers require regeneration or an explicit marker override, and newly generated canonical providers require the matching runtime.

- Keep custom string and bytes decode windows bounded after a delegated conversion fails, so recovery cannot expose following fields. Reject length prefixes that cross the enclosing message boundary even for empty payloads, while retaining valid in-frame empty values and supported noncanonical prefixes. JSON policy container tests use the runtime-selected map type with default features disabled, preserving custom-list coverage.

- Keep shared JSON rejection visitors hygienic in downstream crates and accept 128-bit visits when the value fits the existing 64-bit integer boundary. Wider rejected integers remain redacted, and rejected owned strings and bytes retain their opt-in wiping behavior.

- Enable std for the opt-in WKT and descriptor arbitrary features, as their generated derives require. Add isolated native and Wasm checks, including the guarded WKT combination, while retaining ordinary no_std coverage on bare-metal ARM. The feature-check script selects the repository's toolchain and configuration when called from another directory.

- Reject reserved Windows device stems in native adapter output filenames on every host, using the existing InvalidOutput reason. Cover case variants and numbered COM/LPT ports across closed, payload and borrowed adapters while preserving ordinary filenames and default generation.

- Allow guarded repeated children without Debug, including cleanup-selected messages with skip_debug. The list's own Debug implementation is always redacted and requires no element Debug; remove the unnecessary ProtoList bound without changing cloning, equality, ownership or cleanup. Verify owned, eager/lazy borrowed and JSON round trips, malformed input rejection and explicit cleanup, and synchronize custom-representation builder documentation.

### Security

- Wipe transferred enum JSON tokens and current lazy-view reference allocations, support borrowed inspection of standard owned text/bytes, and qualify generated cleanup constructors against consumer names. Wipe discarded reflective scalar/enum tokens and temporal parser scratch under optional cleanup, while preserving accepted ordinary string ownership.

- Keep cleanup oneof/optional setters and binary codecs independent of consumer `Some` helpers. Reject hand-written closed NullValue markers that do not define numeric zero, including in lenient JSON mode.

- Preserve full guarded-list allocation cleanup after upgrading zeroize: erase vacated element storage after destructors run, including inactive enum payloads. Verify both explicit clearing and destruction with allocator observations.

- Wipe the vacated element slots when zeroizing `UnknownFields` and `buffa-types` `ListValue`. Since zeroize 1.9.1, `Vec::zeroize` no longer overwrites an element's storage after its destructor runs, so unknown-field wire types, payload buffer pointers and capacities, `Value` kind tags and padding stayed in the retained buffer until it was reused or freed. Consumers of 0.1.2 whose lockfile resolved zeroize 1.9.1 are affected and should upgrade. `Struct` entries are still moved out of their hash table without wiping the vacated buckets, which remains a best-effort limitation.

- **Omit wrong-kind values from ProtoJSON decoding diagnostics.** A JSON value of the wrong kind (for example a string where a bool, number, object or array is expected, or a 128-bit integer from a non-JSON deserializer) is now rejected with an error that names the JSON kind but not the value at these positions: bool and string fields, including `optional`, repeated and map positions and oneof variants; the scalar, bytes and container helpers in `json_helpers`, including `proto_list` and the `enum_list` helpers; a generated message with a custom `Deserialize` (a oneof, an extension range or cleanup selection), including the descriptor types in `buffa-descriptor`; `BoolValue` and `StringValue`; `Timestamp`, `Duration` and `FieldMask`; `Struct`, `ListValue`, `Empty` and `Value`; and the same positions in `DynamicMessage`'s JSON codec. A rejected owned string or byte buffer is wiped first under buffa's `zeroize` feature.
  Generated `optional bool` and `optional string` fields now use the new `json_helpers::opt_bool` and `json_helpers::opt_string` modules, repeated and map fields of bool and default `String` values use `proto_seq` (or `proto_list` for a custom collection), `proto_map` and `proto_str_key_map`, and oneof bool and string variants deserialize through `proto_bool` and `proto_string`. An `optional` field of a custom `string_type` therefore no longer needs `serde` impls, and a oneof variant needs `Serialize` only; neither runs the type's own `Deserialize` any more. Code generated by this release requires the `buffa` runtime of the same release; regenerate existing bindings to pick up the changes.
  Generated messages with a custom `Deserialize`, `Struct`, `ListValue`, `Empty`, `Timestamp`, `Duration` and `FieldMask` ask a human-readable deserializer for any kind so that the visitor sees the token; other deserializers keep the typed request. The int32, uint32, int64, uint64, float, double and bytes helpers now read a 128-bit integer that fits in 64 bits as the 64-bit value it holds and reject a wider one with their fixed reason; `Value` and reflective numeric visitors likewise accept values inside their existing 64-bit boundary and redact wider rejections.
  Accepted JSON is unchanged, except that an object member named `$serde_json::private::Number` (the form in which `serde_json`'s `arbitrary_precision` feature delivers a number) is now rejected as a number by these message types and by `Empty`, even where unknown fields are otherwise ignored. The diagnostic for a `null` element or map value is unchanged.
  Still outside this change: a message with a derived `Deserialize` given a non-object, since `serde_json` formats the value before Buffa code runs; an element or map value of such a message type; a repeated message field given a non-array and a `map<string, Message>` field given a non-object; `Any` given a non-object; custom `string_type` elements in repeated and map fields, which keep their own `serde` impls; and the element visitors of `proto_enum`, `closed_enum` and the guarded enum helpers for 128-bit integers and bytes from non-JSON deserializers.

- **Omit the path from `FieldMask` JSON diagnostics.** The generated `FieldMask` quoted a rejected path in its JSON errors. A malformed path in JSON input is now reported as `invalid FieldMask path, expected comma-separated lowerCamelCase paths`, and a path with no JSON form (for example one decoded from binary input) is reported on output as `invalid FieldMask path, it has no proto3 JSON representation`, by the generated `FieldMask`, its view and `DynamicMessage`'s JSON codec alike. Accepted paths are unchanged.

- Integrate guarded-field and owned-view cleanup hardening with fixed JSON diagnostics. Preserve reviewed custom Serde, binary-format, and legal JSON-name compatibility; guarded messages with the reserved arbitrary-precision JSON name redact failures at their typed parser boundary.

- Apply the same Rust type-syntax normalization to guarded collection validation and emission. Parentheses, raw identifiers, turbofish and standard prelude paths can no longer disguise an ordinary Vec that releases unwiped element slots during growth. Opaque aliases and associated types remain subject to the defining crate's documented wipe-owning storage contract.

### Known maintenance limitation

The optional `buffa-types/chrono` conversion API retains Chrono 0.4.45 for source compatibility. [RUSTSEC-2026-0543](https://rustsec.org/advisories/RUSTSEC-2026-0543.html) marks every Chrono version unmaintained and lists no patched release. Default runtime and WKT builds do not enable Chrono; the `chrono` feature and all-features builds do. Existing conversions remain available, and the warning is not suppressed. The existing `jiff` integration provides an alternative for consumers that can migrate.

[0.1.3]: https://github.com/reallyme/buffa/releases/tag/reallyme-v0.1.3

## [0.1.2] - 2026-11-14

### Changed

- Update the ProtoJSON base64 dependency to 0.23.1 with the same scalar engine and allocation-only features.

[0.1.2]: https://github.com/reallyme/buffa/releases/tag/reallyme-v0.1.2

## [0.1.1] - 2026-11-14

### Security

- Enum JSON value errors omit the input name or number. This covers generated enum values, enum field values and elements, registered enum extensions, and reflective enum values. The accepted values and lenient parsing behavior are unchanged. Regenerate existing bindings with the matching generator to update standalone enum deserialization.

- Generated eager, lazy, and owned views and view oneofs honor skip_debug by formatting only a redaction marker with the type name. Preserved unknown fields still round-trip. Regenerate existing bindings to replace their old Debug implementations.

- ProtoJSON decoding errors from map-key parsing, numeric conversion and range checks, base64 decoding, malformed Timestamp and Duration strings, and Any payload decoding omit rejected values. Accepted inputs are unchanged. Unknown-field diagnostics outside Any (including Serde-derived errors), parser and deserializer errors at other boundaries, and serialization errors are outside this change.
- With the runtime `zeroize` feature enabled, standalone enum deserialization wipes string allocations transferred by Serde, including on rejection. Deserializers retain responsibility for their own buffers.

### Added

- `borrowed_views_only_in` omits standard owned wrappers and their `HasMessageView` bindings for selected messages and their containers. Eager and lazy borrowed views remain available.
- `buffa::sensitive::GuardedOwnedView` holds eager views in private wiping wire storage. It encodes directly into that storage from owned messages and exposes only borrowed bytes and views.
- `DecodeOptions::clear_on_merge_error` clears the entire destination if a merge fails. Generated guarded messages wipe fields through their existing `Message::clear` implementation.

[0.1.1]: https://github.com/reallyme/buffa/releases/tag/reallyme-v0.1.1

## [0.1.0] - 2026-11-13

First ReallyMe release. The upstream base is commit `104716922c66e21cf26895a2a5a2a42e6292f9d4`; the reviewed fork integration is `332349be3bd40ae7a33588529ae31f9d8ccba040`. This base is later than upstream tag `v0.9.2`.

### Added

- A fork-specific README with the original upstream README preserved, and a manually approved CI release pipeline that verifies source, full tests and package checksums before uploading.

- Nine packages under the `reallyme-` prefix, with the existing Rust library names and exact dependencies within the package family.
- Separate generator binaries, `protoc-gen-reallyme-buffa` and `protoc-gen-reallyme-buffa-packaging`, which report the fork version. Generated files identify the fork generator and its version.
- Per-field custom bytes, string and repeated representations in the plugin, and opaque bounded decode hooks for bytes and strings.
- Opt-in JSON policies for custom bytes and strings across owned messages, eager and lazy views, owned views, and supported collection positions. Invalid policy bindings fail closed.
- An opt-in message cleanup profile with recursive cleanup, wipe-owning collections and view storage, streaming collection deserialization, borrowed inspection, and depth-bounded arbitrary generation.
- Drop-compatible serde construction, cleanup-aware view-to-owned construction, and a separate guarded temporal/dynamic WKT family behind `buffa-types/sensitive`.
- Unknown wire-field rejection independent of storage, including map entries and closed-enum values. Deferred lazy children are checked when materialized.
- Generic lifecycle, allocation-release, reflection and integration regressions, including the additional tests submitted upstream.

### Changed

- Consumers select the fork packages through Cargo aliases and regenerate all schemas with this exact generator release. Published upstream 0.9.2 bindings are not a compatibility guarantee for this later source base.
- A zero unknown-field allowance rejects discarded unknown fields as well as stored fields. Preserve the positive/default allowance when discarding without rejection is intended. Static extensions and custom descriptor options are unknown fields for this policy.
- Release publication requires manual dispatch from current `main`; successful crate publication is followed by tag and GitHub release creation, following the ReallyMe SSI release sequence. Ordinary branch pushes do not publish packages or plugin binaries.

### Limits

- Cleanup and JSON policies require explicit configuration and suitable representation types. They do not erase parser, transport, foreign-runtime or compiler-generated copies outside their ownership.
- Canonical wire checks, resource limits and transport ownership remain application responsibilities. Supported policy-map combinations and lazy-validation behavior are documented in the guarded-fields guide.

[0.1.0]: https://github.com/reallyme/buffa/releases/tag/reallyme-v0.1.0
