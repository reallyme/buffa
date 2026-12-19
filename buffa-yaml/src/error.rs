/// An error from YAML serialization or deserialization.
///
/// Wraps the underlying `serde_norway` error (the carrier) and exposes the
/// [`Location`] (line and column) of the failure in the YAML input, so callers
/// can render diagnostics without depending on `serde_norway` directly.
///
/// For writer/serialization errors — and reader I/O errors that carry no YAML
/// source location — the message is the carrier's message, and
/// [`source`](std::error::Error::source) is the carrier's source (the carrier
/// itself is never a link in the chain).
///
/// For YAML parse and deserialization failures — whenever `io_error_kind` is
/// `None` **or** `location` is `Some` (including mid-stream reader I/O errors
/// where the parser attached a YAML location/key path) — the raw carrier error
/// is dropped eagerly and both [`Display`](std::fmt::Display) and
/// [`Debug`](std::fmt::Debug) emit a fixed diagnostic with the [`Location`]
/// (when available), with [`source`](std::error::Error::source) returning
/// `None`. This prevents `serde_norway` from leaking untrusted map keys or
/// built-in YAML tag scalar values while still exposing [`io_error_kind`](Self::io_error_kind)
/// when a reader failed.
///
/// `source` is `None` for malformed YAML, for a value that does not fit its
/// field, and for an I/O error from the operating system. The carrier reports
/// a source when a reader or writer fails with an [`std::io::Error`] whose
/// payload has a source of its own, and that source is what is returned. The
/// `io::Error` is not in the chain.
///
/// Reader and writer failures also retain the reported
/// [`std::io::ErrorKind`], available through [`io_error_kind`](Self::io_error_kind).
/// When a writer returns `Ok(0)` for a non-empty buffer, `io_error_kind`
/// returns [`WriteZero`](std::io::ErrorKind::WriteZero).
#[derive(thiserror::Error)]
#[error(transparent)]
pub struct Error {
    inner: InnerError,
}

impl std::fmt::Debug for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(&self.inner, f)
    }
}

enum Carrier {
    Live(serde_norway::Error),
    Redacted(Option<Location>),
}

struct InnerError {
    carrier: Carrier,
    io_error_kind: Option<std::io::ErrorKind>,
}

impl InnerError {
    fn location(&self) -> Option<Location> {
        match &self.carrier {
            Carrier::Live(carrier) => carrier.location().map(|loc| Location {
                line: loc.line(),
                column: loc.column(),
            }),
            Carrier::Redacted(loc) => *loc,
        }
    }
}

impl std::fmt::Debug for InnerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Error")
            .field("message", &format_args!("{self}"))
            .field("location", &self.location())
            .field("io_error_kind", &self.io_error_kind)
            .finish()
    }
}

impl std::fmt::Display for InnerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.carrier {
            Carrier::Redacted(Some(loc)) => write!(
                f,
                "YAML deserialization failed at line {} column {}",
                loc.line, loc.column
            ),
            Carrier::Redacted(None) => f.write_str("YAML deserialization failed"),
            Carrier::Live(carrier) => std::fmt::Display::fmt(carrier, f),
        }
    }
}

impl std::error::Error for InnerError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match &self.carrier {
            Carrier::Redacted(_) => None,
            Carrier::Live(carrier) => carrier.source(),
        }
    }
}

impl Error {
    /// Returns the line and column in the YAML input where the error occurred,
    /// if the carrier was able to determine one.
    #[must_use]
    pub fn location(&self) -> Option<Location> {
        self.inner.location()
    }

    /// Returns the [`std::io::ErrorKind`] of the reader or writer failure
    /// behind this error.
    ///
    /// Only [`from_reader`](crate::from_reader), [`to_writer`](crate::to_writer)
    /// and [`to_writer_view`](crate::to_writer_view) return an error for which
    /// this is `Some`, and only when the reader or writer failed. For every
    /// other error, such as malformed YAML or a value that does not fit its
    /// field, it is `None`.
    #[must_use]
    pub fn io_error_kind(&self) -> Option<std::io::ErrorKind> {
        self.inner.io_error_kind
    }

    pub(crate) fn from_decode_carrier(inner: serde_norway::Error) -> Self {
        Self::from_decode_carrier_with_io_error_kind(inner, None)
    }

    pub(crate) fn from_decode_carrier_with_io_error_kind(
        inner: serde_norway::Error,
        io_error_kind: Option<std::io::ErrorKind>,
    ) -> Self {
        // Drop the raw `serde_norway::Error` eagerly on non-I/O decode failures
        // — and whenever `serde_norway` attached a YAML source location (which
        // can accompany map-key path prefixes even if a reader returned a
        // transient I/O error earlier) — so untrusted map keys or scalar values
        // are never leaked or retained on the heap.
        let location = inner.location().map(|loc| Location {
            line: loc.line(),
            column: loc.column(),
        });
        let carrier = if io_error_kind.is_none() || location.is_some() {
            drop(inner);
            Carrier::Redacted(location)
        } else {
            Carrier::Live(inner)
        };
        Self {
            inner: InnerError {
                carrier,
                io_error_kind,
            },
        }
    }

    pub(crate) fn from_encode_carrier(inner: serde_norway::Error) -> Self {
        Self::from_encode_carrier_with_io_error_kind(inner, None)
    }

    pub(crate) fn from_encode_carrier_with_io_error_kind(
        inner: serde_norway::Error,
        io_error_kind: Option<std::io::ErrorKind>,
    ) -> Self {
        Self {
            inner: InnerError {
                carrier: Carrier::Live(inner),
                io_error_kind,
            },
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct IoErrorCapture(std::rc::Rc<std::cell::Cell<Option<std::io::ErrorKind>>>);

impl IoErrorCapture {
    fn record(&self, error: std::io::Error) -> std::io::Error {
        if error.kind() != std::io::ErrorKind::Interrupted {
            self.record_kind(error.kind());
        }
        error
    }

    fn record_kind(&self, kind: std::io::ErrorKind) {
        self.0.set(Some(kind));
    }

    pub(crate) fn error_kind(&self) -> Option<std::io::ErrorKind> {
        self.0.get()
    }
}

pub(crate) struct CapturedIo<T> {
    inner: T,
    capture: IoErrorCapture,
}

impl<T> CapturedIo<T> {
    pub(crate) fn new(inner: T, capture: IoErrorCapture) -> Self {
        Self { inner, capture }
    }
}

impl<T: std::io::Read> std::io::Read for CapturedIo<T> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.inner
            .read(buf)
            .map_err(|error| self.capture.record(error))
    }
}

impl<T: std::io::Write> std::io::Write for CapturedIo<T> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self.inner.write(buf) {
            Ok(0) if !buf.is_empty() => {
                self.capture.record_kind(std::io::ErrorKind::WriteZero);
                Ok(0)
            }
            Err(error) => Err(self.capture.record(error)),
            result => result,
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner
            .flush()
            .map_err(|error| self.capture.record(error))
    }
}

/// Source location within a YAML document (1-based line and column).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Location {
    /// 1-based line number.
    pub line: usize,
    /// 1-based column number.
    pub column: usize,
}
