use rayon::prelude::*;

use crate::World;
use crate::system::commands::Commands;
use crate::system::system::System;

/// Runs a batch of non-conflicting systems against a shared world.
pub trait Executor: Send {
    /// Executes every system in `batch` and appends their command buffers to
    /// `commands`.
    fn execute(&self, batch: &mut [&mut dyn System], world: &World, commands: &mut Commands);
}

/// Default executor that runs multi-system batches in parallel with rayon and
/// merges their command buffers in batch order.
pub struct SnapshotExecutor;

impl Executor for SnapshotExecutor {
    fn execute(&self, batch: &mut [&mut dyn System], world: &World, commands: &mut Commands) {
        if batch.is_empty() {
            return;
        }
        if let [system] = batch {
            system.run(world, commands);
            return;
        }

        // Systems in a batch have disjoint component and resource access, so
        // they can safely share `&World`. Each gets its own command buffer to
        // avoid racing on one `Commands`; the buffers are then merged in batch
        // order, which preserves the command ordering of sequential execution.
        let local_buffers: Vec<Commands> = batch
            .par_iter_mut()
            .map(|system| {
                let mut local = Commands::new();
                system.run(world, &mut local);
                local
            })
            .collect();

        for mut local in local_buffers {
            commands.append(&mut local);
        }
    }
}

impl Default for SnapshotExecutor {
    fn default() -> Self {
        Self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ResMut;
    use crate::system::Schedule;

    #[derive(Debug, Clone)]
    struct Pos(f32);
    #[derive(Debug, Clone)]
    struct Vel(f32);
    #[derive(Debug)]
    struct Score(i32);
    #[derive(Debug)]
    struct Counter(i32);

    #[test]
    fn parallel_batch_merges_commands_from_every_system() {
        let mut world = World::new();
        let mut schedule = Schedule::new();
        schedule.add_system::<fn(&mut Commands), _>(|cmds: &mut Commands| {
            let entity = cmds.spawn_entity();
            cmds.attach_component(&entity, 1i32);
        });
        schedule.add_system::<fn(&mut Commands), _>(|cmds: &mut Commands| {
            let entity = cmds.spawn_entity();
            cmds.attach_component(&entity, 2i32);
        });

        // Both systems have empty access, so they share one parallel batch even
        // though each spawns an entity with the same local id.
        assert_eq!(schedule.build_batches(), vec![vec![0, 1]]);
        schedule.run(&mut world);

        let store = world.get_component_store::<i32>().expect("i32 store");
        assert_eq!(store.dense.len(), 2);
        assert_eq!(store.get_component(0), Some(&1));
        assert_eq!(store.get_component(1), Some(&2));
    }

    #[test]
    fn parallel_batch_runs_systems_with_disjoint_components() {
        let mut world = World::new();
        let entity = world.spawn_entity();
        world.attach_component(&entity, Pos(0.0)).unwrap();
        world.attach_component(&entity, Vel(0.0)).unwrap();

        let mut schedule = Schedule::new();
        schedule.add_system::<fn(&mut Pos), _>(|pos: &mut Pos| pos.0 += 1.0);
        schedule.add_system::<fn(&mut Vel), _>(|vel: &mut Vel| vel.0 += 2.0);

        assert_eq!(schedule.build_batches(), vec![vec![0, 1]]);
        schedule.run(&mut world);

        assert_eq!(
            world
                .get_component_store::<Pos>()
                .unwrap()
                .get_component(0)
                .unwrap()
                .0,
            1.0
        );
        assert_eq!(
            world
                .get_component_store::<Vel>()
                .unwrap()
                .get_component(0)
                .unwrap()
                .0,
            2.0
        );
    }

    #[test]
    fn parallel_batch_runs_systems_with_disjoint_resources() {
        let mut world = World::new();
        world.insert_resource(Score(0));
        world.insert_resource(Counter(0));

        let mut schedule = Schedule::new();
        schedule.add_system::<fn(ResMut<Score>), _>(|mut score: ResMut<Score>| score.0 += 1);
        schedule
            .add_system::<fn(ResMut<Counter>), _>(|mut counter: ResMut<Counter>| counter.0 += 2);

        assert_eq!(schedule.build_batches(), vec![vec![0, 1]]);
        schedule.run(&mut world);

        assert_eq!(world.get_resource::<Score>().unwrap().0, 1);
        assert_eq!(world.get_resource::<Counter>().unwrap().0, 2);
    }
}
