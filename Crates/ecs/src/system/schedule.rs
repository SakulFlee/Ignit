use crate::World;
use crate::system::access::ComponentAccess;
use crate::system::commands::Commands;
use crate::system::executor::{Executor, SnapshotExecutor};
use crate::system::system::{IntoSystem, System, low_priority, with_interval};

/// A named ordering group for systems.
///
/// Sets run in a fixed order that is independent of the order systems are
/// registered in, which is what makes phase-based scheduling (for example
/// physics register → prepare → step → writeback) reliable. Systems without an
/// explicit set belong to [`SystemSet::DEFAULT`].
///
/// Sets are ordered by declaration, adjusted by [`Schedule::set_after`]
/// constraints. Batches never span two sets, so set order always wins over
/// parallel batching.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SystemSet(usize);

impl SystemSet {
    /// The implicit set used by [`Schedule::add_system`] and friends.
    ///
    /// It is declared first, so by default it runs before any explicitly
    /// declared set. Use [`Schedule::set_after`] to move it.
    pub const DEFAULT: Self = Self(0);
}

struct SetInfo {
    #[allow(dead_code)]
    name: String,
    /// Sets that must run before this one.
    after: Vec<usize>,
}

/// A system plus the schedule-owned scheduling state.
struct Entry {
    system: Box<dyn System>,
    /// Schedule time (seconds, as passed to `run_with_time`) at which this
    /// system last executed. `None` until it has run at least once.
    last_run: Option<f64>,
    /// The ordering group this system belongs to.
    set: SystemSet,
}

impl Entry {
    /// Whether this system should execute at schedule time `now_secs`.
    ///
    /// - Systems without a `desired_interval` are always due (the fast path).
    /// - A throttled system with no previous run is due immediately (first tick).
    /// - Otherwise the full interval must have elapsed. Time that elapsed
    ///   while the system was skipped is *not* made up: it simply becomes
    ///   due once, on the next update cycle.
    fn is_due(&self, now_secs: f64) -> bool {
        let Some(interval) = self.system.desired_interval() else {
            return true;
        };
        match self.last_run {
            None => true,
            Some(last) => now_secs - last >= interval.as_secs_f64(),
        }
    }
}

/// An ordered collection of systems grouped into [`SystemSet`]s and executed
/// in conflict-free batches.
///
/// Systems are added with [`add_system`](Self::add_system) or assigned to an
/// explicit set; sets run in declaration order unless reordered with
/// [`set_after`](Self::set_after)/[`set_before`](Self::set_before). Call
/// [`run`](Self::run) to execute everything or
/// [`run_with_time`](Self::run_with_time) to throttle interval systems.
///
/// ```
/// use ignit_ecs::{Schedule, World};
///
/// #[derive(Debug, Clone)]
/// struct Counter(u32);
///
/// let mut world = World::new();
/// let entity = world.spawn_bundle((Counter(0),));
/// let mut schedule = Schedule::new();
/// schedule.add_system::<fn(&mut Counter), _>(|counter: &mut Counter| counter.0 += 1);
/// schedule.run(&mut world);
///
/// let store = world.get_component_store::<Counter>().unwrap();
/// assert_eq!(store.get_component(entity.index).unwrap().0, 1);
/// ```
pub struct Schedule {
    entries: Vec<Entry>,
    sets: Vec<SetInfo>,
    executor: Box<dyn Executor>,
}

impl Schedule {
    /// Creates an empty schedule with the default set and the default
    /// [`SnapshotExecutor`].
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            sets: vec![SetInfo {
                name: "default".to_string(),
                after: Vec::new(),
            }],
            executor: Box::new(SnapshotExecutor),
        }
    }

    /// Creates an empty schedule using a custom [`Executor`].
    pub fn with_executor(executor: Box<dyn Executor>) -> Self {
        Self {
            entries: Vec::new(),
            sets: vec![SetInfo {
                name: "default".to_string(),
                after: Vec::new(),
            }],
            executor,
        }
    }

    /// Declares a new named set, or returns the existing one with that name.
    ///
    /// Sets run in declaration order unless [`set_after`](Self::set_after)
    /// says otherwise. Declare all sets of a phase pipeline together, then
    /// register systems into them in any order.
    pub fn new_set(&mut self, name: impl Into<String>) -> SystemSet {
        let name = name.into();
        if let Some(index) = self.sets.iter().position(|info| info.name == name) {
            return SystemSet(index);
        }

        self.sets.push(SetInfo {
            name,
            after: Vec::new(),
        });
        SystemSet(self.sets.len() - 1)
    }

    /// Requires `set` to run after `after`.
    ///
    /// Returns the schedule for chaining. Cycles are rejected when the
    /// schedule runs.
    pub fn set_after(&mut self, set: SystemSet, after: SystemSet) -> &mut Self {
        assert!(
            set.0 < self.sets.len(),
            "system set {set:?} was not created by this schedule"
        );
        assert!(
            after.0 < self.sets.len(),
            "system set {after:?} was not created by this schedule"
        );
        assert!(set != after, "a system set cannot be ordered after itself");

        if !self.sets[set.0].after.contains(&after.0) {
            self.sets[set.0].after.push(after.0);
        }
        self
    }

    /// Requires `set` to run before `before`. Shorthand for the reverse edge.
    pub fn set_before(&mut self, set: SystemSet, before: SystemSet) -> &mut Self {
        self.set_after(before, set)
    }

    /// Returns the resolved set order, for diagnostics and tests.
    pub fn set_order(&self) -> Vec<SystemSet> {
        self.resolve_set_order()
    }

    /// Adds a system to `set`.
    ///
    /// Registration order only matters *within* a set; the set order decides
    /// across sets.
    pub fn add_system_to_set<M, S>(&mut self, set: SystemSet, system: S)
    where
        S: IntoSystem<M, System = Box<dyn System>>,
    {
        self.push(Entry {
            system: system.into_system(),
            last_run: None,
            set,
        });
    }

    /// Adds a pre-boxed system to `set`.
    pub fn add_system_boxed_to_set(&mut self, set: SystemSet, system: Box<dyn System>) {
        self.push(Entry {
            system,
            last_run: None,
            set,
        });
    }

    fn push(&mut self, entry: Entry) {
        assert!(
            entry.set.0 < self.sets.len(),
            "system set {:?} was not created by this schedule",
            entry.set
        );
        self.entries.push(entry);
    }

    /// Adds a system to [`SystemSet::DEFAULT`].
    pub fn add_system<M, S>(&mut self, system: S)
    where
        S: IntoSystem<M, System = Box<dyn System>>,
    {
        self.push(Entry {
            system: system.into_system(),
            last_run: None,
            set: SystemSet::DEFAULT,
        });
    }

    /// Add a system that runs at most once per `interval`, instead of every
    /// update cycle. See [`System::desired_interval`] for the exact rules
    /// (first tick always runs; at most one run per `run_with_time` call).
    ///
    /// Requires a clock: pass the current time via
    /// [`Schedule::run_with_time`]. Plain [`Schedule::run`] ignores
    /// intervals and executes everything (useful for tests).
    pub fn add_system_with_interval<M, S>(&mut self, system: S, interval: std::time::Duration)
    where
        S: IntoSystem<M, System = Box<dyn System>>,
    {
        let system = system.into_system();
        self.push(Entry {
            system: with_interval(system, interval),
            last_run: None,
            set: SystemSet::DEFAULT,
        });
    }

    /// Add a low-priority system: runs once per second instead of every
    /// update cycle. See [`LOW_PRIORITY_INTERVAL`](crate::LOW_PRIORITY_INTERVAL).
    pub fn add_low_priority_system<M, S>(&mut self, system: S)
    where
        S: IntoSystem<M, System = Box<dyn System>>,
    {
        let system = system.into_system();
        self.push(Entry {
            system: low_priority(system),
            last_run: None,
            set: SystemSet::DEFAULT,
        });
    }

    /// Add a pre-boxed system directly (useful for systems returned from
    /// Module::setup). If the boxed system reports a `desired_interval`
    /// (e.g. via [`crate::system::system::with_interval`]), it is throttled
    /// accordingly when the schedule is driven by [`Schedule::run_with_time`].
    pub fn add_system_boxed(&mut self, system: Box<dyn System>) {
        self.push(Entry {
            system,
            last_run: None,
            set: SystemSet::DEFAULT,
        });
    }

    /// Add a pre-boxed system that runs at most once per `interval`.
    pub fn add_system_boxed_with_interval(
        &mut self,
        system: Box<dyn System>,
        interval: std::time::Duration,
    ) {
        self.push(Entry {
            system: with_interval(system, interval),
            last_run: None,
            set: SystemSet::DEFAULT,
        });
    }

    /// Returns the number of systems in this schedule.
    pub fn system_count(&self) -> usize {
        self.entries.len()
    }

    /// Runs every system in this schedule, ignoring any desired intervals.
    ///
    /// This is the backwards-compatible behaviour and is convenient in
    /// tests. Frame loops should use [`Schedule::run_with_time`] so that
    /// low-priority (interval) systems are throttled against the clock.
    pub fn run(&mut self, world: &mut World) {
        self.execute(world, None);
    }

    /// Runs this schedule at schedule time `now_secs` (seconds, e.g.
    /// `TotalTime::0`), throttling systems that declare a desired interval.
    ///
    /// A throttled system runs when `now_secs - last_run >= interval`; it
    /// runs at most once per call, and always on its first call. Missed
    /// ticks are dropped, never replayed, so a long frame cannot trigger a
    /// burst of catch-up executions.
    pub fn run_with_time(&mut self, world: &mut World, now_secs: f64) {
        self.execute(world, Some(now_secs));
    }

    fn execute(&mut self, world: &mut World, now_secs: Option<f64>) {
        if self.entries.is_empty() {
            return;
        }

        // Select due systems. Without a clock everything is due (see `run`).
        let due: Vec<usize> = (0..self.entries.len())
            .filter(|&i| now_secs.is_none_or(|now| self.entries[i].is_due(now)))
            .collect();
        if due.is_empty() {
            return;
        }

        let batches = build_batches(&self.entries, &due, &self.resolve_set_order());
        let mut commands = Commands::new();

        for indices in batches {
            // Collect unique mutable references to systems in this batch
            let batch_ptrs: Vec<*mut dyn System> = indices
                .iter()
                .map(|&i| self.entries[i].system.as_mut() as *mut dyn System)
                .collect();
            let mut refs: Vec<&mut dyn System> =
                batch_ptrs.iter().map(|&p| unsafe { &mut *p }).collect();
            self.executor.execute(&mut refs, world, &mut commands);
        }

        commands.flush(world).expect("Commands flush failed");

        // Record execution time for throttled systems. At most one run per
        // call happens (we stamp `now_secs`, not per-system elapsed time),
        // so a stalled frame results in a single run, not catch-up bursts.
        if let Some(now) = now_secs {
            for &i in &due {
                if self.entries[i].system.desired_interval().is_some() {
                    self.entries[i].last_run = Some(now);
                }
            }
        }
    }

    /// Greedy conflict batching over every system in this schedule,
    /// ignoring intervals.
    ///
    /// Batches are grouped per set and never span two sets, so the result is
    /// in execution order. See `build_batches`.
    pub fn build_batches(&self) -> Vec<Vec<usize>> {
        let all: Vec<usize> = (0..self.entries.len()).collect();
        build_batches(&self.entries, &all, &self.resolve_set_order())
    }

    /// Resolves the total order of sets: declaration order, adjusted by the
    /// `set_after` edges, with a stable tie-break on declaration index.
    ///
    /// Panics on a cycle, which can only come from contradictory
    /// `set_after` calls.
    fn resolve_set_order(&self) -> Vec<SystemSet> {
        let count = self.sets.len();
        let mut indegree = vec![0usize; count];
        let mut dependents: Vec<Vec<usize>> = vec![Vec::new(); count];

        for (index, info) in self.sets.iter().enumerate() {
            for &dependency in &info.after {
                dependents[dependency].push(index);
                indegree[index] += 1;
            }
        }

        let mut ready: Vec<usize> = (0..count).filter(|&i| indegree[i] == 0).collect();
        let mut order = Vec::with_capacity(count);

        while !ready.is_empty() {
            ready.sort_unstable();
            let next = ready.remove(0);
            order.push(SystemSet(next));

            for &dependent in &dependents[next] {
                indegree[dependent] -= 1;
                if indegree[dependent] == 0 {
                    ready.push(dependent);
                }
            }
        }

        assert_eq!(
            order.len(),
            count,
            "cyclic system-set ordering: check set_after/set_before edges"
        );

        order
    }
}

/// Greedy conflict batching, grouped per set and preserving set order.
///
/// Within one set, each system is placed in the first batch it doesn't
/// conflict with, preserving registration order. A batch never contains
/// systems from different sets, so setting order always beats batching.
///
/// Only systems that are due this cycle should be passed in `subset`, so
/// skipped systems don't influence batching.
fn build_batches(entries: &[Entry], subset: &[usize], order: &[SystemSet]) -> Vec<Vec<usize>> {
    let mut batches = Vec::new();

    for set in order {
        let members: Vec<usize> = subset
            .iter()
            .copied()
            .filter(|&index| entries[index].set == *set)
            .collect();

        if members.is_empty() {
            continue;
        }

        batches.extend(conflict_batches(entries, &members));
    }

    batches
}

fn conflict_batches(entries: &[Entry], subset: &[usize]) -> Vec<Vec<usize>> {
    if subset.len() <= 1 {
        return subset.iter().map(|&i| vec![i]).collect();
    }

    let mut batches: Vec<Vec<usize>> = Vec::new();
    let mut batch_access: Vec<ComponentAccess> = Vec::new();

    for &idx in subset {
        let access = entries[idx].system.access();
        let mut placed = false;

        for (bi, existing) in batch_access.iter().enumerate() {
            if !access.conflicts_with(existing) {
                batches[bi].push(idx);
                let mut merged = existing.clone();
                merged.reads.extend(&access.reads);
                merged.writes.extend(&access.writes);
                batch_access[bi] = merged;
                placed = true;
                break;
            }
        }

        if !placed {
            batch_access.push(access.clone());
            batches.push(vec![idx]);
        }
    }

    batches
}

impl Default for Schedule {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use super::*;
    use crate::system::system::LOW_PRIORITY_INTERVAL;

    #[derive(Debug, Clone, Copy, Default)]
    #[allow(dead_code)]
    struct Pos(f32, f32);

    #[test]
    fn build_batches_no_conflict() {
        let mut schedule = Schedule::new();
        schedule.add_system::<fn(&Pos), _>(|_: &Pos| {});
        schedule.add_system::<fn(&Pos), _>(|_: &Pos| {});
        schedule.add_system::<fn(&Pos), _>(|_: &Pos| {});

        let batches = schedule.build_batches();
        // All three read-only systems should be in one batch
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].len(), 3);
    }

    #[test]
    fn build_batches_write_conflict() {
        let mut schedule = Schedule::new();
        schedule.add_system::<fn(&mut Pos), _>(|_: &mut Pos| {});
        schedule.add_system::<fn(&mut Pos), _>(|_: &mut Pos| {});

        let batches = schedule.build_batches();
        // Two write systems conflict — should be in separate batches
        assert_eq!(batches.len(), 2);
    }

    #[test]
    fn build_batches_mixed() {
        let mut schedule = Schedule::new();
        schedule.add_system::<fn(&Pos), _>(|_: &Pos| {}); // read
        schedule.add_system::<fn(&mut Pos), _>(|_: &mut Pos| {}); // write
        schedule.add_system::<fn(&Pos), _>(|_: &Pos| {}); // read

        let batches = schedule.build_batches();
        // read + write conflict, but read + read don't
        // Batch 0: read + read, Batch 1: write
        assert_eq!(batches.len(), 2);
    }

    #[test]
    fn add_system_boxed() {
        let mut schedule = Schedule::new();
        let system: Box<dyn crate::System> = (|_: &mut Pos| {}).into_system();
        schedule.add_system_boxed(system);
        assert_eq!(schedule.system_count(), 1);
    }

    #[test]
    fn system_count() {
        let mut schedule = Schedule::new();
        assert_eq!(schedule.system_count(), 0);
        schedule.add_system::<fn(&Pos), _>(|_: &Pos| {});
        assert_eq!(schedule.system_count(), 1);
        schedule.add_system::<fn(&Pos), _>(|_: &Pos| {});
        assert_eq!(schedule.system_count(), 2);
    }

    // -----------------------------------------------------------------------
    // Interval (low priority) scheduling
    // -----------------------------------------------------------------------

    fn counting_system(counter: Arc<AtomicUsize>) -> impl FnMut(&Pos) + Send + 'static {
        move |_: &Pos| {
            counter.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn world_with_pos() -> World {
        let mut world = World::new();
        let e = world.spawn_entity();
        world.attach_component(&e, Pos(0.0, 0.0)).unwrap();
        world
    }

    #[test]
    fn interval_system_runs_on_first_tick() {
        let counter = Arc::new(AtomicUsize::new(0));
        let mut world = world_with_pos();
        let mut schedule = Schedule::new();
        schedule.add_system_with_interval(
            counting_system(Arc::clone(&counter)),
            Duration::from_secs(1),
        );

        schedule.run_with_time(&mut world, 0.0);
        assert_eq!(counter.load(Ordering::Relaxed), 1, "first tick must run");
    }

    #[test]
    fn interval_system_throttles_between_ticks() {
        let counter = Arc::new(AtomicUsize::new(0));
        let mut world = world_with_pos();
        let mut schedule = Schedule::new();
        schedule.add_system_with_interval(
            counting_system(Arc::clone(&counter)),
            Duration::from_secs(1),
        );

        schedule.run_with_time(&mut world, 0.0); // first tick: runs
        schedule.run_with_time(&mut world, 0.5); // 0.5s < 1s: skipped
        schedule.run_with_time(&mut world, 0.999); // still skipped
        schedule.run_with_time(&mut world, 1.0); // exactly 1s elapsed: runs
        assert_eq!(counter.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn interval_system_drops_missed_ticks_no_catchup() {
        let counter = Arc::new(AtomicUsize::new(0));
        let mut world = world_with_pos();
        let mut schedule = Schedule::new();
        schedule.add_system_with_interval(
            counting_system(Arc::clone(&counter)),
            Duration::from_secs(1),
        );

        schedule.run_with_time(&mut world, 0.0); // runs
        schedule.run_with_time(&mut world, 5.0); // 5s stall: exactly one run
        assert_eq!(counter.load(Ordering::Relaxed), 2, "no catch-up burst");

        schedule.run_with_time(&mut world, 5.5); // 0.5s since last run: skipped
        assert_eq!(counter.load(Ordering::Relaxed), 2);
        schedule.run_with_time(&mut world, 6.0); // 1s since last run: runs
        assert_eq!(counter.load(Ordering::Relaxed), 3);
    }

    #[test]
    fn fast_system_runs_every_tick_alongside_throttled() {
        let fast = Arc::new(AtomicUsize::new(0));
        let slow = Arc::new(AtomicUsize::new(0));
        let mut world = world_with_pos();
        let mut schedule = Schedule::new();
        schedule.add_system::<fn(&Pos), _>(counting_system(Arc::clone(&fast)));
        schedule
            .add_system_with_interval(counting_system(Arc::clone(&slow)), Duration::from_secs(1));

        for now in [0.0, 0.25, 0.5, 0.75, 1.0] {
            schedule.run_with_time(&mut world, now);
        }
        assert_eq!(
            fast.load(Ordering::Relaxed),
            5,
            "fast system runs every tick"
        );
        assert_eq!(
            slow.load(Ordering::Relaxed),
            2,
            "slow system runs at 0.0 and 1.0"
        );
    }

    #[test]
    fn low_priority_system_is_one_hertz() {
        let counter = Arc::new(AtomicUsize::new(0));
        let mut world = world_with_pos();
        let mut schedule = Schedule::new();
        schedule.add_low_priority_system(counting_system(Arc::clone(&counter)));

        for now in 0..100 {
            schedule.run_with_time(&mut world, now as f64 * 0.02); // 50 FPS, 2s total
        }
        // t runs 0.00 … 1.98. Runs at t=0.0, then again at t>=1.0 (first tick
        // at t=1.00); t=2.00 is never reached, so exactly 2 runs.
        assert_eq!(counter.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn run_ignores_intervals() {
        let counter = Arc::new(AtomicUsize::new(0));
        let mut world = world_with_pos();
        let mut schedule = Schedule::new();
        schedule.add_system_with_interval(
            counting_system(Arc::clone(&counter)),
            Duration::from_secs(60),
        );

        schedule.run(&mut world);
        schedule.run(&mut world);
        schedule.run(&mut world);
        assert_eq!(
            counter.load(Ordering::Relaxed),
            3,
            "plain run() must execute everything regardless of intervals"
        );
    }

    #[test]
    fn boxed_system_with_interval_is_throttled() {
        let counter = Arc::new(AtomicUsize::new(0));
        let mut world = world_with_pos();
        let mut schedule = Schedule::new();
        let boxed: Box<dyn crate::System> = counting_system(Arc::clone(&counter)).into_system();
        schedule.add_system_boxed_with_interval(boxed, Duration::from_secs(1));

        schedule.run_with_time(&mut world, 0.0); // runs
        schedule.run_with_time(&mut world, 0.5); // skipped
        schedule.run_with_time(&mut world, 1.0); // runs
        assert_eq!(counter.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn with_interval_wrapper_reports_interval() {
        let boxed: Box<dyn crate::System> = (|_: &Pos| {}).into_system();
        assert_eq!(boxed.desired_interval(), None);
        let wrapped = with_interval(boxed, Duration::from_millis(250));
        assert_eq!(wrapped.desired_interval(), Some(Duration::from_millis(250)));
        let lp = low_priority((|_: &Pos| {}).into_system());
        assert_eq!(lp.desired_interval(), Some(LOW_PRIORITY_INTERVAL));
    }

    #[test]
    fn interval_system_skipped_cycles_do_not_flush_commands() {
        let mut world = World::new();
        let mut schedule = Schedule::new();
        // Throttled system that spawns an entity via Commands when it runs.
        schedule.add_system_with_interval(
            |cmds: &mut Commands| {
                let e = cmds.spawn_entity();
                cmds.attach_component(&e, 42i32);
            },
            Duration::from_secs(1),
        );

        schedule.run_with_time(&mut world, 0.0); // runs, spawns 1 entity
        schedule.run_with_time(&mut world, 0.5); // skipped — no spawn
        schedule.run_with_time(&mut world, 1.0); // runs, spawns 1 entity

        let store = world.get_component_store::<i32>().expect("store exists");
        assert_eq!(store.dense.len(), 2, "one spawn per due execution");
    }

    #[test]
    fn batching_uses_only_due_systems() {
        // A throttled writer and a fast writer conflict. On a tick where the
        // throttled one is skipped, the fast one should still run (batching
        // over the due subset only).
        let mut world = world_with_pos();
        let mut schedule = Schedule::new();
        schedule.add_system::<fn(&mut Pos), _>(|pos: &mut Pos| pos.0 += 100.0); // fast
        schedule.add_system_with_interval(|pos: &mut Pos| pos.0 += 1.0, Duration::from_secs(1)); // throttled

        schedule.run_with_time(&mut world, 0.0); // both run: pos = 101
        schedule.run_with_time(&mut world, 0.5); // fast only: pos = 201
        schedule.run_with_time(&mut world, 1.0); // both run: pos = 302

        let store = world.get_component_store::<Pos>().unwrap();
        let pos = store.get_component(0).unwrap();
        assert_eq!(pos.0, 302.0);
    }

    // -----------------------------------------------------------------------
    // System sets
    // -----------------------------------------------------------------------

    /// Records execution order so set ordering can be asserted.
    fn log_system(
        log: Arc<std::sync::Mutex<Vec<&'static str>>>,
        label: &'static str,
    ) -> impl FnMut(&mut Pos) + Send + 'static {
        move |_: &mut Pos| {
            log.lock().unwrap().push(label);
        }
    }

    fn take_log(log: &Arc<std::sync::Mutex<Vec<&'static str>>>) -> Vec<&'static str> {
        log.lock().unwrap().clone()
    }

    #[test]
    fn sets_run_in_declaration_order_regardless_of_registration() {
        let log = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut world = world_with_pos();
        let mut schedule = Schedule::new();

        let prepare = schedule.new_set("prepare");
        let step = schedule.new_set("step");

        // Register the later phase first on purpose.
        schedule.add_system_to_set(step, log_system(Arc::clone(&log), "step"));
        schedule.add_system_to_set(prepare, log_system(Arc::clone(&log), "prepare"));

        schedule.run(&mut world);
        assert_eq!(take_log(&log), vec!["prepare", "step"]);
    }

    #[test]
    fn set_after_overrides_declaration_order() {
        let log = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut world = world_with_pos();
        let mut schedule = Schedule::new();

        let first = schedule.new_set("first");
        let second = schedule.new_set("second");
        schedule.set_after(first, second);

        schedule.add_system_to_set(first, log_system(Arc::clone(&log), "first"));
        schedule.add_system_to_set(second, log_system(Arc::clone(&log), "second"));

        schedule.run(&mut world);
        assert_eq!(take_log(&log), vec!["second", "first"]);
    }

    #[test]
    fn set_before_orders_the_default_set_last() {
        let log = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut world = world_with_pos();
        let mut schedule = Schedule::new();

        let physics = schedule.new_set("physics");
        schedule.set_after(SystemSet::DEFAULT, physics);

        schedule.add_system_to_set(physics, log_system(Arc::clone(&log), "physics"));
        // Unassigned systems belong to the default set.
        schedule.add_system(log_system(Arc::clone(&log), "default"));

        schedule.run(&mut world);
        assert_eq!(take_log(&log), vec!["physics", "default"]);
    }

    #[test]
    fn set_order_is_reported() {
        let mut schedule = Schedule::new();
        let prepare = schedule.new_set("prepare");
        let step = schedule.new_set("step");
        let writeback = schedule.new_set("writeback");

        schedule.set_before(prepare, step);
        schedule.set_before(step, writeback);

        assert_eq!(
            schedule.set_order(),
            vec![SystemSet::DEFAULT, prepare, step, writeback]
        );
    }

    #[test]
    fn new_set_is_idempotent_by_name() {
        let mut schedule = Schedule::new();
        let a = schedule.new_set("physics");
        let b = schedule.new_set("physics");
        assert_eq!(a, b);
        assert_eq!(schedule.set_order().len(), 2); // default + physics
    }

    #[test]
    fn batches_never_span_sets() {
        let mut schedule = Schedule::new();
        let first = schedule.new_set("first");
        let second = schedule.new_set("second");

        // Two read-only systems would share a batch if sets were ignored.
        schedule.add_system_to_set(first, |_: &Pos| {});
        schedule.add_system_to_set(second, |_: &Pos| {});

        let batches = schedule.build_batches();
        assert_eq!(batches.len(), 2);
        assert_eq!(batches[0], vec![0]);
        assert_eq!(batches[1], vec![1]);
    }

    #[test]
    fn a_shared_set_keeps_registration_order_within_the_set() {
        let mut world = world_with_pos();
        let mut schedule = Schedule::new();
        let set = schedule.new_set("ordered");

        schedule.add_system_to_set(set, |pos: &mut Pos| pos.0 = pos.0 * 10.0 + 1.0);
        schedule.add_system_to_set(set, |pos: &mut Pos| pos.0 = pos.0 * 10.0 + 2.0);

        schedule.run(&mut world);
        let store = world.get_component_store::<Pos>().unwrap();
        assert_eq!(store.get_component(0).unwrap().0, 12.0);
    }

    #[test]
    fn boxed_systems_can_join_sets() {
        let log = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut world = world_with_pos();
        let mut schedule = Schedule::new();
        let set = schedule.new_set("boxed");

        schedule.add_system_boxed_to_set(set, log_system(Arc::clone(&log), "boxed").into_system());

        schedule.run(&mut world);
        assert_eq!(take_log(&log), vec!["boxed"]);
    }

    #[test]
    #[should_panic(expected = "cyclic system-set ordering")]
    fn cyclic_set_order_is_rejected() {
        let mut world = world_with_pos();
        let mut schedule = Schedule::new();
        let a = schedule.new_set("a");
        let b = schedule.new_set("b");
        schedule.set_after(a, b);
        schedule.set_after(b, a);
        schedule.add_system_to_set(a, |pos: &mut Pos| pos.0 += 1.0);

        schedule.run(&mut world);
    }
}
