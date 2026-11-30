//! Apply the static middleware's negotiated gzip and deflate to the physical body.

use super::{DeliveryBody, InvalidOutput, Output, header_text};
use bytes::Bytes;
use ferry_application::http::static_compression_policy::{
    CompressionBody, CompressionEncoding, CompressionOutcome, CompressionRoute,
    StaticCompressionRequest, plan_static_compression_for,
};
use flate2::{
    Compression,
    write::{GzEncoder, ZlibEncoder},
};
use http_body_util::{BodyExt, StreamBody};
use hyper::{
    body::{Body, Frame},
    header::HeaderValue,
};
use std::io::{self, Write};

const CODECS: [CompressionEncoding; 3] = [
    CompressionEncoding::Gzip,
    CompressionEncoding::Deflate,
    CompressionEncoding::Identity,
];

enum Encoder {
    Gzip(GzEncoder<Vec<u8>>),
    Deflate(ZlibEncoder<Vec<u8>>),
}

impl Encoder {
    /// Keep codec memory and output local to one socket's selected body.
    fn new(encoding: CompressionEncoding) -> Result<Self, InvalidOutput> {
        match encoding {
            CompressionEncoding::Gzip => Ok(Self::Gzip(GzEncoder::new(
                Vec::new(),
                Compression::default(),
            ))),
            CompressionEncoding::Deflate => Ok(Self::Deflate(ZlibEncoder::new(
                Vec::new(),
                Compression::default(),
            ))),
            _ => Err(InvalidOutput),
        }
    }

    /// Collect the bytes the encoder emitted for this input frame.
    fn push(&mut self, data: &Bytes) -> io::Result<Vec<u8>> {
        match self {
            Self::Gzip(codec) => {
                codec.write_all(data)?;
                Ok(std::mem::take(codec.get_mut()))
            }
            Self::Deflate(codec) => {
                codec.write_all(data)?;
                Ok(std::mem::take(codec.get_mut()))
            }
        }
    }

    /// Emit the stream footer only after the original body completed.
    fn finish(self) -> io::Result<Vec<u8>> {
        match self {
            Self::Gzip(codec) => codec.finish(),
            Self::Deflate(codec) => codec.finish(),
        }
    }
}

/// Compress on demand without buffering the entire published representation.
fn encode(source: DeliveryBody, encoder: Encoder) -> DeliveryBody {
    let stream = futures_util::stream::try_unfold(Some((source, encoder)), |input| async move {
        let Some((mut source, mut encoder)) = input else {
            return Ok(None);
        };
        // some input frames may not produce any compressed bytes yet
        while let Some(frame) = source.frame().await {
            let data = frame?
                .into_data()
                .map_err(|_| io::Error::other("unexpected static response trailer"))?;
            let bytes = encoder.push(&data)?;
            if !bytes.is_empty() {
                return Ok(Some((
                    Frame::data(Bytes::from(bytes)),
                    Some((source, encoder)),
                )));
            }
        }
        let bytes = encoder.finish()?;
        Ok((!bytes.is_empty()).then(|| (Frame::data(Bytes::from(bytes)), None)))
    });
    StreamBody::new(stream).boxed_unsync()
}

/// Apply only the response fields changed by the selected static middleware.
pub(super) fn apply(
    output: &mut Output,
    method: &str,
    route: CompressionRoute,
    accept_encoding: Option<&str>,
) -> Result<(), InvalidOutput> {
    let body = output.end.as_ref().ok_or(InvalidOutput)?;
    let existing = |name| header_text(&output.headers, name);
    let vary = existing("vary");
    let plan = plan_static_compression_for(
        StaticCompressionRequest {
            route,
            method,
            content_type: existing("content-type"),
            cache_control: existing("cache-control"),
            vary,
            content_length: existing("content-length"),
            content_encoding: existing("content-encoding"),
            accept_encoding,
            body: body
                .size_hint()
                .exact()
                .map_or(CompressionBody::Streaming, CompressionBody::Buffered),
        },
        &CODECS,
    );
    // preserve the exact original field when middleware did not change it
    if plan.vary.as_deref() != vary
        && let Some(value) = plan.vary
    {
        output.headers.insert(
            "vary",
            HeaderValue::from_str(&value).map_err(|_| InvalidOutput)?,
        );
    }
    if let CompressionOutcome::Compressed(encoding) = plan.outcome {
        let encoder = Encoder::new(encoding)?;
        output.headers.insert(
            "content-encoding",
            HeaderValue::from_static(encoding.as_str()),
        );
        output.headers.remove("content-length");
        output.end = Some(encode(output.end.take().ok_or(InvalidOutput)?, encoder));
    }
    Ok(())
}
