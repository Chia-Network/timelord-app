# Deployment health and metrics

The Rust service serves Prometheus metrics directly. No exporter or websocket
metrics client is needed for the timelord. The macOS UI and proof computation are
unchanged. The optional deployment listener is disabled by default:

```toml
[service]
status_listen = "127.0.0.1:9257"
observability_listen = "0.0.0.0:9258"
allow_remote_observability = true
```

Non-loopback worker or registered supervisor observability binds require the explicit
`allow_remote_observability = true` opt-in; loopback probes remain available
without it. A directly launched supervisor can explicitly choose a remote bind
with `--monitor-listen`; that administrative CLI option is also an opt-in.
Restart the service after changing listeners. Use a private deployment network or
an authenticated reverse proxy for remote access. The deployment listener exposes
only the three endpoints below; status, history and controls remain local. It has
no built-in authentication or TLS. All listener ports must be distinct, including
ASIC client ports. An occupied listener causes startup to fail with its bind error.
Automatic USB assignment chooses unused client ports starting at 18110, skipping
both HTTP listener ports. If those overlap the usual 18110–18112 range, board
ports can extend above 18112. An unexpected deployment listener exit latches
health as failed on the local status endpoint while proof work continues.

| Endpoint | Response |
| --- | --- |
| `/metrics` | Prometheus text format, available through node/board outages and node-profile switches |
| `/healthz` | Plain `200 Ok` while essential supervision tasks function; `503` after an unexpected exit or during shutdown |
| `/readyz` | JSON `{"ready":true,"reason":"ready"}` with 200; otherwise 503 and a fixed reason |

All three are also on the existing loopback status listener. `/health`,
`/v1/status` and `/v3/history` retain their existing contracts. Endpoints only read
cached state: no USB calls, node RPC, or chart-file reads. Scrapes copy bounded
current hardware fields and do not traverse chart histories.

Readiness requires node authentication, initialized scheduler state and usable
clients for required chains. Managed clients must finish native initialization,
have socket capacity, and have temperature telemetry no older than 30 seconds.
Unmanaged clients must verify work in their current connection generation.
ICC is required only while the adapter has ICC work pending. An idle ICC engine
and paused automatic tuning do not independently fail readiness. A node outage or
recoverable board failure affects readiness, not liveness. A route change keeps
the service live and ready while one board can serve each required chain. Reasons are `setup_required`,
`waiting_for_node`, `waiting_for_chain_state`, `waiting_for_clients`,
`stopping`, `service_unavailable`, and `ready`.

## Metric contract

All application series carry `network` (`mainnet`, `testnet11` or a custom
network name). It follows a live node-profile switch: counters continue under the
new label, so compare rates per network rather than raw totals. Prometheus
supplies region, instance, job and deployment labels. Board labels use configured
serials, falling back to configured IDs. Physical engine numbers are `0`, `1`,
`2`; recovery events without an engine use `unknown`. Socket slots are not
physical engine identities. `chain_assignment` associates boards with chains;
`raw_ips` associates boards with physical engines. No ambiguous multi-engine
socket-to-chain mapping is invented.

One process owner supplies health, progress and the telemetry registry to every
runtime generation. Readiness and metrics use the same captured availability
policy. Inactive or incomplete sessions cannot publish a cached IPS gauge.
Current gauge families are reused across scrapes; vanished labels are removed
without resetting event counters. The registry retains counters and event
timestamps across USB runtime replacements. Counters start at zero and reset only on process restart.
Unobserved measurements are absent. Saved chart history never populates live
metrics. State and assignment labels are replaced when owners change. Counters
for previously seen boards remain, preserving process totals after removal.

All names below have the prefix `chia_timelord_`:

| Metrics | Type / extra labels | Meaning |
| --- | --- | --- |
| `version` | gauge; `version` | Actual service package version, value 1 |
| `build_info` | gauge; `version`, `revision` | Actual service build revision, value 1 |
| `process_start_time_seconds` | gauge | Start of this service process |
| `healthy` | gauge | Probe state, 0 or 1 |
| `ready` | gauge | Probe state, 0 or 1 |
| `topology_changes_total` | counter | Applied chain-route changes |
| `chain_moves_total` | counter | Chains moved between boards by route changes |
| `board_failures_total` | counter; `board` | Native owner failures counted against board reliability (absence is not counted) |
| `safety_journal_resets_total` | counter; `reason` (`missing` or `unreadable`) | Processes that found a previously written but now absent or unreadable board safety journal and started from cautious defaults; at most 1 per process and exported only by the process that reported the reset, so use the raw value, not `increase()`; first-start journal creation is not counted |
| `delayed_bundles_total` | counter; `chain` | Verified chain proofs that waited over 10 seconds for their bundle partner |
| `estimated_ips` | gauge | Latest validated completion from any chain in this node session |
| `chain_estimated_ips` | gauge; `chain` | Latest validated completion for each chain in this session |
| `proofs_verified_total` | counter; `chain` | Native verifier successes for scheduled work |
| `proof_verification_failures_total` | counter; `chain` | Native verifier failures for scheduled work, including priming checks |
| `last_verified_proof_timestamp_seconds` | gauge; `chain` | Wall-clock time of the most recent verified scheduled completion |
| `submissions_total` | counter; `kind` | Successful node writes of signage, infusion or end-of-sub-slot bundles |
| `last_submission_timestamp_seconds` | gauge; `kind` | Wall-clock time of the most recent successful node write of signage, infusion or end-of-sub-slot bundles |
| `board_up` | gauge; `board` | Board passes managed/unmanaged readiness checks |
| `board_state` | gauge; `board,state` | Current state as a one-hot value 1 |
| `board_temperature_celsius` | gauge; `board` | Observed board temperature; omitted without current telemetry |
| `board_frequency_hertz` | gauge; `board` | Observed board frequency; omitted without current telemetry |
| `board_voltage_volts` | gauge; `board` | Observed board voltage; omitted without current telemetry |
| `raw_ips` | gauge; `board,engine` | Running engine's native rate; expires after six seconds |
| `raw_sample_timestamp_seconds` | gauge; `board,engine` | Running engine's observation time; expires after six seconds |
| `chain_assignment` | gauge; `board,chain` | Current assignment, value 1 |
| `asic_recoveries_total` | counter; `board,engine` | Native recovery log events |
| `client_restarts_total` | counter; `board,reason` | Replacement native processes actually launched |
| `thermal_stops_total` | counter; `board` | New thermal guard stops, counted once per latch |
| `node_connected` | gauge | Authenticated node link |
| `node_reconnects_total` | counter | Reconnections after the first authenticated connection |
| `last_node_message_timestamp_seconds` | gauge | Wall-clock time of the last observed node frame |
| `last_peak_received_timestamp_seconds` | gauge | Wall-clock time of the last observed decoded peak |
| `peak_updates_total` | counter; `result` | Scheduler accepted, ignored or rejected peak updates |
| `fastest_timelord` | counter | Node peaks this timelord did not switch to: duplicate, lighter or already infused |
| `slow_timelord` | counter | Node peaks this timelord had to switch to |
| `unfinished_candidates_total` | counter; `outcome,source` | Unfinished-block admission outcomes from node frames or peak retries |
| `scheduler_peak_height` | gauge | Accepted peak height, absent before a peak or after session replacement |
| `deficit` | gauge | Accepted peak deficit, absent before a peak or after session replacement |
| `work_pending` | gauge; `chain` | Adapter has an unfinished scheduled request, 0 or 1 |
| `work_cancelled_total` | counter; `chain` | Adapter requests dropped without completion |
| `vdf_sessions_started_total` | counter; `chain,reason` | Native challenge initialization acknowledged; initial, input change or reconnect |
| `clients_configured` | gauge | Assigned client capacity |
| `clients_connected` | gauge | Observed client sockets (not proof readiness) |
| `chain_required` | gauge; `chain` | Required work roles, for alerts |
| `chain_available` | gauge; `chain` | Usable assigned capacity, for alerts |
| `tuning_paused` | gauge | Automatic tuning paused, not proof service paused |
| `tuning_state` | gauge; `board,state` | Current bounded tuning state |
| `operating_point_changes_total` | counter; `board,reason` | Acknowledged trial, backoff or restore writes |
| `proof_duration_seconds` | histogram; `chain,stage` | Observed proof pipeline stage duration; stages can overlap |
| `submission_duration_seconds` | histogram; `kind` | Time to write a verified bundle to the node |

Alert on the raw `safety_journal_resets_total` value being greater than zero for
either `reason="unreadable"` or `reason="missing"`; both are unexpected after a host
has already written a journal. The value is at most 1 per process and is exported
only by a process that reported a reset, so use the raw value, not `increase()`.
The alert fires on the first scrape of a process that reported a previously
written journal as missing or unreadable. A restart before any board-state save
re-reports the reset, so the series is still exposed and the alert keeps firing;
that is intended. `keep_firing_for: 5m` ignores short scrape failures so the
alert does not flap. The series clears only once a start has saved board state and
a later restart does not re-report, and the series has then been absent for that
hold time (or the worker is stopped, paused, or crashed). `TimelordScrapeFailed`
may then cover an outage. If the worker dies after the first board-state save but
before the first scrape, the next start loads a valid journal and does not
re-report, so the signal can be lost.
`missing` means a journal whose
write had been attempted on this host was absent; the write-lock sidecar remains
after an attempted write, including a failed first persist. A first start (no
journal and no write-lock sidecar) creates the journal and does not increment the
metric. After a previously written journal is missing, the journal stays absent
and every start reports `missing` until a real board-state save writes it.
`unreadable` is a parse or validation failure that is archived; the journal is
left absent, so later starts report `missing`. The `board-safety-corrupt-*`
archive preserves the original reason. This signal
catches accidental loss, not a same-UID adversary, who can remove the write-lock
sidecar as well as the journal.

Chains are `challenge`, `reward`, `infused_challenge`. Bundle kinds are
`signage`, `infusion`, `end_of_sub_slot`. Unfinished candidate outcomes are
`admitted`, `deferred`, `deferred_queue_full`, `candidates_full`, `duplicate`,
`stale`, `ignored` and `rejected`; sources are `node` and `retry`. All
reason/state labels use fixed enumerations; error text, paths, hashes, request
IDs and heights are never labels.

The legacy `estimated_ips` uses existing receipt-time elapsed work and truncation
to tenths, published only after successful native verification. It is absent
before the first completion and cleared on session loss/replacement. Between
completions it holds its last value; it is not current productivity. Consult
verified-proof timestamps and counter progress for freshness. For an exporter-like
window average, average actual scrapes of this held gauge, not per-proof samples.
Independent chain rates must never be summed. A successful submission is a write
to the node, not node acceptance or a network win. ICC priming is not a scheduled
completion and does not update proof counters or IPS.

`proof_duration_seconds` stages use monotonic clocks:

- `discriminant`: actual blocking preparation execution, including cancelled work
  that finishes preparing; excludes worker scheduling delay.
- `client_wait`: lane ownership and native socket availability wait.
- `request_to_verified`: complete scheduled adapter request through verification,
  including waits/recovery retries. Cancelled requests have no completion sample.
- `verification`: native verification work plus its blocking-worker wait.
- `bundle_wait`: time from a chain's verified completion until all required chain
  proofs are ready. Cancelled bundles have no observation.

Stages overlap and must not be summed. Cached discriminants do not create a new
preparation observation. The raw/delivered IPS gap is not a measurement of proof
construction cost. Pending work is only what the adapter observes; private
scheduler queues are not approximated. No scheduler fork is required.

## Scraping, alerts and rollout

Examples are in `monitoring/prometheus.yml`, `monitoring/kubernetes-probes.yml`
and `monitoring/alerts.yml`. Probes use liveness to detect internal failures and
readiness to detect external availability. They must not restart the service
merely for an offline node or recoverable USB failure.

Alerts use counter progress and timestamps rather than `rate(estimated_ips)`.
No-progress alerts retain a 15-minute mainnet / two-hour testnet pending-work
window, after a five-minute counter lookback. Ordinary ASIC recoveries are allowed
and are not independently an alert. Inspect recovery rates together with delivered
IPS and temperatures before adjusting a deployment's policy.

`TimelordAdmissionSaturated` is a warning for sustained unfinished-block admission
pressure, not a safety-critical fault. It sums `candidates_full` and
`deferred_queue_full` across `source`, so drops split between node frames and peak
retries still count together, and one instance raises one alert rather than one
per label combination. The rule uses a fifteen-minute window with a five-minute
hold and a ten-minute keep-firing tail; sparse drops stay quiet, while sustained
pressure alerts and does not immediately re-fire during short dips. A large burst
can exceed the threshold; it then clears after the fifteen-minute window plus the
ten-minute keep-firing tail. See `monitoring/alerts.yml` for the exact expression.

The example alert set also covers scrape/metric loss, internal failure, sustained
node disconnection, missing required chain clients, verification failure, thermal
stops, safety-journal resets, admission saturation, no-verified-progress,
supervisor health and worker availability, lost diagnostics, last-good
configuration fallback and unavailable sleep prevention.

Keep full-node monitoring with the existing full-node exporter. This service does
not emit `chia_full_node_*`, compact-proof series, exporter build information, or
arbitrary debug values. Block/signage alerts and the node's timelord-connection
metrics continue to come from the full-node exporter.

`fastest_timelord` and `slow_timelord` are emitted with the names the
full-node-side timelord exporter uses (`skipping_peak` -> fastest, `new_peak` ->
slow). Fastest counts peaks that were ignored (duplicate or lighter) or whose
block this timelord had already submitted an infusion for; slow counts accepted
peaks it had not. Rejected peaks count in neither. Fastest plus slow equals the
accepted plus ignored values of `peak_updates_total`. A submission is a node
write, not network acceptance, and the Rust scheduler applies its own acceptance
rules (for example, it has no orphan-skip rule), so the counts track intent, not
byte-for-byte chia-blockchain behavior.

Audit dashboard/alert selectors for `job`, `application`, `component`, `network`,
region and instance names before changing targets. Our examples use job
`timelord-app`; existing deployments may use a different job or relabeling scheme.
Do not scrape both old/new timelord exporters as one logical instance or aggregate
their duplicate IPS series. First validate one deployment alongside existing
monitoring, compare aligned raw scrape windows, then replace scrape targets after
review. This PR performs no live deployment or operating-point changes.

## Validation

Install Prometheus (`brew install prometheus` supplies `promtool` on macOS).
`scripts/check.sh` runs the Rust/Swift checks plus exposition/rule validation.
For just the observability checks:

```sh
TIMELORD_TEST_EXPOSITION=/tmp/timelord-fixture.prom cargo test --workspace --locked
grep -Ev '^(# (HELP|TYPE) )?chia_timelord_(fastest|slow)_timelord( |\{|$)' /tmp/timelord-fixture.prom | promtool check metrics
promtool check rules monitoring/alerts.yml
promtool test rules monitoring/alerts.test.yml
```

The `chia_timelord_fastest_timelord` and `chia_timelord_slow_timelord` counters
keep the full-node exporter's names, which lack the `_total`
suffix promtool expects, so they are excluded from the suffix lint only.

Fixtures use isolated sockets, generated TLS identities and simulated native
proofs, never production node/USB state. Offline checks establish contracts, not
hardware performance or production network acceptance.

## Independent work supervision

When launched by the boot supervisor, the worker emits a private datagram once per
second. Reports contain worker PID, supervisor generation, monotonic sequence and
twenty-one bounded slots: production CC/RC/ICC native I/O and arithmetic,
scheduler/submission and eligibility, discovery/topology replacement, critical
persistence, separate admission I/O/arithmetic, admission ownership, and per-board
preparation, and one bounded optional persistence job. Request IDs and scheduler generation fence late cancellation/cleanup.
No proof payload, credential or unbounded identifier enters this protocol. Replayed
or previous-worker reports do not refresh liveness. The supervisor CLI includes
the latest snapshot and its receipt age; process presence is never readiness.

The independent supervisor permits 120 seconds for startup, then 30 seconds
without a fresh worker-runtime report. Stage deadlines are 30 seconds for
discriminant preparation, 15 for handshake/submission, and 60 for native proof
verification or scheduler validation. Native computation plus checkpoint delivery
gets the full iteration target at a conservative 100k IPS plus 60 seconds slack;
it is not a fixed short-proof deadline and does not trust a held raw-speed gauge.
The native protocol currently reports that combined stage, not a separately
measured checkpoint-construction stage. Client absence and idle chains have no
proof deadline. Scheduler eligibility waits receive their actual not-before delay plus 60 seconds
slack. Discovery has a 15-second stage deadline and topology replacement 60 seconds.
Critical safety persistence has a 10-second deadline, admission 45 seconds and
per-board preparation 60 seconds. One optional persistence job can remain visible
without a proof deadline: it holds its permit so delayed disk I/O cannot accumulate
replacement jobs or restart useful proofs. Waiting to acquire an experiment lease has no
hardware-work deadline and does not hold the USB initialization lock. An essential
task exit requests worker replacement even if HTTP remains responsive.

Arithmetic permits and their stage guards live inside the actual blocking job.
Cancelling its caller neither hides it from supervision nor creates an unbounded
queue of replacements. A stage deadline retires/reaps the whole worker process
group, because aborting a Rust future cannot stop GMP. Ordinary transport/sensor
repair stays with the existing board supervisor; ordinary recoveries do not by
themselves trigger this watchdog.

The boot supervisor owns a separate read-only `/healthz`, `/readyz`, `/metrics`
listener, default `127.0.0.1:9259`, selected by
`service.supervisor_observability_listen` at registration. It stays available during
Pause, worker failure and recovery; Run/Pause mutation remains on the private
same-user socket. Health checks supervisor-loop liveness. Readiness additionally
requires requested Run, a fresh identity-matched report and the worker's managed
hardware/node readiness; process presence alone cannot make it ready. Monitor
both endpoints: supervisor metrics describe desired state, worker presence,
readiness, restart count and progress age; worker metrics describe verified work.
No held IPS gauge is invented while the worker is absent.

The supervisor retains its latest 32 recovery records in bounded status output.
PID/generation/sequence checks reject previous owners and replayed progress.
Worker metric counters reset when a worker is replaced; supervisor restart
counters reset when the supervisor is replaced.

Set a reachable supervisor listen address explicitly for remote scraping and
re-register after changing its port/network; ordinary worker reload preserves
registration. Configure the same `network`, `region` and `instance_name` target
labels for both endpoints. The alert examples suppress worker scrape failures
for an explicit durable Pause but continue to monitor the supervisor; an absent
supervisor series never suppresses a legacy worker scrape alert.

## Operational diagnostics

Supervisor metrics also expose `sleep_inhibited`, `log_dropped_bytes_total`,
`log_write_errors_total`, `using_last_good_configuration` and
`configuration_checkpointed`. Sleep prevention belongs to the supervisor while
requested Run, including dependency outages; Pause releases it. Logging is
best-effort and non-blocking. Its failures warn rather than stop useful proofs.
A config checkpoint is promoted only after current readiness and a verified node
submission. Fallback use remains explicit; restored charts do not qualify it.
The example rules warn on lost diagnostics, fallback configuration and missing
sleep inhibition while Run is requested.

Read-only HTTP listeners cap each endpoint at 64 live connections and 60 seconds
per connection. Handler work is bounded to five seconds, with 16 small responses
and four retained history responses at a time. Response permits remain held until
the body is consumed or dropped, so slow readers cannot accumulate history copies.
Excess requests receive 503 or are disconnected at the connection limit. The GUI
and scraper can reconnect normally. Local mutation remains on private Unix sockets.
