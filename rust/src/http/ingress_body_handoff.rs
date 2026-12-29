//! Typed handoff from pure ingress selection to bounded body admission.

use super::{
    body_policy::{
        self, BodyAdmission, BodyBudget, BodyMeta, BodyProfile, BodyRefusal, CompletedBody,
        ContentCoding, DeclaredLength,
    },
    ingress_dispatch::{ApiErrorBoundary, IngressBody, IngressMount, IngressSelection},
    native_ingress_gate::NativeCandidatePermit,
};

/// Owns reading bytes after its exact top-level or nested parser was selected.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BodyParserOwner {
    Global,
    AdReportRoute,
    NativeRoute,
    RevenueCatRoute,
}

/// Owns normalization of a parser refusal after error-mode mount matching.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BodyErrorBoundary {
    OrdinaryApi,
    NativeRoute,
    OuterDefault,
}

/// Names the effect that must precede a route-local parser.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RouteLocalRequirement {
    NativeTransportAndOrigin,
    RevenueCatRateLimit,
}

/// Carries exact route-local selection without granting body-read authority.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RouteLocalBodyCapability {
    profile: BodyProfile,
    parser_owner: BodyParserOwner,
    error_boundary: BodyErrorBoundary,
    requirement: RouteLocalRequirement,
}

/// Rejects a permit paired with a different selected route-local parser.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RouteLocalBindError {
    CapabilityMismatch,
}

impl RouteLocalBodyCapability {
    /// Expose the already selected profile for the owning route adapter.
    pub const fn profile(&self) -> BodyProfile {
        self.profile
    }

    /// Expose the maximum decoded representation size without admitting bytes.
    pub const fn limit(&self) -> usize {
        self.profile.limit()
    }

    /// Identify which nested route owns reading body bytes.
    pub const fn parser_owner(&self) -> BodyParserOwner {
        self.parser_owner
    }

    /// Identify which route-local guard still owns sequencing.
    pub const fn requirement(&self) -> RouteLocalRequirement {
        self.requirement
    }

    /// Identify the route-local error envelope without invoking it.
    pub const fn error_boundary(&self) -> BodyErrorBoundary {
        self.error_boundary
    }

    /// Admit transport framing only for the already rate-admitted raw webhook owner.
    pub(super) fn bind_revenuecat_framing(
        self,
        budget: BodyBudget,
    ) -> Result<IngressBodyBudget, RouteLocalBindError> {
        // never relabel a native or unrelated parser as a webhook framing budget
        if self.profile != BodyProfile::RevenueCatRaw
            || self.parser_owner != BodyParserOwner::RevenueCatRoute
            || self.error_boundary != BodyErrorBoundary::OrdinaryApi
            || self.requirement != RouteLocalRequirement::RevenueCatRateLimit
            || budget.profile() != BodyProfile::RevenueCatRaw
        {
            return Err(RouteLocalBindError::CapabilityMismatch);
        }
        Ok(IngressBodyBudget {
            profile: self.profile,
            parser_owner: self.parser_owner,
            error_boundary: self.error_boundary,
            budget,
        })
    }
}

/// Bind only a native permit's checked body result to its selected budget.
pub(super) fn bind_native_admission(
    capability: RouteLocalBodyCapability,
    permit: NativeCandidatePermit<'_>,
) -> Result<IngressBodyAdmission, RouteLocalBindError> {
    // fail closed if another route-local capability reaches the native bridge
    if capability.profile != BodyProfile::NativeCandidate
        || capability.parser_owner != BodyParserOwner::NativeRoute
        || capability.error_boundary != BodyErrorBoundary::NativeRoute
        || capability.requirement != RouteLocalRequirement::NativeTransportAndOrigin
    {
        return Err(RouteLocalBindError::CapabilityMismatch);
    }
    let admitted = permit.checked_body();
    // a successful permit cannot relabel a budget admitted for another parser
    if matches!(
        &admitted,
        Ok(BodyAdmission::Read(budget)) if budget.profile() != BodyProfile::NativeCandidate
    ) {
        return Err(RouteLocalBindError::CapabilityMismatch);
    }
    Ok(normalize_admission(
        capability.profile,
        capability.parser_owner,
        capability.error_boundary,
        admitted,
    ))
}

/// Grants immediate admission only where no route-local guard remains.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ImmediateBodyCapability {
    profile: BodyProfile,
    parser_owner: BodyParserOwner,
    error_boundary: BodyErrorBoundary,
}

impl ImmediateBodyCapability {
    /// Expose the selected parser profile.
    pub const fn profile(&self) -> BodyProfile {
        self.profile
    }

    /// Expose the maximum decoded representation size.
    pub const fn limit(&self) -> usize {
        self.profile.limit()
    }

    /// Identify which selected middleware owns reading body bytes.
    pub const fn parser_owner(&self) -> BodyParserOwner {
        self.parser_owner
    }

    /// Expose the boundary that owns any admission or streaming refusal.
    pub const fn error_boundary(&self) -> BodyErrorBoundary {
        self.error_boundary
    }

    /// Admit metadata and create a budget before a decoder receives bytes.
    pub fn admit(self, meta: BodyMeta<'_>) -> IngressBodyAdmission {
        normalize_admission(
            self.profile,
            self.parser_owner,
            self.error_boundary,
            body_policy::admit(self.profile, meta),
        )
    }
}

/// Retain the selected boundary across every body-policy outcome.
fn normalize_admission(
    profile: BodyProfile,
    parser_owner: BodyParserOwner,
    error_boundary: BodyErrorBoundary,
    admitted: Result<BodyAdmission, BodyRefusal>,
) -> IngressBodyAdmission {
    // preserve parser fallthrough, budget and refusal as distinct capabilities
    match admitted {
        Ok(BodyAdmission::Unselected) => IngressBodyAdmission::Unselected {
            profile,
            parser_owner,
            error_boundary,
        },
        Ok(BodyAdmission::Read(budget)) => IngressBodyAdmission::Read(IngressBodyBudget {
            profile,
            parser_owner,
            error_boundary,
            budget,
        }),
        Err(reason) => IngressBodyAdmission::Refused(IngressBodyRefusal {
            profile,
            parser_owner,
            error_boundary,
            reason,
        }),
    }
}

/// Result of connecting a complete ingress selection to its parser owner.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IngressBodyPlan {
    NoParser,
    Immediate(ImmediateBodyCapability),
    RouteLocal(RouteLocalBodyCapability),
    InconsistentSelection,
}

/// Result of immediate admission before any representation bytes are decoded.
#[derive(Debug)]
pub enum IngressBodyAdmission {
    Unselected {
        profile: BodyProfile,
        parser_owner: BodyParserOwner,
        error_boundary: BodyErrorBoundary,
    },
    Read(IngressBodyBudget),
    Refused(IngressBodyRefusal),
}

/// Binds one selected parser refusal to its owning response boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IngressBodyRefusal {
    pub profile: BodyProfile,
    pub parser_owner: BodyParserOwner,
    pub error_boundary: BodyErrorBoundary,
    pub reason: BodyRefusal,
}

/// Holds the representation budget that must be charged before forwarding.
#[derive(Debug)]
pub struct IngressBodyBudget {
    profile: BodyProfile,
    parser_owner: BodyParserOwner,
    error_boundary: BodyErrorBoundary,
    budget: BodyBudget,
}

impl IngressBodyBudget {
    /// Expose the selected bounded decoder coding.
    pub const fn coding(&self) -> ContentCoding {
        self.budget.coding()
    }

    /// Use the admitted head's wire length without accepting a separate declaration.
    pub const fn wire_length(&self) -> DeclaredLength {
        self.budget.wire_length()
    }

    /// Expose the selected profile without releasing the budget.
    pub const fn profile(&self) -> BodyProfile {
        self.profile
    }

    /// Expose the selected parser owner without releasing the budget.
    pub const fn parser_owner(&self) -> BodyParserOwner {
        self.parser_owner
    }

    /// Expose the refusal boundary without releasing the budget.
    pub const fn error_boundary(&self) -> BodyErrorBoundary {
        self.error_boundary
    }

    /// Charge one decoded representation chunk before it can be forwarded.
    pub fn charge(&mut self, bytes: usize) -> Result<(), IngressBodyRefusal> {
        self.budget
            .charge(bytes)
            .map_err(|reason| IngressBodyRefusal {
                profile: self.profile,
                parser_owner: self.parser_owner,
                error_boundary: self.error_boundary,
                reason,
            })
    }

    /// Release only a complete accepted representation byte count.
    pub fn finish(self) -> Result<AcceptedIngressBody, IngressBodyRefusal> {
        self.budget
            .finish()
            .map(|bytes| AcceptedIngressBody {
                profile: self.profile,
                parser_owner: self.parser_owner,
                error_boundary: self.error_boundary,
                bytes,
            })
            .map_err(|reason| IngressBodyRefusal {
                profile: self.profile,
                parser_owner: self.parser_owner,
                error_boundary: self.error_boundary,
                reason,
            })
    }

    /// releases one validated owned representation and its ingress proof
    pub fn finish_owned(
        self,
        bytes: Vec<u8>,
    ) -> Result<(AcceptedIngressBody, CompletedBody), IngressBodyRefusal> {
        let profile = self.profile;
        let parser_owner = self.parser_owner;
        let error_boundary = self.error_boundary;
        self.budget
            .finish_owned(bytes)
            .map(|completed| {
                (
                    AcceptedIngressBody {
                        profile,
                        parser_owner,
                        error_boundary,
                        bytes: completed.bytes().len(),
                    },
                    completed,
                )
            })
            .map_err(|reason| IngressBodyRefusal {
                profile,
                parser_owner,
                error_boundary,
                reason,
            })
    }
}

/// Proof that the complete representation stayed within its selected budget.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AcceptedIngressBody {
    pub profile: BodyProfile,
    pub parser_owner: BodyParserOwner,
    pub error_boundary: BodyErrorBoundary,
    pub bytes: usize,
}

/// Select immediate admission or a still-guarded route-local capability.
pub fn prepare_body(selection: &IngressSelection) -> IngressBodyPlan {
    // body-free routes grant no parser authority regardless of terminal owner
    if selection.body == IngressBody::None {
        return IngressBodyPlan::NoParser;
    }
    // accept only combinations produced by the top-level dispatcher
    match (
        &selection.mount,
        selection.body,
        selection.api_error_boundary,
    ) {
        (
            IngressMount::OrdinaryApi(_),
            IngressBody::Verified(profile @ (BodyProfile::AdsJson | BodyProfile::CommonJson | BodyProfile::NotificationsJson)),
            ApiErrorBoundary::Ordinary,
        ) => IngressBodyPlan::Immediate(ImmediateBodyCapability {
            profile,
            parser_owner: BodyParserOwner::Global,
            error_boundary: BodyErrorBoundary::OrdinaryApi,
        }),
        (
            IngressMount::WebStaticFallback,
            IngressBody::Verified(BodyProfile::CommonJson),
            ApiErrorBoundary::None,
        ) => IngressBodyPlan::Immediate(ImmediateBodyCapability {
            profile: BodyProfile::CommonJson,
            parser_owner: BodyParserOwner::Global,
            error_boundary: BodyErrorBoundary::OuterDefault,
        }),
        (IngressMount::AdReport, IngressBody::AdReportJson, ApiErrorBoundary::None) => {
            IngressBodyPlan::Immediate(ImmediateBodyCapability {
                profile: BodyProfile::AdReportJson,
                parser_owner: BodyParserOwner::AdReportRoute,
                error_boundary: BodyErrorBoundary::OuterDefault,
            })
        }
        (
            IngressMount::NativeAutomatic,
            IngressBody::Verified(BodyProfile::NativeCandidate),
            ApiErrorBoundary::None,
        ) => IngressBodyPlan::RouteLocal(RouteLocalBodyCapability {
            profile: BodyProfile::NativeCandidate,
            parser_owner: BodyParserOwner::NativeRoute,
            error_boundary: BodyErrorBoundary::NativeRoute,
            requirement: RouteLocalRequirement::NativeTransportAndOrigin,
        }),
        (
            IngressMount::RevenueCatWebhook,
            IngressBody::Verified(BodyProfile::RevenueCatRaw),
            ApiErrorBoundary::None,
        ) => IngressBodyPlan::RouteLocal(RouteLocalBodyCapability {
            profile: BodyProfile::RevenueCatRaw,
            parser_owner: BodyParserOwner::RevenueCatRoute,
            error_boundary: BodyErrorBoundary::OrdinaryApi,
            requirement: RouteLocalRequirement::RevenueCatRateLimit,
        }),
        _ => IngressBodyPlan::InconsistentSelection,
    }
}
