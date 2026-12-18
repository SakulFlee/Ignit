//! Entity-Component-System world, query, and scheduling toolkit.
//!
//! User guide: <https://ignit-gfx.gitlab.io/Ignit/concepts/ecs.html>
//!
//!
//! [`World`] owns generational [`Entity`] handles, sparse-set component
//! storage, typed resources, and a set of systems executed by a [`Schedule`].
//! Components are plain `Debug + Send + Sync` values; bundles attach several
//! at once, [`Query`] iterates matching components with [`Read`]/[`Write`]
//! access and [`With`]/[`Without`] filters, and [`Commands`] buffers deferred
//! structural changes made inside systems. [`Events`] provides a simple
//! per-frame event queue.
//!
//! ```
//! use ignit_ecs::World;
//!
//! #[derive(Debug, PartialEq)]
//! struct Position(f32, f32);
//!
//! let mut world = World::new();
//! let entity = world.spawn_bundle((Position(1.0, 2.0),));
//! let store = world.get_component_store::<Position>().unwrap();
//! assert_eq!(store.get_component(entity.index), Some(&Position(1.0, 2.0)));
//! ```

mod entity;
pub use entity::*;

mod component;
pub use component::*;

mod world;
pub use world::*;

mod bundle;
pub use bundle::*;

mod error;
pub use error::*;

mod query;
pub use query::*;

mod system;
pub use system::*;

/// Parent/child entity relationships and traversal helpers.
pub mod hierarchy;
pub use hierarchy::{Children, Parent};

/// Per-frame typed event queues.
pub mod events;
pub use events::Events;

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use rand::seq::SliceRandom;

    use crate::World;

    #[test]
    fn performance_validation_spawning_empty_entities() {
        const ENTITY_COUNT: usize = 1024 * 128;

        let mut world = World::new();
        let mut entities = Vec::with_capacity(ENTITY_COUNT);

        let earlier = Instant::now();

        for _ in 0..=ENTITY_COUNT {
            let entity = world.spawn_entity();
            entities.push(entity);
        }

        let duration = Instant::now().duration_since(earlier);
        println!("Duration: {:?}", duration);

        if duration.as_micros() >= 30_000 {
            panic!("Test took too long!");
        }
    }

    #[test]
    fn performance_validation_despawning_empty_entities() {
        const ENTITY_COUNT: usize = 1024 * 128;

        let mut world = World::new();
        let mut entities = Vec::with_capacity(ENTITY_COUNT);

        for _ in 0..=ENTITY_COUNT {
            let entity = world.spawn_entity();
            entities.push(entity);
        }

        // Shuffle entities around to make removing entities harder
        let mut rng = rand::rng();
        entities.shuffle(&mut rng);

        let earlier = Instant::now();

        entities.iter().for_each(|x| world.despawn_entity(x));

        let duration = Instant::now().duration_since(earlier);
        println!("Duration: {:?}", duration);

        if duration.as_secs() >= 7 {
            panic!("Test took too long!");
        }
    }

    #[test]
    fn performance_validation_spawning_one_type() {
        const ENTITY_COUNT: usize = 1024 * 128;

        let mut world = World::new();
        let mut entities = Vec::with_capacity(ENTITY_COUNT);

        for _ in 0..=ENTITY_COUNT {
            let entity = world.spawn_entity();
            entities.push(entity);
        }

        let mut rng = rand::rng();
        entities.shuffle(&mut rng);

        let earlier = Instant::now();
        entities.iter().enumerate().for_each(|(idx, entity_id)| {
            world
                .attach_component(entity_id, idx)
                .expect("Attachment failure")
        });

        let duration = Instant::now().duration_since(earlier);
        println!("Duration:\t{:?}", duration);

        if duration.as_micros() >= 100_000 {
            panic!("Test took too long!");
        }
    }
}
