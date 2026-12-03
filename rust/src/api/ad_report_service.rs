//! private ad report resolution, aggregate projection, and canonical CSV

extern crate alloc;

use alloc::{string::String, vec, vec::Vec};
use core::{cmp::Ordering, future::Future};

use crate::contract::generated_ads::{
    AdCampaign, AdCampaignReport, AdCampaignReportTotals, AdDailyMetrics, AdSlotId,
};

pub const AD_REPORT_TOKEN_PREFIX: &str = "adr_";
pub const AD_REPORT_METHODOLOGY: &str = "Aggregate informational reporting by the exposure's America/Los_Angeles issuance date. An opportunity is a fully visible slot marker for one continuous second, including scheduled pauses when serving is switched off. A viewable impression is at least 50% of the creative for one continuous second. Click-through rate divides clicks by served ads; viewable click-through rate divides clicks by viewable impressions. Counts are not unique people, audited fraud-free traffic, or billable units.";

/// opaque token shape preserved from the JSON boundary
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdReportServiceToken<'token> {
    String(&'token str),
    Other,
}

/// SHA-256 output kept opaque to report service callers
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct AdReportTokenHash([u8; 32]);

impl AdReportTokenHash {
    /// construct one digest from the trusted hashing boundary
    pub const fn from_sha256(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// expose digest bytes only to the active-share storage adapter
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

/// immutable campaign fields returned by the database adapter
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StoredAdCampaign {
    pub advertiser_name: String,
    pub arrival_terminal_id: Option<String>,
    pub body: String,
    pub departure_terminal_id: Option<String>,
    pub ended_early_at_iso: Option<String>,
    pub ends_at_iso: String,
    pub headline: String,
    pub id: String,
    pub placement_key: String,
    pub report_name: String,
    pub slot: AdSlotId,
    pub starts_at_iso: String,
    pub target_url: String,
}

/// one ascending stored daily aggregate row
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StoredAdDailyMetrics {
    pub business_date: String,
    pub click_count: Option<String>,
    pub opportunity_count: Option<String>,
    pub served_count: Option<String>,
    pub viewable_count: Option<String>,
}

/// bounded service failure without token or stored-count disclosure
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdReportServiceError<EffectError> {
    Effect(EffectError),
    CampaignNotFound,
    InvalidStoredCount,
}

impl<EffectError> AdReportServiceError<EffectError> {
    /// return the one source-defined public status
    pub const fn status(&self) -> Option<u16> {
        match self {
            Self::CampaignNotFound => Some(404),
            Self::Effect(_) | Self::InvalidStoredCount => None,
        }
    }

    /// return the exact source error message when it is public
    pub const fn message(&self) -> Option<&'static str> {
        match self {
            Self::CampaignNotFound => Some("Ad campaign not found"),
            Self::Effect(_) | Self::InvalidStoredCount => None,
        }
    }
}

/// trusted hashing and read-only database effects
pub trait AdReportServiceEffects {
    type Error: Send;

    /// hash one already prefix-validated opaque token
    fn hash_report_token(&mut self, token: &str) -> AdReportTokenHash;

    /// find only an unrevoked share by its digest and return only campaign id
    fn find_active_share_campaign_id<'effect>(
        &'effect mut self,
        token_hash: AdReportTokenHash,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect;

    /// load one immutable campaign snapshot by primary key
    fn find_campaign<'effect>(
        &'effect mut self,
        campaign_id: &'effect str,
    ) -> impl Future<Output = Result<Option<StoredAdCampaign>, Self::Error>> + Send + 'effect;

    /// load campaign daily rows ordered by business date ascending
    fn list_campaign_daily_metrics_ascending<'effect>(
        &'effect mut self,
        campaign_id: &'effect str,
    ) -> impl Future<Output = Result<Vec<StoredAdDailyMetrics>, Self::Error>> + Send + 'effect;
}

/// resolve an opaque active share into its campaign-scoped aggregate report
pub async fn get_shared_ad_campaign_report<E: AdReportServiceEffects>(
    token: AdReportServiceToken<'_>,
    effects: &mut E,
) -> Result<Option<AdCampaignReport>, AdReportServiceError<E::Error>> {
    // reject nonstrings before hashing or storage access
    let AdReportServiceToken::String(token) = token else {
        return Ok(None);
    };
    // preserve the exact case-sensitive report prefix gate
    if !token.starts_with(AD_REPORT_TOKEN_PREFIX) {
        return Ok(None);
    }
    let token_hash = effects.hash_report_token(token);
    let campaign_id = effects
        .find_active_share_campaign_id(token_hash)
        .await
        .map_err(AdReportServiceError::Effect)?;
    // invalid and revoked shares remain indistinguishable
    let Some(campaign_id) = campaign_id else {
        return Ok(None);
    };
    get_ad_campaign_report(&campaign_id, effects)
        .await
        .map(Some)
}

/// project one campaign and its ascending daily aggregates
pub async fn get_ad_campaign_report<E: AdReportServiceEffects>(
    campaign_id: &str,
    effects: &mut E,
) -> Result<AdCampaignReport, AdReportServiceError<E::Error>> {
    let campaign = effects
        .find_campaign(campaign_id)
        .await
        .map_err(AdReportServiceError::Effect)?;
    // preserve the source's explicit 404 when a referenced campaign is absent
    let Some(campaign) = campaign else {
        return Err(AdReportServiceError::CampaignNotFound);
    };
    let stored_daily = effects
        .list_campaign_daily_metrics_ascending(campaign_id)
        .await
        .map_err(AdReportServiceError::Effect)?;
    project_campaign_report(campaign, stored_daily)
}

/// serialize one report using the canonical six-column CSV projection
pub fn campaign_report_csv(report: &AdCampaignReport) -> String {
    let mut csv = String::new();
    push_csv_row(
        &mut csv,
        &[
            "date",
            "placement",
            "opportunities",
            "served",
            "viewable",
            "clicks",
        ],
    );
    // retain report daily order exactly
    for row in &report.daily {
        csv.push('\n');
        push_csv_row(
            &mut csv,
            &[
                &row.business_date,
                &report.campaign.placement_key,
                &row.opportunity_count,
                &row.served_count,
                &row.viewable_count,
                &row.click_count,
            ],
        );
    }
    csv
}

/// project stored fields and derive exact totals and rounded rates
fn project_campaign_report<EffectError>(
    campaign: StoredAdCampaign,
    stored_daily: Vec<StoredAdDailyMetrics>,
) -> Result<AdCampaignReport, AdReportServiceError<EffectError>> {
    let mut daily = Vec::with_capacity(stored_daily.len());
    let mut click_total = DecimalNatural::zero();
    let mut opportunity_total = DecimalNatural::zero();
    let mut served_total = DecimalNatural::zero();
    let mut viewable_total = DecimalNatural::zero();
    // project rows and sum each nonnegative database counter
    for row in stored_daily {
        let (click_count, click) = projected_count(row.click_count)?;
        let (opportunity_count, opportunity) = projected_count(row.opportunity_count)?;
        let (served_count, served) = projected_count(row.served_count)?;
        let (viewable_count, viewable) = projected_count(row.viewable_count)?;
        click_total.add_assign(&click);
        opportunity_total.add_assign(&opportunity);
        served_total.add_assign(&served);
        viewable_total.add_assign(&viewable);
        daily.push(AdDailyMetrics {
            business_date: row.business_date,
            click_count,
            opportunity_count,
            served_count,
            viewable_count,
        });
    }
    let totals = AdCampaignReportTotals {
        click_count: click_total.decimal_string(),
        opportunity_count: opportunity_total.decimal_string(),
        served_count: served_total.decimal_string(),
        viewable_count: viewable_total.decimal_string(),
        click_through_rate: rounded_rate(&click_total, &served_total),
        viewable_click_through_rate: rounded_rate(&click_total, &viewable_total),
        viewability_rate: rounded_rate(&viewable_total, &served_total),
    };
    Ok(AdCampaignReport {
        campaign: project_campaign(campaign),
        daily,
        methodology: String::from(AD_REPORT_METHODOLOGY),
        totals,
    })
}

/// convert one stored campaign into the generated shared contract
fn project_campaign(campaign: StoredAdCampaign) -> AdCampaign {
    AdCampaign {
        advertiser_name: campaign.advertiser_name,
        arrival_terminal_id: campaign.arrival_terminal_id,
        body: campaign.body,
        departure_terminal_id: campaign.departure_terminal_id,
        ended_early_at: campaign.ended_early_at_iso,
        ends_at: campaign.ends_at_iso,
        headline: campaign.headline,
        id: campaign.id,
        placement_key: campaign.placement_key,
        report_name: campaign.report_name,
        slot: campaign.slot,
        starts_at: campaign.starts_at_iso,
        target_url: campaign.target_url,
    }
}

/// preserve stored display text while validating its nonnegative integer value
fn projected_count<EffectError>(
    stored: Option<String>,
) -> Result<(String, DecimalNatural), AdReportServiceError<EffectError>> {
    let display = stored.unwrap_or_else(|| String::from("0"));
    let value = DecimalNatural::parse(&display).ok_or(AdReportServiceError::InvalidStoredCount)?;
    Ok((display, value))
}

/// match the source's rounded hundredths percentage formula
fn rounded_rate(numerator: &DecimalNatural, denominator: &DecimalNatural) -> Option<String> {
    // omit rates with a zero denominator
    if denominator.is_zero() {
        return None;
    }
    let scaled = numerator.multiply_small(10_000);
    let rounded = scaled.added(&denominator.divide_small(2).0);
    let hundredths = rounded.divide(denominator);
    let (whole, fractional) = hundredths.divide_small(100);
    Some(alloc::format!(
        "{}.{fractional:02}%",
        whole.decimal_string()
    ))
}

/// append one complete CSV row without intermediate cell allocations
fn push_csv_row(output: &mut String, cells: &[&str]) {
    // preserve exact column order and separators
    for (index, cell) in cells.iter().enumerate() {
        // separate every cell after the first
        if index != 0 {
            output.push(',');
        }
        push_csv_cell(output, cell);
    }
}

/// append one quoted cell and neutralize spreadsheet formula prefixes
fn push_csv_cell(output: &mut String, value: &str) {
    output.push('"');
    // prefix only the exact source-defined formula-leading ASCII bytes
    if value
        .as_bytes()
        .first()
        .is_some_and(|first| matches!(first, b'=' | b'+' | b'-' | b'@'))
    {
        output.push('\'');
    }
    // double every embedded quote
    for character in value.chars() {
        // escape quotes using the canonical doubled representation
        if character == '"' {
            output.push('"');
        }
        output.push(character);
    }
    output.push('"');
}

/// arbitrary-precision nonnegative decimal used for PostgreSQL bigint totals
#[derive(Clone, Debug, Eq, PartialEq)]
struct DecimalNatural {
    digits: Vec<u8>,
}

impl DecimalNatural {
    /// construct decimal zero
    fn zero() -> Self {
        Self { digits: vec![0] }
    }

    /// parse one nonempty ASCII decimal and canonicalize leading zeroes
    fn parse(value: &str) -> Option<Self> {
        // reject shapes PostgreSQL BIGINT cannot produce
        if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let digits = value.bytes().map(|byte| byte - b'0').collect();
        Some(Self {
            digits: canonical_digits(digits),
        })
    }

    /// report whether the canonical value is zero
    fn is_zero(&self) -> bool {
        self.digits == [0]
    }

    /// render canonical base-ten digits
    fn decimal_string(&self) -> String {
        self.digits
            .iter()
            .map(|digit| char::from(b'0' + digit))
            .collect()
    }

    /// add another arbitrary-precision value in place
    fn add_assign(&mut self, other: &Self) {
        let width = self.digits.len().max(other.digits.len());
        let mut output = vec![0; width];
        let mut carry = 0_u8;
        // add from least significant digits toward the front
        for offset in 0..width {
            let left = digit_from_end(&self.digits, offset);
            let right = digit_from_end(&other.digits, offset);
            let sum = left + right + carry;
            output[width - offset - 1] = sum % 10;
            carry = sum / 10;
        }
        // retain the final carry as a new leading digit
        if carry != 0 {
            output.insert(0, carry);
        }
        self.digits = output;
    }

    /// return the sum without mutating either operand
    fn added(&self, other: &Self) -> Self {
        let mut sum = self.clone();
        sum.add_assign(other);
        sum
    }

    /// multiply by one bounded scalar
    fn multiply_small(&self, multiplier: u32) -> Self {
        let mut reversed = Vec::with_capacity(self.digits.len() + 4);
        let mut carry = 0_u32;
        // multiply from least significant digits toward the front
        for digit in self.digits.iter().rev() {
            let product = u32::from(*digit) * multiplier + carry;
            reversed.push((product % 10) as u8);
            carry = product / 10;
        }
        // flush every remaining carry digit
        while carry != 0 {
            reversed.push((carry % 10) as u8);
            carry /= 10;
        }
        reversed.reverse();
        Self {
            digits: canonical_digits(reversed),
        }
    }

    /// divide by one nonzero bounded scalar and return quotient plus remainder
    fn divide_small(&self, divisor: u32) -> (Self, u32) {
        let mut quotient = Vec::with_capacity(self.digits.len());
        let mut remainder = 0_u32;
        // carry each base-ten remainder into the next digit
        for digit in &self.digits {
            let value = remainder * 10 + u32::from(*digit);
            quotient.push((value / divisor) as u8);
            remainder = value % divisor;
        }
        (
            Self {
                digits: canonical_digits(quotient),
            },
            remainder,
        )
    }

    /// perform arbitrary-precision decimal long division
    fn divide(&self, divisor: &Self) -> Self {
        let mut quotient = Vec::with_capacity(self.digits.len());
        let mut remainder = Self::zero();
        // consume numerator digits from most to least significant
        for digit in &self.digits {
            remainder = remainder.multiply_small(10);
            remainder.add_assign(&Self {
                digits: vec![*digit],
            });
            let mut quotient_digit = 0;
            // choose the greatest single digit that fits the remainder
            for candidate in (1_u8..=9).rev() {
                let product = divisor.multiply_small(u32::from(candidate));
                // subtract only a fitting candidate
                if product.compare(&remainder) != Ordering::Greater {
                    remainder.subtract_assign(&product);
                    quotient_digit = candidate;
                    break;
                }
            }
            quotient.push(quotient_digit);
        }
        Self {
            digits: canonical_digits(quotient),
        }
    }

    /// compare canonical arbitrary-precision values
    fn compare(&self, other: &Self) -> Ordering {
        self.digits
            .len()
            .cmp(&other.digits.len())
            .then_with(|| self.digits.cmp(&other.digits))
    }

    /// subtract one known-smaller value in place
    fn subtract_assign(&mut self, other: &Self) {
        let width = self.digits.len();
        let mut borrow = 0_i8;
        // subtract from least significant digits toward the front
        for offset in 0..width {
            let index = width - offset - 1;
            let right = i8::try_from(digit_from_end(&other.digits, offset)).unwrap_or(0);
            let mut difference = i8::try_from(self.digits[index]).unwrap_or(0) - right - borrow;
            // borrow one decimal place only when needed
            if difference < 0 {
                difference += 10;
                borrow = 1;
            } else {
                borrow = 0;
            }
            self.digits[index] = difference as u8;
        }
        self.digits = canonical_digits(core::mem::take(&mut self.digits));
    }
}

/// read one digit counted from the least-significant end
fn digit_from_end(digits: &[u8], offset: usize) -> u8 {
    digits
        .len()
        .checked_sub(offset + 1)
        .map_or(0, |index| digits[index])
}

/// remove leading zeroes while retaining one zero digit
fn canonical_digits(digits: Vec<u8>) -> Vec<u8> {
    // retain canonical zero for defensive empty intermediate values
    if digits.is_empty() {
        return vec![0];
    }
    let first_nonzero = digits
        .iter()
        .position(|digit| *digit != 0)
        .unwrap_or(digits.len().saturating_sub(1));
    digits[first_nonzero..].to_vec()
}
