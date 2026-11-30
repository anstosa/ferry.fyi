//! Retain only complete admitted representation bytes for route-local processing.

use super::{
    body_policy::{CompletedBody, ContentCoding},
    ingress_body_handoff::{AcceptedIngressBody, IngressBodyBudget, IngressBodyRefusal},
};

/// No parser, signer or logger can borrow partial body bytes from this buffer.
pub struct BoundedBodyBuffer {
    budget: IngressBodyBudget,
    bytes: Vec<u8>,
}

/// The complete representation and its already selected error/decoder ownership.
pub struct AcceptedBodyRepresentation {
    accepted: AcceptedIngressBody,
    completed: CompletedBody,
}

impl BoundedBodyBuffer {
    /// Attach an already admitted route budget without preallocating a declared length.
    pub const fn new(budget: IngressBodyBudget) -> Self {
        Self {
            budget,
            bytes: Vec::new(),
        }
    }

    /// Select the bounded transport codec before supplying its representation chunks.
    pub const fn coding(&self) -> ContentCoding {
        self.budget.coding()
    }

    /// Charge identity or already decoded representation bytes before retaining them.
    pub fn append_representation(&mut self, chunk: &[u8]) -> Result<(), IngressBodyRefusal> {
        // on first refusal release the whole candidate without exposing its prefix
        if let Err(refusal) = self.budget.charge(chunk.len()) {
            self.bytes = Vec::new();
            return Err(refusal);
        }
        let required = self.bytes.len() + chunk.len();
        // keep growth amortized but never request an allocation beyond the route limit
        if required > self.bytes.capacity() {
            let target = required.max(
                self.bytes
                    .capacity()
                    .saturating_mul(2)
                    .min(self.budget.profile().limit()),
            );
            self.bytes.reserve_exact(target - self.bytes.len());
        }
        self.bytes.extend_from_slice(chunk);
        Ok(())
    }

    /// releases exact bytes only after terminal validation
    pub fn finish(self) -> Result<AcceptedBodyRepresentation, IngressBodyRefusal> {
        let (accepted, completed) = self.budget.finish_owned(self.bytes)?;
        Ok(AcceptedBodyRepresentation {
            accepted,
            completed,
        })
    }
}

impl AcceptedBodyRepresentation {
    /// Inspect complete parser ownership without releasing representation bytes.
    pub const fn accepted(&self) -> AcceptedIngressBody {
        self.accepted
    }

    /// borrows exact admitted bytes without rewriting
    pub fn bytes(&self) -> &[u8] {
        self.completed.bytes()
    }

    /// preserves selected ownership while releasing bytes
    pub fn into_parts(self) -> (AcceptedIngressBody, Vec<u8>) {
        (self.accepted, self.completed.into_bytes())
    }

    /// preserves completed body authority for a typed consumer
    pub fn into_validated_parts(self) -> (AcceptedIngressBody, CompletedBody) {
        (self.accepted, self.completed)
    }
}

#[cfg(test)]
#[path = "bounded_body_buffer_tests.rs"]
mod tests;
