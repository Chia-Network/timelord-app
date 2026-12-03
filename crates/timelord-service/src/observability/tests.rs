use super::metrics::{REVISION, VERSION};
use super::*;
use crate::runtime::{HardwareState, RuntimeState};
use crate::safety::JournalReset;
use crate::{Shared, runtime::RawState};
use axum::http::{StatusCode, header};
use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use timelord_core::{Chain, Config, Network};
use tokio::sync::watch;
use tower::ServiceExt;
fn fixture() -> (Arc<Shared>, Arc<Metrics>, HttpState) {
    let mut config = Config::default();
    config.node_mut().certificate = Some("/fixture/no-io.crt".into());
    config.node_mut().private_key = Some("/fixture/no-io.key".into());
    config.node_mut().ca_certificate = Some("/fixture/no-io-ca.crt".into());
    config.hardware.client_binary = Some("/fixture/no-io-client".into());
    config.hardware.boards=vec![toml::from_str("id='a'\nname='A'\nserial='SERIAL-A'\nclient_port=18110\ndevice_location=1\nprofile='manual'").unwrap()];
    let metrics = Metrics::new(Network::Mainnet).unwrap();
    metrics.register_boards(&config);
    let process = crate::operational::State::new(metrics.clone());
    let now = crate::unix_now();
    let mut runtime = {
        let mut fixture = RuntimeState::new(false);
        fixture.metric_epoch = metrics.begin_session();
        fixture.scheduler_initialized = true;
        fixture.node = "authenticated".into();
        fixture
    };
    runtime.boards.insert(
        "a".into(),
        HardwareState {
            lifecycle: crate::board_lifecycle::BoardLifecycle::fixture(
                crate::board_lifecycle::Phase::Connected,
                true,
                None,
                1,
            ),
            temperature_c: Some(40.),
            temperature_unix: now,
            frequency_mhz: Some(1500.),
            voltage_v: Some(1.),
            ..Default::default()
        },
    );
    let shared = Arc::new(
        crate::Shared::new(
            None,
            config,
            Arc::new(Mutex::new(runtime)),
            process.clone(),
            now,
            now,
        )
        .routed_by_config()
        .connected("a", &[0, 1]),
    );
    let (_, current) = watch::channel(shared.clone());
    let http = HttpState { current, process };
    (shared, metrics, http)
}
fn value(body: &str, name: &str, labels: &[&str]) -> Option<f64> {
    body.lines()
        .find(|line| {
            !line.starts_with('#')
                && (line.starts_with(&format!("{name}{{")) || line.starts_with(&format!("{name} ")))
                && labels.iter().all(|label| line.contains(label))
        })
        .and_then(|line| line.rsplit_once(' '))
        .and_then(|(_, v)| v.parse().ok())
}
fn labels<'a>(body: &'a str, name: &str) -> BTreeMap<&'a str, &'a str> {
    let line = body
        .lines()
        .find(|line| line.starts_with(&format!("{name}{{")))
        .unwrap();
    let labels = line.split_once('{').unwrap().1.split_once('}').unwrap().0;
    labels
        .split(',')
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap();
            (key, value.trim_matches('"'))
        })
        .collect()
}
async fn response(http: HttpState, path: &str) -> (StatusCode, String, String) {
    let response = routes()
        .with_state(http)
        .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let content = response
        .headers()
        .get(header::CONTENT_TYPE)
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    let body = String::from_utf8(
        to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    (status, content, body)
}
#[tokio::test]
async fn probes_distinguish_internal_failure_dependencies_and_normal_idle() {
    let (shared, _metrics, http) = fixture();
    assert_eq!(response(http.clone(), "/healthz").await.0, StatusCode::OK);
    // Two clients can cover CC/RC while ICC has no work. Tuning pause is independent.
    shared.runtime.lock().unwrap().tuning_paused = true;
    assert_eq!(response(http.clone(), "/readyz").await.0, StatusCode::OK);
    shared.runtime.lock().unwrap().pending[2] = 1;
    assert_eq!(
        response(http.clone(), "/readyz").await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    shared.runtime.lock().unwrap().pending[2] = 0;
    shared.runtime.lock().unwrap().node = "disconnected".into();
    assert_eq!(response(http.clone(), "/healthz").await.0, StatusCode::OK);
    assert!(
        response(http.clone(), "/readyz")
            .await
            .2
            .contains("waiting_for_node")
    );
    shared.process.fail();
    let body = response(http.clone(), "/metrics").await.2;
    assert_eq!(value(&body, "chia_timelord_healthy", &[]), Some(0.));
    assert_eq!(value(&body, "chia_timelord_ready", &[]), Some(0.));
    assert_eq!(
        response(http.clone(), "/healthz").await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert!(
        response(http.clone(), "/readyz")
            .await
            .2
            .contains("service_unavailable")
    );
    shared.process.stop();
    assert_eq!(
        response(http, "/healthz").await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
}
#[tokio::test]
async fn readiness_requires_initialization_fresh_managed_telemetry_or_verified_generation() {
    let (mut shared, _metrics, mut http) = fixture();
    shared.runtime.lock().unwrap().scheduler_initialized = false;
    assert!(
        response(http.clone(), "/readyz")
            .await
            .2
            .contains("waiting_for_chain_state")
    );
    shared.runtime.lock().unwrap().scheduler_initialized = true;
    shared
        .runtime
        .lock()
        .unwrap()
        .boards
        .get_mut("a")
        .unwrap()
        .temperature_unix = 1;
    assert_eq!(
        response(http.clone(), "/readyz").await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    // No filesystem access: a missing/unmanaged native binary changes the readiness source.
    let mut config = shared.config.clone();
    config.hardware.client_binary = None;
    shared = Arc::new(
        crate::Shared::new(
            None,
            config,
            shared.runtime.clone(),
            shared.process.clone(),
            shared.started_unix,
            shared.service_started_unix,
        )
        .with_clients(shared.clients.clone())
        .routed(shared.assignments()),
    );
    let (_, current) = watch::channel(shared.clone());
    http.current = current;
    assert_eq!(
        response(http.clone(), "/readyz").await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    shared
        .runtime
        .lock()
        .unwrap()
        .boards
        .get_mut("a")
        .unwrap()
        .lifecycle
        .verified(1, 0, 1);
    shared
        .runtime
        .lock()
        .unwrap()
        .boards
        .get_mut("a")
        .unwrap()
        .lifecycle
        .verified(1, 1, 1);
    assert_eq!(response(http.clone(), "/readyz").await.0, StatusCode::OK);
    // A reused socket slot needs a new proof; a verified predecessor is insufficient.
    shared
        .runtime
        .lock()
        .unwrap()
        .boards
        .get_mut("a")
        .unwrap()
        .lifecycle
        .forget_slot(1);
    assert_eq!(
        response(http.clone(), "/readyz").await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    shared
        .runtime
        .lock()
        .unwrap()
        .boards
        .get_mut("a")
        .unwrap()
        .lifecycle
        .verified(1, 1, 1);
    shared
        .runtime
        .lock()
        .unwrap()
        .boards
        .get_mut("a")
        .unwrap()
        .lifecycle
        .testing()
        .begin_attempt(crate::unix_now());
    assert_eq!(
        response(http.clone(), "/readyz").await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    shared.process.stop();
    assert!(
        response(http.clone(), "/readyz")
            .await
            .2
            .contains("stopping")
    );
    let body = response(http, "/metrics").await.2;
    assert!(!body.contains("chia_timelord_chain_assignment{"));
}
#[test]
fn compatibility_uses_last_completion_from_any_chain_and_drops_old_session_gauges() {
    let (shared, metrics, _) = fixture();
    let epoch = shared.runtime.lock().unwrap().metric_epoch;
    let initial = metrics.render(&shared, crate::unix_now()).unwrap();
    assert_eq!(value(&initial, "chia_timelord_estimated_ips", &[]), None);
    metrics.verified(epoch, Chain::Challenge, 1_000_000.9);
    metrics.verified(epoch, Chain::Reward, 900_000.1);
    metrics.verified(epoch, Chain::InfusedChallenge, 800_000.3);
    for stage in [
        ProofStage::Discriminant,
        ProofStage::ClientWait,
        ProofStage::RequestToVerified,
        ProofStage::Verification,
        ProofStage::BundleWait,
    ] {
        metrics.duration(Chain::Reward, stage, Duration::from_millis(2));
    }
    metrics.submitted(SubmissionKind::Signage, Duration::from_millis(1));
    let body = metrics.render(&shared, crate::unix_now()).unwrap();
    for stage in [
        ProofStage::Discriminant,
        ProofStage::ClientWait,
        ProofStage::RequestToVerified,
        ProofStage::Verification,
        ProofStage::BundleWait,
    ] {
        assert_eq!(
            value(
                &body,
                "chia_timelord_proof_duration_seconds_count",
                &[&format!("stage=\"{}\"", stage.label())]
            ),
            Some(1.)
        );
    }
    assert_eq!(
        value(&body, "chia_timelord_estimated_ips", &[]),
        Some(800_000.3)
    );
    if let Ok(path) = std::env::var("TIMELORD_TEST_EXPOSITION") {
        std::fs::write(path, &body).unwrap();
    }
    assert_eq!(
        value(
            &body,
            "chia_timelord_chain_estimated_ips",
            &["chain=\"challenge\""]
        ),
        Some(1_000_000.9)
    );
    assert_eq!(
        value(
            &body,
            "chia_timelord_proofs_verified_total",
            &["chain=\"reward\""]
        ),
        Some(1.)
    );
    assert!(
        body.lines()
            .filter(|l| !l.starts_with('#') && l.starts_with("chia_"))
            .all(|l| l.contains("network=\"mainnet\""))
    );
    metrics.disconnect(epoch);
    assert_eq!(
        value(
            &metrics.render(&shared, crate::unix_now()).unwrap(),
            "chia_timelord_estimated_ips",
            &[]
        ),
        None
    );
    let next = metrics.begin_session();
    shared.runtime.lock().unwrap().metric_epoch = next;
    metrics.verified(epoch, Chain::Reward, 2_000_000.);
    let body = metrics.render(&shared, crate::unix_now()).unwrap();
    assert_eq!(value(&body, "chia_timelord_estimated_ips", &[]), None);
    assert_eq!(
        value(
            &body,
            "chia_timelord_proofs_verified_total",
            &["chain=\"reward\""]
        ),
        Some(2.)
    );
    metrics.verified(next, Chain::Reward, 990_000.);
    assert_eq!(
        value(
            &metrics.render(&shared, crate::unix_now()).unwrap(),
            "chia_timelord_estimated_ips",
            &[]
        ),
        Some(990_000.)
    );
}
#[test]
fn raw_temperature_and_assignments_are_current_and_use_stable_identity() {
    let (shared, metrics, _) = fixture();
    let now = crate::unix_now();
    shared
        .runtime
        .lock()
        .unwrap()
        .boards
        .get_mut("a")
        .unwrap()
        .raw_sample(1, 1_200_000., RawState::Running, now);
    let body = metrics.render(&shared, now).unwrap();
    assert_eq!(
        value(
            &body,
            "chia_timelord_raw_ips",
            &["board=\"SERIAL-A\"", "engine=\"1\""]
        ),
        Some(1_200_000.)
    );
    assert_eq!(
        value(&body, "chia_timelord_board_frequency_hertz", &[]),
        Some(1_500_000_000.)
    );
    let raw_line = body
        .lines()
        .find(|l| l.starts_with("chia_timelord_raw_ips{"))
        .unwrap();
    assert!(!raw_line.contains("chain="));
    assert_eq!(
        value(
            &metrics.render(&shared, now + 6).unwrap(),
            "chia_timelord_raw_ips",
            &[]
        ),
        None
    );
    assert_eq!(
        value(
            &metrics.render(&shared, now + 31).unwrap(),
            "chia_timelord_board_temperature_celsius",
            &[]
        ),
        None
    );
    shared
        .runtime
        .lock()
        .unwrap()
        .boards
        .get_mut("a")
        .unwrap()
        .lifecycle
        .testing()
        .fault(crate::board_lifecycle::Fault::Transport, "lost".into(), now);
    let body = metrics.render(&shared, now).unwrap();
    assert_eq!(value(&body, "chia_timelord_raw_ips", &[]), None);
    assert_eq!(value(&body, "chia_timelord_board_up", &[]), Some(0.));
}
#[test]
fn serial_identity_survives_owner_change_and_obsolete_gauges_disappear() {
    let (shared, metrics, _) = fixture();
    let now = crate::unix_now();
    let mut config = shared.config.clone();
    config.hardware.boards[0].id = "new-owner".into();
    let hardware = shared.runtime.lock().unwrap().boards.remove("a").unwrap();
    shared
        .runtime
        .lock()
        .unwrap()
        .boards
        .insert("new-owner".into(), hardware);
    metrics.register_boards(&config);
    let moved = crate::Shared::new(
        None,
        config,
        shared.runtime.clone(),
        shared.process.clone(),
        now,
        now,
    )
    .routed_by_config()
    .connected("new-owner", &[0, 1]);
    let body = metrics.render(&moved, now).unwrap();
    assert_eq!(
        value(&body, "chia_timelord_board_up", &["board=\"SERIAL-A\""]),
        Some(1.)
    );
    assert!(!body.contains("board=\"new-owner\""));
    moved
        .runtime
        .lock()
        .unwrap()
        .boards
        .get_mut("new-owner")
        .unwrap()
        .temperature_c = None;
    let body = metrics.render(&moved, now).unwrap();
    assert_eq!(value(&body, "chia_timelord_ready", &[]), Some(0.));
    assert_eq!(
        value(&body, "chia_timelord_board_temperature_celsius", &[]),
        None
    );
    let removed = crate::Shared::new(
        None,
        Config::default(),
        moved.runtime.clone(),
        moved.process.clone(),
        now,
        now,
    );
    let body = metrics.render(&removed, now).unwrap();
    assert!(!body.contains("chia_timelord_chain_assignment{"));
    assert!(!body.contains("chia_timelord_board_state{"));
    assert!(body.contains("chia_timelord_asic_recoveries_total{"));
}
#[test]
fn process_totals_and_label_less_metrics_keep_their_exposition() {
    type Recorder = fn(&Metrics);
    let (shared, metrics, _) = fixture();
    let label_less: [(&str, Recorder, f64); 5] = [
        ("chia_timelord_chain_moves_total", |m| m.chains_moved(2), 2.),
        (
            "chia_timelord_topology_changes_total",
            Metrics::topology_changed,
            1.,
        ),
        (
            "chia_timelord_node_reconnects_total",
            |m| {
                m.connected();
                m.connected();
            },
            1.,
        ),
        (
            "chia_timelord_fastest_timelord",
            |m| m.peak_standing(PeakStanding::Fastest),
            1.,
        ),
        (
            "chia_timelord_slow_timelord",
            |m| m.peak_standing(PeakStanding::Slow),
            1.,
        ),
    ];
    let initial = metrics.render(&shared, crate::unix_now()).unwrap();
    for (name, _, _) in label_less {
        assert!(
            initial
                .lines()
                .any(|line| line.starts_with(&format!("# HELP {name} "))),
            "{name} initial HELP"
        );
        assert!(
            initial.contains(&format!("# TYPE {name} counter\n")),
            "{name} initial TYPE"
        );
        assert_eq!(
            value(&initial, name, &["network=\"mainnet\""]),
            Some(0.),
            "{name} initial"
        );
    }
    for name in [
        "chia_timelord_last_verified_proof_timestamp_seconds",
        "chia_timelord_last_submission_timestamp_seconds",
        "chia_timelord_last_node_message_timestamp_seconds",
        "chia_timelord_last_peak_received_timestamp_seconds",
    ] {
        assert_eq!(value(&initial, name, &[]), None, "{name} initial");
    }
    for (_, record, _) in label_less {
        record(&metrics);
    }
    metrics.asic_recovered("SERIAL-A", 1);
    metrics.submitted(SubmissionKind::Infusion, Duration::from_millis(2));
    metrics.unfinished_candidate(UnfinishedOutcome::Deferred, UnfinishedSource::Retry);
    metrics.duration(
        Chain::Reward,
        ProofStage::Verification,
        Duration::from_millis(3),
    );
    metrics.client_started("SERIAL-A", RestartReason::Topology);
    metrics.client_started("SERIAL-A", RestartReason::Usb);
    let node_message_before = crate::unix_now();
    metrics.node_message_received();
    let node_message_after = crate::unix_now();
    let peak_before = crate::unix_now();
    metrics.peak_received();
    let peak_after = crate::unix_now();
    assert_eq!(
        metrics.counter("client_restarts_total", &["SERIAL-A", "usb"]),
        1
    );
    assert_eq!(
        metrics.counter("asic_recoveries_total", &["SERIAL-A", "1"]),
        1
    );
    assert_eq!(
        metrics.counter("unfinished_candidates_total", &["deferred", "retry"]),
        1
    );
    let before = metrics.render(&shared, crate::unix_now()).unwrap();
    for (name, _, expected) in label_less {
        assert_eq!(
            value(&before, name, &["network=\"mainnet\""]),
            Some(expected),
            "{name} after"
        );
    }
    for (name, start, end) in [
        (
            "chia_timelord_last_node_message_timestamp_seconds",
            node_message_before,
            node_message_after,
        ),
        (
            "chia_timelord_last_peak_received_timestamp_seconds",
            peak_before,
            peak_after,
        ),
    ] {
        let timestamp = value(&before, name, &["network=\"mainnet\""]).unwrap();
        assert!(
            timestamp >= start as f64 && timestamp <= end as f64,
            "{name} after: {timestamp} not in {start}..={end}"
        );
    }
    let mut state = shared.runtime.lock().unwrap();
    *state = {
        let mut fixture = RuntimeState::new(false);
        fixture.metric_epoch = metrics.begin_session();
        fixture
    };
    drop(state);
    let after = metrics.render(&shared, crate::unix_now()).unwrap();
    for name in [
        "chia_timelord_asic_recoveries_total",
        "chia_timelord_chain_moves_total",
        "chia_timelord_fastest_timelord",
        "chia_timelord_last_node_message_timestamp_seconds",
        "chia_timelord_last_peak_received_timestamp_seconds",
        "chia_timelord_node_reconnects_total",
        "chia_timelord_slow_timelord",
        "chia_timelord_submissions_total",
        "chia_timelord_topology_changes_total",
    ] {
        assert_eq!(value(&before, name, &[]), value(&after, name, &[]));
    }
    assert_eq!(
        value(
            &after,
            "chia_timelord_proof_duration_seconds_count",
            &["stage=\"verification\""]
        ),
        Some(1.)
    );
    assert_eq!(
        value(&before, "chia_timelord_process_start_time_seconds", &[]),
        value(&after, "chia_timelord_process_start_time_seconds", &[])
    );
    let fresh = Metrics::new(Network::Mainnet)
        .unwrap()
        .render(&shared, crate::unix_now())
        .unwrap();
    assert_eq!(
        value(
            &fresh,
            "chia_timelord_submissions_total",
            &["kind=\"infusion\""]
        ),
        Some(0.)
    );
}

// Keep this fixture covering every documented metric family, including gauges
// that only appear in specific runtime states.
fn fixture_with_every_family() -> (Arc<Shared>, Arc<Metrics>) {
    let (shared, metrics, _) = fixture();
    let now = crate::unix_now();
    let epoch = shared.runtime.lock().unwrap().metric_epoch;
    {
        let mut state = shared.runtime.lock().unwrap();
        state.scheduler_height = Some(1_000);
        state.scheduler_deficit = Some(0);
        state
            .boards
            .get_mut("a")
            .unwrap()
            .raw_sample(1, 1_200_000., RawState::Running, now);
    }
    metrics.verified(epoch, Chain::Challenge, 1_000_000.);
    metrics.submitted(SubmissionKind::Signage, Duration::from_millis(1));
    metrics.duration(
        Chain::Challenge,
        ProofStage::Discriminant,
        Duration::from_millis(1),
    );
    metrics.safety_journal_reset(JournalReset::Missing);
    metrics.node_message_received();
    metrics.peak_received();
    (shared, metrics)
}

#[test]
fn build_info_series_have_version_and_revision_labels() {
    let (shared, metrics, _) = fixture();
    let body = metrics.render(&shared, crate::unix_now()).unwrap();
    assert_eq!(
        labels(&body, "chia_timelord_version"),
        BTreeMap::from([("network", "mainnet"), ("version", VERSION)])
    );
    assert_eq!(value(&body, "chia_timelord_version", &[]), Some(1.));
    assert_eq!(
        labels(&body, "chia_timelord_build_info"),
        BTreeMap::from([
            ("network", "mainnet"),
            ("revision", REVISION),
            ("version", VERSION),
        ])
    );
    assert_eq!(value(&body, "chia_timelord_build_info", &[]), Some(1.));
}

#[test]
fn documented_metric_help_matches_exposition() {
    let (shared, metrics) = fixture_with_every_family();
    let body = metrics.render(&shared, crate::unix_now()).unwrap();

    let docs = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/observability.md"
    ))
    .unwrap();
    let table = docs
        .split_once("| Metrics | Type / extra labels | Meaning |")
        .unwrap()
        .1;
    let mut documented = BTreeMap::new();
    for line in table.lines().skip(1) {
        if !line.starts_with('|') {
            break;
        }
        if line.starts_with("| ---") {
            continue;
        }
        let cells = line.split('|').map(str::trim).collect::<Vec<_>>();
        assert_eq!(cells.len(), 5, "unexpected docs row: {line}");
        let name = cells[1].trim_matches('`');
        assert!(
            documented
                .insert(name.to_owned(), cells[3].replace('`', ""))
                .is_none(),
            "duplicate docs row for {name}"
        );
    }
    let mut exported = BTreeMap::new();
    for line in body.lines() {
        if let Some(rest) = line.strip_prefix("# HELP chia_timelord_") {
            let (name, help) = rest.split_once(' ').unwrap();
            assert!(
                exported.insert(name.to_owned(), help.to_owned()).is_none(),
                "duplicate HELP for {name}"
            );
        }
    }
    for (name, help) in &exported {
        assert_eq!(documented.get(name), Some(help), "HELP drift for {name}");
    }
    for name in documented.keys() {
        assert!(
            exported.contains_key(name),
            "documented metric {name} is not exported"
        );
    }
}

#[test]
fn pending_activity_counts_cancellation_but_not_completed_work() {
    let (shared, metrics, _) = fixture();
    let activity = Activity::new(&shared.runtime, Chain::Challenge, Some(&metrics));
    assert_eq!(shared.runtime.lock().unwrap().pending[0], 1);
    drop(activity);
    let mut completed = Activity::new(&shared.runtime, Chain::Challenge, Some(&metrics));
    completed.finish();
    drop(completed);
    assert_eq!(shared.runtime.lock().unwrap().pending[0], 0);
    let body = metrics.render(&shared, crate::unix_now()).unwrap();
    assert_eq!(
        value(
            &body,
            "chia_timelord_work_cancelled_total",
            &["chain=\"challenge\""]
        ),
        Some(1.)
    );
    assert_eq!(
        value(
            &body,
            "chia_timelord_proof_duration_seconds_count",
            &["stage=\"request_to_verified\""]
        ),
        Some(1.)
    );
}
#[tokio::test]
async fn exposition_isolated_routes_and_concurrent_scrapes_are_consistent() {
    let (shared, metrics, http) = fixture();
    let epoch = shared.runtime.lock().unwrap().metric_epoch;
    metrics.verified(epoch, Chain::Challenge, 999_999.9);
    let producing = tokio::spawn({
        let metrics = metrics.clone();
        let runtime = shared.runtime.clone();
        async move {
            let mut activity = Activity::new(&runtime, Chain::Challenge, Some(&metrics));
            for _ in 0..50 {
                metrics.verified(epoch, Chain::Challenge, 999_999.9);
                tokio::task::yield_now().await;
            }
            activity.finish();
        }
    });
    let mut requests = tokio::task::JoinSet::new();
    for _ in 0..20 {
        let http = http.clone();
        requests.spawn(async move { response(http, "/metrics").await });
    }
    while let Some(result) = requests.join_next().await {
        let (status, content, body) = result.unwrap();
        assert_eq!(status, StatusCode::OK);
        assert!(content.starts_with("text/plain; version=0.0.4"));
        assert_eq!(
            value(&body, "chia_timelord_estimated_ips", &[]),
            Some(999_999.9)
        );
    }
    producing.await.unwrap();
    assert_eq!(metrics.counter("proofs_verified_total", &["challenge"]), 51);
    let status = routes()
        .with_state(http)
        .oneshot(
            Request::builder()
                .uri("/v1/status")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(status.status(), StatusCode::NOT_FOUND);
}
#[test]
fn restart_classification_uses_typed_causes_not_display_text() {
    use crate::hardware::{NativeFailure, NativeFailureKind};
    for (kind, expected) in [
        (NativeFailureKind::Thermal, RestartReason::Thermal),
        (NativeFailureKind::Readback, RestartReason::Readback),
        (NativeFailureKind::SensorUnavailable, RestartReason::Sensor),
        (NativeFailureKind::ControlClosed, RestartReason::Process),
        (NativeFailureKind::Protocol, RestartReason::Process),
    ] {
        let error = anyhow::Error::new(NativeFailure::new(kind, "arbitrary display text"))
            .context("Board name");
        assert_eq!(restart_reason(&error), expected);
    }
    for text in [
        "temperature_limit",
        "temperature_limit readback USB verification",
    ] {
        assert_eq!(
            restart_reason(&anyhow::anyhow!(text)),
            RestartReason::Process
        );
    }
}

#[test]
fn incomplete_snapshots_never_republish_a_previous_productive_gauge() {
    let (shared, metrics, _) = fixture();
    let epoch = shared.runtime.lock().unwrap().metric_epoch;
    metrics.verified(epoch, Chain::Challenge, 1_000_000.);
    assert!(
        metrics
            .render(&shared, crate::unix_now())
            .unwrap()
            .contains("chia_timelord_estimated_ips{")
    );
    let process = shared.process.clone();
    shared.runtime.lock().unwrap().node = "disconnected".into();
    assert!(
        !metrics
            .render(&shared, crate::unix_now())
            .unwrap()
            .contains("chia_timelord_estimated_ips{")
    );
    shared.runtime.lock().unwrap().node = "authenticated".into();
    process.stop();
    let stopping = metrics.render(&shared, crate::unix_now()).unwrap();
    assert!(!stopping.contains("chia_timelord_estimated_ips{"));
    assert!(!stopping.contains("chia_timelord_chain_estimated_ips{"));
}

#[test]
fn productive_work_survives_observer_failure_but_not_essential_failure() {
    let (shared, _, _) = fixture();
    let process = shared.process.clone();
    process.fail();
    let state = snapshot(&shared, crate::unix_now());
    assert!(state.work_ready);
    assert!(!state.healthy);
    assert!(!state.readiness.ready);
    assert_eq!(state.readiness.reason, "service_unavailable");
    process.essential_failure();
    let state = snapshot(&shared, crate::unix_now());
    assert!(!state.work_ready);
    assert_eq!(state.epoch, None);
}
#[test]
fn admission_activity_counts_pending_work_without_a_metric_handle() {
    let runtime = Mutex::new(RuntimeState::admission());
    let mut completed = Activity::new(&runtime, Chain::Challenge, None);
    assert_eq!(runtime.lock().unwrap().pending[0], 1);
    completed.finish();
    drop(completed);
    drop(Activity::new(&runtime, Chain::Challenge, None));
    assert_eq!(runtime.lock().unwrap().pending[0], 0);
}
#[test]
fn candidates_full_is_exported_at_zero_before_any_event() {
    let (shared, _, _) = fixture();
    let body = Metrics::new(Network::Mainnet)
        .unwrap()
        .render(&shared, crate::unix_now())
        .unwrap();
    for source in ["node", "retry"] {
        assert_eq!(
            value(
                &body,
                "chia_timelord_unfinished_candidates_total",
                &[
                    "outcome=\"candidates_full\"",
                    &format!("source=\"{source}\"")
                ]
            ),
            Some(0.),
            "{source}"
        );
    }
}
