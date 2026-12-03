//! Write the typed schedule projection directly into one JSON byte buffer.

// share the exact scalar formatter with SSR and the ordinary HTTP routes
use crate::ssr::snapshot_scalars as scalars;

pub use scalars::js_number_text::Error as ScheduleWireError;

pub(super) struct ScheduleJsonWriter {
    bytes: Vec<u8>,
}

impl ScheduleJsonWriter {
    /// Create the single response buffer without allocating before the first value.
    pub(super) fn new() -> Self {
        Self { bytes: Vec::new() }
    }

    /// Transfer the completed representation to the ordinary HTTP buffer.
    pub(super) fn finish(self) -> Vec<u8> {
        self.bytes
    }

    /// Emit strings using the shared ECMAScript scalar encoder.
    pub(super) fn string(&mut self, value: &str) -> Result<(), ScheduleWireError> {
        scalars::push_json_string(&mut self.bytes, value);
        Ok(())
    }

    /// Convert nonfinite numbers to null as JSON.stringify does.
    pub(super) fn number(&mut self, value: f64) -> Result<(), ScheduleWireError> {
        // guards belong to the source object projector, not the raw scalar encoder
        if !value.is_finite() {
            return self.null();
        }
        let text = scalars::js_number_text::number_to_string(value)?;
        self.bytes.extend_from_slice(text.as_str().as_bytes());
        Ok(())
    }

    /// Emit the explicit JSON null spelling rather than an omitted property.
    pub(super) fn null(&mut self) -> Result<(), ScheduleWireError> {
        self.bytes.extend_from_slice(b"null");
        Ok(())
    }

    /// Emit a boolean scalar, including when it is an array member.
    pub(super) fn boolean(&mut self, value: bool) -> Result<(), ScheduleWireError> {
        self.bytes
            .extend_from_slice(if value { b"true" } else { b"false" });
        Ok(())
    }

    /// Keep array order without building intermediate JSON values.
    pub(super) fn array<T>(
        &mut self,
        values: &[T],
        mut item: impl FnMut(&mut Self, &T) -> Result<(), ScheduleWireError>,
    ) -> Result<(), ScheduleWireError> {
        self.bytes.push(b'[');
        // retain separators only between actual array entries
        for (index, value) in values.iter().enumerate() {
            // the first entry has no preceding separator
            if index != 0 {
                self.bytes.push(b',');
            }
            item(self, value)?;
        }
        self.bytes.push(b']');
        Ok(())
    }

    /// Scope field separators to the enclosing object and preserve insertion order.
    pub(super) fn object(
        &mut self,
        fields: impl FnOnce(&mut ScheduleJsonObject<'_>) -> Result<(), ScheduleWireError>,
    ) -> Result<(), ScheduleWireError> {
        self.bytes.push(b'{');
        fields(&mut ScheduleJsonObject {
            writer: self,
            separated: false,
        })?;
        self.bytes.push(b'}');
        Ok(())
    }
}

pub(super) struct ScheduleJsonObject<'a> {
    writer: &'a mut ScheduleJsonWriter,
    separated: bool,
}

impl ScheduleJsonObject<'_> {
    /// Append one present property before calling its value serializer.
    pub(super) fn field(
        &mut self,
        key: &str,
        value: impl FnOnce(&mut ScheduleJsonWriter) -> Result<(), ScheduleWireError>,
    ) -> Result<(), ScheduleWireError> {
        // missing fields never call field and therefore never consume a separator
        if self.separated {
            self.writer.bytes.push(b',');
        }
        self.separated = true;
        self.writer.string(key)?;
        self.writer.bytes.push(b':');
        value(self.writer)
    }

    /// Write one present string field.
    pub(super) fn string(
        &mut self,
        key: &'static str,
        value: &str,
    ) -> Result<(), ScheduleWireError> {
        self.field(key, |writer| writer.string(value))
    }

    /// Write one present numeric field, without a projection predicate.
    pub(super) fn number(
        &mut self,
        key: &'static str,
        value: f64,
    ) -> Result<(), ScheduleWireError> {
        self.field(key, |writer| writer.number(value))
    }

    /// Write one present boolean while preserving false.
    pub(super) fn boolean(
        &mut self,
        key: &'static str,
        value: bool,
    ) -> Result<(), ScheduleWireError> {
        self.field(key, |writer| writer.boolean(value))
    }

    /// Write an explicit null member.
    pub(super) fn null(&mut self, key: &'static str) -> Result<(), ScheduleWireError> {
        self.field(key, ScheduleJsonWriter::null)
    }

    /// Omit missing numbers but preserve ordinary nonfinite-to-null serialization.
    pub(super) fn opt_number(
        &mut self,
        key: &'static str,
        value: Option<f64>,
    ) -> Result<(), ScheduleWireError> {
        // an absent option is equivalent to undefined on a source object
        if let Some(value) = value {
            self.number(key, value)?;
        }
        Ok(())
    }

    /// Apply the source Number.isFinite spread guard before emitting.
    pub(super) fn finite_number(
        &mut self,
        key: &'static str,
        value: Option<f64>,
    ) -> Result<(), ScheduleWireError> {
        self.opt_number(key, value.filter(|number| number.is_finite()))
    }
}
