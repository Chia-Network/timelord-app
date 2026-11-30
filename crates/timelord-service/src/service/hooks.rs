//! Test-only observation hooks keyed by the service's status listen address so
//! parallel tests cannot observe each other's service loops.
use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::Mutex,
    time::{Duration, Instant},
};
use tokio::sync::watch;

/// Poll the reactor with a tiny virtual step. A wall-clock deadline, not this
/// step, bounds waits on real work: a paused virtual budget can expire in
/// milliseconds while the process-global `INITIALIZATION` lock or real I/O is
/// still in flight.
pub(crate) async fn yield_reactor() {
    tokio::task::yield_now().await;
    tokio::time::advance(Duration::from_nanos(1)).await;
}

#[derive(Clone, Copy)]
enum Kind {
    PrepareRetry,
    InventoryCycle,
}

#[derive(Default)]
struct Hooks {
    prepare_retry: HashMap<SocketAddr, watch::Sender<u64>>,
    inventory_cycle: HashMap<SocketAddr, watch::Sender<u64>>,
}

static HOOKS: Mutex<Option<Hooks>> = Mutex::new(None);

fn hooks() -> std::sync::MutexGuard<'static, Option<Hooks>> {
    HOOKS.lock().unwrap()
}

fn senders(hooks: &mut Hooks, kind: Kind) -> &mut HashMap<SocketAddr, watch::Sender<u64>> {
    match kind {
        Kind::PrepareRetry => &mut hooks.prepare_retry,
        Kind::InventoryCycle => &mut hooks.inventory_cycle,
    }
}

pub(crate) struct Counter {
    address: SocketAddr,
    kind: Kind,
    receiver: watch::Receiver<u64>,
}

impl Counter {
    pub(crate) fn count(&self) -> u64 {
        *self.receiver.borrow()
    }

    pub(crate) async fn wait_for_at_least(&mut self, count: u64, deadline: Instant) -> bool {
        loop {
            if *self.receiver.borrow() >= count {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            tokio::select! {
                result = self.receiver.wait_for(|value| *value >= count) => {
                    return result.is_ok();
                }
                _ = yield_reactor() => {}
            }
        }
    }
}

impl Drop for Counter {
    fn drop(&mut self) {
        if let Some(hooks) = hooks().as_mut() {
            senders(hooks, self.kind).remove(&self.address);
        }
    }
}

fn arm(address: SocketAddr, kind: Kind) -> Counter {
    let (sender, receiver) = watch::channel(0);
    senders(hooks().get_or_insert_with(Hooks::default), kind).insert(address, sender);
    Counter {
        address,
        kind,
        receiver,
    }
}

pub(crate) fn arm_prepare_retry(address: SocketAddr) -> Counter {
    arm(address, Kind::PrepareRetry)
}

pub(crate) fn arm_inventory_cycle(address: SocketAddr) -> Counter {
    arm(address, Kind::InventoryCycle)
}

fn record(address: SocketAddr, kind: Kind) {
    let sender = hooks()
        .as_ref()
        .and_then(|hooks| match kind {
            Kind::PrepareRetry => hooks.prepare_retry.get(&address),
            Kind::InventoryCycle => hooks.inventory_cycle.get(&address),
        })
        .cloned();
    if let Some(sender) = sender {
        sender.send_modify(|value| *value += 1);
    }
}

pub(crate) fn record_prepare_retry(address: SocketAddr) {
    record(address, Kind::PrepareRetry);
}

pub(crate) fn record_inventory_cycle(address: SocketAddr) {
    record(address, Kind::InventoryCycle);
}
