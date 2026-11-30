//! Process-local rate limit accounting and draft-8 response metadata.

use std::collections::{HashMap, hash_map::Entry};
use std::fmt;
use std::hash::Hash;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use super::api_policy::ApiClass;

const SECOND_MS: u64 = 1_000;
const MINUTE_MS: u64 = 60 * SECOND_MS;
const DAY_MS: u64 = 24 * 60 * MINUTE_MS;
const IPV6_PREFIX: u8 = 56;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LimitPolicy {
    pub identifier: &'static str,
    pub environment_variable: &'static str,
    pub default_limit: u64,
    pub window_ms: u64,
}

/// Returns the five installed ordinary policy limits, leaving other routes to their owners.
pub const fn ordinary_limit(route: ApiClass) -> Option<LimitPolicy> {
    let (identifier, environment_variable, default_limit) = match route {
        ApiClass::PaidProvider => ("paid-provider", "API_PAID_PROVIDER_LIMIT", 15),
        ApiClass::AdMeasurement => ("ad-measurement", "API_AD_MEASUREMENT_LIMIT", 240),
        ApiClass::AnonymousRead => ("anonymous-read", "API_ANONYMOUS_READ_LIMIT", 600),
        ApiClass::SensitiveLookup => ("sensitive-lookup", "API_SENSITIVE_LOOKUP_LIMIT", 30),
        ApiClass::UpstreamRefresh => ("upstream-refresh", "API_UPSTREAM_REFRESH_LIMIT", 10),
        ApiClass::Ota | ApiClass::Authenticated | ApiClass::AutomaticNative => return None,
    };
    Some(LimitPolicy {
        identifier,
        environment_variable,
        default_limit,
        window_ms: MINUTE_MS,
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeLimit {
    EnrollmentBurst,
    EnrollmentDaily,
    IpBurst,
    IpDaily,
}

impl NativeLimit {
    /// Retains the distinct native identifiers, budgets and window lengths.
    pub const fn policy(self) -> LimitPolicy {
        let (identifier, environment_variable, default_limit, window_ms) = match self {
            Self::EnrollmentBurst => (
                "automatic-native-enrollment-burst",
                "AUTOMATIC_NATIVE_ENROLLMENT_BURST_LIMIT",
                30,
                MINUTE_MS,
            ),
            Self::EnrollmentDaily => (
                "automatic-native-enrollment-daily",
                "AUTOMATIC_NATIVE_ENROLLMENT_DAILY_LIMIT",
                500,
                DAY_MS,
            ),
            Self::IpBurst => (
                "automatic-native-ip-burst",
                "AUTOMATIC_NATIVE_IP_BURST_LIMIT",
                120,
                MINUTE_MS,
            ),
            Self::IpDaily => (
                "automatic-native-ip-daily",
                "AUTOMATIC_NATIVE_IP_DAILY_LIMIT",
                2_000,
                DAY_MS,
            ),
        };
        LimitPolicy {
            identifier,
            environment_variable,
            default_limit,
            window_ms,
        }
    }
}

impl LimitPolicy {
    /// Applies the original positive-safe-integer rule once at limiter construction.
    pub fn configured_limit(self, value: Option<&str>) -> u64 {
        value
            .and_then(positive_js_integer)
            .unwrap_or(self.default_limit)
    }
}

/// Uses ECMAScript whitespace and accepts Number's radix or decimal notation.
fn positive_js_integer(input: &str) -> Option<u64> {
    let value = super::js_safe_integer::js_safe_integer(input)?;
    (value > 0).then_some(value as u64)
}

/// A limiter key formed only from the address already selected by trusted ingress.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum IpPartition {
    V4(Ipv4Addr),
    V6Prefix56(Ipv6Addr),
}

impl IpPartition {
    /// Matches plain, mapped, compatible dotted, and native IPv6 key grouping.
    pub fn from_trusted_text(text: &str) -> Option<Self> {
        let (address, zone) = text
            .split_once('%')
            .map_or((text, None), |(address, zone)| (address, Some(zone)));
        // the interface suffix is valid only on ipv6 and is never part of the key
        if zone.is_some_and(|zone| {
            !address.contains(':')
                || zone.is_empty()
                || !zone
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b':'))
        }) {
            return None;
        }
        match address.parse::<IpAddr>().ok()? {
            IpAddr::V4(ip) => Some(Self::V4(ip)),
            IpAddr::V6(ip) => {
                // mapped hexadecimal and dotted spellings share the plain IPv4 key
                if let Some(mapped) = ip.to_ipv4_mapped() {
                    return Some(Self::V4(mapped));
                }
                // compatible embedding is recognized only in explicit dotted notation
                let bits = u128::from(ip);
                if address.contains('.') && bits >> 32 == 0 {
                    return Some(Self::V4(Ipv4Addr::from(bits as u32)));
                }
                let mask = u128::MAX << (128 - IPV6_PREFIX);
                Some(Self::V6Prefix56(Ipv6Addr::from(bits & mask)))
            }
        }
    }
}

impl fmt::Display for IpPartition {
    /// Prints the exact network text also used to derive draft-8 partition headers.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::V4(ip) => write!(formatter, "{ip}"),
            Self::V6Prefix56(ip) => write!(formatter, "{ip}/{IPV6_PREFIX}"),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct HitCount {
    total: u64,
    reset_at_ms: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LimitHit {
    pub limit: u64,
    pub used: u64,
    pub reset_at_ms: u64,
}

impl LimitHit {
    /// The limit-th request still succeeds; only later requests are blocked.
    pub const fn is_blocked(self) -> bool {
        self.used > self.limit
    }

    /// A refusal cannot produce a negative remaining request count.
    pub const fn remaining(self) -> u64 {
        self.limit.saturating_sub(self.used)
    }

    /// Convert the current deadline using ceiling seconds, without overflow.
    pub const fn retry_in_seconds(self, now_ms: u64) -> u64 {
        self.reset_at_ms.saturating_sub(now_ms).div_ceil(SECOND_MS)
    }
}

/// Two generations retain recent keys without a full-map sweep on request paths.
pub struct MemoryLimiter<K> {
    limit: u64,
    window_ms: u64,
    current: HashMap<K, HitCount>,
    previous: HashMap<K, HitCount>,
}

impl<K: Hash + Eq> MemoryLimiter<K> {
    /// Creates an independent process-local partition for one limiter instance.
    pub fn new(policy: LimitPolicy, limit_override: Option<&str>) -> Self {
        Self {
            limit: policy.configured_limit(limit_override),
            window_ms: policy.window_ms,
            current: HashMap::new(),
            previous: HashMap::new(),
        }
    }

    /// Counts an already-admitted request and resets only at the client's deadline.
    pub fn hit(&mut self, key: K, now_ms: u64) -> LimitHit {
        let renewal = || HitCount {
            total: 0,
            reset_at_ms: now_ms.saturating_add(self.window_ms),
        };
        let client = match self.current.entry(key) {
            Entry::Occupied(current) => current.into_mut(),
            Entry::Vacant(slot) => {
                let prior = self.previous.remove(slot.key()).unwrap_or_else(renewal);
                slot.insert(prior)
            }
        };
        // equality belongs to the first request of the new window
        if client.reset_at_ms <= now_ms {
            *client = renewal();
        }
        client.total = client.total.saturating_add(1);
        LimitHit {
            limit: self.limit,
            used: client.total,
            reset_at_ms: client.reset_at_ms,
        }
    }

    /// Advances one existing maintenance tick without starting any timer.
    pub fn rotate(&mut self) {
        self.previous = std::mem::take(&mut self.current);
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Draft8Headers {
    pub rate_limit: String,
    pub policy: String,
    pub retry_after: Option<u64>,
}

/// Formats the existing wire fields using the injected SHA-256 prefix for the trusted key.
pub fn draft8_headers(
    policy: LimitPolicy,
    hit: LimitHit,
    now_ms: u64,
    sha256_first_six_bytes: [u8; 6],
) -> Draft8Headers {
    let name = policy.identifier;
    let reset = hit.retry_in_seconds(now_ms);
    let seconds = policy.window_ms.div_ceil(SECOND_MS);
    let encoded = encode_partition(sha256_first_six_bytes);
    let partition = std::str::from_utf8(&encoded).expect("fixed ASCII alphabet");
    Draft8Headers {
        rate_limit: format!("\"{name}\"; r={}; t={reset}", hit.remaining()),
        policy: format!("\"{name}\"; q={}; w={seconds}; pk=:{partition}:", hit.limit),
        retry_after: hit.is_blocked().then_some(reset),
    }
}

/// Base64 encodes the twelve lower-case hex characters, not the six digest bytes.
fn encode_partition(digest: [u8; 6]) -> [u8; 16] {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut hex = [0; 12];
    // each selected digest byte becomes two ASCII hex characters
    for (pair, byte) in hex.chunks_exact_mut(2).zip(digest) {
        pair[0] = HEX[usize::from(byte >> 4)];
        pair[1] = HEX[usize::from(byte & 15)];
    }
    let mut result = [0; 16];
    // twelve input bytes produce four complete groups with no padding
    for (output, group) in result.chunks_exact_mut(4).zip(hex.chunks_exact(3)) {
        let [a, b, c] = [group[0], group[1], group[2]];
        output[0] = BASE64[usize::from(a >> 2)];
        output[1] = BASE64[usize::from((a & 3) << 4 | b >> 4)];
        output[2] = BASE64[usize::from((b & 15) << 2 | c >> 6)];
        output[3] = BASE64[usize::from(c & 63)];
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    // maintenance retains active counters but frees an idle previous generation
    #[test]
    fn maintenance_reclaims_untouched_keys_without_resetting_active_windows() {
        let mut store =
            MemoryLimiter::new(ordinary_limit(ApiClass::AnonymousRead).unwrap(), Some("2"));
        assert_eq!(store.hit("active", 1_000).used, 1);
        assert_eq!(store.hit("idle", 1_000).used, 1);
        store.rotate();
        assert_eq!(store.hit("active", 59_999).used, 2);
        store.rotate();
        assert_eq!(store.previous.len(), 1);
        assert_eq!(store.hit("active", 60_000).used, 3);
        assert_eq!(store.hit("active", 61_000).used, 1);
        store.rotate();
        store.rotate();
        assert!(store.current.is_empty() && store.previous.is_empty());
        assert_eq!(store.hit("active", 180_000).used, 1);
    }

    // keys come from validated ingress text rather than silently dropping invalid suffixes
    #[test]
    fn malformed_partition_addresses_are_not_keys() {
        // each case is outside the accepted ipv4 or ipv6 grammar
        for ip in [
            "not-an-ip",
            "192.0.2.1%eth0",
            "fe80::4%",
            "fe80::%x_y",
            "[::1]",
            "fe80::%é",
        ] {
            assert_eq!(IpPartition::from_trusted_text(ip), None);
        }
    }
}
