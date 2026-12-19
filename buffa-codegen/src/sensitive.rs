// Modified by ReallyMe Technologies Limited.
//! Recursive owned-message cleanup, enabled explicitly by the consumer.

use crate::context::{CodeGenContext, MessageScope};
use crate::generated::descriptor::{field_descriptor_proto::Type, DescriptorProto};
use crate::{BytesRepr, CodeGenError, StringRepr, ZeroizeConfigurationErrorReason as Reason};
use proc_macro2::{Ident, TokenStream};
use quote::quote;

pub(crate) fn message_impl(
    scope: MessageScope<'_>,
    msg: &DescriptorProto,
    name: &Ident,
    resolver: &crate::imports::ImportResolver,
) -> Result<TokenStream, CodeGenError> {
    let MessageScope {
        ctx,
        proto_fqn,
        features,
        ..
    } = scope;
    if !ctx.zeroizes_message(proto_fqn) {
        // An ordinary container would relocate or snapshot a guarded
        // descendant without wiping the stale copy, so it must be selected.
        if ctx.contains_guarded_message(proto_fqn) {
            let reason = if ctx.config.generate_reflection {
                Reason::ReflectionParent
            } else {
                Reason::ContainingMessage
            };
            return Err(invalid(proto_fqn, reason));
        }
        return Ok(quote! {});
    }
    if ctx.preserve_unknown_fields(proto_fqn) {
        return Err(invalid(proto_fqn, Reason::UnknownFieldStorage));
    }
    let mut clear_stmts = Vec::new();
    let mut guards = Vec::new();
    for field in &msg.field {
        let field_name = field
            .name
            .as_deref()
            .ok_or(CodeGenError::MissingField("field.name"))?;
        let ty = crate::impl_message::effective_type(ctx, field, features);
        let string_repr = crate::impl_message::field_string_repr(ctx, proto_fqn, field_name);
        let bytes_repr = crate::impl_message::field_bytes_repr(ctx, proto_fqn, field_name);
        let is_repeated = field.label.unwrap_or_default()
            == crate::generated::descriptor::field_descriptor_proto::Label::LABEL_REPEATED;
        if is_repeated && !wipe_owning_collection(ctx, msg, field, proto_fqn, field_name) {
            return Err(invalid(proto_fqn, Reason::CollectionRepresentation));
        }
        let mut slot_types = vec![ty];
        if let Some(entry) = crate::message::find_map_entry(msg, field) {
            if crate::message::map_entry_key_type(ctx, entry, features) == Some(Type::TYPE_BYTES) {
                return Err(invalid(proto_fqn, Reason::RawMapKey));
            }
            slot_types = entry
                .field
                .iter()
                .map(|slot| crate::impl_message::effective_type_in_map_entry(ctx, slot, features))
                .collect();
        }
        for slot in slot_types {
            let path = match slot {
                Type::TYPE_STRING => match &string_repr {
                    StringRepr::Custom(path) => Some(path),
                    _ => return Err(invalid(proto_fqn, Reason::BufferRepresentation)),
                },
                Type::TYPE_BYTES => match &bytes_repr {
                    BytesRepr::Custom(path) => Some(path),
                    _ => return Err(invalid(proto_fqn, Reason::BufferRepresentation)),
                },
                _ => None,
            };
            if let Some(path) = path {
                if ctx.config.generate_json && !ctx.is_json_policy_type(path) {
                    return Err(invalid(proto_fqn, Reason::JsonPolicy));
                }
                let ty = crate::parse_custom_type_path(path)?;
                guards.push(quote! {__requires_wipe_owner::<#ty>();});
            }
        }
        // Imported messages must own their cleanup too. A Zeroize-only
        // implementation would not protect a child that fails before it can
        // be inserted into this parent.
        let map_entry = crate::message::find_map_entry(msg, field);
        let message_slot = map_entry
            .and_then(|entry| entry.field.iter().find(|slot| slot.number == Some(2)))
            .unwrap_or(field);
        let message_type = crate::impl_message::effective_type(ctx, message_slot, features);
        if matches!(message_type, Type::TYPE_MESSAGE | Type::TYPE_GROUP) {
            let ty = crate::message::scalar_or_message_type_nested(
                ctx,
                message_slot,
                scope.current_package,
                scope.nesting,
                features,
                resolver,
            )?;
            guards.push(quote! { __requires_wipe_owner::<#ty>(); });
            if !is_repeated && map_entry.is_none() {
                let pointer_repr = if crate::impl_message::is_real_oneof_member(field) {
                    let oneof_name = field
                        .oneof_index
                        .and_then(|idx| usize::try_from(idx).ok())
                        .and_then(|idx| msg.oneof_decl.get(idx))
                        .and_then(|oneof| oneof.name.as_deref())
                        .ok_or(CodeGenError::MissingField("oneof.name"))?;
                    let dotted_fqn = format!(".{proto_fqn}.{oneof_name}.{field_name}");
                    crate::oneof::variant_boxed(ctx, message_type, &dotted_fqn)
                        .then(|| ctx.pointer_repr(&dotted_fqn))
                } else {
                    Some(crate::impl_message::field_pointer_repr(
                        ctx, proto_fqn, field_name,
                    ))
                };
                if let Some(pointer_repr @ crate::PointerRepr::Custom(_)) = pointer_repr {
                    let ptr_ty = pointer_repr.pointer_type(&ty)?;
                    guards.push(quote! { __requires_wipe_owner::<#ptr_ty>(); });
                }
            }
        }
        if is_repeated {
            let info = crate::message::classify_field(scope, msg, field, resolver)?;
            // This assertion is outside the message impl, where `Self` is
            // unavailable for recursive repeated fields.
            let ty = info.concrete_type();
            guards.push(quote! { __requires_wipe_owner::<#ty>(); });
        }
        if !crate::impl_message::is_real_oneof_member(field) {
            let ident = ctx.field_ident(field_name, field.number.unwrap_or(0));
            if !is_repeated && crate::impl_message::is_explicit_presence_scalar(field, ty, features)
            {
                clear_stmts.push(quote! { ::buffa::sensitive::zeroize_option(&mut self.#ident); });
            } else {
                clear_stmts
                    .push(quote! { ::buffa::sensitive::Zeroize::zeroize(&mut self.#ident); });
            }
        }
    }
    for (index, oneof) in msg.oneof_decl.iter().enumerate() {
        if msg.field.iter().any(|field| {
            crate::impl_message::is_real_oneof_member(field)
                && field.oneof_index.and_then(|i| usize::try_from(i).ok()) == Some(index)
        }) {
            let ident = ctx.oneof_ident(
                oneof
                    .name
                    .as_deref()
                    .ok_or(CodeGenError::MissingField("oneof.name"))?,
            );
            clear_stmts.push(quote! { ::buffa::sensitive::zeroize_option(&mut self.#ident); });
        }
    }
    let guard_check = if guards.is_empty() {
        quote! {}
    } else {
        quote! {
            const _:fn()=||{
                fn __requires_wipe_owner<T: ::buffa::sensitive::Zeroize+::buffa::sensitive::ZeroizeOnDrop>(){}
                #(#guards)*
            };
        }
    };
    let allow = crate::message::deprecated_field_allow(ctx, msg, proto_fqn);
    Ok(quote! {
        #allow
        #guard_check
        #allow
        impl ::buffa::sensitive::Zeroize for #name {
            fn zeroize(&mut self) { #(#clear_stmts)* }
        }
        impl ::buffa::sensitive::ZeroizeOnDrop for #name {}
        impl ::core::ops::Drop for #name {
            fn drop(&mut self) { ::buffa::sensitive::Zeroize::zeroize(self); }
        }
    })
}

/// `#[allow(deprecated)]` when a oneof enum or any of its variants (or their
/// referenced types) is deprecated.
pub(crate) fn oneof_deprecated_allow(
    ctx: &CodeGenContext<'_>,
    msg: &DescriptorProto,
    proto_fqn: &str,
    oneof_name: &str,
    fields: &[&crate::generated::descriptor::FieldDescriptorProto],
) -> TokenStream {
    let any_deprecated = fields.iter().any(|field| {
        let name = field.name.as_deref().unwrap_or_default();
        let variant_fqn = format!("{proto_fqn}.{oneof_name}.{name}");
        let field_fqn = format!("{proto_fqn}.{name}");
        crate::message::field_is_deprecated(ctx, field, &variant_fqn)
            || crate::message::field_is_deprecated(ctx, field, &field_fqn)
    });
    if any_deprecated {
        quote! { #[allow(deprecated)] }
    } else {
        crate::message::deprecated_field_allow(ctx, msg, proto_fqn)
    }
}

pub(crate) fn oneof_impl(
    ctx: &CodeGenContext<'_>,
    proto_fqn: &str,
    name: &Ident,
    variants: impl Iterator<Item = (Ident, bool)>,
    allow: &TokenStream,
) -> TokenStream {
    if !ctx.zeroizes_message(proto_fqn) {
        return quote! {};
    }
    let arms: Vec<_> = variants
        .map(|(variant, deref_box)| {
            if deref_box {
                quote! { Self::#variant(value) => ::buffa::sensitive::Zeroize::zeroize(&mut **value), }
            } else {
                quote! { Self::#variant(value) => ::buffa::sensitive::Zeroize::zeroize(value), }
            }
        })
        .collect();
    quote! {
        #allow
        impl ::buffa::sensitive::Zeroize for #name {
            fn zeroize(&mut self) { match self { #(#arms)* } }
        }
        impl ::buffa::sensitive::ZeroizeOnDrop for #name {}
        impl ::core::ops::Drop for #name { fn drop(&mut self) { ::buffa::sensitive::Zeroize::zeroize(self); } }
    }
}

/// Wipe view-owned scalar slots and collections without touching borrowed input.
pub(crate) fn view_impl(
    scope: MessageScope<'_>,
    msg: &DescriptorProto,
    name: &Ident,
    lazy: bool,
) -> Result<TokenStream, CodeGenError> {
    let ctx = scope.ctx;
    if !ctx.zeroizes_message(scope.proto_fqn) {
        return Ok(quote! {});
    }
    let mut clear_stmts = Vec::new();
    let mut child_checks = Vec::new();
    for field in &msg.field {
        let entry = crate::message::find_map_entry(msg, field);
        let child = entry
            .and_then(|entry| entry.field.iter().find(|slot| slot.number == Some(2)))
            .unwrap_or(field);
        if matches!(
            crate::impl_message::effective_type(ctx, child, scope.features),
            Type::TYPE_MESSAGE | Type::TYPE_GROUP
        ) {
            let deferred = lazy
                && entry.is_none()
                && !crate::impl_message::is_real_oneof_member(field)
                && crate::lazy_view::is_lazy_field(scope, field);
            let ty = if deferred {
                crate::view::resolve_lazy_view_ty_tokens(scope, child, &quote! {'a})?
            } else {
                crate::view::resolve_view_ty_tokens(scope, child, &quote! {'a})?
            };
            child_checks.push(quote! {__requires_view_wipe_owner::<#ty>();});
        }

        if crate::impl_message::is_real_oneof_member(field) {
            continue;
        }
        let repeated = field.label.unwrap_or_default()
            == crate::generated::descriptor::field_descriptor_proto::Label::LABEL_REPEATED;
        let ty = crate::impl_message::effective_type(ctx, field, scope.features);
        let ident = ctx.field_ident(
            field
                .name
                .as_deref()
                .ok_or(CodeGenError::MissingField("field.name"))?,
            field.number.unwrap_or(0),
        );
        if !repeated && matches!(ty, Type::TYPE_STRING | Type::TYPE_BYTES) {
            clear_stmts.push(quote! { ::buffa::sensitive::reset_copy(&mut self.#ident); });
            continue;
        }
        if !repeated && crate::impl_message::is_explicit_presence_scalar(field, ty, scope.features)
        {
            clear_stmts.push(quote! { ::buffa::sensitive::zeroize_option(&mut self.#ident); });
        } else {
            clear_stmts.push(quote! { ::buffa::sensitive::Zeroize::zeroize(&mut self.#ident); });
        }
    }
    for (index, oneof) in msg.oneof_decl.iter().enumerate() {
        if msg.field.iter().any(|field| {
            crate::impl_message::is_real_oneof_member(field)
                && field.oneof_index.and_then(|i| usize::try_from(i).ok()) == Some(index)
        }) {
            let ident = ctx.oneof_ident(
                oneof
                    .name
                    .as_deref()
                    .ok_or(CodeGenError::MissingField("oneof.name"))?,
            );
            clear_stmts.push(quote! { ::buffa::sensitive::zeroize_option(&mut self.#ident); });
        }
    }
    // Clear hidden proto2/editions required-field presence bitmasks so
    // `has_<required>()` returns `false` after `view.zeroize()`.
    for word in crate::view::required_seen_word_idents(scope, msg) {
        clear_stmts.push(quote! { ::buffa::sensitive::Zeroize::zeroize(&mut self.#word); });
    }
    let checks = if child_checks.is_empty() {
        quote! {}
    } else {
        quote! {
            fn __requires_view_wipe_owner<T: ::buffa::sensitive::Zeroize+::buffa::sensitive::ZeroizeOnDrop>(){}
            #(#child_checks)*
        }
    };
    let allow = crate::message::deprecated_field_allow(ctx, msg, scope.proto_fqn);
    Ok(quote! {
        #allow
        impl<'a> ::buffa::sensitive::Zeroize for #name<'a> {
            fn zeroize(&mut self) { #checks #(#clear_stmts)* }
        }
        impl<'a> ::buffa::sensitive::ZeroizeOnDrop for #name<'a> {}
        impl<'a> ::core::ops::Drop for #name<'a> {
            fn drop(&mut self) { ::buffa::sensitive::Zeroize::zeroize(self); }
        }
    })
}

pub(crate) fn view_oneof_impl(
    scope: MessageScope<'_>,
    msg: &DescriptorProto,
    oneof_name: &str,
    fields: &[&crate::generated::descriptor::FieldDescriptorProto],
    name: &Ident,
    generics: &TokenStream,
) -> Result<TokenStream, CodeGenError> {
    if !scope.ctx.zeroizes_message(scope.proto_fqn) {
        return Ok(quote! {});
    }
    let arms = fields.iter().map(|field| {
        let name = field.name.as_deref().ok_or(CodeGenError::MissingField("field.name"))?;
        let variant = crate::oneof::oneof_variant_ident(name);
        Ok(match crate::impl_message::effective_type(scope.ctx, field, scope.features) {
            Type::TYPE_STRING | Type::TYPE_BYTES => {
                quote! { Self::#variant(value) => ::buffa::sensitive::reset_copy(value), }
            }
            Type::TYPE_MESSAGE | Type::TYPE_GROUP => quote! {
                Self::#variant(value) => ::buffa::sensitive::Zeroize::zeroize(&mut **value),
            },
            _ => quote! { Self::#variant(value) => ::buffa::sensitive::Zeroize::zeroize(value), },
        })
    }).collect::<Result<Vec<TokenStream>, CodeGenError>>()?;
    let allow = oneof_deprecated_allow(scope.ctx, msg, scope.proto_fqn, oneof_name, fields);
    Ok(quote! {
        #allow
        impl #generics ::buffa::sensitive::Zeroize for #name #generics {
            fn zeroize(&mut self) { match self { #(#arms)* } }
        }
        impl #generics ::buffa::sensitive::ZeroizeOnDrop for #name #generics {}
        impl #generics ::core::ops::Drop for #name #generics {
            fn drop(&mut self) { ::buffa::sensitive::Zeroize::zeroize(self); }
        }
    })
}

/// Whether a repeated or map field's collection can own cleanup of its
/// elements. A `Vec` implements the cleanup traits for wipe-owning elements,
/// yet moves them on growth and releases the old allocation unwiped, so an
/// explicit rule selecting one is rejected. `HashMap` and `BTreeMap` would
/// fail the trait bounds at compile time; rejecting them here names the
/// problem earlier. Other custom collections are checked by their trait
/// bounds only, so a crate-local alias or newtype over `Vec` is not detected.
fn wipe_owning_collection(
    ctx: &CodeGenContext<'_>,
    msg: &DescriptorProto,
    field: &crate::generated::descriptor::FieldDescriptorProto,
    proto_fqn: &str,
    field_name: &str,
) -> bool {
    if crate::message::find_map_entry(msg, field).is_some() {
        return matches!(
            crate::impl_message::field_map_repr(ctx, proto_fqn, field_name),
            crate::MapRepr::Custom(_)
        );
    }
    match crate::impl_message::field_repeated_repr(ctx, proto_fqn, field_name) {
        crate::RepeatedRepr::Custom(template) => !names_std_vec(&template),
        _ => false,
    }
}

/// Whether a custom collection template names the standard `Vec` itself.
fn names_std_vec(template: &str) -> bool {
    fn unraw_ident(ident: &syn::Ident) -> String {
        let text = ident.to_string();
        text.strip_prefix("r#").unwrap_or(&text).to_owned()
    }

    fn type_names_std_vec(mut ty: &syn::Type) -> bool {
        loop {
            match ty {
                syn::Type::Paren(paren) => ty = paren.elem.as_ref(),
                syn::Type::Group(group) => ty = group.elem.as_ref(),
                _ => break,
            }
        }
        let syn::Type::Path(path) = ty else {
            return false;
        };
        let names: Vec<String> = path
            .path
            .segments
            .iter()
            .map(|segment| unraw_ident(&segment.ident))
            .collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        if let Some(qself) = &path.qself {
            let mut self_ty = qself.ty.as_ref();
            loop {
                match self_ty {
                    syn::Type::Paren(paren) => self_ty = paren.elem.as_ref(),
                    syn::Type::Group(group) => self_ty = group.elem.as_ref(),
                    _ => break,
                }
            }
            if matches!(self_ty, syn::Type::Slice(_)) || type_names_std_vec(self_ty) {
                return matches!(
                    names.as_slice(),
                    ["ToOwned", "Owned"]
                        | ["borrow", "ToOwned", "Owned"]
                        | ["std" | "alloc", "borrow", "ToOwned", "Owned"]
                        | ["buffa", "alloc", "borrow", "ToOwned", "Owned"]
                        | ["prelude", _, "ToOwned", "Owned"]
                        | ["std" | "alloc", "prelude", _, "ToOwned", "Owned"]
                        | ["buffa", "alloc", "prelude", _, "ToOwned", "Owned"]
                );
            }
            return false;
        }
        matches!(
            names.as_slice(),
            ["Vec"]
                | ["vec", "Vec"]
                | ["std" | "alloc", "vec", "Vec"]
                | ["buffa", "alloc", "vec", "Vec"]
                | ["prelude", _, "Vec"]
                | ["std" | "alloc", "prelude", _, "Vec"]
                | ["buffa", "alloc", "prelude", _, "Vec"]
        )
    }

    // Validation and emission must agree on equivalent type syntax. Otherwise
    // parentheses or raw identifiers can disguise a standard Vec, whose
    // cleanup traits do not protect allocations released during growth.
    let Ok(ty) = crate::context::normalized_rust_type(&template.replace('*', "()")) else {
        return false;
    };
    type_names_std_vec(&ty)
}

fn invalid(message: &str, reason: Reason) -> CodeGenError {
    CodeGenError::InvalidZeroizeConfiguration {
        message: message.into(),
        reason,
    }
}

/// Build a dropping owner before evaluating any fallible field initializer.
/// Otherwise Rust drops initialized fields on error, but plain scalar fields
/// in a partially initialized aggregate never reach the message's destructor.
pub(crate) fn owned_from_view(
    ctx: &CodeGenContext<'_>,
    proto_fqn: &str,
    owned: &TokenStream,
    fields: &[(Ident, TokenStream)],
) -> TokenStream {
    if !ctx.zeroizes_message(proto_fqn) {
        let initializers = fields.iter().map(|(name, value)| quote! { #name: #value, });
        return quote! {
            ::core::result::Result::Ok(#owned {
                #(#initializers)*
                ..::core::default::Default::default()
            })
        };
    }
    let assignments = fields
        .iter()
        .map(|(name, value)| quote! { __owned.#name = #value; });
    let mutable = if fields.is_empty() {
        quote! {}
    } else {
        quote! {mut}
    };
    quote! {
        let #mutable __owned = <#owned as ::core::default::Default>::default();
        #(#assignments)*
        ::core::result::Result::Ok(__owned)
    }
}
