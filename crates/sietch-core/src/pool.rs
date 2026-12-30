//! Resident CLI processes kept warm between turns and shared by all providers.
//!
//! `acquire` lends an idle slot or hands out a [`Ticket`] for a process the caller starts itself.
//! Both are tracked while checked out, so an account or path change taints them and they are shut
//! down instead of pooled when the turn ends. Dropping either one never leaks a process.
//!
//! Call these methods from within a Tokio runtime: shutdowns run in their own tasks, so a
//! cancelled caller cannot interrupt them.
use crate::{bridge::Backend, settings::Config, *};
use std::{
    any::Any,
    collections::HashMap,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    sync::{watch, Notify},
    task::JoinHandle,
    time::timeout,
};

pub(crate) const REAP_INTERVAL: Duration = Duration::from_secs(15);
const THREAD_IDLE_TIMEOUT: Duration = Duration::from_secs(2);
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(3);
/// Covers a thread idle callback followed by a shutdown.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(6);

pub type SlotFuture<'a> = Pin<Box<dyn Future<Output = ()> + Send + 'a>>;

/// A warm provider process.
pub trait ResidentSlot: Any + Send {
    /// Value of `SIETCH_SESSION_SLOT` in the process environment.
    fn slot_id(&self) -> &str;
    fn provider(&self) -> AgentProvider;
    fn account_id(&self) -> &str;
    fn loaded_thread_id(&self) -> Option<&str>;
    /// Called once per idle period while a thread stays loaded, e.g. to unsubscribe from it.
    /// The slot cannot be lent meanwhile, and is shut down if this takes over two seconds.
    fn on_thread_idle(&mut self) -> SlotFuture<'_> {
        Box::pin(async {})
    }
    /// Ends the whole process tree. After three seconds the slot is dropped instead,
    /// so dropping it must also kill the process.
    fn shutdown(self: Box<Self>) -> SlotFuture<'static>;
    /// Must not block: called while the pool is locked.
    fn is_alive(&mut self) -> bool;
}
type Slot = Box<dyn ResidentSlot>;

/// Everything a process is started with and cannot change later.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlotKey {
    pub account_id: String,
    /// Opaque to the pool: executable, working directory, access mode and similar.
    pub fingerprint: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Policy {
    pub thread_idle: Option<Duration>,
    pub process_idle: Duration,
    /// Idle slots kept across all keys of the provider.
    pub max_idle: usize,
}
impl Policy {
    pub const fn of(provider: AgentProvider) -> Self {
        let (thread_idle, process_idle, max_idle) = match provider {
            AgentProvider::Codex => (Some(Duration::from_secs(180)), 600, 2),
            AgentProvider::Antigravity | AgentProvider::Acp => (None, 300, 2),
            AgentProvider::Claude => (None, 300, 3),
        };
        Self {
            thread_idle,
            process_idle: Duration::from_secs(process_idle),
            max_idle,
        }
    }
}

struct Idle {
    provider: AgentProvider,
    key: SlotKey,
    slot: Slot,
    since: Instant,
    thread_idled: bool,
}
struct Active {
    provider: AgentProvider,
    account_id: String,
    tainted: bool,
}
#[derive(Default)]
struct State {
    next: u64,
    /// Ordered by return time, oldest first.
    idle: Vec<Idle>,
    active: HashMap<u64, Active>,
    /// Slots whose shutdown has not finished.
    closing: usize,
}
impl State {
    fn track(&mut self, provider: AgentProvider, account_id: &str) -> u64 {
        self.next += 1;
        self.active.insert(
            self.next,
            Active {
                provider,
                account_id: account_id.into(),
                tainted: false,
            },
        );
        self.next
    }
    /// Removes matching idle slots, already counted as closing.
    fn take_idle(&mut self, mut matches: impl FnMut(&mut Idle) -> bool) -> Vec<Slot> {
        let mut taken = vec![];
        let mut kept = vec![];
        for mut idle in self.idle.drain(..) {
            if matches(&mut idle) {
                taken.push(idle.slot);
            } else {
                kept.push(idle);
            }
        }
        self.idle = kept;
        self.closing += taken.len();
        taken
    }
}

pub struct SessionPool {
    state: Mutex<State>,
    policy: fn(AgentProvider) -> Policy,
    closed: watch::Sender<bool>,
    /// Signalled whenever `active` or `closing` shrinks.
    drained: Notify,
}
impl Default for SessionPool {
    fn default() -> Self {
        Self::with_policy(Policy::of)
    }
}

/// Result of [`SessionPool::acquire`].
pub enum Acquired {
    Reused(Lease),
    /// Nothing suitable is idle: start a process, then [`Ticket::fill`].
    Vacant(Ticket),
}

/// Active entry, removed on drop.
struct Entry {
    pool: Arc<SessionPool>,
    id: u64,
    provider: AgentProvider,
    key: SlotKey,
}
impl Drop for Entry {
    fn drop(&mut self) {
        self.pool.state.lock().unwrap().active.remove(&self.id);
        self.pool.drained.notify_waiters();
    }
}

/// Tracks a process from before it starts, so an invalidation meanwhile still taints it.
pub struct Ticket(Entry);
impl Ticket {
    pub fn fill(self, slot: Box<dyn ResidentSlot>) -> Lease {
        debug_assert!(slot.provider() == self.0.provider);
        debug_assert_eq!(slot.account_id(), self.0.key.account_id);
        Lease {
            slot: Some(slot),
            entry: self.0,
        }
    }
}

/// Exclusive use of one slot. Shuts it down when dropped without [`SessionPool::release`].
pub struct Lease {
    slot: Option<Slot>,
    entry: Entry,
}
impl Lease {
    /// Finalize the fingerprint once the CLI reports its session ID.
    pub fn set_key(&mut self, key: SlotKey) {
        assert_eq!(self.entry.key.account_id, key.account_id);
        self.entry.key = key;
    }

    pub fn slot(&mut self) -> &mut dyn ResidentSlot {
        self.slot.as_deref_mut().expect("slot held until release")
    }
    /// The provider's concrete slot type.
    pub fn downcast<T: ResidentSlot>(&mut self) -> Option<&mut T> {
        let slot: &mut dyn Any = self.slot();
        slot.downcast_mut()
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(slot) = self.slot.take() {
            let pool = &self.entry.pool;
            pool.state.lock().unwrap().closing += 1;
            pool.close(vec![slot]);
        }
    }
}

/// One unit of `State::closing`.
struct Closing(Arc<SessionPool>);
impl Drop for Closing {
    fn drop(&mut self) {
        self.0.state.lock().unwrap().closing -= 1;
        self.0.drained.notify_waiters();
    }
}

async fn join(tasks: Vec<JoinHandle<()>>) {
    for task in tasks {
        let _ = task.await;
    }
}

impl SessionPool {
    pub fn with_policy(policy: fn(AgentProvider) -> Policy) -> Self {
        Self {
            state: Default::default(),
            policy,
            closed: watch::channel(false).0,
            drained: Default::default(),
        }
    }

    /// Shuts down slots already counted in `State::closing`.
    fn close(self: &Arc<Self>, slots: Vec<Slot>) -> Vec<JoinHandle<()>> {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            // Only a lease dropped outside the runtime gets here. Dropping the slot kills it.
            for slot in slots {
                let _closing = Closing(self.clone());
                drop(slot);
            }
            return vec![];
        };
        slots
            .into_iter()
            .map(|slot| {
                let closing = Closing(self.clone());
                runtime.spawn(async move {
                    let _closing = closing;
                    let _ = timeout(SHUTDOWN_TIMEOUT, slot.shutdown()).await;
                })
            })
            .collect()
    }

    /// Lends an idle slot started with `key`, preferring one that has `preferred_thread_id` loaded,
    /// then the most recently used. Never lends a busy slot. Fails after `shutdown_all`.
    pub fn acquire(
        self: &Arc<Self>,
        provider: AgentProvider,
        key: &SlotKey,
        preferred_thread_id: Option<&str>,
    ) -> anyhow::Result<Acquired> {
        let mut state = self.state.lock().unwrap();
        anyhow::ensure!(!*self.closed.borrow(), "Session pool is shut down");
        let matches = |i: &Idle| i.provider == provider && i.key == *key;
        let dead = state.take_idle(|i| matches(i) && !i.slot.is_alive());
        let found = state
            .idle
            .iter()
            .rposition(|i| {
                matches(i)
                    && preferred_thread_id.is_some()
                    && i.slot.loaded_thread_id() == preferred_thread_id
            })
            .or_else(|| state.idle.iter().rposition(matches));
        let slot = found.map(|at| state.idle.remove(at).slot);
        let id = state.track(provider, &key.account_id);
        drop(state);
        self.close(dead);
        let entry = Entry {
            pool: self.clone(),
            id,
            provider,
            key: key.clone(),
        };
        Ok(match slot {
            Some(slot) => Acquired::Reused(Lease {
                slot: Some(slot),
                entry,
            }),
            None => Acquired::Vacant(Ticket(entry)),
        })
    }

    /// Returns a slot after a turn. Shuts it down when it is tainted or dead, and evicts the
    /// longest idle slots over the provider's cap. Waits for those shutdowns.
    pub async fn release(self: &Arc<Self>, lease: Lease) {
        self.release_at(lease, Instant::now()).await
    }
    async fn release_at(self: &Arc<Self>, lease: Lease, now: Instant) {
        join(self.put_back(lease, now, false)).await
    }
    fn put_back(
        self: &Arc<Self>,
        mut lease: Lease,
        since: Instant,
        thread_idled: bool,
    ) -> Vec<JoinHandle<()>> {
        let mut slot = lease.slot.take().expect("slot held until release");
        let alive = slot.is_alive();
        let provider = lease.entry.provider;
        let victims = {
            let mut state = self.state.lock().unwrap();
            let tainted = state
                .active
                .remove(&lease.entry.id)
                .is_none_or(|a| a.tainted);
            if tainted || !alive || *self.closed.borrow() {
                state.closing += 1;
                vec![slot]
            } else {
                let at = state.idle.partition_point(|i| i.since <= since);
                state.idle.insert(
                    at,
                    Idle {
                        provider,
                        key: lease.entry.key.clone(),
                        slot,
                        since,
                        thread_idled,
                    },
                );
                let count = state.idle.iter().filter(|i| i.provider == provider).count();
                let mut excess = count.saturating_sub((self.policy)(provider).max_idle);
                state.take_idle(|i| {
                    let evict = i.provider == provider && excess > 0;
                    excess -= evict as usize;
                    evict
                })
            }
        };
        self.close(victims)
    }

    /// Shuts down a checked-out slot whose state is unknown, e.g. after an error or cancel.
    pub async fn retire(self: &Arc<Self>, mut lease: Lease) {
        let slot = lease.slot.take().expect("slot held until release");
        self.state.lock().unwrap().closing += 1;
        let tasks = self.close(vec![slot]);
        drop(lease);
        join(tasks).await
    }

    /// Drop stale process state before compacting a thread with different launch flags.
    pub(crate) async fn retire_idle_thread(
        self: &Arc<Self>,
        provider: AgentProvider,
        thread: &str,
    ) {
        let slots = self
            .state
            .lock()
            .unwrap()
            .take_idle(|i| i.provider == provider && i.slot.loaded_thread_id() == Some(thread));
        join(self.close(slots)).await
    }

    /// Shuts down the account's idle slots and taints the checked-out ones.
    pub async fn invalidate_account(self: &Arc<Self>, provider: AgentProvider, account_id: &str) {
        self.invalidate(provider, Some(account_id)).await
    }
    pub async fn invalidate_provider(self: &Arc<Self>, provider: AgentProvider) {
        self.invalidate(provider, None).await
    }
    async fn invalidate(self: &Arc<Self>, provider: AgentProvider, account: Option<&str>) {
        let hit = |p, a: &str| p == provider && account.is_none_or(|id| id == a);
        let slots = {
            let mut state = self.state.lock().unwrap();
            for a in state.active.values_mut() {
                a.tainted |= hit(a.provider, &a.account_id);
            }
            state.take_idle(|i| hit(i.provider, &i.key.account_id))
        };
        join(self.close(slots)).await
    }

    /// Applies the idle policies as of `now`.
    async fn reap_at(self: &Arc<Self>, now: Instant) {
        let (expired, resting) = {
            let mut state = self.state.lock().unwrap();
            let expired = state.take_idle(|i| {
                now.saturating_duration_since(i.since) >= (self.policy)(i.provider).process_idle
                    || !i.slot.is_alive()
            });
            let (due, kept): (Vec<_>, _) =
                std::mem::take(&mut state.idle).into_iter().partition(|i| {
                    !i.thread_idled
                        && i.slot.loaded_thread_id().is_some()
                        && (self.policy)(i.provider)
                            .thread_idle
                            .is_some_and(|d| now.saturating_duration_since(i.since) >= d)
                });
            state.idle = kept;
            // Check these out so that they are neither lent nor missed by an invalidation.
            let resting: Vec<_> = due
                .into_iter()
                .map(|i| {
                    let id = state.track(i.provider, &i.key.account_id);
                    let entry = Entry {
                        pool: self.clone(),
                        id,
                        provider: i.provider,
                        key: i.key,
                    };
                    let slot = Some(i.slot);
                    (Lease { slot, entry }, i.since)
                })
                .collect();
            (expired, resting)
        };
        let mut tasks = self.close(expired);
        for (mut lease, since) in resting {
            let pool = self.clone();
            tasks.push(tokio::spawn(async move {
                let idled = timeout(THREAD_IDLE_TIMEOUT, lease.slot().on_thread_idle()).await;
                if idled.is_ok() {
                    join(pool.put_back(lease, since, true)).await;
                } else {
                    pool.retire(lease).await;
                }
            }));
        }
        join(tasks).await
    }

    /// Reaps periodically until `shutdown_all` or until the pool itself is dropped.
    pub(crate) fn spawn_reaper(self: &Arc<Self>, interval: Duration) -> JoinHandle<()> {
        let pool = Arc::downgrade(self);
        let mut closed = self.closed.subscribe();
        tokio::spawn(async move {
            // Ends with Ok once closed and with Err once the pool is gone.
            while timeout(interval, closed.wait_for(|c| *c)).await.is_err() {
                let Some(pool) = pool.upgrade() else { return };
                pool.reap_at(Instant::now()).await;
            }
        })
    }

    /// Refuses further checkouts, shuts down idle slots and waits a bounded time for
    /// checked-out ones, which are shut down as they come back.
    pub async fn shutdown_all(self: &Arc<Self>) {
        let slots = {
            let mut state = self.state.lock().unwrap();
            self.closed.send_replace(true);
            state.take_idle(|_| true)
        };
        self.close(slots);
        let drained = async {
            loop {
                let changed = self.drained.notified();
                {
                    let state = self.state.lock().unwrap();
                    if state.active.is_empty() && state.closing == 0 {
                        return;
                    }
                }
                changed.await;
            }
        };
        let _ = timeout(DRAIN_TIMEOUT, drained).await;
    }
}

/// Settings changes that make running resident processes stale.
impl Backend {
    /// Cancels active runs, then ends all resident processes. The backend cannot run agents after.
    pub async fn shutdown(&self) {
        self.cancel_all_and_wait(Duration::from_secs(2)).await;
        self.pool.shutdown_all().await;
    }
    async fn invalidate_account(&self, config: &Config, id: &str) {
        if let Some(a) = config.accounts.iter().find(|a| a.id == id) {
            self.pool.invalidate_account(a.provider, id).await;
        }
    }
    pub async fn update_settings(&self, update: SettingsUpdate) -> anyhow::Result<()> {
        let old = self.settings.config()?;
        self.settings.update(update)?;
        let new = self.settings.config()?;
        if old.custom_acp_providers != new.custom_acp_providers {
            self.pool.invalidate_provider(AgentProvider::Acp).await;
        }
        let isolation_changed = old.harness.isolate_cli != new.harness.isolate_cli;
        for (provider, old, new) in [
            (AgentProvider::Codex, old.codex_path, new.codex_path),
            (AgentProvider::Antigravity, old.agy_path, new.agy_path),
            (AgentProvider::Claude, old.claude_path, new.claude_path),
        ] {
            if old != new || (isolation_changed && provider != AgentProvider::Antigravity) {
                self.pool.invalidate_provider(provider).await;
            }
        }
        Ok(())
    }
    pub async fn update_account(
        &self,
        id: &str,
        label: Option<String>,
        enabled: Option<bool>,
        is_default: Option<bool>,
    ) -> anyhow::Result<()> {
        self.settings
            .update_account(id, label, enabled, is_default)?;
        self.invalidate_account(&self.settings.config()?, id).await;
        Ok(())
    }
    pub async fn remove_account(&self, id: &str) -> anyhow::Result<()> {
        let config = self.settings.config()?;
        // Idle processes may hold files in the account directory about to be deleted.
        self.invalidate_account(&config, id).await;
        let result = self.settings.remove_account(id);
        self.invalidate_account(&config, id).await;
        result
    }
    pub async fn login_account_oauth(&self, id: &str) -> anyhow::Result<ProviderAccountAuthStatus> {
        let config = self.settings.config()?;
        let result = self.settings.login_account_oauth(id).await;
        // A failed attempt may still have replaced the stored credentials.
        self.invalidate_account(&config, id).await;
        result
    }
    pub async fn logout_account_oauth(
        &self,
        id: &str,
    ) -> anyhow::Result<ProviderAccountAuthStatus> {
        let config = self.settings.config()?;
        let result = self.settings.logout_account_oauth(id).await;
        self.invalidate_account(&config, id).await;
        result
    }
    pub async fn login_provider_oauth(
        &self,
        provider: AgentProvider,
    ) -> anyhow::Result<ProviderAuthStatus> {
        let id = self.settings.config()?.default_account(provider).id.clone();
        Ok(self.login_account_oauth(&id).await?.auth)
    }
    pub async fn logout_provider_oauth(
        &self,
        provider: AgentProvider,
    ) -> anyhow::Result<ProviderAuthStatus> {
        let id = self.settings.config()?.default_account(provider).id.clone();
        Ok(self.logout_account_oauth(&id).await?.auth)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use AgentProvider::*;

    type Log = Arc<Mutex<Vec<String>>>;
    struct Mock {
        id: String,
        provider: AgentProvider,
        account: String,
        thread: Option<String>,
        alive: bool,
        hang: bool,
        log: Log,
    }
    impl ResidentSlot for Mock {
        fn slot_id(&self) -> &str {
            &self.id
        }
        fn provider(&self) -> AgentProvider {
            self.provider
        }
        fn account_id(&self) -> &str {
            &self.account
        }
        fn loaded_thread_id(&self) -> Option<&str> {
            self.thread.as_deref()
        }
        fn on_thread_idle(&mut self) -> SlotFuture<'_> {
            Box::pin(async {
                tokio::task::yield_now().await;
                self.log.lock().unwrap().push(format!("idle {}", self.id));
                if self.hang {
                    std::future::pending::<()>().await;
                }
                self.thread = None;
            })
        }
        fn shutdown(self: Box<Self>) -> SlotFuture<'static> {
            Box::pin(async move {
                tokio::task::yield_now().await;
                self.log.lock().unwrap().push(format!("down {}", self.id));
            })
        }
        fn is_alive(&mut self) -> bool {
            self.alive
        }
    }

    struct Fixture {
        pool: Arc<SessionPool>,
        log: Log,
        now: Instant,
    }
    impl Fixture {
        fn new() -> Self {
            Self {
                pool: Default::default(),
                log: Default::default(),
                now: Instant::now(),
            }
        }
        fn at(&self, secs: u64) -> Instant {
            self.now + Duration::from_secs(secs)
        }
        fn log(&self) -> Vec<String> {
            std::mem::take(&mut self.log.lock().unwrap())
        }
        fn mock(
            &self,
            provider: AgentProvider,
            account: &str,
            id: &str,
            thread: &str,
        ) -> Box<Mock> {
            Box::new(Mock {
                id: id.into(),
                provider,
                account: account.into(),
                thread: (!thread.is_empty()).then(|| thread.into()),
                alive: true,
                hang: false,
                log: self.log.clone(),
            })
        }
        fn start(&self, provider: AgentProvider, account: &str, id: &str, thread: &str) -> Lease {
            // An unused fingerprint always misses, whatever is idle.
            let ticket = match self
                .pool
                .acquire(provider, &key(account, id), None)
                .unwrap()
            {
                Acquired::Vacant(t) => t,
                Acquired::Reused(_) => panic!("unexpected reuse"),
            };
            let mut lease = ticket.fill(self.mock(provider, account, id, thread));
            lease.entry.key = key(account, "");
            lease
        }
        fn reuse(
            &self,
            provider: AgentProvider,
            account: &str,
            thread: Option<&str>,
        ) -> Option<Lease> {
            match self
                .pool
                .acquire(provider, &key(account, ""), thread)
                .unwrap()
            {
                Acquired::Reused(lease) => Some(lease),
                Acquired::Vacant(_) => None,
            }
        }
        fn idle(&self) -> Vec<String> {
            let state = self.pool.state.lock().unwrap();
            state.idle.iter().map(|i| i.slot.slot_id().into()).collect()
        }
    }
    fn key(account: &str, fingerprint: &str) -> SlotKey {
        SlotKey {
            account_id: account.into(),
            fingerprint: fingerprint.into(),
        }
    }

    #[test]
    fn policies() {
        let secs = Duration::from_secs;
        for (provider, thread_idle, process_idle, max_idle) in [
            (Codex, Some(secs(180)), secs(600), 2),
            (Antigravity, None, secs(300), 2),
            (Claude, None, secs(300), 3),
        ] {
            assert_eq!(
                Policy::of(provider),
                Policy {
                    thread_idle,
                    process_idle,
                    max_idle
                }
            );
        }
    }

    #[tokio::test]
    async fn prefers_loaded_thread() {
        let f = Fixture::new();
        let (a, b) = (
            f.start(Codex, "x", "a", "t1"),
            f.start(Codex, "x", "b", "t2"),
        );
        f.pool.release_at(a, f.at(0)).await;
        f.pool.release_at(b, f.at(1)).await;
        for (thread, expected) in [
            (Some("t1"), "a"),
            (Some("t2"), "b"),
            (Some("other"), "b"),
            (None, "b"),
        ] {
            let mut lease = f.reuse(Codex, "x", thread).unwrap();
            assert_eq!(lease.slot().slot_id(), expected);
            assert_eq!(lease.downcast::<Mock>().unwrap().id, expected);
            let since = if expected == "a" { 0 } else { 1 };
            f.pool.release_at(lease, f.at(since)).await;
        }
        assert!(f.reuse(Codex, "y", Some("t1")).is_none());
        assert!(f.reuse(Claude, "x", Some("t1")).is_none());
        let other = f.pool.acquire(Codex, &key("x", "other cwd"), Some("t1"));
        assert!(matches!(other.unwrap(), Acquired::Vacant(_)));
        assert!(f.log().is_empty());
    }

    #[tokio::test]
    async fn busy_slots_are_exclusive() {
        let f = Fixture::new();
        let lease = f.start(Codex, "x", "a", "t");
        assert!(f.reuse(Codex, "x", Some("t")).is_none());
        f.pool.release(lease).await;
        let first = f.reuse(Codex, "x", Some("t")).unwrap();
        assert!(f.reuse(Codex, "x", Some("t")).is_none());
        f.pool.retire(first).await;
        assert_eq!(f.log(), ["down a"]);
        assert!(f.reuse(Codex, "x", Some("t")).is_none());
        assert!(f.pool.state.lock().unwrap().active.is_empty());
    }

    #[tokio::test]
    async fn evicts_oldest_over_cap() {
        let f = Fixture::new();
        let leases = ["a", "b", "c", "d"].map(|id| f.start(Claude, "x", id, ""));
        let codex = f.start(Codex, "x", "codex", "");
        f.pool.release_at(codex, f.at(0)).await;
        for (i, lease) in leases.into_iter().enumerate() {
            f.pool.release_at(lease, f.at(i as u64 + 1)).await;
        }
        assert_eq!(f.log(), ["down a"]);
        assert_eq!(f.idle(), ["codex", "b", "c", "d"]);
    }

    #[tokio::test]
    async fn dead_slots_are_not_reused() {
        let f = Fixture::new();
        let mut a = f.start(Codex, "x", "a", "");
        a.downcast::<Mock>().unwrap().alive = false;
        f.pool.release(a).await;
        assert_eq!(f.log(), ["down a"]);
        let b = f.start(Codex, "x", "b", "");
        f.pool.release(b).await;
        let kill = |f: &Fixture| {
            let mut state = f.pool.state.lock().unwrap();
            let slot: &mut dyn Any = &mut *state.idle[0].slot;
            slot.downcast_mut::<Mock>().unwrap().alive = false;
        };
        kill(&f);
        assert!(f.reuse(Codex, "x", None).is_none());
        let c = f.start(Codex, "x", "c", "");
        f.pool.release_at(c, f.at(0)).await;
        kill(&f);
        f.pool.reap_at(f.at(0)).await;
        f.pool.shutdown_all().await;
        // Closed by separate tasks, in either order.
        let mut log = f.log();
        log.sort();
        assert_eq!(log, ["down b", "down c"]);
    }

    #[tokio::test]
    async fn thread_idle_fires_once_per_idle_period() {
        let f = Fixture::new();
        let (a, b) = (f.start(Codex, "x", "a", "t"), f.start(Codex, "x", "b", ""));
        let claude = f.start(Claude, "x", "claude", "t");
        for lease in [a, b, claude] {
            f.pool.release_at(lease, f.at(0)).await;
        }
        f.pool.reap_at(f.at(179)).await;
        assert!(f.log().is_empty());
        f.pool.reap_at(f.at(180)).await;
        // Without a loaded thread there is nothing to unload.
        assert_eq!(f.log(), ["idle a"]);
        f.pool.reap_at(f.at(195)).await;
        assert!(f.log().is_empty());

        let mut a = f.reuse(Codex, "x", None).unwrap();
        a.downcast::<Mock>().unwrap().thread = Some("t2".into());
        f.pool.release_at(a, f.at(200)).await;
        f.pool.reap_at(f.at(290)).await;
        assert!(f.log().is_empty());
        f.pool.reap_at(f.at(380)).await;
        let log = f.log();
        assert!(log.contains(&"down claude".into()), "{log:?}");
        assert_eq!(log.iter().filter(|l| l.starts_with("idle")).count(), 1);
    }

    #[tokio::test]
    async fn stuck_thread_idle_retires() {
        let f = Fixture::new();
        let mut a = f.start(Codex, "x", "a", "t");
        a.downcast::<Mock>().unwrap().hang = true;
        f.pool.release_at(a, f.at(0)).await;
        f.pool.reap_at(f.at(200)).await;
        assert_eq!(f.log(), ["idle a", "down a"]);
        assert!(f.idle().is_empty());
    }

    #[tokio::test]
    async fn process_idle_reaps() {
        let f = Fixture::new();
        for (provider, id) in [(Codex, "codex"), (Antigravity, "agy"), (Claude, "claude")] {
            f.pool
                .release_at(f.start(provider, "x", id, ""), f.at(0))
                .await;
        }
        f.pool.reap_at(f.at(299)).await;
        assert_eq!(f.idle().len(), 3);
        f.pool.reap_at(f.at(300)).await;
        assert_eq!(f.idle(), ["codex"]);
        // Unloading a thread does not extend the process lifetime.
        f.pool.reap_at(f.at(600)).await;
        assert!(f.idle().is_empty());
        assert_eq!(f.log().len(), 3);
    }

    #[tokio::test]
    async fn background_reaper_stops() {
        let pool = Arc::new(SessionPool::with_policy(|p| Policy {
            process_idle: Duration::ZERO,
            ..Policy::of(p)
        }));
        let f = Fixture {
            pool,
            ..Fixture::new()
        };
        let reaper = f.pool.spawn_reaper(Duration::from_millis(5));
        f.pool.release(f.start(Codex, "x", "a", "")).await;
        let wait = Duration::from_secs(5);
        timeout(wait, async {
            while f.log.lock().unwrap().is_empty() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        f.pool.shutdown_all().await;
        timeout(wait, reaper).await.unwrap().unwrap();

        let pool = Arc::new(SessionPool::default());
        let orphan = pool.spawn_reaper(Duration::from_secs(60));
        drop(pool);
        timeout(wait, orphan).await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn invalidation_taints_active() {
        let f = Fixture::new();
        let (idle, busy) = (
            f.start(Codex, "x", "idle", ""),
            f.start(Codex, "x", "busy", ""),
        );
        let (other, claude) = (
            f.start(Codex, "y", "other", ""),
            f.start(Claude, "x", "claude", ""),
        );
        let Acquired::Vacant(starting) = f.pool.acquire(Codex, &key("x", ""), None).unwrap() else {
            panic!()
        };
        f.pool.release(idle).await;
        f.pool.invalidate_account(Codex, "x").await;
        assert_eq!(f.log(), ["down idle"]);
        f.pool.release(busy).await;
        assert_eq!(f.log(), ["down busy"]);
        // Started with the old credentials while they were being replaced.
        let started = starting.fill(f.mock(Codex, "x", "starting", ""));
        f.pool.release(started).await;
        assert_eq!(f.log(), ["down starting"]);

        f.pool.release(claude).await;
        f.pool.invalidate_provider(Codex).await;
        f.pool.release(other).await;
        assert_eq!(f.log(), ["down other"]);
        assert_eq!(f.idle(), ["claude"]);
        // Later slots are unaffected.
        f.pool.release(f.start(Codex, "x", "new", "")).await;
        assert!(f.reuse(Codex, "x", None).is_some());
    }

    #[tokio::test]
    async fn dropped_lease_shuts_down() {
        let f = Fixture::new();
        drop(f.start(Codex, "x", "a", ""));
        f.pool.shutdown_all().await;
        assert_eq!(f.log(), ["down a"]);
    }

    #[tokio::test]
    async fn shutdown_all_drains() {
        let f = Fixture::new();
        for id in ["a", "b"] {
            f.pool.release(f.start(Claude, "x", id, "")).await;
        }
        let busy = f.start(Codex, "x", "busy", "");
        let pool = f.pool.clone();
        let stopping = tokio::spawn(async move { pool.shutdown_all().await });
        while !*f.pool.closed.borrow() {
            tokio::task::yield_now().await;
        }
        assert!(f.pool.acquire(Codex, &key("x", ""), None).is_err());
        assert!(!stopping.is_finished());
        f.pool.release(busy).await;
        stopping.await.unwrap();
        let mut log = f.log();
        log.sort();
        assert_eq!(log, ["down a", "down b", "down busy"]);
        let state = f.pool.state.lock().unwrap();
        assert!(state.idle.is_empty() && state.active.is_empty() && state.closing == 0);
    }

    #[tokio::test]
    async fn settings_changes_invalidate() {
        let tmp = tempfile::tempdir().unwrap();
        let app = Backend::start(
            crate::store::Store::new(Arc::new(|_| {})),
            crate::settings::Settings::new(tmp.path().into()),
            Arc::new(|_| {}),
        )
        .await
        .unwrap();
        app.settings.add_account(Codex, "extra".into()).unwrap();
        let config = app.settings.config().unwrap();
        let extra = config.accounts.last().unwrap().id.clone();
        let f = Fixture {
            pool: app.pool.clone(),
            ..Fixture::new()
        };
        let fill = async || {
            for (provider, account, id) in [
                (Codex, "codex-default", "codex"),
                (Codex, &*extra, "extra"),
                (Antigravity, "antigravity-default", "agy"),
                (Claude, "claude-default", "claude"),
            ] {
                if !f.idle().iter().any(|i| i == id) {
                    f.pool.release(f.start(provider, account, id, "")).await;
                }
            }
        };
        let sorted = || {
            let mut log = f.log();
            log.sort();
            log
        };
        let path = |p: &str| Some(p.to_owned());
        for (update, expected) in [
            (
                SettingsUpdate {
                    codex_path: path("codex-x"),
                    ..Default::default()
                },
                &["down codex", "down extra"][..],
            ),
            // Same path again, plus an unrelated setting.
            (
                SettingsUpdate {
                    codex_path: path(" codex-x "),
                    codex_model: path("m"),
                    ..Default::default()
                },
                &[],
            ),
            (
                SettingsUpdate {
                    agy_path: path("a"),
                    claude_path: path("c"),
                    ..Default::default()
                },
                &["down agy", "down claude"],
            ),
        ] {
            fill().await;
            app.update_settings(update).await.unwrap();
            assert_eq!(sorted(), expected);
        }
        fill().await;
        app.update_account(&extra, None, Some(false), None)
            .await
            .unwrap();
        assert_eq!(sorted(), ["down extra"]);
        fill().await;
        app.remove_account(&extra).await.unwrap();
        assert_eq!(sorted(), ["down extra"]);
        app.shutdown().await;
        assert_eq!(sorted(), ["down agy", "down claude", "down codex"]);
    }
}
