//! Index descriptor identities and resolve singular, compatible payload paths.

use std::collections::{BTreeMap, BTreeSet};

use super::{AdapterError, ErrorReason};
use crate::adapters::FieldSource;
use crate::generated::descriptor::field_descriptor_proto::{Label, Type};
use crate::generated::descriptor::{
    DescriptorProto, EnumDescriptorProto, FieldDescriptorProto, FileDescriptorProto,
};

pub(super) const MAX_FIELD_DEPTH: usize = 64;

// A choice belongs to a specific message instance. The same nested
// message type may appear at more than one path in a single payload.
pub(super) type Choices<'a> = BTreeMap<(&'a str, &'a [String], i32), &'a str>;

pub(super) struct Schema<'a> {
    enums: BTreeMap<String, (&'a EnumDescriptorProto, &'a str)>,
    messages: BTreeMap<String, (&'a DescriptorProto, &'a str)>,
    pub(super) native_selectors: BTreeMap<String, BTreeSet<String>>,
}

impl<'a> Schema<'a> {
    pub(super) fn new(files: &'a [FileDescriptorProto]) -> Result<Self, AdapterError> {
        let mut schema = Self {
            enums: BTreeMap::new(),
            messages: BTreeMap::new(),
            native_selectors: BTreeMap::new(),
        };
        let mut file_names = BTreeSet::new();
        for file in files {
            let file_name = file.name.as_deref().ok_or(ErrorReason::InvalidDescriptor)?;
            if file_name.is_empty() || !file_names.insert(file_name) {
                return Err(ErrorReason::InvalidDescriptor.into());
            }
            let package = file.package.as_deref().unwrap_or_default();
            if !package.is_empty() && package.split('.').any(str::is_empty) {
                return Err(ErrorReason::InvalidDescriptor.into());
            }
            let prefix = if package.is_empty() {
                String::new()
            } else {
                format!(".{package}")
            };
            schema.add_enums(&prefix, &file.enum_type, file_name)?;
            // An explicit stack also bounds traversal of adversarial hand-built
            // descriptors without relying on the thread's recursion limit.
            let mut pending: Vec<_> = file
                .message_type
                .iter()
                .map(|m| (prefix.clone(), m))
                .collect();
            while let Some((parent, message)) = pending.pop() {
                let name = message
                    .name
                    .as_deref()
                    .ok_or(ErrorReason::InvalidDescriptor)?;
                if name.is_empty() || name.contains('.') {
                    return Err(ErrorReason::InvalidDescriptor.into());
                }
                validate_fields(message)?;
                let fqn = format!("{parent}.{name}");
                if schema
                    .messages
                    .insert(fqn.clone(), (message, file_name))
                    .is_some()
                {
                    return Err(ErrorReason::InvalidDescriptor.into());
                }
                schema.add_enums(&fqn, &message.enum_type, file_name)?;
                pending.extend(message.nested_type.iter().map(|m| (fqn.clone(), m)));
            }
        }
        if schema
            .enums
            .keys()
            .any(|name| schema.messages.contains_key(name))
        {
            return Err(ErrorReason::InvalidDescriptor.into());
        }
        Ok(schema)
    }

    fn add_enums(
        &mut self,
        parent: &str,
        enums: &'a [EnumDescriptorProto],
        file: &'a str,
    ) -> Result<(), AdapterError> {
        for descriptor in enums {
            let name = descriptor
                .name
                .as_deref()
                .ok_or(ErrorReason::InvalidDescriptor)?;
            if name.is_empty() || name.contains('.') {
                return Err(ErrorReason::InvalidDescriptor.into());
            }
            if self
                .enums
                .insert(format!("{parent}.{name}"), (descriptor, file))
                .is_some()
            {
                return Err(ErrorReason::InvalidDescriptor.into());
            }
        }
        Ok(())
    }

    pub(super) fn enumeration(&self, name: &str) -> Result<&'a EnumDescriptorProto, AdapterError> {
        self.enums
            .get(name)
            .map(|(e, _)| *e)
            .ok_or_else(|| ErrorReason::MissingDescriptor.into())
    }

    pub(super) fn message(&self, name: &str) -> Result<&'a DescriptorProto, AdapterError> {
        self.messages
            .get(name)
            .map(|(m, _)| *m)
            .ok_or_else(|| ErrorReason::MissingDescriptor.into())
    }

    pub(super) fn in_scope(&self, name: &str, requested: &[String]) -> Result<(), AdapterError> {
        let file = self
            .enums
            .get(name)
            .map(|(_, f)| f)
            .or_else(|| self.messages.get(name).map(|(_, f)| f))
            .ok_or(ErrorReason::MissingDescriptor)?;
        if !requested.iter().any(|f| f == file) {
            return Err(ErrorReason::GenerationScope.into());
        }
        Ok(())
    }

    pub(super) fn field<'b>(
        &self,
        source: &'b FieldSource,
        choices: &mut Choices<'b>,
    ) -> Result<&'a FieldDescriptorProto, AdapterError> {
        if source.path.is_empty() || source.path.len() > MAX_FIELD_DEPTH {
            return Err(ErrorReason::InvalidPayload.into());
        }
        let mut message = self.message(&source.message)?;
        let mut parts = source.path.iter().enumerate().peekable();
        while let Some((depth, part)) = parts.next() {
            let field = message
                .field
                .iter()
                .find(|field| field.name.as_ref() == Some(part))
                .ok_or(ErrorReason::MissingDescriptor)?;
            if field.label == Some(Label::LABEL_REPEATED) {
                return Err(ErrorReason::OwnershipMismatch.into());
            }
            if let Some(index) = field.oneof_index {
                let prefix = source
                    .path
                    .get(..depth)
                    .ok_or(ErrorReason::InvalidPayload)?;
                if choices
                    .insert((&source.message, prefix, index), part)
                    .is_some_and(|previous| previous != part)
                {
                    return Err(ErrorReason::InvalidPayload.into());
                }
            }
            if parts.peek().is_none() {
                return Ok(field);
            }
            if field.r#type != Some(Type::TYPE_MESSAGE) || field.proto3_optional == Some(true) {
                return Err(ErrorReason::InvalidPayload.into());
            }
            message = self.message(
                field
                    .type_name
                    .as_deref()
                    .ok_or(ErrorReason::InvalidDescriptor)?,
            )?;
        }
        Err(ErrorReason::InvalidPayload.into())
    }
}

// The direct adapter API also accepts in-memory descriptors. A field
// selected by name must have exactly one wire identity, even in a nested
// payload. Unlike enum values, fields cannot legally alias a number.
fn validate_fields(message: &DescriptorProto) -> Result<(), AdapterError> {
    use buffa::encoding::{
        FIRST_RESERVED_FIELD_NUMBER, LAST_RESERVED_FIELD_NUMBER, MAX_FIELD_NUMBER,
    };

    let mut names = BTreeSet::new();
    let mut numbers = BTreeSet::new();
    for field in &message.field {
        let name = field
            .name
            .as_deref()
            .ok_or(ErrorReason::InvalidDescriptor)?;
        let number = field
            .number
            .and_then(|n| u32::try_from(n).ok())
            .ok_or(ErrorReason::InvalidDescriptor)?;
        if let Some(index) = field.oneof_index {
            let index = usize::try_from(index).map_err(|_| ErrorReason::InvalidDescriptor)?;
            if field.label != Some(Label::LABEL_OPTIONAL) || message.oneof_decl.get(index).is_none()
            {
                return Err(ErrorReason::InvalidDescriptor.into());
            }
        }
        if name.is_empty()
            || field.label.is_none()
            // DescriptorProto permits symbolic references without a type
            // tag. Projected paths still require a known concrete shape.
            || (field.r#type.is_none() && field.type_name.as_deref().is_none_or(str::is_empty))
            || !names.insert(name)
            || !(1..=MAX_FIELD_NUMBER).contains(&number)
            || (FIRST_RESERVED_FIELD_NUMBER..=LAST_RESERVED_FIELD_NUMBER).contains(&number)
            || !numbers.insert(number)
        {
            return Err(ErrorReason::InvalidDescriptor.into());
        }
    }
    Ok(())
}
