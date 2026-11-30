//! Actual RevenueCat list pagination and normalized subscription source; physical HTTP is held.

use super::{
    revenuecat_subscription_normalization::{
        RevenueCatScalarRuntime, normalize_revenuecat_subscription,
    },
    supporter_reconcile_projection::ReconcileSubscription,
    supporter_runtime_read::AuthorityJson,
};
use crate::contract::generated_supporter::SupporterEnvironment;
use std::{fmt, future::Future};

#[path = "../../spikes/js_whitespace.rs"]
mod js_whitespace;

pub const REVENUECAT_ORIGIN: &str = "https://api.revenuecat.com";
pub const REVENUECAT_PAGE_LIMIT: usize = 100;
pub const REVENUECAT_TIMEOUT_MILLIS: u64 = 10_000;

/// Preserve a private selected request credential without permitting incidental diagnostics.
pub struct RevenueCatRequestSecret(String);
impl RevenueCatRequestSecret {
    /// Borrow the selected value only for the actual held HTTP authorization header.
    pub fn expose_for_transport(&self) -> &str {
        &self.0
    }
}
impl fmt::Debug for RevenueCatRequestSecret {
    /// Never display the selected bearer credential.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("[redacted]")
    }
}

#[derive(Debug)]
pub struct RevenueCatListRequest {
    pub url: String,
    pub method: &'static str,
    pub accept: &'static str,
    pub authorization: RevenueCatRequestSecret,
    pub timeout_millis: u64,
}

/// Retain the response and its original timeout signal through the JSON read.
pub trait RevenueCatListResponse: Send {
    type Error: Send;
    /// Read the actual HTTP status before deciding whether to parse a body.
    fn status(&self) -> u16;
    /// Decode JSON only for a successful non-404 response.
    fn json(self) -> impl Future<Output = Result<AuthorityJson, Self::Error>> + Send;
}

pub trait RevenueCatSubscriptionSource: RevenueCatScalarRuntime + Send
where
    Self::Error: Send,
{
    type Response: RevenueCatListResponse<Error = Self::Error>;
    /// Read the exact raw project environment value once for the list operation.
    fn project_id_value(&mut self) -> Option<String>;
    /// Read the exact raw secret environment value independently for every page.
    fn secret_value(&mut self) -> Option<String>;
    /// Start one fixed-origin held request; all physical transport/TLS remains outside this module.
    fn fetch(
        &mut self,
        request: RevenueCatListRequest,
    ) -> impl Future<Output = Result<Self::Response, Self::Error>> + Send;
    /// Parse only starting_after through the actual URL authority; never fetch a returned URL.
    fn starting_after_from_url(&mut self, value: &str, base: &'static str) -> Option<String>;
}

#[derive(Debug, PartialEq)]
pub enum RevenueCatListError<E> {
    MissingProject,
    MissingSecret { page: usize },
    Fetch { page: usize, error: E },
    Status { page: usize, status: u16 },
    Json { page: usize, error: E },
    Normalize { page: usize, error: E },
}

/// Read decoded provider properties without interpreting a returned URL as a request destination.
fn field<'a>(value: &'a AuthorityJson, key: &str) -> Option<&'a AuthorityJson> {
    match value {
        AuthorityJson::Object(entries) => entries
            .iter()
            .rev()
            .find_map(|(name, value)| (name == key).then_some(value)),
        _ => None,
    }
}

/// Match source JavaScript truthiness for decoded JSON response values.
fn truthy(value: &AuthorityJson) -> bool {
    match value {
        AuthorityJson::Null => false,
        AuthorityJson::Boolean(value) => *value,
        AuthorityJson::Number(value) => *value != 0.0 && !value.is_nan(),
        AuthorityJson::String(value) => !value.is_empty(),
        AuthorityJson::Array(_) | AuthorityJson::Object(_) => true,
    }
}

/// Apply the required source environment trim and presence check.
fn required(value: Option<String>) -> Option<String> {
    value
        .map(|value| {
            value
                .trim_matches(js_whitespace::is_js_whitespace)
                .to_owned()
        })
        .filter(|value| !value.is_empty())
}

/// Encode source path components and form query values with their distinct JS safe sets.
fn encode(value: &str, form: bool) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut encoded = String::new();
    // form encoding preserves only its own safe set and represents space as '+'
    for byte in value.bytes() {
        let safe = byte.is_ascii_alphanumeric()
            || if form {
                matches!(byte, b'*' | b'-' | b'.' | b'_')
            } else {
                matches!(
                    byte,
                    b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
                )
            };
        if safe {
            encoded.push(byte as char);
        } else if form && byte == b' ' {
            encoded.push('+');
        } else {
            encoded.push('%');
            encoded.push(HEX[(byte >> 4) as usize] as char);
            encoded.push(HEX[(byte & 15) as usize] as char);
        }
    }
    encoded
}

/// Preserve the source bounded identifier check in UTF-16 code units.
fn identifier(value: &str) -> Option<String> {
    (!value.is_empty() && value.encode_utf16().count() <= 512).then(|| value.to_owned())
}

/// Decode a cursor without following the provider's returned next_page URL.
fn cursor<R: RevenueCatSubscriptionSource>(
    runtime: &mut R,
    value: Option<&AuthorityJson>,
) -> Option<String>
where
    R::Error: Send,
{
    match value {
        Some(value @ AuthorityJson::Object(_)) => match field(value, "starting_after") {
            Some(AuthorityJson::String(text)) => identifier(text),
            _ => None,
        },
        // the source isObject includes arrays, whose JSON form has no starting_after property
        Some(AuthorityJson::Array(_)) => None,
        Some(AuthorityJson::String(text))
            if !text.is_empty() && text.encode_utf16().count() <= 4096 =>
        {
            runtime
                .starting_after_from_url(text, REVENUECAT_ORIGIN)
                .and_then(|value| identifier(&value))
        }
        _ => None,
    }
}

/// Read every authorized environment page in source order, capped at the original page count.
pub async fn list_revenuecat_subscriptions<R: RevenueCatSubscriptionSource>(
    runtime: &mut R,
    app_user_id: &str,
    environment: SupporterEnvironment,
) -> Result<Vec<ReconcileSubscription>, RevenueCatListError<R::Error>>
where
    R::Error: Send,
{
    let project =
        required(runtime.project_id_value()).ok_or(RevenueCatListError::MissingProject)?;
    let project = encode(&project, false);
    let customer = encode(app_user_id, false);
    let mut subscriptions = Vec::new();
    let mut next: Option<String> = None;
    // the source retains duplicate pages/rows and stops after exactly 100 requests
    for page in 0..REVENUECAT_PAGE_LIMIT {
        let mut url = format!(
            "{REVENUECAT_ORIGIN}/v2/projects/{project}/customers/{customer}/subscriptions?environment={}&limit={REVENUECAT_PAGE_LIMIT}",
            environment.as_str()
        );
        if let Some(value) = next.as_deref() {
            url.push_str("&starting_after=");
            url.push_str(&encode(value, true));
        }
        let secret =
            required(runtime.secret_value()).ok_or(RevenueCatListError::MissingSecret { page })?;
        let response = runtime
            .fetch(RevenueCatListRequest {
                url,
                method: "GET",
                accept: "application/json",
                authorization: RevenueCatRequestSecret(format!("Bearer {secret}")),
                timeout_millis: REVENUECAT_TIMEOUT_MILLIS,
            })
            .await
            .map_err(|error| RevenueCatListError::Fetch { page, error })?;
        let status = response.status();
        // even a later 404 discards all previously collected subscriptions in the source
        if status == 404 {
            return Ok(Vec::new());
        }
        if !(200..300).contains(&status) {
            return Err(RevenueCatListError::Status { page, status });
        }
        let value = response
            .json()
            .await
            .map_err(|error| RevenueCatListError::Json { page, error })?;
        // source returns [] on any falsy decoded response
        if !truthy(&value) {
            return Ok(Vec::new());
        }
        if let Some(AuthorityJson::Array(items)) = field(&value, "items") {
            for item in items {
                if let Some(subscription) = normalize_revenuecat_subscription(runtime, item)
                    .map_err(|error| RevenueCatListError::Normalize { page, error })?
                {
                    subscriptions.push(subscription);
                }
            }
        }
        next = cursor(runtime, field(&value, "next_page"));
        if next.is_none() {
            break;
        }
    }
    Ok(subscriptions)
}

#[cfg(test)]
#[path = "revenuecat_subscriptions_source_tests.rs"]
mod tests;
