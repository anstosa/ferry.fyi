use super::*;
use std::future::ready;
use std::task::{Context, Poll, Waker};

/// poll only immediately settled fixture futures.
fn run<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("fixture unexpectedly suspended"),
    }
}

/// one observer over an already owner-retained synthetic operation.
struct Receipt<T> {
    settled: AdExposureSettled<T, &'static str>,
}

impl<T: Send> AdExposureStarted<T, &'static str> for Receipt<T> {
    /// deliver the retained settlement without a runtime.
    fn settle(self) -> impl Future<Output = AdExposureSettled<T, &'static str>> + Send {
        ready(self.settled)
    }
}

/// one observer over an owner-retained synthetic insert.
struct InsertReceipt {
    settled: Result<(), &'static str>,
}

impl AdExposureInsertStarted<&'static str> for InsertReceipt {
    /// deliver the retained insert settlement without a runtime.
    fn settle(self) -> impl Future<Output = Result<(), &'static str>> + Send {
        ready(self.settled)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Failure {
    Placement,
    Control,
    Campaign,
    Random,
    Hash,
    Bucket,
    Insert,
}

struct Owner {
    trace: Vec<String>,
    enabled: Option<String>,
    parsed: bool,
    placement_enabled: bool,
    ads_enabled: bool,
    campaign: Option<AdExposureCampaign>,
    failure: Option<Failure>,
    sequences: [u64; 3],
    duplicate_sequence: bool,
    dual_failure: bool,
    bucket: Option<AdExposurePacificBucket>,
    inserted: Vec<AdExposureInsertBind>,
}

impl Default for Owner {
    fn default() -> Self {
        Self {
            trace: Vec::new(),
            enabled: None,
            parsed: true,
            placement_enabled: true,
            ads_enabled: true,
            campaign: Some(campaign()),
            failure: None,
            sequences: [1, 2, 3],
            duplicate_sequence: false,
            dual_failure: false,
            bucket: Some(AdExposurePacificBucket {
                business_date: "2026-08-04".into(),
                business_hour: 23,
            }),
            inserted: Vec::new(),
        }
    }
}

/// construct one complete campaign projection.
fn campaign() -> AdExposureCampaign {
    AdExposureCampaign {
        advertiser_name: "Island Coffee".into(),
        body: "Coffee near the dock.".into(),
        headline: "Fuel up".into(),
        id: "00000000-0000-4000-8000-000000000007".into(),
        placement_key: "schedule--3--7".into(),
        target_url: "https://example.invalid/menu".into(),
    }
}

/// build one completed read with its owner-assigned sequence.
fn receipt<T>(sequence: u64, output: Result<T, AdExposureIssueError<&'static str>>) -> Receipt<T> {
    Receipt {
        settled: AdExposureSettled {
            completion_sequence: sequence,
            output,
        },
    }
}

impl AdExposureIssueOwner for Owner {
    type Error = &'static str;
    type Read<T: Send + 'static> = Receipt<T>;
    type Insert = InsertReceipt;

    /// observe default Date evaluation before the body switch.
    fn sample_default_now_millis(&mut self) -> i64 {
        self.trace.push("clock".into());
        1_785_913_140_000
    }

    /// observe the exact raw environment lookup.
    fn measurement_enabled_value(&mut self) -> Option<String> {
        self.trace.push("switch".into());
        self.enabled.clone()
    }

    /// return one canonical directional placement.
    fn parse_placement_key(&mut self, value: &str) -> Option<ParsedAdPlacementKey> {
        self.trace.push(format!("parse:{value}"));
        self.parsed.then(|| ParsedAdPlacementKey {
            arrival_terminal_id: Some("7".into()),
            departure_terminal_id: Some("3".into()),
            slot: AdSlotId::Schedule,
        })
    }

    /// validate the first branch request and retain it before returning a receipt.
    fn start_placement(
        &mut self,
        request: Result<AdExposurePlacementRead, AdExposureIssueError<Self::Error>>,
    ) -> Receipt<AdExposurePlacement> {
        self.trace.push("start-placement".into());
        let output = match request {
            Err(error) => Err(error),
            Ok(request) => {
                assert_eq!(request.select_sql, AD_EXPOSURE_PLACEMENT_SELECT_SQL);
                assert_eq!(request.defaults.key, "schedule--3--7");
                assert_eq!(request.defaults.departure_terminal_id.as_deref(), Some("3"));
                assert_eq!(request.defaults.arrival_terminal_id.as_deref(), Some("7"));
                assert_eq!(request.defaults.slot, AdSlotId::Schedule);
                assert!(!request.defaults.enabled);
                if self.failure == Some(Failure::Placement) {
                    Err(AdExposureIssueError::Source {
                        phase: AdExposureIssuePhase::Placement,
                        source: "placement",
                    })
                } else {
                    Ok(AdExposurePlacement {
                        enabled: self.placement_enabled,
                    })
                }
            }
        };
        receipt(self.sequences[0], output)
    }

    /// validate singleton defaults and retain the second branch.
    fn start_site_control(
        &mut self,
        request: AdExposureSiteControlRead,
    ) -> Receipt<AdExposureSiteControl> {
        self.trace.push("start-control".into());
        assert_eq!(request.select_sql, AD_EXPOSURE_SITE_CONTROL_SELECT_SQL);
        assert_eq!(request.key, "public");
        assert!(!request.ads_enabled);
        assert!(request.crawler_policy_empty);
        assert!(request.leaderboard_indexing_enabled);
        assert!(request.leaderboard_sharing_enabled);
        assert!(!request.maintenance_enabled);
        assert_eq!(request.maintenance_message, "");
        let output = if self.failure == Some(Failure::Control) || self.dual_failure {
            Err(AdExposureIssueError::Source {
                phase: AdExposureIssuePhase::SiteControl,
                source: "control",
            })
        } else {
            Ok(AdExposureSiteControl {
                ads_enabled: self.ads_enabled,
            })
        };
        let sequence = if self.duplicate_sequence {
            self.sequences[0]
        } else {
            self.sequences[1]
        };
        receipt(sequence, output)
    }

    /// validate the repeated time predicates and retain the third branch.
    fn start_campaign(
        &mut self,
        request: AdExposureCampaignRead,
    ) -> Receipt<Option<AdExposureCampaign>> {
        self.trace.push("start-campaign".into());
        assert_eq!(request.sql, AD_EXPOSURE_CAMPAIGN_SELECT_SQL);
        assert!(matches!(
            request.placement_key.as_str(),
            "schedule--3--7" | "invalid"
        ));
        assert_eq!(
            request.ends_after_millis,
            request.starts_at_or_before_millis
        );
        assert_eq!(request.ends_after_millis, request.ended_early_after_millis);
        let output = if self.failure == Some(Failure::Campaign) {
            Err(AdExposureIssueError::Source {
                phase: AdExposureIssuePhase::Campaign,
                source: "campaign",
            })
        } else {
            Ok(self.campaign.clone())
        };
        receipt(self.sequences[2], output)
    }

    /// return deterministic synthetic random bytes.
    fn random_bytes_32(&mut self) -> Result<[u8; 32], Self::Error> {
        self.trace.push("random".into());
        if self.failure == Some(Failure::Random) {
            return Err("random");
        }
        Ok(std::array::from_fn(|index| index as u8))
    }

    /// return a deterministic digest owned outside this source module.
    fn sha256(&mut self, value: &str) -> Result<[u8; 32], Self::Error> {
        self.trace.push(format!("hash:{value}"));
        if self.failure == Some(Failure::Hash) {
            return Err("hash");
        }
        Ok([0xab; 32])
    }

    /// return the selected Pacific bucket or a private failure.
    fn pacific_bucket(
        &mut self,
        now_millis: i64,
    ) -> Result<Option<AdExposurePacificBucket>, Self::Error> {
        self.trace.push(format!("pacific:{now_millis}"));
        if self.failure == Some(Failure::Bucket) {
            return Err("bucket");
        }
        Ok(self.bucket.clone())
    }

    /// sample the model clock only immediately before insertion.
    fn sample_model_timestamp_millis(&mut self) -> i64 {
        self.trace.push("model-clock".into());
        1_785_913_140_123
    }

    /// retain the exact insert bind for assertions.
    fn start_exposure_insert(
        &mut self,
        sql: &'static str,
        bind: AdExposureInsertBind,
    ) -> InsertReceipt {
        assert_eq!(sql, AD_EXPOSURE_INSERT_SQL);
        self.trace.push("insert".into());
        if self.failure == Some(Failure::Insert) {
            return InsertReceipt {
                settled: Err("insert"),
            };
        }
        self.inserted.push(bind);
        InsertReceipt { settled: Ok(()) }
    }
}

#[test]
fn disabled_samples_default_date_then_returns_exact_empty_shape() {
    let mut owner = Owner {
        enabled: Some("false".into()),
        ..Owner::default()
    };
    assert_eq!(
        run(issue_ad_exposure(&mut owner, "not-even-parsed")).unwrap(),
        AdExposure {
            creative: None,
            expires_at: None,
            token: None,
        }
    );
    assert_eq!(owner.trace, ["clock", "switch"]);
    assert!(owner.inserted.is_empty());
}

#[test]
fn issues_exact_token_bucket_insert_and_creative() {
    let mut owner = Owner::default();
    let exposure = run(issue_ad_exposure_at(
        &mut owner,
        "schedule--3--7",
        1_785_913_140_000,
    ))
    .unwrap();
    assert_eq!(
        exposure.token.as_deref(),
        Some("adx_AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8")
    );
    assert_eq!(
        exposure.expires_at.as_deref(),
        Some("2026-08-05T08:59:00.000Z")
    );
    assert_eq!(
        exposure.creative,
        Some(AdCampaignCreative {
            advertiser_name: "Island Coffee".into(),
            body: "Coffee near the dock.".into(),
            campaign_id: "00000000-0000-4000-8000-000000000007".into(),
            headline: "Fuel up".into(),
            placement_key: "schedule--3--7".into(),
            target_url: "https://example.invalid/menu".into(),
        })
    );
    assert_eq!(owner.inserted.len(), 1);
    let bind = &owner.inserted[0];
    assert_eq!(bind.business_date, "2026-08-04");
    assert_eq!(bind.business_hour, 23);
    assert_eq!(
        bind.campaign_id.as_deref(),
        Some("00000000-0000-4000-8000-000000000007")
    );
    assert!(bind.servable);
    assert_eq!(bind.token_hash, "ab".repeat(32));
    assert_eq!(bind.expires_at_millis, 1_785_920_340_000);
    assert_eq!(bind.created_updated_at_millis, 1_785_913_140_123);
    assert_eq!(
        &owner.trace[..5],
        [
            "switch",
            "parse:schedule--3--7",
            "start-placement",
            "start-control",
            "start-campaign"
        ]
    );
}

#[test]
fn unservable_decisions_preserve_campaign_presence() {
    let mut owner = Owner {
        ads_enabled: false,
        ..Owner::default()
    };
    let exposure = run(issue_ad_exposure_at(&mut owner, "schedule--3--7", 0)).unwrap();
    assert!(exposure.creative.is_none());
    assert!(!owner.inserted[0].servable);
    assert_eq!(
        owner.inserted[0].campaign_id.as_deref(),
        Some("00000000-0000-4000-8000-000000000007")
    );
    let mut owner = Owner {
        campaign: None,
        ..Owner::default()
    };
    let exposure = run(issue_ad_exposure_at(&mut owner, "schedule--3--7", 0)).unwrap();
    assert!(exposure.creative.is_none());
    assert!(!owner.inserted[0].servable);
    assert!(owner.inserted[0].campaign_id.is_none());
}

#[test]
fn invalid_placement_still_starts_both_sibling_reads() {
    let mut owner = Owner {
        parsed: false,
        ..Owner::default()
    };
    assert_eq!(
        run(issue_ad_exposure_at(&mut owner, "invalid", 0)),
        Err(AdExposureIssueError::InvalidPlacement)
    );
    assert_eq!(
        owner.trace,
        [
            "switch",
            "parse:invalid",
            "start-placement",
            "start-control",
            "start-campaign"
        ]
    );
}

#[test]
fn earliest_actual_rejection_wins_and_duplicate_order_fails_closed() {
    let mut owner = Owner {
        failure: Some(Failure::Placement),
        dual_failure: true,
        sequences: [3, 1, 2],
        ..Owner::default()
    };
    // the control rejection settled first even though placement was polled first
    assert!(matches!(
        run(issue_ad_exposure_at(&mut owner, "schedule--3--7", 0)),
        Err(AdExposureIssueError::Source {
            phase: AdExposureIssuePhase::SiteControl,
            source: "control"
        })
    ));
    assert!(owner.trace.contains(&"start-control".into()));
    assert!(owner.trace.contains(&"start-campaign".into()));
    let mut owner = Owner {
        duplicate_sequence: true,
        ..Owner::default()
    };
    assert_eq!(
        run(issue_ad_exposure_at(&mut owner, "schedule--3--7", 0)),
        Err(AdExposureIssueError::InvalidCompletionOrder)
    );
}

#[test]
fn all_private_failures_stop_before_insert_without_fallback() {
    for (failure, phase) in [
        (Failure::Random, AdExposureIssuePhase::Random),
        (Failure::Hash, AdExposureIssuePhase::Hash),
        (Failure::Bucket, AdExposureIssuePhase::PacificBucket),
        (Failure::Insert, AdExposureIssuePhase::ExposureInsert),
    ] {
        let mut owner = Owner {
            failure: Some(failure),
            ..Owner::default()
        };
        assert!(matches!(
            run(issue_ad_exposure_at(&mut owner, "schedule--3--7", 0)),
            Err(AdExposureIssueError::Source { phase: observed, .. }) if observed == phase
        ));
        assert!(owner.inserted.is_empty());
    }
    let mut owner = Owner {
        bucket: Some(AdExposurePacificBucket {
            business_date: "2026-08-04".into(),
            business_hour: 24,
        }),
        ..Owner::default()
    };
    assert_eq!(
        run(issue_ad_exposure_at(&mut owner, "schedule--3--7", 0)),
        Err(AdExposureIssueError::InvalidPacificBucket)
    );
}

#[test]
fn installed_statement_binds_are_complete_and_ordered() {
    println!(
        "AD_EXPOSURE_SQL\tplacement-select\t{AD_EXPOSURE_PLACEMENT_SELECT_SQL}\t[\"schedule--3--7\"]"
    );
    println!("AD_EXPOSURE_SQL\tsite-select\t{AD_EXPOSURE_SITE_CONTROL_SELECT_SQL}\t[\"public\"]");
    println!(
        "AD_EXPOSURE_SQL\tcampaign\t{AD_EXPOSURE_CAMPAIGN_SELECT_SQL}\t[1785913140000,1785913140000,\"schedule--3--7\",1785913140000]"
    );
    println!(
        "AD_EXPOSURE_SQL\texposure\t{AD_EXPOSURE_INSERT_SQL}\t[\"2026-08-04\",23,\"00000000-0000-4000-8000-000000000007\",false,1785920340000,false,\"schedule--3--7\",true,false,\"{}\",false,1785913140123,1785913140123]",
        "ab".repeat(32)
    );
}

/// Prove an earlier publication arriving after its first pending poll wins.
#[test]
fn concurrent_earlier_rejection_between_observer_polls_wins() {
    use std::cell::Cell;
    let earlier_published = Cell::new(false);
    let earlier_polls = Cell::new(0);
    let later_polls = Cell::new(0);
    let first = std::future::poll_fn(|_| {
        earlier_polls.set(earlier_polls.get() + 1);
        // the first scan occurs before its publication; the rescan sees it ready
        if earlier_published.get() {
            Poll::Ready(AdExposureSettled::<(), _> {
                completion_sequence: 1,
                output: Err(AdExposureIssueError::Source {
                    phase: AdExposureIssuePhase::Placement,
                    source: "earlier",
                }),
            })
        } else {
            Poll::Pending
        }
    });
    let second = std::future::poll_fn(|_| {
        later_polls.set(later_polls.get() + 1);
        // earlier publication is complete before this later receipt becomes observable
        earlier_published.set(true);
        Poll::Ready(AdExposureSettled::<(), _> {
            completion_sequence: 2,
            output: Err(AdExposureIssueError::Source {
                phase: AdExposureIssuePhase::SiteControl,
                source: "later",
            }),
        })
    });
    let third = std::future::pending::<AdExposureSettled<(), &'static str>>();
    let result = run(join_three_started(first, second, third));
    assert_eq!(
        result,
        Err(AdExposureIssueError::Source {
            phase: AdExposureIssuePhase::Placement,
            source: "earlier",
        })
    );
    assert_eq!(earlier_polls.get(), 2);
    assert_eq!(later_polls.get(), 1);
}
