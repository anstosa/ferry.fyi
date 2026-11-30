use super::*;
use crate::contract::generated_ads::{AdSlotId, ParsedAdPlacementKey};
use crate::persistence::ad_exposure_issue::*;
use std::{
    future::{Future, ready},
    task::{Context, Poll, Waker},
};
const PLACEMENT: &str = "schedule--3--7";
const EMPTY_INPUT: &str = r#"["schedule--3--7",null,null,null,null,null,null]"#;
const ACTIVE_INPUT: &str = r#"["schedule--3--7","campaign","Island \"Coffee\"","Fuel\nup","Café ☕\u0000","schedule--3--7","https://example.invalid/menu"]"#;
const EMPTY_HASH: &str = "53caf27638c0795a7fe4ebc3caacf358ae2eaeb5acc10a74f034801f4926a289";
const ACTIVE_HASH: &str = "7adcc66d0979d1d9fb6f96af3e0aef6a4d8892c175e78689c64443a08a47bc4e";

/// Poll only synthetic immediately settled effects.
fn run<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("fixture unexpectedly suspended"),
    }
}

/// Decode the actual source fixture digest into the held hash result.
fn digest(value: &str) -> [u8; 32] {
    let mut result = [0; 32];
    // every pair is one byte from the fixed source oracle
    for (index, byte) in result.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&value[index * 2..index * 2 + 2], 16).unwrap();
    }
    result
}

struct Receipt<T>(AdExposureSettled<T, &'static str>);
impl<T: Send + 'static> AdExposureStarted<T, &'static str> for Receipt<T> {
    // observe the already owner-retained result
    fn settle(self) -> impl Future<Output = AdExposureSettled<T, &'static str>> + Send {
        ready(self.0)
    }
}
struct Insert;
impl AdExposureInsertStarted<&'static str> for Insert {
    // the public state never starts measurement insertion
    fn settle(self) -> impl Future<Output = Result<(), &'static str>> + Send {
        ready(Err("unexpected insert"))
    }
}
#[derive(Default)]
struct Owner {
    trace: Vec<&'static str>,
    switch: Option<String>,
    servable: bool,
    fail_read: bool,
    fail_hash: bool,
    hash_inputs: Vec<String>,
}

impl AdExposureIssueOwner for Owner {
    type Error = &'static str;
    type Read<T: Send + 'static> = Receipt<T>;
    type Insert = Insert;
    // default Date before the source gate
    fn sample_default_now_millis(&mut self) -> i64 {
        self.trace.push("clock");
        100
    }
    // only literal false disables
    fn measurement_enabled_value(&mut self) -> Option<String> {
        self.trace.push("switch");
        self.switch.clone()
    }
    // use the actual accepted canonical placement request shape
    fn parse_placement_key(&mut self, value: &str) -> Option<ParsedAdPlacementKey> {
        assert_eq!(value, PLACEMENT);
        self.trace.push("parse");
        Some(ParsedAdPlacementKey {
            slot: AdSlotId::Schedule,
            departure_terminal_id: Some("3".into()),
            arrival_terminal_id: Some("7".into()),
        })
    }
    // record the shared source placement read
    fn start_placement(
        &mut self,
        request: Result<AdExposurePlacementRead, AdExposureIssueError<Self::Error>>,
    ) -> Receipt<AdExposurePlacement> {
        assert_eq!(request.unwrap().defaults.key, PLACEMENT);
        self.trace.push("placement");
        Receipt(AdExposureSettled {
            completion_sequence: 1,
            output: if self.fail_read {
                Err(AdExposureIssueError::Source {
                    phase: AdExposureIssuePhase::Placement,
                    source: "read",
                })
            } else {
                Ok(AdExposurePlacement {
                    enabled: self.servable,
                })
            },
        })
    }
    // start the singleton read regardless of earlier rejection
    fn start_site_control(
        &mut self,
        request: AdExposureSiteControlRead,
    ) -> Receipt<AdExposureSiteControl> {
        assert_eq!(request.key, "public");
        self.trace.push("control");
        Receipt(AdExposureSettled {
            completion_sequence: 2,
            output: Ok(AdExposureSiteControl { ads_enabled: true }),
        })
    }
    // preserve the source scheduled campaign instant
    fn start_campaign(
        &mut self,
        request: AdExposureCampaignRead,
    ) -> Receipt<Option<AdExposureCampaign>> {
        assert_eq!(request.placement_key, PLACEMENT);
        assert_eq!(request.starts_at_or_before_millis, 100);
        self.trace.push("campaign");
        Receipt(AdExposureSettled {
            completion_sequence: 3,
            output: Ok(Some(AdExposureCampaign {
                id: "campaign".into(),
                advertiser_name: "Island \"Coffee\"".into(),
                headline: "Fuel\nup".into(),
                body: "Café ☕\u{0000}".into(),
                placement_key: PLACEMENT.into(),
                target_url: "https://example.invalid/menu".into(),
            })),
        })
    }
    // SSR must never allocate a measurement token
    fn random_bytes_32(&mut self) -> Result<[u8; 32], Self::Error> {
        panic!("public state generated a token")
    }
    // hash the complete source string with a fixture digest verified by actual Node
    fn sha256(&mut self, input: &str) -> Result<[u8; 32], Self::Error> {
        self.trace.push("hash");
        self.hash_inputs.push(input.into());
        if self.fail_hash {
            return Err("hash");
        }
        match input {
            EMPTY_INPUT => Ok(digest(EMPTY_HASH)),
            ACTIVE_INPUT => Ok(digest(ACTIVE_HASH)),
            _ => panic!("unexpected source fingerprint input: {input}"),
        }
    }
    // public state never enters reporting bucket calculation
    fn pacific_bucket(&mut self, _: i64) -> Result<Option<AdExposurePacificBucket>, Self::Error> {
        panic!("unexpected reporting bucket")
    }
    // public state does not sample exposure insertion time
    fn sample_model_timestamp_millis(&mut self) -> i64 {
        panic!("unexpected exposure model time")
    }
    // public state never creates an exposure
    fn start_exposure_insert(&mut self, _: &'static str, _: AdExposureInsertBind) -> Insert {
        panic!("unexpected exposure insert")
    }
}

#[test]
fn disabled_state_hashes_null_fields_without_any_serving_reads() {
    let mut owner = Owner {
        switch: Some("false".into()),
        ..Default::default()
    };
    let state = run(get_public_ad_serving_state(&mut owner, PLACEMENT)).unwrap();
    assert_eq!(
        state,
        PublicAdServingState {
            creative: None,
            fingerprint: EMPTY_HASH.into(),
            placement_key: PLACEMENT.into()
        }
    );
    assert_eq!(owner.trace, ["clock", "switch", "hash"]);
    assert_eq!(owner.hash_inputs, [EMPTY_INPUT]);
}

#[test]
fn enabled_and_unservable_use_the_same_source_decision_and_hash_only_effective_creative() {
    let mut owner = Owner {
        switch: Some("False".into()),
        servable: true,
        ..Default::default()
    };
    let state = run(get_public_ad_serving_state(&mut owner, PLACEMENT)).unwrap();
    assert_eq!(state.fingerprint, ACTIVE_HASH);
    assert_eq!(state.creative.unwrap().campaign_id, "campaign");
    assert_eq!(
        owner.trace,
        [
            "clock",
            "switch",
            "parse",
            "placement",
            "control",
            "campaign",
            "hash"
        ]
    );
    owner.trace.clear();
    owner.servable = false;
    let state = run(get_public_ad_serving_state(&mut owner, PLACEMENT)).unwrap();
    assert_eq!(state.fingerprint, EMPTY_HASH);
    assert_eq!(state.creative, None);
    assert_eq!(
        owner.trace,
        [
            "clock",
            "switch",
            "parse",
            "placement",
            "control",
            "campaign",
            "hash"
        ]
    );
    assert_eq!(owner.hash_inputs, [ACTIVE_INPUT, EMPTY_INPUT]);
}

#[test]
fn explicit_clock_does_not_resample_and_creative_wrapper_samples_once() {
    let mut owner = Owner {
        servable: true,
        ..Default::default()
    };
    let state = run(get_public_ad_serving_state_at(&mut owner, PLACEMENT, 100)).unwrap();
    assert_eq!(owner.trace.first(), Some(&"switch"));
    owner.trace.clear();
    let creative = run(get_servable_ad_creative(&mut owner, PLACEMENT)).unwrap();
    assert_eq!(creative, state.creative);
    assert_eq!(
        owner.trace.iter().filter(|name| **name == "clock").count(),
        1
    );
}

#[test]
fn read_rejection_starts_survivors_but_does_not_hash_and_hash_failure_is_explicit() {
    let mut owner = Owner {
        servable: true,
        fail_read: true,
        ..Default::default()
    };
    assert_eq!(
        run(get_public_ad_serving_state(&mut owner, PLACEMENT)),
        Err(AdExposureIssueError::Source {
            phase: AdExposureIssuePhase::Placement,
            source: "read"
        })
    );
    assert_eq!(
        owner.trace,
        [
            "clock",
            "switch",
            "parse",
            "placement",
            "control",
            "campaign"
        ]
    );
    owner.trace.clear();
    owner.fail_read = false;
    owner.fail_hash = true;
    assert_eq!(
        run(get_public_ad_serving_state(&mut owner, PLACEMENT)),
        Err(AdExposureIssueError::Source {
            phase: AdExposureIssuePhase::Hash,
            source: "hash"
        })
    );
    assert_eq!(owner.trace.last(), Some(&"hash"));
}

/// Emit exact fingerprint input bytes and digest from the actual public state.
#[test]
fn installed_fingerprint_observations() {
    let mut owner = Owner {
        switch: Some("false".into()),
        ..Default::default()
    };
    let disabled = run(get_public_ad_serving_state(&mut owner, PLACEMENT)).unwrap();
    owner.switch = Some("False".into());
    owner.servable = true;
    let enabled = run(get_public_ad_serving_state(&mut owner, PLACEMENT)).unwrap();
    owner.servable = false;
    let unavailable = run(get_public_ad_serving_state(&mut owner, PLACEMENT)).unwrap();
    owner.servable = true;
    run(get_servable_ad_creative(&mut owner, PLACEMENT)).unwrap();
    for (input, fingerprint) in owner.hash_inputs.iter().zip([
        disabled.fingerprint,
        enabled.fingerprint.clone(),
        unavailable.fingerprint,
        enabled.fingerprint,
    ]) {
        println!("AD_SERVING_HASH\t{input:?}\t{fingerprint}");
    }
}
