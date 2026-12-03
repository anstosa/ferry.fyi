//! exact raw JSON wire boundary for owner camera document mutations

use crate::{
    contract::WsfStatus,
    http::{
        buffered_response::{BufferedPlan, BufferedResponse, plan_buffered},
        freshness::{Freshness, ResponseEntity},
        http_entity_digest::legacy_entity_tag_digest,
    },
    ssr::snapshot_scalars,
};

use super::{
    camera_diagnostic_document_mutation::{
        CameraDiagnosticDocumentMutationBody, CameraDiagnosticDocumentMutationEffects,
        CameraDiagnosticDocumentMutationMetadata, CameraDiagnosticDocumentMutationResponse,
        CameraDiagnosticJsonValue, CameraDiagnosticMutationAdmission, save_camera_annotations,
        save_camera_benchmark_labels,
    },
    public_read_wire::write_wsf_status,
    public_schedule_json::{ScheduleJsonWriter, ScheduleWireError},
};

/// one complete representation plus exact no-store response metadata
#[derive(Debug)]
pub struct CameraDiagnosticDocumentMutationWireResponse {
    pub metadata: CameraDiagnosticDocumentMutationMetadata,
    representation: Vec<u8>,
    buffered: bool,
}

impl CameraDiagnosticDocumentMutationWireResponse {
    /// lend the complete response representation
    pub fn representation(&self) -> &[u8] {
        &self.representation
    }

    /// Finalize only ordinary buffered owner errors, never raw debugger replies.
    pub fn buffered_plan<'body, 'request>(
        &'body self,
        freshness: Freshness<'request>,
    ) -> Option<BufferedPlan<'body, 'request>> {
        self.buffered.then(|| {
            plan_buffered(
                BufferedResponse {
                    method: "POST",
                    status: self.metadata.status,
                    body: Some(&self.representation),
                    entity: ResponseEntity::default(),
                    freshness,
                    transfer_encoding_present: false,
                    generate_strong_etag: true,
                },
                legacy_entity_tag_digest,
            )
        })
    }
}

/// distinguish an injected mutation failure from deterministic serialization failure
#[derive(Debug)]
pub enum CameraDiagnosticDocumentMutationRouteError<E> {
    Effect(E),
    Wire(ScheduleWireError),
}

/// execute and encode one owner annotation save
pub async fn save_camera_annotations_route<E, S>(
    admission: CameraDiagnosticMutationAdmission<'_, '_>,
    body: CameraDiagnosticJsonValue,
    effects: &E,
    status: S,
) -> Result<
    CameraDiagnosticDocumentMutationWireResponse,
    CameraDiagnosticDocumentMutationRouteError<E::MutationError>,
>
where
    E: CameraDiagnosticDocumentMutationEffects,
    S: FnOnce() -> WsfStatus,
{
    let response = save_camera_annotations(admission, body, effects, status)
        .await
        .map_err(CameraDiagnosticDocumentMutationRouteError::Effect)?;
    encode_camera_diagnostic_document_mutation(response)
        .map_err(CameraDiagnosticDocumentMutationRouteError::Wire)
}

/// execute and encode one owner benchmark-label save
pub async fn save_camera_benchmark_labels_route<E, S>(
    admission: CameraDiagnosticMutationAdmission<'_, '_>,
    body: CameraDiagnosticJsonValue,
    effects: &E,
    status: S,
) -> Result<
    CameraDiagnosticDocumentMutationWireResponse,
    CameraDiagnosticDocumentMutationRouteError<E::MutationError>,
>
where
    E: CameraDiagnosticDocumentMutationEffects,
    S: FnOnce() -> WsfStatus,
{
    let response = save_camera_benchmark_labels(admission, body, effects, status)
        .await
        .map_err(CameraDiagnosticDocumentMutationRouteError::Effect)?;
    encode_camera_diagnostic_document_mutation(response)
        .map_err(CameraDiagnosticDocumentMutationRouteError::Wire)
}

/// encode raw debugger results with a newline and wrapped owner failures without one
pub fn encode_camera_diagnostic_document_mutation(
    response: CameraDiagnosticDocumentMutationResponse,
) -> Result<CameraDiagnosticDocumentMutationWireResponse, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    let raw = match response.body {
        CameraDiagnosticDocumentMutationBody::Saved { file } => {
            writer.object(|object| {
                object.string("file", &file)?;
                object.boolean("ok", true)
            })?;
            true
        }
        CameraDiagnosticDocumentMutationBody::ValidationError { error } => {
            writer.object(|object| object.string("error", &error))?;
            true
        }
        CameraDiagnosticDocumentMutationBody::RateLimitError => {
            writer.object(|object| object.string("error", "Rate limit exceeded"))?;
            true
        }
        CameraDiagnosticDocumentMutationBody::OwnerError { error, wsf_status } => {
            writer.object(|object| {
                object.field("wsfStatus", |writer| write_wsf_status(writer, wsf_status))?;
                object.field("body", |writer| {
                    writer.object(|object| object.string("error", error))
                })
            })?;
            false
        }
    };
    let mut representation = writer.finish();
    // sendRawJson appends one newline while ordinary API owner errors do not
    if raw {
        representation.push(b'\n');
    }
    Ok(CameraDiagnosticDocumentMutationWireResponse {
        metadata: response.metadata,
        representation,
        buffered: !raw,
    })
}

/// serialize one held JSON payload exactly as JSON.stringify before the atomic write
pub fn encode_camera_diagnostic_document(
    value: &CameraDiagnosticJsonValue,
) -> Result<Vec<u8>, ScheduleWireError> {
    let mut bytes = Vec::new();
    write_pretty_json(&mut bytes, value, 0)?;
    bytes.push(b'\n');
    Ok(bytes)
}

/// recursively reproduce JSON.stringify's two-space repository document format
fn write_pretty_json(
    output: &mut Vec<u8>,
    value: &CameraDiagnosticJsonValue,
    depth: usize,
) -> Result<(), ScheduleWireError> {
    match value {
        CameraDiagnosticJsonValue::Null => output.extend_from_slice(b"null"),
        CameraDiagnosticJsonValue::Bool(value) => {
            output.extend_from_slice(if *value { b"true" } else { b"false" });
        }
        CameraDiagnosticJsonValue::Number(value) => {
            // JSON.stringify converts nonfinite object and array numbers to null
            if value.is_finite() {
                let text = snapshot_scalars::js_number_text::number_to_string(*value)?;
                output.extend_from_slice(text.as_str().as_bytes());
            } else {
                output.extend_from_slice(b"null");
            }
        }
        CameraDiagnosticJsonValue::String(value) => {
            snapshot_scalars::push_json_string(output, value);
        }
        CameraDiagnosticJsonValue::Array(values) => {
            output.push(b'[');
            // nonempty arrays use one value per indented line
            if !values.is_empty() {
                output.push(b'\n');
                for (index, value) in values.iter().enumerate() {
                    push_indent(output, depth + 1);
                    write_pretty_json(output, value, depth + 1)?;
                    // every value except the last retains a trailing comma
                    if index + 1 != values.len() {
                        output.push(b',');
                    }
                    output.push(b'\n');
                }
                push_indent(output, depth);
            }
            output.push(b']');
        }
        CameraDiagnosticJsonValue::Object(fields) => {
            output.push(b'{');
            // the decoding boundary owns ECMAScript own-key order and unique keys
            if !fields.is_empty() {
                output.push(b'\n');
                for (index, (key, value)) in fields.iter().enumerate() {
                    push_indent(output, depth + 1);
                    snapshot_scalars::push_json_string(output, key);
                    output.extend_from_slice(b": ");
                    write_pretty_json(output, value, depth + 1)?;
                    // every field except the last retains a trailing comma
                    if index + 1 != fields.len() {
                        output.push(b',');
                    }
                    output.push(b'\n');
                }
                push_indent(output, depth);
            }
            output.push(b'}');
        }
    }
    Ok(())
}

/// append one two-space indentation prefix
fn push_indent(output: &mut Vec<u8>, depth: usize) {
    // match JSON.stringify's repeated two-space gap at every nesting level
    for _ in 0..depth {
        output.extend_from_slice(b"  ");
    }
}

#[cfg(test)]
#[path = "camera_diagnostic_document_mutation_wire_tests.rs"]
mod tests;
