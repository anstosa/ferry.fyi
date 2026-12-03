use super::*;
use crate::{
    api::{
        camera_diagnostic_read_wire::read_public_camera_diagnostic_route,
        camera_diagnostic_reads::{
            CameraDiagnosticRead, CameraDiagnosticReadRate, DevelopmentCameraDiagnostics,
            PublicCameraDiagnosticRead,
        },
    },
    http::{camera_diagnostic_rate::CameraDiagnosticRateLimits, rate_limit::IpPartition},
};
use std::{
    future::ready,
    pin::pin,
    sync::Mutex,
    task::{Context, Poll, Waker},
};

/// Settle the deliberately synchronous inert storage futures.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("fixture unexpectedly pending"),
    }
}

#[derive(Default)]
struct Storage {
    trace: Mutex<Vec<&'static str>>,
    empty: bool,
    inconsistent: bool,
}

impl CameraCaptureListEffects for Storage {
    type Error = ();

    /// Observe root admission without creating a filesystem path.
    fn ensure_capture_root(&self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.trace.lock().unwrap().push("root");
        ready(Ok(()))
    }

    /// Lend the exact inert directory enumeration order.
    fn list_capture_directory(
        &self,
    ) -> impl Future<Output = Result<Vec<CameraCaptureDirectoryEntry>, Self::Error>> + Send {
        self.trace.lock().unwrap().push("entries");
        let entries = if self.empty {
            vec![]
        } else {
            [
                ("run-old", true),
                ("run-new", true),
                ("run-empty", true),
                ("notes", false),
            ]
            .into_iter()
            .map(|(name, is_directory)| CameraCaptureDirectoryEntry {
                name: name.into(),
                is_directory,
            })
            .collect()
        };
        ready(Ok(entries))
    }

    /// Return all selected facts in the source enumeration order.
    fn read_capture_run_facts<'effect>(
        &'effect self,
        session_ids: &'effect [String],
    ) -> impl Future<Output = Result<Vec<CameraCaptureRunFacts>, Self::Error>> + Send + 'effect
    {
        self.trace.lock().unwrap().push("facts");
        assert_eq!(session_ids, ["run-old", "run-new", "run-empty"]);
        let mut facts = vec![
            CameraCaptureRunFacts {
                session_id: "run-old".into(),
                request: Some(CameraCaptureRequestFacts {
                    camera_ids: Some(vec!["camera-a".into()]),
                    image_limit: Some(12.0),
                    interval_seconds: Some(5.0),
                }),
                session: None,
                stored_bytes: 0.0,
                log_tail: "waiting\n".into(),
            },
            CameraCaptureRunFacts {
                session_id: "run-new".into(),
                request: Some(CameraCaptureRequestFacts {
                    camera_ids: Some(vec!["camera-a".into()]),
                    image_limit: Some(12.0),
                    interval_seconds: Some(5.0),
                }),
                session: Some(CameraCaptureSessionFacts {
                    camera_ids: Some(vec![]),
                    started_at: Some("2026-11-26T04:00:00.000Z".into()),
                    image_limit: Some(0.0),
                    stored_frames: Some(2.0),
                    status: Some("completed".into()),
                    rounds_completed: Some(3.0),
                    ..Default::default()
                }),
                stored_bytes: 512.0,
                log_tail: "done\n".into(),
            },
            CameraCaptureRunFacts {
                session_id: "run-empty".into(),
                request: None,
                session: None,
                stored_bytes: 0.0,
                log_tail: String::new(),
            },
        ];
        // exercise the service's identity contract on an inconsistent held response
        if self.inconsistent {
            facts.swap(0, 1);
        }
        ready(Ok(facts))
    }

    /// Fixture keys use source-equivalent simple ASCII collation.
    fn compare_capture_sort_keys(&self, left: &str, right: &str) -> Ordering {
        left.cmp(right)
    }
}

struct NoDocuments;

impl CameraDiagnosticFileEffects for NoDocuments {
    type Error = ();

    /// No unrelated document read is part of the list route.
    fn read_document(
        &self,
        _document: CameraDiagnosticDocument,
    ) -> impl Future<Output = Result<Vec<u8>, Self::Error>> + Send {
        ready(Err(()))
    }

    /// No media read is part of the list route.
    fn read_benchmark_frame<'effect>(
        &'effect self,
        _filename: &'effect str,
    ) -> impl Future<Output = Result<Option<CameraDiagnosticFrame>, Self::Error>> + Send + 'effect
    {
        ready(Err(()))
    }
}

// Execute the actual native service behind the existing public capture-list route.
#[test]
fn emits_native_capture_list() {
    let store = Storage::default();
    let limits = CameraDiagnosticRateLimits::default();
    let effects = CameraDiagnosticReadApplication {
        identity: &(),
        documents: &NoDocuments,
        captures: &store,
    };
    let permit = PublicCameraDiagnosticRead::admit(
        DevelopmentCameraDiagnostics::admit(Some("development")),
        "GET",
    )
    .unwrap();
    let response = settle(read_public_camera_diagnostic_route(
        permit,
        CameraDiagnosticRead::CaptureRuns,
        CameraDiagnosticReadRate {
            limits: &limits,
            partition: IpPartition::from_trusted_text("192.0.2.10").unwrap(),
            now_ms: 1000,
            partition_digest: [0; 6],
        },
        &effects,
    ))
    .unwrap();
    assert_eq!(response.metadata.status, 200);
    assert_eq!(response.metadata.rate_headers.len(), 1);
    assert_eq!(*store.trace.lock().unwrap(), ["root", "entries", "facts"]);
    println!("capture summary begin");
    print!(
        "{}",
        std::str::from_utf8(response.representation()).unwrap()
    );
    println!("capture summary end");
}

// Empty roots never request arbitrary summary facts.
#[test]
fn empty_root_does_not_read_run_facts() {
    let store = Storage {
        empty: true,
        ..Default::default()
    };
    assert!(settle(list_camera_capture_runs(&store)).unwrap().is_empty());
    assert_eq!(*store.trace.lock().unwrap(), ["root", "entries"]);
}

// A wrong physical identity cannot be substituted into a normal summary.
#[test]
fn inconsistent_batch_is_not_projected() {
    let store = Storage {
        inconsistent: true,
        ..Default::default()
    };
    assert!(matches!(
        settle(list_camera_capture_runs(&store)),
        Err(CameraCaptureListError::UnexpectedFacts)
    ));
}
