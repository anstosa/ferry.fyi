//! Compose one owned native ingress through framing, dispatch and HTTP output.

use super::{
    body_decode_stream::{BodyDecoder, DecodeFailure},
    body_policy::{BodyMeta, BodyProfile, ContentCoding, NativeWireFailure},
    bounded_body_buffer::AcceptedBodyRepresentation,
    buffered_response_writer::BufferedResponseSink,
    framed_request_body::{
        BodyErrorOutput, BodyOutputReadiness, DrainedBodyOutput, FramedRequestBody,
        RequestBodyFailure, RequestBodyFrame,
    },
    freshness::Freshness,
    ingress_body_error::{EarlyBodyError, plan_early_body_error},
    ingress_body_handoff::{BodyErrorBoundary, BodyParserOwner},
    ingress_dispatch::{BoundIngress, IngressMount},
    ingress_request_body::{RequestBodyPreparation, prepare_request_body},
    native_access::{
        candidate::{
            NativeCandidateDecoder, NativeCandidateDispatch, NativeCandidateEffects,
            dispatch_native_candidate,
        },
        config::{NativeConfigEffects, dispatch_native_config},
        revoke::{NativeRevokeEffects, dispatch_native_revoke},
        status::{NativeStatusEffects, dispatch_native_status},
    },
    native_configuration::NativeConfigurationPorts,
    native_gate_response_output::{
        NativeEarlyBodyResponseOutput, NativeGateResponseOutputError,
        write_native_early_body_refusal, write_native_gate_refusal,
    },
    native_ingress_gate::{
        NativeBodyFreeEndpoint, NativeBodyFreePermit, NativeGateRefusal, NativeIngressHead,
        NativeIngressPolicy,
    },
    native_read_response_output::{
        NativeReportOutputError, write_native_candidate, write_native_config_read,
        write_native_revoke, write_native_status_read,
    },
    rate_limit::IpPartition,
};

/// Request-local values a trusted transport adapter reads from one physical request.
pub struct NativeTerminalIntakeMetadata<'request> {
    pub head: NativeIngressHead<'request>,
    pub policy: NativeIngressPolicy<'request>,
    pub ip: IpPartition,
    pub authorization: Option<&'request str>,
    pub trusted_origin: Option<&'request str>,
    pub freshness: Freshness<'request>,
}

/// Seal one owned ingress together with all metadata used by its native terminal.
pub struct NativeTerminalIntake<'request> {
    ingress: BoundIngress<'request>,
    browser_origin: Option<&'request str>,
    content_encoding: Option<&'request str>,
    body: BodyMeta<'request>,
    policy: NativeIngressPolicy<'request>,
    ip: IpPartition,
    authorization: Option<&'request str>,
    trusted_origin: Option<&'request str>,
    freshness: Freshness<'request>,
}

/// Establish the trusted physical-adapter boundary before typed custody begins.
pub fn assemble_native_terminal_intake<'request>(
    ingress: BoundIngress<'request>,
    metadata: NativeTerminalIntakeMetadata<'request>,
) -> NativeTerminalIntake<'request> {
    let NativeIngressHead {
        browser_origin,
        content_encoding,
        body,
    } = metadata.head;
    NativeTerminalIntake {
        ingress,
        browser_origin,
        content_encoding,
        body,
        policy: metadata.policy,
        ip: metadata.ip,
        authorization: metadata.authorization,
        trusted_origin: metadata.trusted_origin,
        freshness: metadata.freshness,
    }
}

impl<'request> NativeTerminalIntake<'request> {
    /// Observe the exact ingress without releasing any separately supplied metadata.
    pub const fn ingress(&self) -> &BoundIngress<'request> {
        &self.ingress
    }

    /// Reconstruct the immutable head view retained at trusted intake assembly.
    pub const fn head(&self) -> NativeIngressHead<'_> {
        NativeIngressHead {
            browser_origin: self.browser_origin,
            content_encoding: self.content_encoding,
            body: self.body,
        }
    }

    /// Return the retained native guard policy without widening its authority.
    pub const fn policy(&self) -> NativeIngressPolicy<'_> {
        self.policy
    }

    /// Return the trusted address partition fixed at intake assembly.
    pub const fn ip(&self) -> IpPartition {
        self.ip
    }

    /// Return the exact borrowed authorization header fixed at intake assembly.
    pub const fn authorization(&self) -> Option<&str> {
        self.authorization
    }

    /// Return the configured trusted origin fixed at intake assembly.
    pub const fn trusted_origin(&self) -> Option<&str> {
        self.trusted_origin
    }

    /// Return the conditional request metadata fixed at intake assembly.
    pub const fn freshness(&self) -> Freshness<'_> {
        self.freshness
    }
}

/// Preserve native-owned states and every original unselected preparation.
pub enum NativeTerminalPreparation<'request, D> {
    Handoff(NativeTerminalHandoff<'request, D>),
    Inconsistent(NativeTerminalHandoff<'request, D>),
    Refused(BoundNativeTerminalRefusal<'request>),
    BodyFree(BoundNativeBodyFree<'request>),
    Candidate(BoundNativeCandidateReader<'request, D>),
}

/// Retain an unselected or inconsistent preparation with the exact ingress that made it.
pub struct NativeTerminalHandoff<'request, D> {
    intake: NativeTerminalIntake<'request>,
    preparation: RequestBodyPreparation<D>,
}

impl<'request, D> NativeTerminalHandoff<'request, D> {
    /// Return the original intake and preparation without manufacturing selected custody.
    pub fn into_parts(self) -> (NativeTerminalIntake<'request>, RequestBodyPreparation<D>) {
        (self.intake, self.preparation)
    }

    /// Observe the retained intake without releasing its preparation state.
    pub const fn intake(&self) -> &NativeTerminalIntake<'request> {
        &self.intake
    }

    /// Observe the retained ingress without detaching it from request metadata.
    pub const fn ingress(&self) -> &BoundIngress<'request> {
        self.intake.ingress()
    }
}

/// Keep guard and parser refusals distinct inside the owned native boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum NativeTerminalRefusal {
    Gate(NativeGateRefusal),
    CandidateGuard(NativeWireFailure),
    Parser(NativeWireFailure),
}

/// Bind one native refusal to the exact ingress that selected its response owner.
pub struct BoundNativeTerminalRefusal<'request> {
    intake: NativeTerminalIntake<'request>,
    refusal: NativeTerminalRefusal,
}

impl BoundNativeTerminalRefusal<'_> {
    /// Observe the original selected request without opening another dispatch path.
    pub const fn ingress(&self) -> &BoundIngress<'_> {
        self.intake.ingress()
    }

    /// Observe all retained request metadata without releasing refusal custody.
    pub const fn intake(&self) -> &NativeTerminalIntake<'_> {
        &self.intake
    }

    /// write guards early only with retained input custody and parser errors after drain
    pub fn settle<S: BufferedResponseSink>(
        self,
        readiness: BodyOutputReadiness,
        sink: &mut S,
    ) -> Result<BodyErrorOutput<Self>, NativeGateResponseOutputError<S::Error>> {
        // a committed or disconnected transport cannot keep response ownership
        if readiness == BodyOutputReadiness::TransportUnowned {
            return Ok(BodyErrorOutput::TransportUnowned);
        }
        let writable = match readiness {
            BodyOutputReadiness::Drained => true,
            BodyOutputReadiness::WritableBeforeDrain => matches!(
                self.refusal,
                NativeTerminalRefusal::Gate(_) | NativeTerminalRefusal::CandidateGuard(_)
            ),
            BodyOutputReadiness::DrainRequired | BodyOutputReadiness::TransportUnowned => false,
        };
        // retain the original head and validator context through any pending drain
        if !writable {
            return Ok(BodyErrorOutput::AwaitDrain(self));
        }
        let method = self.intake.ingress.request().method;
        let strict_transport_security = self.intake.ingress.selection().strict_transport_security;
        let freshness = self.intake.freshness;
        let emitted = match self.refusal {
            NativeTerminalRefusal::Gate(refusal) => {
                write_native_gate_refusal(
                    method,
                    refusal,
                    freshness,
                    strict_transport_security,
                    sink,
                )?;
                NativeEarlyBodyResponseOutput::Written
            }
            NativeTerminalRefusal::CandidateGuard(wire) | NativeTerminalRefusal::Parser(wire) => {
                write_native_early_body_refusal(
                    method,
                    EarlyBodyError::Native(wire),
                    freshness,
                    strict_transport_security,
                    sink,
                )?
            }
        };
        // keep any unrecognized response with its original refusal owner
        Ok(match emitted {
            NativeEarlyBodyResponseOutput::Written => BodyErrorOutput::Written,
            NativeEarlyBodyResponseOutput::Handoff(_) => BodyErrorOutput::Handoff(self),
        })
    }
}

/// Bind one body-free permit to the exact ingress that produced it.
pub struct BoundNativeBodyFree<'request> {
    intake: NativeTerminalIntake<'request>,
    permit: NativeBodyFreePermit,
}

impl BoundNativeBodyFree<'_> {
    /// Observe the selected request without releasing its endpoint permit.
    pub const fn ingress(&self) -> &BoundIngress<'_> {
        self.intake.ingress()
    }

    /// Observe all fixed request metadata without releasing endpoint custody.
    pub const fn intake(&self) -> &NativeTerminalIntake<'_> {
        &self.intake
    }

    /// Inspect the sealed endpoint before the terminal consumes its permit.
    pub const fn endpoint(&self) -> NativeBodyFreeEndpoint {
        self.permit.endpoint()
    }
}

/// Retain one selected native reader with the same ingress until verified EOF.
pub struct BoundNativeCandidateReader<'request, D> {
    intake: NativeTerminalIntake<'request>,
    reader: FramedRequestBody<D>,
}

/// Bind one complete candidate representation to its original guarded ingress.
pub struct BoundNativeCandidateBody<'request> {
    intake: NativeTerminalIntake<'request>,
    body: AcceptedBodyRepresentation,
}

impl BoundNativeCandidateBody<'_> {
    /// Observe the original candidate request without releasing its body.
    pub const fn ingress(&self) -> &BoundIngress<'_> {
        self.intake.ingress()
    }

    /// Observe all fixed request metadata without releasing the candidate body.
    pub const fn intake(&self) -> &NativeTerminalIntake<'_> {
        &self.intake
    }

    /// Borrow only the already accepted complete representation bytes.
    pub fn bytes(&self) -> &[u8] {
        self.body.bytes()
    }
}

/// Preserve an unexpected accepted owner without granting candidate dispatch.
pub struct NativeCandidateBodyHandoff<'request> {
    intake: NativeTerminalIntake<'request>,
    body: AcceptedBodyRepresentation,
}

impl<'request> NativeCandidateBodyHandoff<'request> {
    /// Return the unchanged intake and allocation to their original owner.
    pub fn into_parts(self) -> (NativeTerminalIntake<'request>, AcceptedBodyRepresentation) {
        (self.intake, self.body)
    }
}

/// Preserve a transport-owned failure with the original selected ingress.
pub struct BoundNativeCandidateReadFailure<'request> {
    intake: NativeTerminalIntake<'request>,
    failure: RequestBodyFailure,
}

impl BoundNativeCandidateReadFailure<'_> {
    /// Observe the original request without turning its failure into a response.
    pub const fn ingress(&self) -> &BoundIngress<'_> {
        self.intake.ingress()
    }

    /// Observe all fixed metadata without releasing the transport failure.
    pub const fn intake(&self) -> &NativeTerminalIntake<'_> {
        &self.intake
    }

    /// return the transport diagnostic without allowing it to be changed
    pub const fn failure(&self) -> RequestBodyFailure {
        self.failure
    }
}

/// a rejected frame releases no reader or accepted body
pub enum NativeCandidateRejection<'request> {
    Refused(BoundNativeTerminalRefusal<'request>),
    ReadFailed(BoundNativeCandidateReadFailure<'request>),
}

/// Release only a complete native representation or its exact existing owner.
pub enum NativeCandidateReadCompletion<'request> {
    Accepted(BoundNativeCandidateBody<'request>),
    Refused(BoundNativeTerminalRefusal<'request>),
    BodyHandoff(NativeCandidateBodyHandoff<'request>),
    ReadFailed(BoundNativeCandidateReadFailure<'request>),
}

impl<'request, D: BodyDecoder> BoundNativeCandidateReader<'request, D> {
    /// consume the candidate reader on its first rejected frame
    #[expect(
        clippy::result_large_err,
        reason = "a rejected frame retains its exact intake without an extra allocation"
    )]
    pub fn frame(
        mut self,
        frame: RequestBodyFrame<'_>,
    ) -> Result<Self, NativeCandidateRejection<'request>> {
        // the reader has already dropped partial bytes on either failure kind
        if let Err(failure) = self.reader.frame(frame) {
            return Err(classify_native_read_failure(self.intake, failure));
        }
        Ok(self)
    }

    /// Complete framing and normalize only failures owned by this native parser.
    pub fn end(self) -> NativeCandidateReadCompletion<'request> {
        let Self { intake, reader } = self;
        // successful completion still proves exact native ownership before dispatch
        match reader.end() {
            Ok(body) => {
                let accepted = body.accepted();
                if accepted.profile == BodyProfile::NativeCandidate
                    && accepted.parser_owner == BodyParserOwner::NativeRoute
                    && accepted.error_boundary == BodyErrorBoundary::NativeRoute
                    && accepted.bytes == body.bytes().len()
                {
                    NativeCandidateReadCompletion::Accepted(BoundNativeCandidateBody {
                        intake,
                        body,
                    })
                } else {
                    NativeCandidateReadCompletion::BodyHandoff(NativeCandidateBodyHandoff {
                        intake,
                        body,
                    })
                }
            }
            Err(failure) => match classify_native_read_failure(intake, failure) {
                NativeCandidateRejection::Refused(refusal) => {
                    NativeCandidateReadCompletion::Refused(refusal)
                }
                NativeCandidateRejection::ReadFailed(failure) => {
                    NativeCandidateReadCompletion::ReadFailed(failure)
                }
            },
        }
    }

    /// Preserve an interrupted transport failure without creating a parser response.
    pub fn interrupted(self) -> BoundNativeCandidateReadFailure<'request> {
        BoundNativeCandidateReadFailure {
            intake: self.intake,
            failure: self.reader.interrupted(),
        }
    }
}

/// normalize only candidate parser failures and retain broken framing with transport
fn classify_native_read_failure(
    intake: NativeTerminalIntake<'_>,
    failure: RequestBodyFailure,
) -> NativeCandidateRejection<'_> {
    // native admits only identity so a valid parser error comes from its native budget
    if let RequestBodyFailure::Decode(cause) = failure
        && let EarlyBodyError::Native(wire) = plan_early_body_error("POST", "/candidates", cause)
    {
        return NativeCandidateRejection::Refused(BoundNativeTerminalRefusal {
            intake,
            refusal: NativeTerminalRefusal::Parser(wire),
        });
    }
    NativeCandidateRejection::ReadFailed(BoundNativeCandidateReadFailure { intake, failure })
}

/// Prepare one exact owned ingress without accepting an independent selection proof.
pub fn prepare_native_terminal<'request, D: BodyDecoder>(
    intake: NativeTerminalIntake<'request>,
    make_decoder: impl FnOnce(ContentCoding) -> Result<D, DecodeFailure>,
) -> NativeTerminalPreparation<'request, D> {
    let selected_native = intake.ingress.selection().mount == IngressMount::NativeAutomatic;
    let preparation =
        prepare_request_body(&intake.ingress, intake.head(), intake.policy, make_decoder);
    // a nonnative owner retains both the original ingress and its preparation
    if !selected_native {
        return NativeTerminalPreparation::Handoff(NativeTerminalHandoff {
            intake,
            preparation,
        });
    }
    // only states produced from this exact owned native ingress can become selected
    match preparation {
        RequestBodyPreparation::NativeRefused(refusal) => {
            NativeTerminalPreparation::Refused(BoundNativeTerminalRefusal {
                intake,
                refusal: NativeTerminalRefusal::Gate(refusal),
            })
        }
        RequestBodyPreparation::NativeGuardBodyRefused(wire) => {
            NativeTerminalPreparation::Refused(BoundNativeTerminalRefusal {
                intake,
                refusal: NativeTerminalRefusal::CandidateGuard(wire),
            })
        }
        RequestBodyPreparation::ParserRefused(EarlyBodyError::Native(wire)) => {
            NativeTerminalPreparation::Refused(BoundNativeTerminalRefusal {
                intake,
                refusal: NativeTerminalRefusal::Parser(wire),
            })
        }
        RequestBodyPreparation::NativeBodyFree(permit) => {
            NativeTerminalPreparation::BodyFree(BoundNativeBodyFree { intake, permit })
        }
        RequestBodyPreparation::Read(reader) => {
            NativeTerminalPreparation::Candidate(BoundNativeCandidateReader { intake, reader })
        }
        preparation => NativeTerminalPreparation::Inconsistent(NativeTerminalHandoff {
            intake,
            preparation,
        }),
    }
}

/// Keep the three body-free service owners distinct while selecting only one.
pub struct NativeBodyFreeEffects<'effects, C, T, R> {
    pub config: &'effects mut C,
    pub status: &'effects mut T,
    pub revoke: &'effects mut R,
}

/// Distinguish a violated sealed endpoint invariant from physical output failure.
#[derive(Debug, Eq, PartialEq)]
pub enum NativeTerminalApplicationError<E> {
    InconsistentEndpoint,
    Output(NativeReportOutputError<E>),
}

/// run the selected body-free endpoint only while it still owns a writable reply
pub async fn run_native_body_free_terminal<'request, C, T, R, P, S>(
    selected: BoundNativeBodyFree<'request>,
    readiness: BodyOutputReadiness,
    ports: &P,
    effects: NativeBodyFreeEffects<'_, C, T, R>,
    sink: &mut S,
) -> Result<BodyErrorOutput<BoundNativeBodyFree<'request>>, NativeTerminalApplicationError<S::Error>>
where
    C: NativeConfigEffects,
    T: NativeStatusEffects,
    R: NativeRevokeEffects,
    P: NativeConfigurationPorts,
    S: BufferedResponseSink,
{
    // a body-free route can proceed with transport custody of any unread input
    match readiness {
        BodyOutputReadiness::TransportUnowned => return Ok(BodyErrorOutput::TransportUnowned),
        BodyOutputReadiness::DrainRequired => return Ok(BodyErrorOutput::AwaitDrain(selected)),
        BodyOutputReadiness::Drained | BodyOutputReadiness::WritableBeforeDrain => {}
    }
    let BoundNativeBodyFree { intake, permit } = selected;
    let endpoint = permit.endpoint();
    let ip = intake.ip;
    let authorization = intake.authorization;
    let trusted_origin = intake.trusted_origin;
    let freshness = intake.freshness;
    let strict_transport_security = intake.ingress.selection().strict_transport_security;
    // inspect the sealed subtype before consuming it in the exact dispatch path
    match endpoint {
        NativeBodyFreeEndpoint::Config => {
            let report = dispatch_native_config(
                permit,
                ip,
                authorization,
                trusted_origin,
                ports,
                effects.config,
            )
            .await
            .map_err(|_| NativeTerminalApplicationError::InconsistentEndpoint)?;
            write_native_config_read(report, freshness, strict_transport_security, sink)
                .map_err(NativeTerminalApplicationError::Output)
        }
        NativeBodyFreeEndpoint::Status => {
            let report = dispatch_native_status(permit, ip, authorization, effects.status)
                .await
                .map_err(|_| NativeTerminalApplicationError::InconsistentEndpoint)?;
            write_native_status_read(report, freshness, strict_transport_security, sink)
                .map_err(NativeTerminalApplicationError::Output)
        }
        NativeBodyFreeEndpoint::Revoke => {
            let report = dispatch_native_revoke(permit, ip, authorization, effects.revoke)
                .await
                .map_err(|_| NativeTerminalApplicationError::InconsistentEndpoint)?;
            write_native_revoke(report, freshness, strict_transport_security, sink)
                .map_err(NativeTerminalApplicationError::Output)
        }
    }?;
    Ok(BodyErrorOutput::Written)
}

/// Preserve an unexpected unowned report with its exact guarded ingress.
pub struct NativeCandidateTerminalHandoff<'request> {
    intake: NativeTerminalIntake<'request>,
    report: NativeCandidateDispatch,
}

impl<'request> NativeCandidateTerminalHandoff<'request> {
    /// Return the original intake and sealed unowned dispatch unchanged.
    pub fn into_parts(self) -> (NativeTerminalIntake<'request>, NativeCandidateDispatch) {
        (self.intake, self.report)
    }
}

/// Report whether the candidate emitted or retained its original response owner.
#[expect(
    clippy::large_enum_variant,
    reason = "the rare handoff preserves one exact ingress and body allocation without a second heap owner"
)]
pub enum NativeCandidateTerminalOutput<'request> {
    Written,
    Handoff(NativeCandidateTerminalHandoff<'request>),
}

/// dispatch one completed candidate only after the transport confirms writable drain
pub async fn run_native_candidate_terminal<'request, E, D, S>(
    selected: BoundNativeCandidateBody<'request>,
    drained: DrainedBodyOutput,
    decoder: &mut D,
    effects: &mut E,
    sink: &mut S,
) -> Result<NativeCandidateTerminalOutput<'request>, NativeTerminalApplicationError<S::Error>>
where
    E: NativeCandidateEffects,
    D: NativeCandidateDecoder,
    S: BufferedResponseSink,
{
    let BoundNativeCandidateBody { intake, body } = selected;
    let ip = intake.ip;
    let authorization = intake.authorization;
    let freshness = intake.freshness;
    let strict_transport_security = intake.ingress.selection().strict_transport_security;
    let report = dispatch_native_candidate(
        drained,
        body,
        intake.body.charset,
        ip,
        authorization,
        decoder,
        effects,
    )
    .await;
    let retained = write_native_candidate(report, freshness, strict_transport_security, sink)
        .map_err(NativeTerminalApplicationError::Output)?;
    // only an internal owner mismatch can return from the selected report writer
    Ok(match retained {
        Some(report) => NativeCandidateTerminalOutput::Handoff(NativeCandidateTerminalHandoff {
            intake,
            report,
        }),
        None => NativeCandidateTerminalOutput::Written,
    })
}

#[cfg(test)]
#[path = "native_terminal_application_tests.rs"]
mod tests;
