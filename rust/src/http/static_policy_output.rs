//! deliver finalized static policy and automatic options responses to the held output sink.

use super::{
    buffered_response::{BufferedPlan, ContentLengthPlan},
    buffered_response_writer::{
        BufferedHeaderName as Name, BufferedHeaderOperation as Operation,
        BufferedHeaderValue as Value, BufferedResponseHeaders, BufferedResponseSink,
        write_buffered_response,
    },
    cache::CacheHeaders,
    public_terminal_output::finalized,
    static_asset_output::outer_headers,
    static_policy_documents::{
        StaticOptions, StaticPolicyFailure, StaticPolicyOutcome, StaticPolicyQuota,
    },
    web_body_error_application::write_policy_error_entity,
};

/// borrowed quota fields retained separately for typed output composition.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct StaticQuotaHeaderProjection<'quota> {
    pub(crate) rate_limit: Option<&'quota str>,
    pub(crate) rate_limit_policy: Option<&'quota str>,
    pub(crate) retry_after_secs: Option<u64>,
}

/// project existing static quota fields without combining or allocating header values.
pub(crate) fn static_quota_headers(quota: &StaticPolicyQuota) -> StaticQuotaHeaderProjection<'_> {
    StaticQuotaHeaderProjection {
        rate_limit: quota.rate_limit.as_deref(),
        rate_limit_policy: quota.rate_limit_policy.as_deref(),
        retry_after_secs: quota.retry_after_secs,
    }
}

/// preserve the two nonterminal policy outcomes without writing transport state.
pub enum StaticPolicyWriteOutcome<'outcome, E> {
    Written,
    Continue,
    Forward {
        failure: &'outcome StaticPolicyFailure<E>,
        cache: CacheHeaders,
        quota: &'outcome StaticPolicyQuota,
    },
}

impl<E> StaticPolicyOutcome<E> {
    /// Complete a real policy error with its installed cache and rate headers.
    pub(super) fn write_forward<S: BufferedResponseSink>(
        &self,
        method: &str,
        hsts: Option<&str>,
        can_finish: impl FnOnce(&StaticPolicyFailure<E>) -> bool,
        sink: &mut S,
    ) -> Result<bool, S::Error> {
        let Self::Forward {
            failure,
            cache,
            quota,
        } = self
        else {
            return Ok(false);
        };
        // unconfigured providers stay with the outer owner
        if !can_finish(failure) {
            return Ok(false);
        }
        sink.status(500)?;
        outer_headers(*cache, hsts, sink)?;
        // retain fields already installed by the dedicated policy limiter
        for (name, value) in [
            (Name::RateLimit, quota.rate_limit.as_deref()),
            (Name::RateLimitPolicy, quota.rate_limit_policy.as_deref()),
        ] {
            if let Some(value) = value {
                sink.append(name, Value::Text(value))?;
            }
        }
        if let Some(delay) = quota.retry_after_secs {
            sink.set(Name::RetryAfter, Value::Seconds(delay))?;
        }
        write_policy_error_entity(method, sink)?;
        Ok(true)
    }

    /// write one terminal policy response or return its existing nonterminal owner unchanged.
    pub fn write<S: BufferedResponseSink>(
        &self,
        strict_transport_security: Option<&str>,
        sink: &mut S,
    ) -> Result<StaticPolicyWriteOutcome<'_, E>, S::Error> {
        match self {
            Self::Continue => Ok(StaticPolicyWriteOutcome::Continue),
            Self::Forward {
                failure,
                cache,
                quota,
            } => Ok(StaticPolicyWriteOutcome::Forward {
                failure,
                cache: *cache,
                quota,
            }),
            Self::Options(options) => {
                options.write(
                    &StaticPolicyQuota::default(),
                    strict_transport_security,
                    sink,
                )?;
                Ok(StaticPolicyWriteOutcome::Written)
            }
            Self::Send {
                status,
                cache,
                quota,
                content_type,
                etag,
                content_length,
                body,
            } => {
                write_static_response(
                    sink,
                    StaticResponseFields {
                        cache: *cache,
                        quota,
                        strict_transport_security,
                        content_type: *content_type,
                        x_content_type_options: None,
                        allow: None,
                    },
                    finalized(*status, etag.as_deref(), *content_length, body.as_deref()),
                )?;
                Ok(StaticPolicyWriteOutcome::Written)
            }
        }
    }
}

impl StaticOptions {
    /// write static-router automatic options with its selected policy or browser quota.
    pub fn write<S: BufferedResponseSink>(
        &self,
        quota: &StaticPolicyQuota,
        strict_transport_security: Option<&str>,
        sink: &mut S,
    ) -> Result<(), S::Error> {
        write_static_response(
            sink,
            StaticResponseFields {
                cache: self.cache,
                quota,
                strict_transport_security,
                content_type: Some(Self::CONTENT_TYPE),
                x_content_type_options: Some(Self::CONTENT_TYPE_OPTIONS),
                allow: Some(Self::ALLOW),
            },
            BufferedPlan {
                status: Self::STATUS,
                etag: None,
                content_length: ContentLengthPlan::Set(Self::CONTENT_LENGTH),
                strip_content_type: false,
                strip_transfer_encoding: false,
                body: Some(Self::ALLOW.as_bytes()),
            },
        )
    }
}

/// retained static headers before the finalized entity plan is written.
struct StaticResponseFields<'headers> {
    cache: CacheHeaders,
    quota: &'headers StaticPolicyQuota,
    strict_transport_security: Option<&'headers str>,
    content_type: Option<&'headers str>,
    x_content_type_options: Option<&'headers str>,
    allow: Option<&'headers str>,
}

/// compose typed static cache, quota and entity fields in installed output order.
fn write_static_response<S: BufferedResponseSink>(
    sink: &mut S,
    fields: StaticResponseFields<'_>,
    plan: BufferedPlan<'_, '_>,
) -> Result<(), S::Error> {
    let quota = static_quota_headers(fields.quota);
    let quota_additional = [
        quota
            .rate_limit
            .map(|value| Operation::Append(Name::RateLimit, Value::Text(value))),
        quota
            .rate_limit_policy
            .map(|value| Operation::Append(Name::RateLimitPolicy, Value::Text(value))),
    ];
    let additional = [
        fields
            .allow
            .map(|value| Operation::Set(Name::Allow, Value::Text(value))),
        quota_additional[0],
        quota_additional[1],
    ];
    write_buffered_response(
        sink,
        BufferedResponseHeaders {
            cache: fields.cache,
            allow_origin: None,
            strict_transport_security: fields.strict_transport_security,
            vary_append: &[],
            rate: &[],
            nested_rate: &[],
            retry_after: quota.retry_after_secs,
            www_authenticate: None,
            robots: None,
            content_disposition: None,
            content_type: fields.content_type,
            x_content_type_options: fields.x_content_type_options,
            additional: &additional,
        },
        plan,
    )
}

#[cfg(test)]
#[path = "static_policy_output_tests.rs"]
mod tests;
