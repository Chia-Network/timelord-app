//! Typed events shared by producers; exporter label strings stop here.
use timelord_core::{Chain, Config};

pub fn proof_lane(c: Chain) -> timelord_supervisor::progress::ProofLane {
    use timelord_supervisor::progress::ProofLane;
    match c {
        Chain::Challenge => ProofLane::Challenge,
        Chain::Reward => ProofLane::Reward,
        Chain::InfusedChallenge => ProofLane::InfusedChallenge,
    }
}
pub fn chain(c: Chain) -> &'static str {
    match c {
        Chain::Challenge => "challenge",
        Chain::Reward => "reward",
        Chain::InfusedChallenge => "infused_challenge",
    }
}
pub(super) fn index(c: Chain) -> usize {
    match c {
        Chain::Challenge => 0,
        Chain::Reward => 1,
        Chain::InfusedChallenge => 2,
    }
}
pub fn board(config: &Config, id: &str) -> String {
    config
        .hardware
        .boards
        .iter()
        .find(|b| b.id == id)
        .map(|b| b.serial.as_deref().unwrap_or(&b.id).to_owned())
        .unwrap_or_else(|| id.to_owned())
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProofStage {
    Discriminant,
    ClientWait,
    RequestToVerified,
    Verification,
    BundleWait,
}
impl ProofStage {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Discriminant => "discriminant",
            Self::ClientWait => "client_wait",
            Self::RequestToVerified => "request_to_verified",
            Self::Verification => "verification",
            Self::BundleWait => "bundle_wait",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubmissionKind {
    Signage,
    Infusion,
    EndOfSubSlot,
}
impl SubmissionKind {
    pub(super) const ALL: [Self; 3] = [Self::Signage, Self::Infusion, Self::EndOfSubSlot];
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Signage => "signage",
            Self::Infusion => "infusion",
            Self::EndOfSubSlot => "end_of_sub_slot",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestartReason {
    Thermal,
    Readback,
    Sensor,
    Verification,
    Usb,
    Process,
    Topology,
}
impl RestartReason {
    pub(super) const ALL: [Self; 7] = [
        Self::Thermal,
        Self::Readback,
        Self::Sensor,
        Self::Verification,
        Self::Usb,
        Self::Process,
        Self::Topology,
    ];
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Thermal => "thermal",
            Self::Readback => "readback",
            Self::Sensor => "sensor",
            Self::Verification => "verification",
            Self::Usb => "usb",
            Self::Process => "process",
            Self::Topology => "topology",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeakResult {
    Accepted,
    Ignored,
    Rejected,
}
impl PeakResult {
    pub(super) const ALL: [Self; 3] = [Self::Accepted, Self::Ignored, Self::Rejected];
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Accepted => "accepted",
            Self::Ignored => "ignored",
            Self::Rejected => "rejected",
        }
    }
}
/// Whether a peak update was produced faster or slower than the network.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeakStanding {
    Fastest,
    Slow,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnfinishedOutcome {
    Admitted,
    Deferred,
    DeferredQueueFull,
    CandidatesFull,
    Duplicate,
    Stale,
    Ignored,
    Rejected,
}
impl UnfinishedOutcome {
    pub(super) const ALL: [Self; 8] = [
        Self::Admitted,
        Self::Deferred,
        Self::DeferredQueueFull,
        Self::CandidatesFull,
        Self::Duplicate,
        Self::Stale,
        Self::Ignored,
        Self::Rejected,
    ];
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Admitted => "admitted",
            Self::Deferred => "deferred",
            Self::DeferredQueueFull => "deferred_queue_full",
            Self::CandidatesFull => "candidates_full",
            Self::Duplicate => "duplicate",
            Self::Stale => "stale",
            Self::Ignored => "ignored",
            Self::Rejected => "rejected",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnfinishedSource {
    Node,
    Retry,
}
impl UnfinishedSource {
    pub(super) const ALL: [Self; 2] = [Self::Node, Self::Retry];
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Node => "node",
            Self::Retry => "retry",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionReason {
    Initial,
    InputChange,
    Reconnect,
}
impl SessionReason {
    pub(super) const ALL: [Self; 3] = [Self::Initial, Self::InputChange, Self::Reconnect];
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Initial => "initial",
            Self::InputChange => "input_change",
            Self::Reconnect => "reconnect",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperatingPointReason {
    Trial,
    Backoff,
    Restore,
}
impl OperatingPointReason {
    pub(super) const ALL: [Self; 3] = [Self::Trial, Self::Backoff, Self::Restore];
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Trial => "trial",
            Self::Backoff => "backoff",
            Self::Restore => "restore",
        }
    }
}
pub fn restart_reason(error: &anyhow::Error) -> RestartReason {
    use crate::hardware::{NativeFailure, NativeFailureKind};
    if let Some(failure) = error.downcast_ref::<NativeFailure>() {
        match failure.kind {
            NativeFailureKind::Thermal => RestartReason::Thermal,
            NativeFailureKind::SensorUnavailable => RestartReason::Sensor,
            NativeFailureKind::Readback => RestartReason::Readback,
            NativeFailureKind::ControlClosed
            | NativeFailureKind::Protocol
            | NativeFailureKind::Stalled
            | NativeFailureKind::Exited => RestartReason::Process,
        }
    } else if let Some(failure) = error.downcast_ref::<crate::asic::AsicFailure>() {
        if failure.verification {
            RestartReason::Verification
        } else {
            RestartReason::Usb
        }
    } else {
        RestartReason::Process
    }
}
