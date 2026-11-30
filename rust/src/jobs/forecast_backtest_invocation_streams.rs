//! collect canonical direct-backtest invocation digests from the existing estimator audit callback

use super::{
    forecast_backtest_audit::{ForecastBacktestDigestError, get_backtest_estimator_input_digest},
    forecast_backtest_comparison::BacktestInvocationDigests,
    forecast_backtest_history::BacktestCrossing,
    forecast_historical_estimator_held::ForecastHistoricalAuditSink,
    forecast_historical_sample_preparation::ForecastHistoricalAuditRef,
};

/// approved digest provider performs one exact per-invocation hash without external I/O
pub trait BacktestInvocationSha256 {
    type Error;
    /// hash one complete canonical estimator input
    fn sha256(&mut self, bytes: &[u8]) -> Result<[u8; 32], Self::Error>;
}

/// one independent streaming sha256 context from the approved runtime owner
pub trait BacktestSha256Stream {
    type Error;
    /// update the stream with the actual source byte fragment
    fn update(&mut self, bytes: &[u8]) -> Result<(), Self::Error>;
    /// consume the completed stream without a provisional digest
    fn finish(self) -> Result<[u8; 32], Self::Error>;
}

/// retain the three canonical independent invocation streams
pub struct BacktestInvocationStreams<S> {
    comparable: S,
    as_of: S,
    capacity: S,
    failed: bool,
}

/// a failed callback cannot publish partial invocation evidence
#[derive(Debug, Eq, PartialEq)]
pub enum BacktestInvocationStreamCompletionError<E> {
    FailedAudit,
    Digest(E),
}

impl<S: BacktestSha256Stream> BacktestInvocationStreams<S> {
    /// adopt three separately initialized provider contexts for one comparison side
    pub const fn new(comparable: S, as_of: S, capacity: S) -> Self {
        Self {
            comparable,
            as_of,
            capacity,
            failed: false,
        }
    }

    /// consume complete streams after a successful estimator sweep
    pub fn finish(
        self,
    ) -> Result<BacktestInvocationDigests, BacktestInvocationStreamCompletionError<S::Error>> {
        // a failed audit may already have changed one stream and must never publish a partial result
        if self.failed {
            return Err(BacktestInvocationStreamCompletionError::FailedAudit);
        }
        Ok(BacktestInvocationDigests {
            comparable: self
                .comparable
                .finish()
                .map_err(BacktestInvocationStreamCompletionError::Digest)?,
            as_of: self
                .as_of
                .finish()
                .map_err(BacktestInvocationStreamCompletionError::Digest)?,
            capacity: self
                .capacity
                .finish()
                .map_err(BacktestInvocationStreamCompletionError::Digest)?,
        })
    }
}

/// keep preparation, one-shot digest and streaming failures distinct
#[derive(Debug, Eq, PartialEq)]
pub enum BacktestInvocationAuditError<H, S> {
    Poisoned,
    Invocation(ForecastBacktestDigestError<H>),
    Number(js_number_text::Error),
    Stream(S),
}

/// bind the audit callback to the exact selected target and one comparison side
pub struct BacktestInvocationAuditSink<'a, H, S> {
    target: &'a BacktestCrossing,
    hasher: &'a mut H,
    streams: &'a mut BacktestInvocationStreams<S>,
}

impl<'a, H, S> BacktestInvocationAuditSink<'a, H, S> {
    /// borrow one actual target and the side-specific digest custody
    pub const fn new(
        target: &'a BacktestCrossing,
        hasher: &'a mut H,
        streams: &'a mut BacktestInvocationStreams<S>,
    ) -> Self {
        Self {
            target,
            hasher,
            streams,
        }
    }
}

impl<H, S> ForecastHistoricalAuditSink for BacktestInvocationAuditSink<'_, H, S>
where
    H: BacktestInvocationSha256,
    S: BacktestSha256Stream,
{
    type Error = BacktestInvocationAuditError<H::Error, S::Error>;

    /// reproduce the three source hash updates for the exact actual estimator invocation
    fn emit_historical_audit(
        &mut self,
        audit: ForecastHistoricalAuditRef<'_>,
    ) -> Result<(), Self::Error> {
        // stop accepting callbacks after any earlier audit or stream failure
        if self.streams.failed {
            return Err(BacktestInvocationAuditError::Poisoned);
        }
        let result = self.update_audit(audit);
        self.streams.failed = result.is_err();
        result
    }
}

impl<H, S> BacktestInvocationAuditSink<'_, H, S>
where
    H: BacktestInvocationSha256,
    S: BacktestSha256Stream,
{
    /// update the actual invocation streams in source order
    fn update_audit(
        &mut self,
        audit: ForecastHistoricalAuditRef<'_>,
    ) -> Result<(), BacktestInvocationAuditError<H::Error, S::Error>> {
        let digest = get_backtest_estimator_input_digest(&audit, self.target, |bytes| {
            self.hasher.sha256(bytes)
        })
        .map_err(BacktestInvocationAuditError::Invocation)?;
        let as_of = js_number_text::number_to_string(audit.as_of())
            .map_err(BacktestInvocationAuditError::Number)?;
        let capacity = js_number_text::number_to_string(audit.target_capacity())
            .map_err(BacktestInvocationAuditError::Number)?;
        // keep all rendering checks ahead of the first provider stream mutation
        self.streams
            .comparable
            .update(digest.as_bytes())
            .map_err(BacktestInvocationAuditError::Stream)?;
        self.streams
            .comparable
            .update(b"|")
            .map_err(BacktestInvocationAuditError::Stream)?;
        self.streams
            .as_of
            .update(as_of.as_str().as_bytes())
            .map_err(BacktestInvocationAuditError::Stream)?;
        self.streams
            .as_of
            .update(b"|")
            .map_err(BacktestInvocationAuditError::Stream)?;
        self.streams
            .capacity
            .update(capacity.as_str().as_bytes())
            .map_err(BacktestInvocationAuditError::Stream)?;
        self.streams
            .capacity
            .update(b"|")
            .map_err(BacktestInvocationAuditError::Stream)?;
        Ok(())
    }
}
