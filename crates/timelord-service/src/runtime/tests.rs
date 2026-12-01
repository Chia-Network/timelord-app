use super::*;

#[path = "tests/node_fixture.rs"]
mod node_fixture;
use node_fixture::*;

#[test]
fn timelord_handshake_capability_is_advertised_once() {
    let greeting = timelord_handshake("mainnet");
    assert_eq!(
        greeting
            .capabilities
            .iter()
            .filter(|capability| capability.0 == 6)
            .count(),
        1
    );
    assert!(greeting.capabilities.contains(&(6, "1".to_owned())));
    let other = handshake("mainnet", NodeType::FullNode, 0);
    assert!(
        !other
            .capabilities
            .iter()
            .any(|capability| capability.0 == 6)
    );
}

use crate::unix_now;
#[test]
fn busy_node_confirmation_keeps_the_connection_and_withholds_stale_work() {
    let sent = Instant::now();
    for seconds in [5, 10, 25, 32, 59] {
        assert!(
            waiting_for_infusion_confirmation(
                true,
                Some(sent),
                sent + Duration::from_secs(seconds),
            )
            .unwrap(),
            "Expired scheduler must remain blocked while node validation finishes"
        );
    }
    for seconds in [60, 90] {
        assert!(
            waiting_for_infusion_confirmation(
                true,
                Some(sent),
                sent + Duration::from_secs(seconds),
            )
            .is_err(),
            "Repeated node messages must not extend the submission deadline"
        );
    }
    assert!(waiting_for_infusion_confirmation(true, None, sent).is_err());
    // An accepted peak clears the scheduler's wait and permits fresh work.
    assert!(!waiting_for_infusion_confirmation(false, None, sent).unwrap());
    assert!(
        !waiting_for_infusion_confirmation(false, Some(sent), sent + Duration::from_secs(90))
            .unwrap()
    );
    // A later successful infusion submission gets its own bounded window.
    let later = sent + Duration::from_secs(100);
    assert!(
        waiting_for_infusion_confirmation(true, Some(later), later + Duration::from_secs(5))
            .unwrap()
    );
}

#[test]
fn current_unfinished_envelope_is_exact_and_does_not_silently_ignore_mmr() {
    let current = include_bytes!("../../tests/fixtures/unfinished-block.bin");
    let decoded = decode_unfinished(current).unwrap();
    assert_eq!(decoded.difficulty, 2416);
    assert_eq!(decoded.sub_slot_iters, 587202560);
    let legacy = &current[..current.len() - 1];
    assert_eq!(decode_unfinished(legacy).unwrap(), decoded);
    assert!(decode_unfinished(&legacy[..legacy.len() - 1]).is_err());
    let mut mmr = legacy.to_vec();
    mmr.push(1);
    mmr.extend([42; 32]);
    assert_eq!(
        decode_unfinished(&mmr).unwrap().header_mmr_root,
        Some(dg_xch_core::blockchain::sized_bytes::Bytes32::const_new(
            [42; 32]
        ))
    );
    for extension in [vec![2], vec![0, 0], vec![1], vec![1; 32], vec![1; 34]] {
        let mut malformed = legacy.to_vec();
        malformed.extend(extension);
        assert!(decode_unfinished(&malformed).is_err());
    }
}
#[test]
fn invalid_candidate_does_not_reset_the_scheduler_or_discard_later_work() {
    use dg_xch_core::protocols::timelord::NewUnfinishedBlockTimelord;
    let fixture = fixture_json();
    let mut scheduler = fixture_scheduler();
    let metrics = crate::observability::Metrics::new(timelord_core::Network::Mainnet).unwrap();
    let version = ChiaProtocolVersion::default();
    scheduler.set_peak(fixture_peak()).unwrap();
    let generation = scheduler.generation();
    let raw = fixture_peer_sequence(1);
    let mut bad: NewUnfinishedBlockTimelord = decode_exact(&raw).unwrap();
    bad.reward_chain_block.proof_of_space =
        serde_json::from_value(fixture["rows"][0]["reward_block"]["proof_of_space"].clone())
            .unwrap();
    bad.reward_chain_block.proof_of_space.proof =
        serde_json::from_value(serde_json::json!("0x00")).unwrap();
    let rejected = handle_unfinished(&mut scheduler, &bad.to_bytes(version).unwrap(), &metrics);
    assert!(
        rejected.is_err(),
        "invalid candidate must be rejected, not deferred"
    );
    assert_eq!(
        metrics.counter("unfinished_candidates_total", &["rejected", "node"]),
        1
    );
    assert_eq!(
        metrics.counter("unfinished_candidates_total", &["rejected", "retry"]),
        0
    );
    assert!(scheduler.initialized());
    assert_eq!(scheduler.generation(), generation);
    let expected_hash = decode_exact::<NewUnfinishedBlockTimelord>(&raw)
        .unwrap()
        .reward_chain_block
        .hash()
        .unwrap();
    let admitted = handle_unfinished(&mut scheduler, &raw, &metrics).unwrap();
    assert_eq!(admitted, Admission::Admitted(expected_hash));
    assert_eq!(
        metrics.counter("unfinished_candidates_total", &["admitted", "node"]),
        1
    );
    assert_eq!(
        metrics.counter("unfinished_candidates_total", &["admitted", "retry"]),
        0
    );
    assert!(scheduler.initialized());
    assert_eq!(scheduler.generation(), generation);
    assert!(
        !scheduler
            .add_unfinished(decode_exact(&raw).unwrap())
            .unwrap(),
        "later valid candidate was already admitted"
    );
}
#[test]
fn early_infused_request_keeps_the_validated_input_and_generation() {
    use dg_xch_core::blockchain::{
        class_group_element::ClassgroupElement,
        sized_bytes::{Bytes32, Bytes100},
    };
    let input = ClassgroupElement {
        data: Bytes100::const_new([5; 100]),
    };
    let work = primer_request(Bytes32::const_new([42; 32]), input, 73, 1024);
    assert_eq!(work.input, input);
    assert_eq!(work.generation, 73);
    assert_eq!(work.iterations, 1);
    assert_eq!(work.discriminant_bits, 1024);
}
#[test]
fn peer_role_network_and_message_type_are_all_required() {
    let mut greeting = handshake("mainnet", NodeType::FullNode, 8444);
    assert!(validate_handshake(ProtocolMessageTypes::Handshake, &greeting, "mainnet").is_ok());
    assert!(validate_handshake(ProtocolMessageTypes::Handshake, &greeting, "testnet11").is_err());
    greeting.node_type = NodeType::Farmer as u8;
    assert!(validate_handshake(ProtocolMessageTypes::Handshake, &greeting, "mainnet").is_err());
    assert!(
        validate_handshake(ProtocolMessageTypes::NewPeakTimelord, &greeting, "mainnet").is_err()
    );
}
#[tokio::test]
async fn custom_network_uses_the_exact_exported_id_over_authenticated_tls() {
    fixture("chia.net", false, true).await.unwrap();
}
async fn fixture(server_name: &str, board_fault: bool, custom: bool) -> Result<()> {
    let TlsFixture {
        _temp,
        mut config,
        listener,
        server_tls,
        network_id,
    } = tls_fixture(server_name, custom).await?;
    let task = tokio::spawn(async move {
        let mut socket = accept_node(listener, server_tls, network_id).await?;
        if board_fault {
            socket
                .send(Message::Ping(b"board-isolation".to_vec().into()))
                .await?;
            loop {
                match socket
                    .next()
                    .await
                    .context("Peer closed during board fault")??
                {
                    Message::Pong(value) if value.as_ref() == b"board-isolation" => break,
                    Message::Ping(value) => socket.send(Message::Pong(value)).await?,
                    _ => {}
                }
            }
        } else {
            let _ = socket.next().await;
        }
        Ok::<_, anyhow::Error>(())
    });
    if board_fault {
        config.hardware.boards = vec![toml::from_str(
            "id='failed'\nname='Failed'\nclient_port=18110",
        )?];
        let process = crate::operational::State::fixture();
        let runtime = Arc::new(std::sync::Mutex::new(RuntimeState::default()));
        runtime.lock().unwrap().boards.insert(
            "failed".into(),
            HardwareState {
                lifecycle: crate::board_lifecycle::BoardLifecycle::fixture(
                    crate::board_lifecycle::Phase::InvalidProof,
                    false,
                    Some(crate::board_lifecycle::Fault::InvalidProof),
                    0,
                ),
                ..Default::default()
            },
        );
        let backend = AsicBackend::new(runtime.clone(), process.clone());
        let shared = Arc::new(
            crate::Shared::new(
                None,
                config,
                runtime,
                process,
                unix_now(),
                crate::unix_now(),
            )
            .routed_by_config(),
        );
        let session = tokio::spawn(session(shared, Arc::new(backend)));
        let result = tokio::time::timeout(Duration::from_secs(3), task).await;
        session.abort();
        let _ = session.await;
        result???;
        return Ok(());
    }
    let result = connect(&config).await;
    match result {
        Ok(mut socket) => {
            socket.close(None).await?;
            task.await??;
            Ok(())
        }
        Err(error) => {
            task.abort();
            let _ = task.await;
            Err(error)
        }
    }
}
#[tokio::test]
async fn submissions_count_only_successful_sends() {
    let (shared, stage, metrics) = submission_fixture();
    assert!(
        submit(&shared, SubmissionKind::Signage, &stage, async {
            bail!("fixture send failed")
        })
        .await
        .is_err()
    );
    assert_eq!(metrics.counter("submissions_total", &["signage"]), 0);
    submit(&shared, SubmissionKind::Signage, &stage, async { Ok(()) })
        .await
        .unwrap();
    assert_eq!(metrics.counter("submissions_total", &["signage"]), 1);
}
fn submission_fixture() -> (
    crate::Shared,
    timelord_supervisor::progress::Guard,
    Arc<crate::observability::Metrics>,
) {
    let metrics = crate::observability::Metrics::new(timelord_core::Network::Mainnet).unwrap();
    let process = crate::operational::State::new(metrics.clone());
    let shared = crate::Shared::new(
        None,
        Config::default(),
        Arc::new(std::sync::Mutex::new(RuntimeState::new(false))),
        process,
        unix_now(),
        unix_now(),
    );
    let stage = shared.process.progress.begin(
        timelord_supervisor::progress::Resource::Scheduler,
        0,
        0,
        timelord_supervisor::progress::Stage::Scheduler,
    );
    (shared, stage, metrics)
}
#[tokio::test]
async fn submit_recorded_does_not_record_a_failed_write() {
    let (shared, stage, metrics) = submission_fixture();
    let hash = Bytes32::const_new([9; 32]);
    let mut submitted = SubmittedInfusions::default();
    assert!(
        submit_recorded(
            &shared,
            SubmissionKind::Infusion,
            &stage,
            async { bail!("fixture send failed") },
            Some(hash),
            &mut submitted,
        )
        .await
        .is_err()
    );
    assert!(!submitted.take(&hash));
    assert!(submitted.last_written().is_none());
    assert_eq!(metrics.counter("submissions_total", &["infusion"]), 0);
}
#[tokio::test]
async fn submit_recorded_records_an_infusion_after_a_successful_write() {
    let (shared, stage, metrics) = submission_fixture();
    let hash = Bytes32::const_new([9; 32]);
    let mut submitted = SubmittedInfusions::default();
    submit_recorded(
        &shared,
        SubmissionKind::Infusion,
        &stage,
        async { Ok(()) },
        Some(hash),
        &mut submitted,
    )
    .await
    .unwrap();
    assert_eq!(metrics.counter("submissions_total", &["infusion"]), 1);
    assert!(submitted.last_written().is_some());
    assert!(submitted.take(&hash));
}
#[tokio::test]
async fn submit_recorded_without_an_infusion_records_nothing() {
    let (shared, stage, _) = submission_fixture();
    let mut submitted = SubmittedInfusions::default();
    submit_recorded(
        &shared,
        SubmissionKind::Signage,
        &stage,
        async { Ok(()) },
        None,
        &mut submitted,
    )
    .await
    .unwrap();
    assert!(submitted.hashes.is_empty());
    assert!(submitted.last_written().is_none());
}
#[tokio::test]
async fn submission_transitions_the_scheduler_owner_instead_of_replacing_it() {
    use timelord_supervisor::progress::{Resource, Stage};
    let metrics = crate::observability::Metrics::new(timelord_core::Network::Mainnet).unwrap();
    let process = crate::operational::State::new(metrics.clone());
    let shared = crate::Shared::new(
        None,
        Config::default(),
        Arc::new(std::sync::Mutex::new(RuntimeState::new(false))),
        process,
        unix_now(),
        unix_now(),
    );
    let process = shared.process.clone();
    let guard = process
        .progress
        .begin(Resource::Scheduler, 12, 42, Stage::Scheduler);
    let scheduler = |sequence| {
        process
            .progress
            .snapshot(1, sequence)
            .unwrap()
            .slot(Resource::Scheduler)
    };
    let previous = scheduler(1).unwrap();
    submit(&shared, SubmissionKind::Signage, &guard, async {
        let work = scheduler(2).unwrap();
        assert_eq!(work.id, previous.id);
        assert_eq!(work.generation, previous.generation);
        assert_eq!(work.stage, Stage::Submitting);
        Ok(())
    })
    .await
    .unwrap();
    assert!(scheduler(3).is_some());
    drop(guard);
    assert!(scheduler(4).is_none());
}

#[tokio::test]
async fn authenticates_a_mutual_tls_chia_websocket_with_a_fixture_only_identity() {
    fixture("chia.net", false, false).await.unwrap();
}
#[tokio::test]
async fn rejects_an_incorrect_tls_server_name() {
    assert!(fixture("wrong.invalid", false, false).await.is_err());
}
#[tokio::test]
async fn full_node_session_keeps_answering_while_a_board_is_latched_off() {
    fixture("chia.net", true, false).await.unwrap();
}
#[tokio::test]
async fn session_records_a_new_peak_from_the_node() {
    let TlsFixture {
        _temp,
        config,
        listener,
        server_tls,
        network_id,
    } = tls_fixture("chia.net", true).await.unwrap();
    let peak = fixture_peak();
    let frame = encode(ProtocolMessageTypes::NewPeakTimelord, &peak, None).unwrap();
    let task = tokio::spawn(async move {
        let mut socket = accept_node(listener, server_tls, network_id).await?;
        socket.send(frame).await?;
        while let Some(_frame) = socket.next().await {}
        Ok::<_, anyhow::Error>(())
    });
    let process = crate::operational::State::fixture();
    let runtime = Arc::new(std::sync::Mutex::new(RuntimeState::default()));
    let backend = AsicBackend::new(runtime.clone(), process.clone());
    let shared = Arc::new(
        crate::Shared::new(
            None,
            config,
            runtime,
            process,
            unix_now(),
            crate::unix_now(),
        )
        .routed_by_config(),
    );
    let metrics = shared.metrics().unwrap().clone();
    let session = tokio::spawn(session(shared, Arc::new(backend)));
    let observed = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if metrics.counter("slow_timelord", &[]) == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    // session() does not exit on its own while no board is configured; abort is required.
    session.abort();
    let _ = session.await;
    tokio::time::timeout(Duration::from_secs(3), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    observed.expect("the session did not record the node's peak");
    assert_eq!(metrics.counter("peak_updates_total", &["accepted"]), 1);
    assert_eq!(metrics.counter("fastest_timelord", &[]), 0);
}

struct LogBuffer(Arc<std::sync::Mutex<Vec<u8>>>);
impl std::io::Write for LogBuffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
fn capture_logs(run: impl FnOnce()) -> String {
    let buffer = Arc::new(std::sync::Mutex::new(Vec::new()));
    let writer = buffer.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(move || LogBuffer(writer.clone()))
        .finish();
    tracing::subscriber::with_default(subscriber, run);
    String::from_utf8(buffer.lock().unwrap().clone()).unwrap()
}

#[test]
fn candidates_full_admission_maps_to_its_own_outcome() {
    assert_eq!(
        admission_outcome(Admission::CandidatesFull),
        UnfinishedOutcome::CandidatesFull
    );
}

#[test]
fn candidates_full_logs_a_distinct_warning() {
    let logs = capture_logs(|| {
        log_admission(
            Admission::CandidatesFull,
            None,
            UnfinishedSource::Retry,
            None,
        )
    });
    assert!(
        logs.lines().any(|line| line.contains(" WARN ")
            && line.contains(
                "Unfinished block matches the current peak but the scheduled-candidate set is full"
            )),
        "{logs}"
    );
}

#[test]
fn retry_candidates_full_counts_only_its_outcome() {
    let metrics = crate::observability::Metrics::new(timelord_core::Network::Mainnet).unwrap();
    let hash = dg_xch_core::blockchain::sized_bytes::Bytes32::const_new([9; 32]);
    let outcome: Result<Admission, String> = Ok(Admission::CandidatesFull);
    record(outcome, UnfinishedSource::Retry, None, Some(hash), &metrics);
    assert_eq!(
        metrics.counter("unfinished_candidates_total", &["candidates_full", "retry"]),
        1
    );
    assert_eq!(
        metrics.counter("unfinished_candidates_total", &["ignored", "retry"]),
        0
    );
    assert_eq!(
        metrics.counter("unfinished_candidates_total", &["duplicate", "retry"]),
        0
    );
}

#[test]
fn retry_candidates_full_warning_includes_the_block_hash() {
    let metrics = crate::observability::Metrics::new(timelord_core::Network::Mainnet).unwrap();
    let hash = dg_xch_core::blockchain::sized_bytes::Bytes32::const_new([9; 32]);
    let outcome: Result<Admission, String> = Ok(Admission::CandidatesFull);
    let logs =
        capture_logs(|| record(outcome, UnfinishedSource::Retry, None, Some(hash), &metrics));
    assert!(
        logs.lines().any(|line| line.contains(" WARN ")
            && line.contains(
                "Unfinished block matches the current peak but the scheduled-candidate set is full"
            )
            && line.contains(&hash.to_string())),
        "{logs}"
    );
}

#[test]
fn retry_deferred_queue_full_warning_includes_the_block_hash() {
    let metrics = crate::observability::Metrics::new(timelord_core::Network::Mainnet).unwrap();
    let hash = dg_xch_core::blockchain::sized_bytes::Bytes32::const_new([10; 32]);
    let outcome: Result<Admission, String> = Ok(Admission::DeferredQueueFull);
    let logs =
        capture_logs(|| record(outcome, UnfinishedSource::Retry, None, Some(hash), &metrics));
    assert!(
        logs.lines().any(|line| line.contains(" WARN ")
            && line.contains("Deferred unfinished block queue is full")
            && line.contains(&hash.to_string())),
        "{logs}"
    );
}

#[test]
fn retry_outcomes_are_recorded_with_their_hash_and_source() {
    let metrics = crate::observability::Metrics::new(timelord_core::Network::Mainnet).unwrap();
    let hash = dg_xch_core::blockchain::sized_bytes::Bytes32::const_new([11; 32]);
    let outcome: Result<Admission, String> = Ok(Admission::CandidatesFull);
    let logs = capture_logs(|| record_retry_outcomes([(hash, outcome)], &metrics));
    assert!(
        logs.lines().any(|line| line.contains(" WARN ")
            && line.contains(
                "Unfinished block matches the current peak but the scheduled-candidate set is full"
            )
            && line.contains(&hash.to_string())),
        "{logs}"
    );
    assert_eq!(
        metrics.counter("unfinished_candidates_total", &["candidates_full", "retry"]),
        1
    );
}

#[test]
fn retry_rejection_counts_as_rejected_not_ignored() {
    let metrics = crate::observability::Metrics::new(timelord_core::Network::Mainnet).unwrap();
    let hash = dg_xch_core::blockchain::sized_bytes::Bytes32::const_new([12; 32]);
    let logs = capture_logs(|| {
        record(
            Err("fixture rejection"),
            UnfinishedSource::Retry,
            None,
            Some(hash),
            &metrics,
        )
    });
    assert!(
        logs.lines().any(|line| line.contains(" WARN ")
            && line.contains("Rejected unfinished block")
            && line.contains(&hash.to_string())),
        "{logs}"
    );
    assert_eq!(
        metrics.counter("unfinished_candidates_total", &["rejected", "retry"]),
        1
    );
    assert_eq!(
        metrics.counter("unfinished_candidates_total", &["ignored", "retry"]),
        0
    );
}

fn fixture_json() -> serde_json::Value {
    serde_json::from_str(include_str!("../../../../fixtures/dg-xch/chia_hf2.json")).unwrap()
}

fn fixture_peer_sequence(index: usize) -> Vec<u8> {
    let fixture = fixture_json();
    let text = fixture["peer_sequence"][index]["bytes"].as_str().unwrap();
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

fn fixture_peak() -> dg_xch_core::protocols::timelord::NewPeakTimelord {
    decode_exact(&fixture_peer_sequence(0)).unwrap()
}

fn fixture_scheduler() -> Scheduler {
    let node = crate::network::tests::node();
    let mut constants = crate::network::resolve(&node).unwrap().constants;
    constants.hard_fork_height = 0;
    constants.epoch_blocks = 768;
    constants.number_zero_bits_plot_filter_v2 = 7;
    constants.max_plot_strength = 9;
    Scheduler::new(constants, false, None).unwrap()
}

#[test]
fn peak_standing_is_fastest_when_the_infused_hash_was_submitted() {
    let peak = fixture_peak();
    let hash = peak.reward_chain_block.get_unfinished().hash().unwrap();
    let mut submitted = SubmittedInfusions::default();
    submitted.record(hash);
    let metrics = crate::observability::Metrics::new(timelord_core::Network::Mainnet).unwrap();
    let result: Result<bool, std::io::Error> = Ok(true);
    observe_peak(&result, &peak, &mut submitted, &metrics);
    assert_eq!(metrics.counter("fastest_timelord", &[]), 1);
    assert_eq!(metrics.counter("slow_timelord", &[]), 0);
    assert_eq!(metrics.counter("peak_updates_total", &["accepted"]), 1);
    observe_peak(&result, &peak, &mut submitted, &metrics);
    assert_eq!(metrics.counter("fastest_timelord", &[]), 1);
    assert_eq!(metrics.counter("slow_timelord", &[]), 1);
}

#[test]
fn peak_standing_is_slow_when_an_unrelated_hash_was_submitted() {
    let peak = fixture_peak();
    let mut submitted = SubmittedInfusions::default();
    submitted.record(Bytes32::const_new([7; 32]));
    let metrics = crate::observability::Metrics::new(timelord_core::Network::Mainnet).unwrap();
    let result: Result<bool, std::io::Error> = Ok(true);
    observe_peak(&result, &peak, &mut submitted, &metrics);
    assert_eq!(metrics.counter("slow_timelord", &[]), 1);
    assert_eq!(metrics.counter("fastest_timelord", &[]), 0);
}

#[test]
fn peak_standing_matches_the_scheduler_and_preserves_the_invariant() {
    let peak = fixture_peak();
    let mut scheduler = fixture_scheduler();
    let metrics = crate::observability::Metrics::new(timelord_core::Network::Mainnet).unwrap();
    let mut submitted = SubmittedInfusions::default();
    for _ in 0..2 {
        let result = scheduler.set_peak(peak.clone());
        observe_peak(&result, &peak, &mut submitted, &metrics);
    }
    assert_eq!(metrics.counter("slow_timelord", &[]), 1);
    assert_eq!(metrics.counter("fastest_timelord", &[]), 1);
    let accepted = metrics.counter("peak_updates_total", &["accepted"]);
    let ignored = metrics.counter("peak_updates_total", &["ignored"]);
    assert_eq!(
        metrics.counter("fastest_timelord", &[]) + metrics.counter("slow_timelord", &[]),
        accepted + ignored
    );
}

#[test]
fn peak_standing_is_absent_for_a_rejected_peak() {
    let peak = fixture_peak();
    let metrics = crate::observability::Metrics::new(timelord_core::Network::Mainnet).unwrap();
    let mut submitted = SubmittedInfusions::default();
    let result: Result<bool, std::io::Error> = Err(std::io::Error::other("fixture rejection"));
    observe_peak(&result, &peak, &mut submitted, &metrics);
    assert_eq!(metrics.counter("peak_updates_total", &["rejected"]), 1);
    assert_eq!(metrics.counter("fastest_timelord", &[]), 0);
    assert_eq!(metrics.counter("slow_timelord", &[]), 0);
}

#[test]
fn accepted_peak_clears_the_last_written_infusion() {
    let peak = fixture_peak();
    let mut submitted = SubmittedInfusions::default();
    submitted.record(Bytes32::const_new([8; 32]));
    assert!(submitted.last_written().is_some());
    let metrics = crate::observability::Metrics::new(timelord_core::Network::Mainnet).unwrap();
    let result: Result<bool, std::io::Error> = Ok(true);
    observe_peak(&result, &peak, &mut submitted, &metrics);
    assert!(submitted.last_written().is_none());
}

#[test]
fn ignored_peak_keeps_the_last_written_infusion() {
    let peak = fixture_peak();
    let mut submitted = SubmittedInfusions::default();
    submitted.record(Bytes32::const_new([8; 32]));
    let metrics = crate::observability::Metrics::new(timelord_core::Network::Mainnet).unwrap();
    let result: Result<bool, std::io::Error> = Ok(false);
    observe_peak(&result, &peak, &mut submitted, &metrics);
    assert!(submitted.last_written().is_some());
}

#[test]
fn unfinished_hash_matches_the_fixture_rows() {
    let fixture = fixture_json();
    for row in fixture["rows"].as_array().unwrap() {
        let block: dg_xch_core::blockchain::reward_chain_block::RewardChainBlock =
            serde_json::from_value(row["reward_block"].clone()).unwrap();
        let expected = row["unfinished_reward_hash"]
            .as_str()
            .unwrap()
            .parse::<Bytes32>()
            .unwrap();
        assert_eq!(block.get_unfinished().hash().unwrap(), expected);
    }
}

#[test]
fn submitted_infusions_dedupe_repeated_hashes() {
    let mut submitted = SubmittedInfusions::default();
    let hash = Bytes32::const_new([42; 32]);
    submitted.record(hash);
    submitted.record(hash);
    assert_eq!(submitted.hashes.len(), 1);
}

#[test]
fn submitted_infusions_are_bounded_and_evict_the_oldest() {
    let mut submitted = SubmittedInfusions::default();
    let hash = |value: u8| Bytes32::const_new([value; 32]);
    for value in 0..=SUBMITTED_INFUSIONS_LIMIT as u8 {
        submitted.record(hash(value));
    }
    assert_eq!(submitted.hashes.len(), SUBMITTED_INFUSIONS_LIMIT);
    assert!(!submitted.take(&hash(0)));
    assert!(submitted.take(&hash(1)));
}
