// Modified by ReallyMe Technologies Limited.
//! JSON parse options and bounded guarded JSON output helpers for protobuf JSON.
//!
//! When the `std` and `zeroize` features are enabled, this module also exports
//! `encode_guarded_json`, `encode_guarded_json_array`,
//! `encode_guarded_json_object`, `GuardedJsonMessage`, `JsonEncodeError`,
//! and `Zeroizing` for two-pass bounded JSON serialization into wiping buffers.
//!
//! The protobuf JSON spec says parsers should reject unknown fields by default
//! but **may provide an option** to ignore them. This module exposes that
//! option, matching the per-call semantics of C++ and Java reference
//! implementations.
//!
//! The options here are runtime ones: unknown enum *values*
//! ([`JsonParseOptions::ignore_unknown_enum_values`]), unregistered
//! extension keys ([`JsonParseOptions::strict_extension_keys`]),
//! `google.protobuf.Any` `@type` values without a `/`
//! ([`JsonParseOptions::strict_any_type_urls`]), element-memory budgets
//! ([`JsonParseOptions::element_memory_limit`]), and nesting recursion bounds
//! ([`JsonParseOptions::recursion_limit`]). Unknown
//! *field names* are not governed here: generated deserializers ignore them
//! unless the code was generated with
//! `buffa_build::Config::deny_unknown_json_fields` (or its path-scoped
//! `deny_unknown_json_fields_in`).
//!
//! # Two mutually exclusive APIs: scoped (std) vs global (no_std)
//!
//! Serde's `Deserialize` trait has no context parameter, so runtime options
//! must be passed through ambient state. The available mechanism differs
//! between `std` and `no_std` builds — each build exposes exactly one:
//!
//! | Build | Mechanism | API | Scoping |
//! |---|---|---|---|
//! | `std` | Thread-local | `with_json_parse_options` | Per-closure, nestable, per-thread |
//! | `no_std` | `AtomicPtr` to leaked `Box` | `set_global_json_parse_options` | Process-wide, set-once |
//!
//! The two APIs do not interact. `set_global_json_parse_options` is only
//! compiled in `no_std` builds; `with_json_parse_options` only in `std`.
//! In `no_std` builds, the active recursion depth counter is also a single
//! process-wide `AtomicU32` (concurrent parses in multi-core/RTOS `no_std`
//! environments share that counter, while `element_memory_limit` is enforced
//! locally per container).
//!
//! ## `std`: scoped per-closure options
//!
//! ```ignore
//! use buffa::json::{JsonParseOptions, with_json_parse_options};
//!
//! let opts = JsonParseOptions::new().ignore_unknown_enum_values(true);
//! let msg = with_json_parse_options(&opts, || {
//!     serde_json::from_str::<MyMessage>(json_str)
//! });
//! // Options revert to defaults here. Concurrent threads are independent.
//! ```
//!
//! ## `no_std`: global set-once options
//!
//! ```ignore
//! use buffa::json::{JsonParseOptions, set_global_json_parse_options};
//!
//! // Call ONCE during startup (e.g. in your init function).
//! set_global_json_parse_options(
//!     &JsonParseOptions::new().ignore_unknown_enum_values(true)
//! );
//!
//! // All subsequent JSON deserialization uses these options.
//! let msg: MyMessage = serde_json::from_str(json_str)?;
//! ```
//!
//! The global setter is **idempotent for identical options** — calling it
//! multiple times with the same configuration is a no-op, so initialization
//! from multiple modules is safe as long as they agree. Calling it with
//! *different* options after the first call triggers a `debug_assert!` (panic
//! in debug builds; the second call is silently ignored in release). Treat the
//! first successful call as locking in behaviour for the process lifetime.
//!
//! # What `ignore_unknown_enum_values` changes for each kind of field
//!
//! The option covers enum values that the enum does not declare. With the
//! option set, a generated message type handles such a value as the table
//! says, in `std` and `no_std` builds alike:
//!
//! | Field | Unknown name | Undeclared number, closed enum |
//! |---|---|---|
//! | implicit presence, or `required` | default value (0 for an open enum) | parse error |
//! | explicit presence (the Rust type is `Option`), or `oneof` member | left unset | left unset |
//! | `repeated` or `map` | element or entry dropped | element or entry dropped |
//! | extension | parse error | kept |
//!
//! An undeclared number is an integer in the `i32` range that the enum does
//! not declare. An open enum keeps one as
//! [`EnumValue::Unknown`](crate::EnumValue::Unknown) in every kind of field.
//! With the option off, each cell is a parse error, and an extension still
//! keeps the number.
//!
//! A value that cannot be an enum value is a parse error in every kind of
//! field, with the option on or off. Such a value is a bool, an object, an
//! array, a number written with a fraction or an exponent (such as `1.0`), or
//! an integer outside the `i32` range. A `null` element of a repeated enum
//! field is a parse error in both modes for both open and closed enums (except
//! `google.protobuf.NullValue`, whose JSON representation is `null`). A `null`
//! value in a closed enum map or a guarded open enum map is also a parse error
//! in both modes (except `google.protobuf.NullValue`); in an unguarded open
//! enum map it is read as the enum's default value.
//!
//! The option applies to generated message types. JSON parsing of a
//! `DynamicMessage` in `buffa-descriptor` does not read the option, and an
//! unknown enum name is a parse error there.

#[cfg(all(feature = "std", feature = "zeroize"))]
mod guarded_output;
#[cfg(all(feature = "std", feature = "zeroize"))]
#[cfg_attr(
    docsrs,
    doc(cfg(all(feature = "json", feature = "std", feature = "zeroize")))
)]
pub use crate::sensitive::Zeroizing;
#[cfg(all(feature = "std", feature = "zeroize"))]
#[cfg_attr(
    docsrs,
    doc(cfg(all(feature = "json", feature = "std", feature = "zeroize")))
)]
pub use guarded_output::{
    encode_guarded_json, encode_guarded_json_array, encode_guarded_json_object, GuardedJsonMessage,
    JsonEncodeError,
};

/// Options controlling protobuf JSON parsing behavior.
///
/// Use [`JsonParseOptions::new`] plus builder methods to construct:
///
/// ```
/// # use buffa::json::JsonParseOptions;
/// let opts = JsonParseOptions::new().ignore_unknown_enum_values(true);
/// # assert!(opts.ignore_unknown_enum_values);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct JsonParseOptions {
    /// When `true`, an enum name that the enum does not declare is replaced
    /// with the default value, left unset, or dropped, depending on the kind
    /// of field. In an `optional`, `oneof`, `repeated` or `map` field of a
    /// closed enum, a number in the `i32` range that the enum does not declare
    /// is left unset or dropped too. A value that cannot be an enum value, such
    /// as a bool or `1.5`, is a parse error with the option on or off. See
    /// the [module docs](self) for each kind of field. Default: `false`.
    pub ignore_unknown_enum_values: bool,
    /// When `true`, `"[pkg.ext]"` JSON keys that are not in the extension
    /// registry produce a parse error instead of being silently dropped.
    ///
    /// The default (`false`, lenient) matches the pre-extension-registry
    /// behavior where all unknown keys were dropped by serde's derive.
    /// protobuf-go (`protojson/decode.go:175`) and protobuf-es
    /// (`from-json.ts:251`) both error on unregistered extension keys unless
    /// their respective ignore-unknown flags are set; set `true` here to
    /// match. The error pinpoints the missing registration.
    ///
    /// Extendee mismatch (key IS registered but extends a different message)
    /// always errors regardless of this flag — that's a contract violation,
    /// not a mere miss.
    ///
    /// This flag covers `"[pkg.ext]"` keys only, and only for messages that
    /// preserve unknown fields. Ordinary unknown field names are governed by
    /// the codegen option `buffa_build::Config::deny_unknown_json_fields`,
    /// which also rejects `"[pkg.ext]"` keys on a message generated with
    /// preservation off.
    pub strict_extension_keys: bool,
    /// When `true`, the `@type` of a `google.protobuf.Any` must be a type
    /// URL: it must contain a `/`. A bare message full name such as
    /// `"pkg.Message"` is a parse error.
    ///
    /// With the default (`false`), a bare full name is accepted when the
    /// type registry has a JSON entry for a message of that name, and the
    /// `Any` keeps it as its `type_url`. protobuf-go and Python read such a
    /// name. C++ and Java reject it, and `any.proto` says that a type URL
    /// contains at least one `/`. Set `true` to reject what C++ and Java
    /// reject.
    ///
    /// A bare name without a JSON entry is a parse error with the option on
    /// or off, and so is an `@type` that is empty or ends in `/`.
    ///
    /// The option covers parsing, and generated message types only.
    /// Serialization writes the `type_url` an `Any` holds, and
    /// `Any::type_name` and `Any::is_message` in `buffa-types` read a bare
    /// name with the option on or off: test `type_url` for a `/` yourself
    /// where that matters. JSON parsing of a `DynamicMessage` does not read
    /// the option. Set `DynamicMessageSeed::strict_any_type_urls` in
    /// `buffa-descriptor` for that.
    pub strict_any_type_urls: bool,
    /// Maximum total element memory (in bytes) materialized in repeated fields,
    /// map entries, boxed singular sub-messages, `Struct` / `ListValue` /
    /// `FieldMask` well-known types (including guarded `sensitive::*` types),
    /// and buffered `Any` / extension payloads.
    ///
    /// Default: [`DEFAULT_ELEMENT_MEMORY_LIMIT`](crate::DEFAULT_ELEMENT_MEMORY_LIMIT)
    /// (32 MiB). Set to `usize::MAX` to disable the budget.
    ///
    /// Inside `with_json_parse_options` (or
    /// `DecodeOptions::decode_json_from_slice` / `decode_json_from_str`)
    /// on `std`, every container and sub-message across the entire closure
    /// draws from one shared budget. Outside a scope (or on `no_std`), each
    /// individual container enforces this limit locally (singular boxed fields
    /// accumulate across siblings only inside a scope on `std`). Custom
    /// non-guarded collections (`list_type_custom` / `map_type_custom`) whose
    /// field does not use a ProtoJSON container helper (i.e. routed through
    /// `null_as_default`) retain their own `Deserialize` impl and are not
    /// element-budgeted by buffa.
    ///
    /// Use [`is_element_memory_limit_error`] to distinguish budget rejections
    /// from malformed JSON errors.
    pub element_memory_limit: usize,
    /// Maximum nesting depth for protobuf messages, repeated/map containers,
    /// `Value` / `Struct` / `ListValue` / `Any` containers, and buffered
    /// JSON objects/arrays decoded from JSON or YAML.
    ///
    /// Default: [`RECURSION_LIMIT`](crate::RECURSION_LIMIT) (100).
    ///
    /// Every nested message, repeated/map container, dynamic JSON value
    /// container, and buffered object/array consumes one level of this budget.
    /// Note that `serde_json` also enforces its own structural recursion limit
    /// (128 by default), so setting a value above 128 on `serde_json` still
    /// hits `serde_json`'s limit unless disabled on the deserializer. For
    /// deserializers without a built-in depth limit (such as `buffa-yaml`),
    /// this bound applies directly.
    ///
    /// Use [`is_recursion_limit_error`] to distinguish depth rejections from
    /// malformed JSON errors.
    pub recursion_limit: u32,
}

impl Default for JsonParseOptions {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl JsonParseOptions {
    const DEFAULT: Self = Self {
        ignore_unknown_enum_values: false,
        strict_extension_keys: false,
        strict_any_type_urls: false,
        element_memory_limit: crate::DEFAULT_ELEMENT_MEMORY_LIMIT,
        recursion_limit: crate::RECURSION_LIMIT,
    };

    /// Create new parse options with default settings (`false` for boolean
    /// flags, [`DEFAULT_ELEMENT_MEMORY_LIMIT`](crate::DEFAULT_ELEMENT_MEMORY_LIMIT)
    /// for `element_memory_limit`, and [`RECURSION_LIMIT`](crate::RECURSION_LIMIT)
    /// for `recursion_limit`).
    pub fn new() -> Self {
        Self::DEFAULT
    }

    /// Set whether enum values that the enum does not declare are ignored
    /// instead of producing a parse error. See the [module docs](self) for
    /// what "ignored" means for each kind of field.
    #[must_use]
    pub fn ignore_unknown_enum_values(mut self, ignore: bool) -> Self {
        self.ignore_unknown_enum_values = ignore;
        self
    }

    /// Set whether unregistered `"[pkg.ext]"` JSON keys produce a parse error
    /// (`true`) or are silently dropped (`false`, the default).
    #[must_use]
    pub fn strict_extension_keys(mut self, strict: bool) -> Self {
        self.strict_extension_keys = strict;
        self
    }

    /// Set whether the `@type` of a `google.protobuf.Any` must contain a `/`
    /// (`true`), or may also be the bare full name of a registered message
    /// (`false`, the default).
    #[must_use]
    pub fn strict_any_type_urls(mut self, strict: bool) -> Self {
        self.strict_any_type_urls = strict;
        self
    }

    /// Set the maximum element memory budget in bytes for JSON/YAML
    /// deserialization. Pass `usize::MAX` to disable.
    ///
    /// Default: [`DEFAULT_ELEMENT_MEMORY_LIMIT`](crate::DEFAULT_ELEMENT_MEMORY_LIMIT) (32 MiB).
    #[must_use]
    pub fn element_memory_limit(mut self, limit: usize) -> Self {
        self.element_memory_limit = limit;
        self
    }

    /// Set the maximum message/container nesting depth for JSON/YAML
    /// deserialization.
    ///
    /// Default: [`RECURSION_LIMIT`](crate::RECURSION_LIMIT) (100).
    #[must_use]
    pub fn recursion_limit(mut self, limit: u32) -> Self {
        self.recursion_limit = limit;
        self
    }
}

/// Error message used when JSON/YAML deserialization exceeds the element-memory
/// budget (matches [`DecodeError::ElementMemoryLimitExceeded`](crate::DecodeError::ElementMemoryLimitExceeded)).
pub(crate) const ELEMENT_MEMORY_LIMIT_EXCEEDED: &str = "element memory limit exceeded";

/// Error message used when JSON/YAML deserialization exceeds the recursion
/// depth limit (matches [`DecodeError::RecursionLimitExceeded`](crate::DecodeError::RecursionLimitExceeded)).
pub(crate) const RECURSION_LIMIT_EXCEEDED: &str = "recursion limit exceeded";

/// Returns `true` if `err` was caused by exceeding
/// [`JsonParseOptions::element_memory_limit`] during JSON deserialization.
///
/// Uses a prefix check (`starts_with`) so an attacker-controlled unknown field
/// name or string cannot spoof a limit error.
///
/// Returns `true` for both generated-message JSON decoding and reflective
/// `DynamicMessage::from_json` element-memory budget errors, and `false` for
/// `DecodeOptions::decode_json_from_*`'s `max_message_size` rejection
/// (`"message length exceeds the size limit"`).
#[must_use]
pub fn is_element_memory_limit_error(err: &serde_json::Error) -> bool {
    is_element_memory_limit_message(&alloc::string::ToString::to_string(err))
}

/// Returns `true` if `err` was caused by exceeding
/// [`JsonParseOptions::recursion_limit`] during JSON deserialization.
///
/// Uses a prefix check (`starts_with`) so an attacker-controlled unknown field
/// name or string cannot spoof a limit error.
///
/// Also returns `true` for `serde_json`'s built-in 128-level structural
/// recursion limit (`"recursion limit exceeded at line ..."`). Returns `false`
/// for `Any`/extension expansion depth caps (`MAX_ANY_EXPANSION_DEPTH`),
/// reflective `DynamicMessage::from_json` nesting errors (`"message nesting
/// depth exceeds ..."`), and `max_message_size` rejections.
#[must_use]
pub fn is_recursion_limit_error(err: &serde_json::Error) -> bool {
    is_recursion_limit_message(&alloc::string::ToString::to_string(err))
}

#[must_use]
pub(crate) fn is_element_memory_limit_message(msg: &str) -> bool {
    msg.starts_with(ELEMENT_MEMORY_LIMIT_EXCEEDED)
}

#[must_use]
pub(crate) fn is_recursion_limit_message(msg: &str) -> bool {
    msg.starts_with(RECURSION_LIMIT_EXCEEDED)
}

// ─────────────────────────────────────────────────────────────────────────────
// std: thread-local scoped options
// ─────────────────────────────────────────────────────────────────────────────

#[cfg(feature = "std")]
mod std_impl {
    use super::{JsonParseOptions, ELEMENT_MEMORY_LIMIT_EXCEEDED, RECURSION_LIMIT_EXCEEDED};
    use std::cell::Cell;

    #[derive(Clone, Copy)]
    struct JsonThreadState {
        options: JsonParseOptions,
        element_budget: Option<usize>,
        depth_remaining: Option<u32>,
        bare_depth: u32,
        scope_id: u64,
        next_scope_id: u64,
    }

    impl JsonThreadState {
        const DEFAULT: Self = Self {
            options: JsonParseOptions::DEFAULT,
            element_budget: None,
            depth_remaining: None,
            bare_depth: 0,
            scope_id: 0,
            next_scope_id: 1,
        };
    }

    thread_local! {
        static STATE: Cell<JsonThreadState> = const { Cell::new(JsonThreadState::DEFAULT) };
    }

    /// Run a closure with the given parse options active.
    ///
    /// The options affect JSON deserialization within the closure. This is
    /// **thread-local** state — concurrent parses on different threads are
    /// independent. The previous options and live budgets are restored when
    /// the closure returns (or panics), so scopes nest correctly.
    ///
    /// Entering this scope installs a fresh element-memory budget of
    /// `opts.element_memory_limit` bytes and a fresh recursion budget of
    /// `opts.recursion_limit` levels shared across all parses executed inside
    /// `f`. Call `with_json_parse_options` per parse (or use
    /// [`DecodeOptions::decode_json_from_slice`](crate::DecodeOptions::decode_json_from_slice)
    /// / [`decode_json_from_str`](crate::DecodeOptions::decode_json_from_str))
    /// when you want an independent budget per message.
    ///
    /// This function is only available with the `std` feature. In `no_std`
    /// builds, use `set_global_json_parse_options` instead (see the module
    /// documentation for the usage contract).
    pub fn with_json_parse_options<T>(opts: &JsonParseOptions, f: impl FnOnce() -> T) -> T {
        let prev = STATE.with(|c| {
            let prev = c.get();
            let scope_id = prev.next_scope_id;
            c.set(JsonThreadState {
                options: *opts,
                element_budget: Some(opts.element_memory_limit),
                depth_remaining: Some(opts.recursion_limit),
                bare_depth: prev.bare_depth,
                scope_id,
                next_scope_id: scope_id.wrapping_add(1).max(1),
            });
            prev
        });
        struct Guard {
            prev: JsonThreadState,
        }
        impl Drop for Guard {
            fn drop(&mut self) {
                STATE.with(|c| {
                    let cur = c.get();
                    c.set(JsonThreadState {
                        options: self.prev.options,
                        element_budget: self.prev.element_budget,
                        depth_remaining: self.prev.depth_remaining,
                        bare_depth: cur.bare_depth,
                        scope_id: self.prev.scope_id,
                        next_scope_id: cur.next_scope_id,
                    });
                });
            }
        }
        let _guard = Guard { prev };
        f()
    }

    /// Run `f` with a shared scope initialized from the current thread-local
    /// `JsonParseOptions` if no scope is currently active; if a scope is
    /// already active, run `f` directly so the caller's live budget and depth
    /// remain in force.
    pub(crate) fn with_default_budget_if_unscoped<T>(f: impl FnOnce() -> T) -> T {
        let unscoped_opts = STATE.with(|c| {
            let state = c.get();
            if state.element_budget.is_none() {
                Some(state.options)
            } else {
                None
            }
        });
        match unscoped_opts {
            Some(opts) => with_json_parse_options(&opts, f),
            None => f(),
        }
    }

    /// Run `f` preserving any enclosing boolean `JsonParseOptions` flags while
    /// installing the given `element_memory_limit` and `recursion_limit`.
    pub(crate) fn with_decode_limits<T>(
        element_memory_limit: usize,
        recursion_limit: u32,
        f: impl FnOnce() -> T,
    ) -> T {
        let mut opts = STATE.with(|c| c.get().options);
        opts.element_memory_limit = element_memory_limit;
        opts.recursion_limit = recursion_limit;
        with_json_parse_options(&opts, f)
    }

    pub(crate) fn ignore_unknown_enum_values() -> bool {
        STATE.with(|c| c.get().options.ignore_unknown_enum_values)
    }

    pub(crate) fn strict_extension_keys() -> bool {
        STATE.with(|c| c.get().options.strict_extension_keys)
    }

    pub(crate) fn strict_any_type_urls() -> bool {
        STATE.with(|c| c.get().options.strict_any_type_urls)
    }

    pub(crate) fn charge_element_memory<E: serde::de::Error>(
        local_used: &mut usize,
        bytes: usize,
    ) -> Result<(), E> {
        STATE.with(|cell| {
            let mut state = cell.get();
            if let Some(remaining) = state.element_budget {
                if remaining == usize::MAX {
                    return Ok(());
                }
                match remaining.checked_sub(bytes) {
                    Some(next) => {
                        state.element_budget = Some(next);
                        cell.set(state);
                        Ok(())
                    }
                    None => Err(E::custom(ELEMENT_MEMORY_LIMIT_EXCEEDED)),
                }
            } else {
                let limit = state.options.element_memory_limit;
                if limit == usize::MAX {
                    return Ok(());
                }
                match local_used.checked_add(bytes) {
                    Some(next) if next <= limit => {
                        *local_used = next;
                        Ok(())
                    }
                    _ => Err(E::custom(ELEMENT_MEMORY_LIMIT_EXCEEDED)),
                }
            }
        })
    }

    pub(crate) fn budget_scope_id() -> u64 {
        STATE.with(|cell| cell.get().scope_id)
    }

    pub(crate) fn budget_snapshot() -> Option<usize> {
        STATE.with(|c| c.get().element_budget)
    }

    pub(crate) fn refund_element_memory(bytes: usize) {
        if bytes == 0 {
            return;
        }
        STATE.with(|cell| {
            let mut state = cell.get();
            if let Some(remaining) = state.element_budget {
                if remaining != usize::MAX {
                    let limit = state.options.element_memory_limit;
                    state.element_budget = Some(remaining.saturating_add(bytes).min(limit));
                    cell.set(state);
                }
            }
        });
    }

    pub(crate) fn remaining_element_memory(local_used: usize) -> usize {
        STATE.with(|cell| {
            let state = cell.get();
            match state.element_budget {
                Some(remaining) => remaining,
                None => state
                    .options
                    .element_memory_limit
                    .saturating_sub(local_used),
            }
        })
    }

    #[must_use]
    pub(crate) struct RecursionGuard {
        scope_id: Option<u64>,
    }

    impl Drop for RecursionGuard {
        fn drop(&mut self) {
            STATE.with(|cell| {
                let mut state = cell.get();
                if let Some(guard_scope) = self.scope_id {
                    if state.scope_id == guard_scope {
                        if let Some(rem) = state.depth_remaining {
                            state.depth_remaining =
                                Some(rem.saturating_add(1).min(state.options.recursion_limit));
                            cell.set(state);
                        }
                    }
                } else {
                    state.bare_depth = state.bare_depth.saturating_sub(1);
                    cell.set(state);
                }
            });
        }
    }

    pub(crate) fn enter_recursion<E: serde::de::Error>() -> Result<RecursionGuard, E> {
        STATE.with(|cell| {
            let mut state = cell.get();
            if let Some(rem) = state.depth_remaining {
                let next = rem
                    .checked_sub(1)
                    .ok_or_else(|| E::custom(RECURSION_LIMIT_EXCEEDED))?;
                state.depth_remaining = Some(next);
                cell.set(state);
                Ok(RecursionGuard {
                    scope_id: Some(state.scope_id),
                })
            } else {
                let limit = state.options.recursion_limit;
                if state.bare_depth >= limit {
                    return Err(E::custom(RECURSION_LIMIT_EXCEEDED));
                }
                state.bare_depth += 1;
                cell.set(state);
                Ok(RecursionGuard { scope_id: None })
            }
        })
    }
}

#[cfg(feature = "std")]
pub use std_impl::with_json_parse_options;

// ─────────────────────────────────────────────────────────────────────────────
// no_std: global once-cell options (set once, read lock-free)
// ─────────────────────────────────────────────────────────────────────────────
//
// The module is always compiled so its tests run in std builds too, but
// the public `set_global_json_parse_options` re-export is gated on `not(std)`.

/// Global parse-options state for `no_std` builds.
///
/// Uses [`once_cell::race::OnceBox`] — an `AtomicPtr`-based set-once cell
/// that's `no_std`-compatible and already a buffa dependency (for
/// `DefaultInstance`). This stores the full struct on the heap, so future
/// additions to `JsonParseOptions` (non-boolean fields, integers, strings,
/// etc.) require no changes here.
///
/// [`once_cell::race::OnceBox`]: https://docs.rs/once_cell/latest/once_cell/race/struct.OnceBox.html
#[cfg_attr(feature = "std", allow(dead_code))]
mod global {
    use super::{JsonParseOptions, ELEMENT_MEMORY_LIMIT_EXCEEDED, RECURSION_LIMIT_EXCEEDED};
    use alloc::boxed::Box;
    use core::sync::atomic::{AtomicU32, Ordering};
    use once_cell::race::OnceBox;

    static OPTS: OnceBox<JsonParseOptions> = OnceBox::new();
    static DEPTH: AtomicU32 = AtomicU32::new(0);

    /// Defaults, used when `set_global_json_parse_options` has never been
    /// called. Identical to `JsonParseOptions::default()` but `const`-eval.
    static DEFAULT: JsonParseOptions = JsonParseOptions::DEFAULT;

    /// Set the global JSON parse options.
    ///
    /// # Usage contract
    ///
    /// **Call this once during startup** (e.g. in your firmware init or
    /// `main()`). After the first call, the options are locked in for the
    /// process lifetime.
    ///
    /// Multiple calls with **identical** options are permitted and are no-ops —
    /// this supports initialization from multiple modules that agree on
    /// configuration. Multiple calls with **different** options are a bug:
    /// - In debug builds: `debug_assert!` panics with a mismatch diagnostic.
    /// - In release builds: the second call is silently ignored; the first
    ///   call's options remain in effect.
    ///
    /// # Example
    ///
    /// ```ignore
    /// use buffa::json::{JsonParseOptions, set_global_json_parse_options};
    ///
    /// fn init() {
    ///     set_global_json_parse_options(
    ///         &JsonParseOptions::new().ignore_unknown_enum_values(true)
    ///     );
    /// }
    /// ```
    pub fn set_global_json_parse_options(opts: &JsonParseOptions) {
        // OnceBox returns the winning value even when initializers race. Repeated
        // setup after initialization needs neither a fresh allocation nor a second lookup.
        let existing = OPTS.get_or_init(|| Box::new(*opts));
        debug_assert_eq!(
            existing, opts,
            "set_global_json_parse_options called with options that differ from the \
             first call. The first call's options remain in effect. \
             (existing: {existing:?}, new: {opts:?})"
        );
    }

    /// Get the currently-active options (global or defaults if never set).
    #[inline]
    pub(crate) fn get() -> &'static JsonParseOptions {
        OPTS.get().unwrap_or(&DEFAULT)
    }

    pub(crate) fn ignore_unknown_enum_values() -> bool {
        get().ignore_unknown_enum_values
    }

    pub(crate) fn strict_extension_keys() -> bool {
        get().strict_extension_keys
    }

    pub(crate) fn strict_any_type_urls() -> bool {
        get().strict_any_type_urls
    }

    pub(crate) fn charge_element_memory<E: serde::de::Error>(
        local_used: &mut usize,
        bytes: usize,
    ) -> Result<(), E> {
        let limit = get().element_memory_limit;
        if limit == usize::MAX {
            return Ok(());
        }
        match local_used.checked_add(bytes) {
            Some(next) if next <= limit => {
                *local_used = next;
                Ok(())
            }
            _ => Err(E::custom(ELEMENT_MEMORY_LIMIT_EXCEEDED)),
        }
    }

    pub(crate) fn remaining_element_memory(local_used: usize) -> usize {
        get().element_memory_limit.saturating_sub(local_used)
    }

    #[must_use]
    pub(crate) struct RecursionGuard {
        _private: (),
    }

    impl Drop for RecursionGuard {
        fn drop(&mut self) {
            let _ = DEPTH.try_update(Ordering::Relaxed, Ordering::Relaxed, |cur| {
                cur.checked_sub(1)
            });
        }
    }

    pub(crate) fn enter_recursion<E: serde::de::Error>() -> Result<RecursionGuard, E> {
        let limit = get().recursion_limit;
        DEPTH
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |cur| {
                if cur < limit {
                    Some(cur + 1)
                } else {
                    None
                }
            })
            .map_err(|_| E::custom(RECURSION_LIMIT_EXCEEDED))?;
        Ok(RecursionGuard { _private: () })
    }
}

#[cfg(not(feature = "std"))]
pub use global::set_global_json_parse_options;

// ─────────────────────────────────────────────────────────────────────────────
// Crate-internal read accessor (called from json_helpers.rs)
// ─────────────────────────────────────────────────────────────────────────────

/// Returns `true` if unknown enum string values should be silently accepted.
///
/// In `std` builds, reads the thread-local set by [`with_json_parse_options`].
/// In `no_std` builds, reads the global atomic set by
/// [`set_global_json_parse_options`]. The two mechanisms are mutually
/// exclusive (different builds) and do not interact.
pub(crate) fn ignore_unknown_enum_values() -> bool {
    #[cfg(feature = "std")]
    {
        std_impl::ignore_unknown_enum_values()
    }
    #[cfg(not(feature = "std"))]
    {
        global::ignore_unknown_enum_values()
    }
}

/// Returns `true` if unregistered `"[pkg.ext]"` JSON keys should produce a
/// parse error instead of being silently dropped.
pub(crate) fn strict_extension_keys() -> bool {
    #[cfg(feature = "std")]
    {
        std_impl::strict_extension_keys()
    }
    #[cfg(not(feature = "std"))]
    {
        global::strict_extension_keys()
    }
}

/// Returns `true` if a `google.protobuf.Any` `@type` without a `/` should
/// produce a parse error.
pub(crate) fn strict_any_type_urls() -> bool {
    #[cfg(feature = "std")]
    {
        std_impl::strict_any_type_urls()
    }
    #[cfg(not(feature = "std"))]
    {
        global::strict_any_type_urls()
    }
}

#[cfg(feature = "std")]
pub(crate) use std_impl::{with_decode_limits, with_default_budget_if_unscoped};

#[cfg(not(feature = "std"))]
pub(crate) use global::RecursionGuard;
#[cfg(feature = "std")]
pub(crate) use std_impl::RecursionGuard;

/// Charge `bytes` of element memory against the active JSON/YAML budget.
///
/// Inside a `with_json_parse_options` / `DecodeOptions::decode_json_*` scope
/// (`std`), charges the shared per-scope budget. Outside a scope (or on
/// `no_std`), charges `local_used` up to the active `element_memory_limit`.
pub(crate) fn charge_element_memory<E: serde::de::Error>(
    local_used: &mut usize,
    bytes: usize,
) -> Result<(), E> {
    #[cfg(feature = "std")]
    {
        std_impl::charge_element_memory(local_used, bytes)
    }
    #[cfg(not(feature = "std"))]
    {
        global::charge_element_memory(local_used, bytes)
    }
}

/// Identify the parse that owns a reservation, even across nested scopes.
pub(crate) fn budget_scope_id() -> u64 {
    #[cfg(feature = "std")]
    {
        std_impl::budget_scope_id()
    }
    #[cfg(not(feature = "std"))]
    {
        0
    }
}

/// Snapshot the remaining shared budget (`std` scoped parses only).
pub(crate) fn budget_snapshot() -> Option<usize> {
    #[cfg(feature = "std")]
    {
        std_impl::budget_snapshot()
    }
    #[cfg(not(feature = "std"))]
    {
        None
    }
}

/// Return temporary buffer charges (such as an `Any` object buffer) to the
/// active shared budget (`std` scoped parses only).
pub(crate) fn refund_element_memory(bytes: usize) {
    #[cfg(feature = "std")]
    {
        std_impl::refund_element_memory(bytes);
    }
    #[cfg(not(feature = "std"))]
    {
        let _ = bytes;
    }
}

/// Remaining element-memory bytes available for pre-allocation clamping.
pub(crate) fn remaining_element_memory(local_used: usize) -> usize {
    #[cfg(feature = "std")]
    {
        std_impl::remaining_element_memory(local_used)
    }
    #[cfg(not(feature = "std"))]
    {
        global::remaining_element_memory(local_used)
    }
}

/// Enter one level of JSON/YAML message or container nesting.
pub(crate) fn enter_recursion<E: serde::de::Error>() -> Result<RecursionGuard, E> {
    #[cfg(feature = "std")]
    {
        std_impl::enter_recursion()
    }
    #[cfg(not(feature = "std"))]
    {
        global::enter_recursion()
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Tests
// ─────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    // ── Thread-local (std) behaviour ───────────────────────────────────────
    // These tests use the crate-internal `ignore_unknown_enum_values()` which
    // in std reads ONLY the thread-local, so they don't need to coordinate
    // with the global-atomic tests below.

    #[test]
    fn thread_local_default_does_not_ignore() {
        assert!(!ignore_unknown_enum_values());
    }

    #[test]
    fn thread_local_scope_enables_flag() {
        let opts = JsonParseOptions {
            ignore_unknown_enum_values: true,
            ..Default::default()
        };
        with_json_parse_options(&opts, || {
            assert!(ignore_unknown_enum_values());
        });
        // Restored after closure returns.
        assert!(!ignore_unknown_enum_values());
    }

    #[test]
    fn thread_local_scope_enables_strict_any_type_urls() {
        assert!(!strict_any_type_urls());
        let opts = JsonParseOptions::new().strict_any_type_urls(true);
        with_json_parse_options(&opts, || {
            assert!(strict_any_type_urls());
            assert!(!ignore_unknown_enum_values());
        });
        assert!(!strict_any_type_urls());
    }

    #[test]
    fn thread_local_nested_scopes_restore_correctly() {
        let outer = JsonParseOptions {
            ignore_unknown_enum_values: true,
            ..Default::default()
        };
        let inner = JsonParseOptions {
            ignore_unknown_enum_values: false,
            ..Default::default()
        };
        with_json_parse_options(&outer, || {
            assert!(ignore_unknown_enum_values());
            with_json_parse_options(&inner, || {
                assert!(!ignore_unknown_enum_values());
            });
            assert!(ignore_unknown_enum_values());
        });
    }

    #[test]
    fn thread_local_restored_on_panic() {
        let opts = JsonParseOptions {
            ignore_unknown_enum_values: true,
            ..Default::default()
        };
        let result = std::panic::catch_unwind(|| {
            with_json_parse_options(&opts, || {
                assert!(ignore_unknown_enum_values());
                panic!("boom");
            });
        });
        assert!(result.is_err());
        assert!(!ignore_unknown_enum_values());
    }

    // ── Global set-once behaviour (OnceBox) ─────────────────────────────────
    // Single lifecycle test — the production contract is "set once", so we
    // test that contract once. No reset-between-tests (OnceBox deliberately
    // has no reset; that's the point of "once"). The phases run sequentially
    // in one #[test] so ordering is guaranteed.
    //
    // In no_std builds, `global::set_global_json_parse_options` IS the public
    // `set_global_json_parse_options` — this test verifies its contract.

    #[test]
    fn global_set_once_lifecycle() {
        // Phase 1: never set → defaults.
        assert!(
            !global::ignore_unknown_enum_values(),
            "unset global should return strict defaults"
        );
        assert_eq!(*global::get(), JsonParseOptions::default());

        // Phase 2: independent modules may initialize the same policy concurrently.
        let lenient = JsonParseOptions::new().ignore_unknown_enum_values(true);
        let start = std::sync::Barrier::new(2);
        let initialize = || {
            start.wait();
            global::set_global_json_parse_options(&lenient);
            assert_eq!(*global::get(), lenient);
        };
        std::thread::scope(|scope| {
            scope.spawn(initialize);
            initialize();
        });
        assert!(global::ignore_unknown_enum_values());

        // Phase 3: idempotent re-init with identical options — no panic.
        global::set_global_json_parse_options(&lenient);
        global::set_global_json_parse_options(&lenient);
        assert!(global::ignore_unknown_enum_values());

        // Phase 4: mismatch → debug_assert.
        //
        // Run in a child thread so the panic is catchable (debug_assert panics
        // without unwinding the current test); in release builds this phase
        // asserts the first call's options remain in effect instead.
        let strict = JsonParseOptions::new().ignore_unknown_enum_values(false);
        let result = std::thread::spawn(move || {
            global::set_global_json_parse_options(&strict);
        })
        .join();

        #[cfg(debug_assertions)]
        {
            assert!(
                result.is_err(),
                "mismatch should debug_assert-panic in debug builds"
            );
            // Verify the panic message mentions the mismatch.
            let msg = result.unwrap_err();
            let msg_str = msg
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| msg.downcast_ref::<&str>().copied())
                .unwrap_or("");
            assert!(
                msg_str.contains("differ from the first call"),
                "expected mismatch diagnostic, got: {msg_str}"
            );
        }
        #[cfg(not(debug_assertions))]
        {
            assert!(
                result.is_ok(),
                "release builds silently ignore mismatched second call"
            );
        }

        // Either way: first call's options remain in effect.
        assert!(
            global::ignore_unknown_enum_values(),
            "first call's lenient options should remain in effect after mismatch"
        );
    }

    #[test]
    fn repeated_and_map_null_as_default_enforce_element_memory_limit() {
        #[derive(Debug, Default, serde::Deserialize)]
        struct Holder {
            #[serde(
                default,
                deserialize_with = "crate::json_helpers::repeated_null_as_default"
            )]
            items: alloc::vec::Vec<alloc::string::String>,
            #[serde(default, deserialize_with = "crate::json_helpers::map_null_as_default")]
            kv: alloc::collections::BTreeMap<alloc::string::String, alloc::string::String>,
        }

        let elem_size = core::mem::size_of::<alloc::string::String>();
        let opts = JsonParseOptions::new().element_memory_limit(elem_size * 2);

        let ok: Holder =
            with_json_parse_options(&opts, || serde_json::from_str(r#"{"items":["a","b"]}"#))
                .expect("two items fit in budget");
        assert_eq!(ok.items, ["a", "b"]);
        assert!(ok.kv.is_empty());

        let err = with_json_parse_options(&opts, || {
            serde_json::from_str::<Holder>(r#"{"items":["a","b","c"]}"#)
        })
        .expect_err("three items must exceed budget");
        assert!(
            err.to_string().contains(ELEMENT_MEMORY_LIMIT_EXCEEDED),
            "unexpected error: {err}"
        );

        let err = with_json_parse_options(&opts, || {
            serde_json::from_str::<Holder>(r#"{"items":["a"],"kv":{"k":"v"}}"#)
        })
        .expect_err("combined repeated + map must exceed shared budget");
        assert!(
            err.to_string().contains(ELEMENT_MEMORY_LIMIT_EXCEEDED),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn message_field_enforces_json_recursion_limit_and_boxed_memory() {
        #[derive(Debug, Default, serde::Deserialize)]
        struct Node {
            #[serde(default)]
            next: crate::MessageField<Node, alloc::boxed::Box<Node>>,
        }

        let depth5 = r#"{"next":{"next":{"next":{"next":{"next":{}}}}}}"#;

        let ok = with_json_parse_options(&JsonParseOptions::new().recursion_limit(5), || {
            serde_json::from_str::<Node>(depth5)
        })
        .expect("depth 5 should fit recursion_limit=5");
        assert!(ok.next.is_set());

        let err = with_json_parse_options(&JsonParseOptions::new().recursion_limit(4), || {
            serde_json::from_str::<Node>(depth5)
        })
        .expect_err("depth 5 must exceed recursion_limit=4");
        assert!(
            err.to_string().contains(RECURSION_LIMIT_EXCEEDED),
            "unexpected error: {err}"
        );

        let box_limit = core::mem::size_of::<Node>() * 4;
        let err = with_json_parse_options(
            &JsonParseOptions::new().element_memory_limit(box_limit),
            || serde_json::from_str::<Node>(depth5),
        )
        .expect_err("5 boxed MessageFields must exceed 4-node budget");
        assert!(
            err.to_string().contains(ELEMENT_MEMORY_LIMIT_EXCEEDED),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn decode_options_json_enforces_size_depth_and_memory() {
        #[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
        struct SimpleMsg {
            #[serde(
                default,
                deserialize_with = "crate::json_helpers::repeated_null_as_default"
            )]
            items: alloc::vec::Vec<alloc::string::String>,
            #[serde(default)]
            next: crate::MessageField<SimpleMsg, alloc::boxed::Box<SimpleMsg>>,
        }
        impl crate::DefaultInstance for SimpleMsg {
            fn default_instance() -> &'static Self {
                static INST: crate::__private::OnceBox<SimpleMsg> =
                    crate::__private::OnceBox::new();
                INST.get_or_init(|| alloc::boxed::Box::new(SimpleMsg::default()))
            }
        }
        impl crate::Message for SimpleMsg {
            fn compute_size(&self, _cache: &mut crate::SizeCache) -> u32 {
                0
            }
            fn write_to(&self, _cache: &mut crate::SizeCache, _buf: &mut impl crate::EncodeSink) {}
            fn merge_field(
                &mut self,
                _tag: crate::encoding::Tag,
                _buf: &mut impl bytes::Buf,
                _ctx: crate::DecodeContext<'_>,
            ) -> Result<(), crate::DecodeError> {
                Ok(())
            }
            fn clear(&mut self) {
                self.items.clear();
                self.next = crate::MessageField::none();
            }
        }

        let err = crate::DecodeOptions::new()
            .with_max_message_size(5)
            .decode_json_from_str::<SimpleMsg>(r#"{"items":[]}"#)
            .expect_err("must reject input over max_message_size");
        assert!(
            err.to_string().contains("size limit"),
            "unexpected error: {err}"
        );

        let err = crate::DecodeOptions::new()
            .with_max_message_size(5)
            .decode_json_from_slice::<SimpleMsg>(br#"{"items":[]}"#)
            .expect_err("must reject byte slice over max_message_size");
        assert!(
            err.to_string().contains("size limit"),
            "unexpected error: {err}"
        );

        let err = crate::DecodeOptions::new()
            .with_element_memory_limit(core::mem::size_of::<alloc::string::String>())
            .decode_json_from_str::<SimpleMsg>(r#"{"items":["a","b"]}"#)
            .expect_err("must reject over element_memory_limit");
        assert!(
            err.to_string().contains(ELEMENT_MEMORY_LIMIT_EXCEEDED),
            "unexpected error: {err}"
        );

        let err = crate::DecodeOptions::new()
            .with_recursion_limit(2)
            .decode_json_from_str::<SimpleMsg>(r#"{"next":{"next":{"next":{}}}}"#)
            .expect_err("must reject over recursion_limit");
        assert!(
            err.to_string().contains(RECURSION_LIMIT_EXCEEDED),
            "unexpected error: {err}"
        );

        let enclosing = JsonParseOptions::new().ignore_unknown_enum_values(true);
        with_json_parse_options(&enclosing, || {
            let msg: SimpleMsg = crate::DecodeOptions::new()
                .with_recursion_limit(5)
                .decode_json_from_str(r#"{"items":["ok"]}"#)
                .expect("valid JSON must succeed");
            assert_eq!(msg.items, ["ok"]);
            assert!(ignore_unknown_enum_values());
        });
    }

    #[cfg(feature = "zeroize")]
    #[test]
    fn sensitive_list_and_map_enforce_json_element_memory_limit() {
        let item_size = core::mem::size_of::<alloc::string::String>();
        let opts = JsonParseOptions::new().element_memory_limit(item_size * 2);
        let err = with_json_parse_options(&opts, || {
            serde_json::from_str::<crate::sensitive::List<alloc::string::String>>(
                r#"["a","b","c"]"#,
            )
        })
        .expect_err("sensitive::List must enforce element_memory_limit");
        assert!(
            err.to_string().contains(ELEMENT_MEMORY_LIMIT_EXCEEDED),
            "unexpected error: {err}"
        );

        let entry_size = core::mem::size_of::<(alloc::string::String, alloc::string::String)>();
        let opts = JsonParseOptions::new().element_memory_limit(entry_size);
        let err = with_json_parse_options(&opts, || {
            serde_json::from_str::<
                crate::sensitive::Map<alloc::string::String, alloc::string::String>,
            >(r#"{"a":"1","b":"2"}"#)
        })
        .expect_err("sensitive::Map must enforce element_memory_limit");
        assert!(
            err.to_string().contains(ELEMENT_MEMORY_LIMIT_EXCEEDED),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn repeated_and_map_messages_enforce_recursion_limit() {
        #[derive(Debug, Default, serde::Deserialize)]
        struct Tree {
            #[serde(
                default,
                deserialize_with = "crate::json_helpers::repeated_null_as_default"
            )]
            children: alloc::vec::Vec<Tree>,
            #[serde(default, deserialize_with = "crate::json_helpers::map_null_as_default")]
            by_name: crate::Map<alloc::string::String, Tree>,
        }

        let opts = JsonParseOptions::new().recursion_limit(2);
        // 3 nested `children` arrays must fail at recursion_limit(2).
        let err = with_json_parse_options(&opts, || {
            serde_json::from_str::<Tree>(r#"{"children":[{"children":[{"children":[]}]}]}"#)
        })
        .expect_err("recursive repeated message must hit recursion_limit");
        assert!(err.to_string().contains(RECURSION_LIMIT_EXCEEDED), "{err}");

        // 2 nested `children` arrays succeed at recursion_limit(2).
        let ok = with_json_parse_options(&opts, || {
            serde_json::from_str::<Tree>(r#"{"children":[{"children":[]}]}"#)
        })
        .expect("depth 2 repeated message must succeed at recursion_limit(2)");
        assert_eq!(ok.children.len(), 1);

        // 3 nested `by_name` maps must fail at recursion_limit(2).
        let err = with_json_parse_options(&opts, || {
            serde_json::from_str::<Tree>(r#"{"by_name":{"a":{"by_name":{"b":{"by_name":{}}}}}}"#)
        })
        .expect_err("recursive map message must hit recursion_limit");
        assert!(err.to_string().contains(RECURSION_LIMIT_EXCEEDED), "{err}");

        // 2 nested `by_name` maps succeed at recursion_limit(2).
        let ok_map = with_json_parse_options(&opts, || {
            serde_json::from_str::<Tree>(r#"{"by_name":{"a":{"by_name":{}}}}"#)
        })
        .expect("depth 2 map message must succeed at recursion_limit(2)");
        assert_eq!(ok_map.by_name.len(), 1);
    }

    #[cfg(feature = "zeroize")]
    #[test]
    fn proto_list_erases_inflight_element_on_budget_error() {
        use core::sync::atomic::{AtomicUsize, Ordering};
        static WIPED: AtomicUsize = AtomicUsize::new(0);

        #[derive(Clone, Debug, Default, PartialEq)]
        struct TrackedSecret(alloc::string::String);

        impl zeroize::Zeroize for TrackedSecret {
            fn zeroize(&mut self) {
                self.0.zeroize();
                WIPED.fetch_add(1, Ordering::Relaxed);
            }
        }

        impl crate::json_helpers::ProtoElemJson for TrackedSecret {
            fn serialize_proto_json<S: serde::Serializer>(
                v: &Self,
                s: S,
            ) -> Result<S::Ok, S::Error> {
                s.serialize_str(&v.0)
            }
            fn deserialize_proto_json<'de, D: serde::Deserializer<'de>>(
                d: D,
            ) -> Result<Self, D::Error> {
                let s: alloc::string::String = serde::Deserialize::deserialize(d)?;
                Ok(TrackedSecret(s))
            }
        }

        WIPED.store(0, Ordering::Relaxed);
        let opts =
            JsonParseOptions::new().element_memory_limit(core::mem::size_of::<TrackedSecret>());
        let err = with_json_parse_options(&opts, || {
            let mut de = serde_json::Deserializer::from_str(r#"["first","second_secret"]"#);
            crate::json_helpers::proto_list::deserialize::<
                TrackedSecret,
                crate::sensitive::List<TrackedSecret>,
                _,
            >(&mut de)
        })
        .expect_err("second element must exceed element_memory_limit");
        assert!(
            err.to_string().contains(ELEMENT_MEMORY_LIMIT_EXCEEDED),
            "{err}"
        );
        // Both the already-inserted first element (when the List drops) AND the
        // rejected in-flight second element (via `ProtoList::erase_element`) must
        // have been zeroized.
        assert!(
            WIPED.load(Ordering::Relaxed) >= 2,
            "expected both inserted and in-flight elements to be zeroized, got {}",
            WIPED.load(Ordering::Relaxed)
        );
    }

    #[cfg(feature = "zeroize")]
    #[test]
    fn sensitive_list_and_map_enforce_recursion_limit() {
        #[derive(Debug, Default, serde::Deserialize)]
        struct GuardedTree {
            #[serde(default)]
            children: crate::sensitive::List<GuardedTree>,
            #[serde(default)]
            by_name: crate::sensitive::Map<alloc::string::String, GuardedTree>,
        }
        impl zeroize::Zeroize for GuardedTree {
            fn zeroize(&mut self) {
                self.children.zeroize();
                self.by_name.zeroize();
            }
        }

        let opts = JsonParseOptions::new().recursion_limit(2);
        let err = with_json_parse_options(&opts, || {
            serde_json::from_str::<GuardedTree>(r#"{"children":[{"children":[{"children":[]}]}]}"#)
        })
        .expect_err("recursive sensitive::List must hit recursion_limit");
        assert!(err.to_string().contains(RECURSION_LIMIT_EXCEEDED), "{err}");

        let err = with_json_parse_options(&opts, || {
            serde_json::from_str::<GuardedTree>(
                r#"{"by_name":{"a":{"by_name":{"b":{"by_name":{}}}}}}"#,
            )
        })
        .expect_err("recursive sensitive::Map must hit recursion_limit");
        assert!(err.to_string().contains(RECURSION_LIMIT_EXCEEDED), "{err}");
    }

    #[test]
    fn ignored_value_enforces_recursion_limit_on_forwarding_deserializers() {
        // A deserializer that forwards `deserialize_ignored_any` to
        // `deserialize_any` (the default serde behavior for formats that don't
        // override it) drives `IgnoredValue::visit_seq` recursively.
        struct ForwardingNestedSeq(usize);
        impl<'de> serde::Deserializer<'de> for ForwardingNestedSeq {
            type Error = serde::de::value::Error;
            fn deserialize_any<V: serde::de::Visitor<'de>>(
                self,
                visitor: V,
            ) -> Result<V::Value, Self::Error> {
                if self.0 == 0 {
                    visitor.visit_u64(1)
                } else {
                    struct OneSeq(Option<usize>);
                    impl<'de> serde::de::SeqAccess<'de> for OneSeq {
                        type Error = serde::de::value::Error;
                        fn next_element_seed<T: serde::de::DeserializeSeed<'de>>(
                            &mut self,
                            seed: T,
                        ) -> Result<Option<T::Value>, Self::Error> {
                            match self.0.take() {
                                Some(next) => seed.deserialize(ForwardingNestedSeq(next)).map(Some),
                                None => Ok(None),
                            }
                        }
                    }
                    visitor.visit_seq(OneSeq(Some(self.0 - 1)))
                }
            }
            serde::forward_to_deserialize_any! {
                bool i8 i16 i32 i64 u8 u16 u32 u64 f32 f64 char str string
                bytes byte_buf option unit unit_struct newtype_struct seq tuple
                tuple_struct map struct enum identifier ignored_any
            }
        }

        let opts = JsonParseOptions::new().recursion_limit(3);
        let err = with_json_parse_options(&opts, || {
            <crate::json_helpers::IgnoredValue as serde::Deserialize>::deserialize(
                ForwardingNestedSeq(4),
            )
            .map(|_| ())
        })
        .expect_err("4-deep forwarding sequence must exceed recursion_limit(3)");
        assert!(err.to_string().contains(RECURSION_LIMIT_EXCEEDED), "{err}");

        with_json_parse_options(&opts, || {
            <crate::json_helpers::IgnoredValue as serde::Deserialize>::deserialize(
                ForwardingNestedSeq(3),
            )
        })
        .expect("3-deep forwarding sequence must succeed at recursion_limit(3)");
    }

    #[test]
    fn error_classifiers_match_limit_errors_and_reject_spoofing() {
        #[derive(Debug, Default, serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        #[allow(dead_code)]
        struct StrictMsg {
            #[serde(
                default,
                deserialize_with = "crate::json_helpers::repeated_null_as_default"
            )]
            items: alloc::vec::Vec<alloc::string::String>,
            #[serde(default)]
            next: crate::MessageField<StrictMsg>,
        }

        let mem_err = with_json_parse_options(
            &JsonParseOptions::new()
                .element_memory_limit(core::mem::size_of::<alloc::string::String>()),
            || serde_json::from_str::<StrictMsg>(r#"{"items":["a","b"]}"#),
        )
        .expect_err("must hit element memory limit");
        assert!(is_element_memory_limit_error(&mem_err), "{mem_err}");
        assert!(!is_recursion_limit_error(&mem_err), "{mem_err}");

        let rec_err = with_json_parse_options(&JsonParseOptions::new().recursion_limit(1), || {
            serde_json::from_str::<StrictMsg>(r#"{"next":{"next":{}}}"#)
        })
        .expect_err("must hit recursion limit");
        assert!(is_recursion_limit_error(&rec_err), "{rec_err}");
        assert!(!is_element_memory_limit_error(&rec_err), "{rec_err}");

        // Unknown field names containing the limit phrases must NOT spoof the classifiers.
        let spoof_mem =
            serde_json::from_str::<StrictMsg>(r#"{"element memory limit exceeded": 1}"#)
                .expect_err("unknown field must fail");
        assert!(
            !is_element_memory_limit_error(&spoof_mem),
            "unknown field spoofed element memory classifier: {spoof_mem}"
        );
        let spoof_rec = serde_json::from_str::<StrictMsg>(r#"{"recursion limit exceeded": 1}"#)
            .expect_err("unknown field must fail");
        assert!(
            !is_recursion_limit_error(&spoof_rec),
            "unknown field spoofed recursion classifier: {spoof_rec}"
        );
    }

    #[test]
    fn map_deserializers_reject_private_number_key_and_zst_charges_nonzero() {
        #[derive(Debug, Default, serde::Deserialize)]
        #[allow(dead_code)]
        struct MapHolder {
            #[serde(default, deserialize_with = "crate::json_helpers::map_null_as_default")]
            by_name: crate::Map<alloc::string::String, alloc::string::String>,
        }
        assert!(
            serde_json::from_str::<MapHolder>(
                r#"{"by_name":{"$serde_json::private::Number":"1.5"}}"#
            )
            .is_err(),
            "map_null_as_default must reject $serde_json::private::Number"
        );

        #[derive(Debug, Default, serde::Deserialize)]
        struct EmptyZst {}
        #[derive(Debug, Default, serde::Deserialize)]
        #[allow(dead_code)]
        struct ZstList {
            #[serde(
                default,
                deserialize_with = "crate::json_helpers::repeated_null_as_default"
            )]
            items: alloc::vec::Vec<EmptyZst>,
        }
        assert_eq!(core::mem::size_of::<EmptyZst>(), 0);
        let err = with_json_parse_options(&JsonParseOptions::new().element_memory_limit(2), || {
            serde_json::from_str::<ZstList>(r#"{"items":[{},{},{}]}"#)
        })
        .expect_err("ZST repeated elements must still consume >= 1 byte each");
        assert!(is_element_memory_limit_error(&err), "{err}");
    }

    #[cfg(feature = "zeroize")]
    #[test]
    fn sensitive_map_charges_true_entry_footprint_and_rejects_number_key() {
        let small_footprint =
            <crate::sensitive::Map<i32, bool> as crate::map_codec::MapStorage>::ENTRY_FOOTPRINT;
        assert!(
            small_footprint >= 48,
            "sensitive::Map<i32, bool> ENTRY_FOOTPRINT must reflect dual Box allocations, got {small_footprint}"
        );

        let str_bool_footprint = <crate::sensitive::Map<alloc::string::String, bool> as crate::map_codec::MapStorage>::ENTRY_FOOTPRINT;
        let ok = with_json_parse_options(
            &JsonParseOptions::new().element_memory_limit(str_bool_footprint),
            || {
                serde_json::from_str::<crate::sensitive::Map<alloc::string::String, bool>>(
                    r#"{"a":true}"#,
                )
            },
        )
        .expect("single entry must fit in ENTRY_FOOTPRINT");
        assert_eq!(ok.len(), 1);

        let err = with_json_parse_options(
            &JsonParseOptions::new().element_memory_limit(str_bool_footprint),
            || {
                serde_json::from_str::<crate::sensitive::Map<alloc::string::String, bool>>(
                    r#"{"a":true,"b":false}"#,
                )
            },
        )
        .expect_err("second entry must exceed ENTRY_FOOTPRINT budget");
        assert!(is_element_memory_limit_error(&err), "{err}");

        assert!(
            serde_json::from_str::<
                crate::sensitive::Map<alloc::string::String, alloc::string::String>,
            >(r#"{"$serde_json::private::Number":"1.5"}"#,)
            .is_err(),
            "sensitive::Map must reject $serde_json::private::Number"
        );
    }
}
