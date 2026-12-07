//! Module-local capacity and route-lifetime bookkeeping for both app watches.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::watch;

/// The most watches the module holds open, across every app and device
/// together. Each holds a task and, while its chat is quiet, reads the runner's
/// head every 30 s. The limit only stops a runaway client from holding
/// everything, so it sits far above what the apps take: the desktop follows a
/// chat with up to four watches (transcript, display, notices, tool records),
/// and a page of eight chats takes 32, while the phone follows its open chat.
pub const MAX_OPEN_WATCHES: usize = 128;

/// The most watches one route may hold open. The daemon lets a route have 32
/// requests in flight, and a watch keeps its request in flight for as long as
/// it's open. While every one is taken, the daemon holds the route's next
/// request, and every request the same client sends to any module waits behind
/// it. So watches stop at 24, leaving 8 for the route's reads, sends and uploads.
pub const MAX_ROUTE_WATCHES: usize = 24;

/// An attested route's channel and epoch, supplied by the transport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WatchRoute {
    pub channel: u32,
    pub epoch: u64,
}

#[derive(Default)]
pub struct WatchRegistry {
    state: Mutex<RegistryState>,
}

#[derive(Default)]
struct RegistryState {
    next_id: u64,
    open: HashMap<u64, OpenWatch>,
    stopping: bool,
}

struct OpenWatch {
    route: WatchRoute,
    end: watch::Sender<bool>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum OpenRefusal {
    /// The module holds [`MAX_OPEN_WATCHES`] watches.
    Capacity,
    /// The route holds [`MAX_ROUTE_WATCHES`] watches.
    RouteCapacity,
    Stopping,
}

impl WatchRegistry {
    fn lock(&self) -> std::sync::MutexGuard<'_, RegistryState> {
        self.state.lock().unwrap_or_else(|error| error.into_inner())
    }

    pub fn open(self: &Arc<Self>, route: WatchRoute) -> Result<WatchSlot, OpenRefusal> {
        let mut state = self.lock();
        if state.stopping {
            return Err(OpenRefusal::Stopping);
        }
        if state.open.len() >= MAX_OPEN_WATCHES {
            return Err(OpenRefusal::Capacity);
        }
        let on_route = state
            .open
            .values()
            .filter(|watch| watch.route == route)
            .count();
        if on_route >= MAX_ROUTE_WATCHES {
            return Err(OpenRefusal::RouteCapacity);
        }
        let id = state.next_id;
        state.next_id += 1;
        let (end, ended) = watch::channel(false);
        state.open.insert(id, OpenWatch { route, end });
        Ok(WatchSlot {
            registry: Arc::clone(self),
            id,
            ended,
        })
    }

    /// Signal StreamEnd without releasing capacity until the serving task drops its slot.
    pub fn end_route(&self, route: WatchRoute) {
        for watch in self.lock().open.values() {
            if watch.route == route {
                let _ = watch.end.send(true);
            }
        }
    }

    /// Signal StreamEnd to every open watch, still taking new ones.
    pub fn end_open(&self) {
        for watch in self.lock().open.values() {
            let _ = watch.end.send(true);
        }
    }

    pub fn end_all(&self) {
        let mut state = self.lock();
        state.stopping = true;
        for watch in state.open.values() {
            let _ = watch.end.send(true);
        }
    }

    pub fn open_count(&self) -> usize {
        self.lock().open.len()
    }
}

/// Dropping a slot releases capacity regardless of how the watch ended.
pub struct WatchSlot {
    registry: Arc<WatchRegistry>,
    id: u64,
    ended: watch::Receiver<bool>,
}

impl WatchSlot {
    pub fn ended(&self) -> watch::Receiver<bool> {
        self.ended.clone()
    }
}

impl Drop for WatchSlot {
    fn drop(&mut self) {
        self.registry.lock().open.remove(&self.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ending the open watches leaves the registry taking new ones, unlike a
    /// shutdown.
    #[test]
    fn ending_the_open_watches_still_takes_new_ones() {
        let registry = Arc::new(WatchRegistry::default());
        let route = WatchRoute {
            channel: 1,
            epoch: 2,
        };
        let open = registry.open(route).unwrap();
        registry.end_open();
        assert!(*open.ended.borrow());
        let later = registry.open(route).unwrap();
        assert!(!*later.ended.borrow());
        registry.end_all();
        assert!(matches!(registry.open(route), Err(OpenRefusal::Stopping)));
    }

    /// The module's limit counts every route's watches together: once routes hold
    /// [`MAX_OPEN_WATCHES`] between them, a route with none is refused too.
    #[test]
    fn a_watch_past_the_module_limit_is_refused_and_slots_free_when_watches_end() {
        let registry = Arc::new(WatchRegistry::default());
        let route = WatchRoute {
            channel: 1,
            epoch: 2,
        };
        let mut slots: Vec<_> = (0..MAX_ROUTE_WATCHES)
            .map(|_| registry.open(route).unwrap())
            .collect();
        // The rest on other routes, each within its own limit.
        let mut others: Vec<_> = (MAX_ROUTE_WATCHES..MAX_OPEN_WATCHES)
            .map(|n| {
                let channel = 4 + (n / MAX_ROUTE_WATCHES) as u32;
                registry.open(WatchRoute { channel, epoch: 2 }).unwrap()
            })
            .collect();
        let fresh = WatchRoute {
            channel: 1000,
            epoch: 2,
        };
        assert!(matches!(registry.open(fresh), Err(OpenRefusal::Capacity)));
        assert_eq!(registry.open_count(), MAX_OPEN_WATCHES);
        slots.pop();
        slots.push(registry.open(route).unwrap());
        others.clear();
        registry.end_route(WatchRoute {
            channel: 1,
            epoch: 3,
        });
        assert!(slots.iter().all(|slot| !*slot.ended.borrow()));
        registry.end_route(route);
        assert!(slots.iter().all(|slot| *slot.ended.borrow()));
        drop(slots);
        assert_eq!(registry.open_count(), 0);
        assert!(registry.open(route).is_ok());
    }

    /// One route's watches stop short of the daemon's 32 requests in flight per
    /// route, while other routes still open theirs.
    #[test]
    fn a_route_holding_twenty_four_watches_is_refused_another() {
        let registry = Arc::new(WatchRegistry::default());
        let route = WatchRoute {
            channel: 1,
            epoch: 2,
        };
        let mut slots: Vec<_> = (0..MAX_ROUTE_WATCHES)
            .map(|_| registry.open(route).unwrap())
            .collect();
        assert!(matches!(
            registry.open(route),
            Err(OpenRefusal::RouteCapacity)
        ));
        // The same channel under a new epoch is another route.
        let reopened = WatchRoute {
            channel: 1,
            epoch: 3,
        };
        assert!(registry.open(reopened).is_ok());
        slots.pop();
        assert!(registry.open(route).is_ok());
    }

    #[test]
    fn module_shutdown_ends_every_open_watch_and_refuses_new_ones() {
        let registry = Arc::new(WatchRegistry::default());
        let slots: Vec<_> = (0..2)
            .map(|channel| registry.open(WatchRoute { channel, epoch: 1 }).unwrap())
            .collect();
        registry.end_all();
        assert!(slots.iter().all(|slot| *slot.ended.borrow()));
        assert!(matches!(
            registry.open(WatchRoute {
                channel: 3,
                epoch: 1
            }),
            Err(OpenRefusal::Stopping)
        ));
    }
}
