//! Compare the locked policy projections against both current TypeScript owners.

use super::*;

const CASES: &str = include_str!("native_locked_policy_view_cases.tsv");
const NOW: i64 = 1000;

/// Decode the test row's fixed field order.
fn flag(bits: &str) -> LockedNativeFlag {
    let &[enabled, kill, allowlist] = bits.as_bytes() else {
        panic!("fixture flag requires three bits")
    };
    LockedNativeFlag {
        enabled: enabled == b'1',
        kill_switch: kill == b'1',
        allowlisted: allowlist == b'1',
    }
}

/// Exercise the full status/config policy views and their exact threshold inclusivity.
#[test]
fn actual_locked_policy_fixture() {
    println!("native locked policy oracle begin");
    // full fixture includes healthy bootstrap differences and exact bucket edges
    for row in CASES.lines() {
        let fields = row.split('\t').collect::<Vec<_>>();
        let &[
            label,
            parent,
            automatic,
            profile,
            healthy,
            detector,
            revoked,
            remaining,
            config_scope,
            generation,
            expected,
        ] = fields.as_slice()
        else {
            panic!("invalid policy fixture");
        };
        let scopes = [match config_scope {
            "1" => AutomaticCheckinNativeScope::ConfigRead,
            _ => AutomaticCheckinNativeScope::StatusRead,
        }];
        let view = LockedNativePolicyView {
            parent: flag(parent),
            automatic: flag(automatic),
            profile: (profile != "missing").then_some(LockedNativePolicyProfile {
                opted_out: profile == "out",
                automatic_checkins_enabled: profile != "off",
            }),
            enrollment: LockedNativePolicyEnrollment {
                health_is_healthy: healthy == "1",
                detector_enabled: detector == "1",
                revoked_at: (revoked == "1").then(|| Time::new(NOW - 1).unwrap()),
                token_expires_at: Time::new(NOW + remaining.parse::<i64>().unwrap()).unwrap(),
                scopes: &scopes,
            },
            generation: generation
                .parse()
                .ok()
                .and_then(NativePolicyGeneration::new)
                .map_or(
                    LockedNativePolicyGeneration::Invalid,
                    LockedNativePolicyGeneration::Safe,
                ),
        };
        let now = Time::new(NOW).unwrap();
        let result = match (view.status(now), view.bootstrap(now)) {
            (Ok(status), Ok(config)) => {
                assert_eq!(
                    status.server_policy_generation,
                    config.server_policy_generation.get() as f64
                );
                format!(
                    "{}:{}:{}:{}|{}:{}|{}",
                    status.automatic_enabled,
                    status.credential_expiry_bucket.as_str(),
                    status.rotate_recommended,
                    status.schema_version,
                    config.terminal_enabled,
                    config.vessel_enabled(),
                    config.server_policy_generation.get()
                )
            }
            (
                Err(InvalidLockedNativePolicyGeneration),
                Err(InvalidLockedNativePolicyGeneration),
            ) => "invalid".into(),
            _ => panic!("both locked projections validate the same generation"),
        };
        assert_eq!(result, expected, "{label}");
        println!("{label}\t{result}");
    }
    println!("native locked policy oracle end");
}
