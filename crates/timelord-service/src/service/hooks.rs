//! Test-only observation hooks keyed by the service's status listen address so
//! parallel tests cannot observe each other's service loops.
use std::{collections::BTreeMap, net::SocketAddr, sync::Mutex, time::Instant};
use tokio::sync::watch;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Kind {
    PrepareRetry,
    PrepareSpawn,
    InventoryCycle,
}

static HOOKS: Mutex<BTreeMap<(SocketAddr, Kind), watch::Sender<u64>>> = Mutex::new(BTreeMap::new());

pub(crate) struct Counter {
    key: (SocketAddr, Kind),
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
                result = self.receiver.wait_for(|value| *value >= count) => return result.is_ok(),
                _ = super::test_support::yield_reactor() => {}
            }
        }
    }
}

impl Drop for Counter {
    fn drop(&mut self) {
        HOOKS.lock().unwrap().remove(&self.key);
    }
}

pub(crate) fn arm(address: SocketAddr, kind: Kind) -> Counter {
    let (sender, receiver) = watch::channel(0);
    HOOKS.lock().unwrap().insert((address, kind), sender);
    Counter {
        key: (address, kind),
        receiver,
    }
}

pub(crate) fn record(address: SocketAddr, kind: Kind) {
    let sender = HOOKS.lock().unwrap().get(&(address, kind)).cloned();
    if let Some(sender) = sender {
        sender.send_modify(|value| *value += 1);
    }
}
