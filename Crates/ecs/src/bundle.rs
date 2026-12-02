use crate::{Component, ECSError, Entity, World};

/// A group of components that can be attached to an entity in one operation.
///
/// Bundles are tuples of components. They make spawning and configuring an
/// entity shorter than attaching each component separately:
///
/// ```
/// use ignit_ecs::World;
///
/// #[derive(Debug)]
/// struct Position(f32, f32);
/// #[derive(Debug)]
/// struct Velocity(f32, f32);
///
/// let mut world = World::new();
///
/// let entity = world.spawn_bundle((Position(1.0, 2.0), Velocity(3.0, 4.0)));
/// world
///     .attach_bundle(&entity, (Position(5.0, 6.0), Velocity(7.0, 8.0)))
///     .unwrap();
/// ```
///
/// Components are attached in tuple order, and attaching a component replaces
/// an existing value of the same type rather than adding a second one.
pub trait Bundle: Send + Sync + 'static {
    /// Attaches every component in this bundle to `entity`.
    ///
    /// Returns [`ECSError::InvalidEntity`] if `entity` is stale, in which case
    /// nothing is attached.
    fn attach_to(self, world: &mut World, entity: &Entity) -> Result<(), ECSError>;
}

impl Bundle for () {
    fn attach_to(self, world: &mut World, entity: &Entity) -> Result<(), ECSError> {
        if world.is_valid(entity) {
            Ok(())
        } else {
            Err(ECSError::InvalidEntity(*entity))
        }
    }
}

macro_rules! impl_bundle {
    ($($component:ident),+) => {
        impl<$($component: Component),+> Bundle for ($($component,)+) {
            #[allow(non_snake_case)]
            fn attach_to(self, world: &mut World, entity: &Entity) -> Result<(), ECSError> {
                let ($($component,)+) = self;
                $(world.attach_component(entity, $component)?;)+
                Ok(())
            }
        }
    };
}

impl_bundle!(A);
impl_bundle!(A, B);
impl_bundle!(A, B, C);
impl_bundle!(A, B, C, D);
impl_bundle!(A, B, C, D, E);
impl_bundle!(A, B, C, D, E, F);
impl_bundle!(A, B, C, D, E, F, G);
impl_bundle!(A, B, C, D, E, F, G, H);
impl_bundle!(A, B, C, D, E, F, G, H, I);
impl_bundle!(A, B, C, D, E, F, G, H, I, J);
impl_bundle!(A, B, C, D, E, F, G, H, I, J, K);
impl_bundle!(A, B, C, D, E, F, G, H, I, J, K, L);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Commands;

    #[derive(Debug, PartialEq)]
    struct Position(f32, f32);

    #[derive(Debug, PartialEq)]
    struct Velocity(f32, f32);

    #[derive(Debug, PartialEq)]
    struct Health(u32);

    #[test]
    fn spawn_bundle_attaches_every_component() {
        let mut world = World::new();

        let entity = world.spawn_bundle((Position(1.0, 2.0), Velocity(3.0, 4.0), Health(5)));

        assert!(world.is_valid(&entity));
        assert_eq!(
            world
                .get_component_store::<Position>()
                .expect("Position store")
                .get_component(entity.index),
            Some(&Position(1.0, 2.0))
        );
        assert_eq!(
            world
                .get_component_store::<Velocity>()
                .expect("Velocity store")
                .get_component(entity.index),
            Some(&Velocity(3.0, 4.0))
        );
        assert_eq!(
            world
                .get_component_store::<Health>()
                .expect("Health store")
                .get_component(entity.index),
            Some(&Health(5))
        );
    }

    #[test]
    fn attach_bundle_adds_and_replaces_components() {
        let mut world = World::new();
        let entity = world.spawn_bundle((Position(1.0, 2.0), Health(3)));

        world
            .attach_bundle(&entity, (Position(4.0, 5.0), Velocity(6.0, 7.0)))
            .expect("Attachment failure");

        // Existing values are replaced, new ones are added.
        assert_eq!(
            world
                .get_component_store::<Position>()
                .expect("Position store")
                .get_component(entity.index),
            Some(&Position(4.0, 5.0))
        );
        assert_eq!(
            world
                .get_component_store::<Velocity>()
                .expect("Velocity store")
                .get_component(entity.index),
            Some(&Velocity(6.0, 7.0))
        );
        assert_eq!(
            world
                .get_component_store::<Health>()
                .expect("Health store")
                .get_component(entity.index),
            Some(&Health(3))
        );
    }

    #[test]
    fn attach_bundle_rejects_stale_entities() {
        let mut world = World::new();
        let entity = world.spawn_entity();
        world.despawn_entity(&entity);

        let result = world.attach_bundle(&entity, (Position(1.0, 2.0), Health(3)));

        assert!(matches!(result, Err(ECSError::InvalidEntity(_))));
        assert!(
            world.get_component_store::<Position>().is_none(),
            "nothing should be attached to a stale entity"
        );
    }

    #[test]
    fn empty_bundle_is_a_validated_no_op() {
        let mut world = World::new();
        let entity = world.spawn_entity();

        world.attach_bundle(&entity, ()).expect("Valid entity");
        world.despawn_entity(&entity);
        assert!(matches!(
            world.attach_bundle(&entity, ()),
            Err(ECSError::InvalidEntity(_))
        ));
    }

    #[test]
    fn commands_spawn_bundle_and_attach_bundle() {
        let mut world = World::new();
        let mut commands = Commands::new();

        let entity = commands.spawn_bundle((Position(1.0, 2.0), Health(3)));
        commands.attach_bundle(&entity, (Velocity(4.0, 5.0), Health(6)));

        commands.flush(&mut world).expect("Flush failure");

        let store = world
            .get_component_store::<Position>()
            .expect("Position store");
        assert_eq!(store.dense.len(), 1);

        let index = store.dense[0];
        assert_eq!(store.get_component(index), Some(&Position(1.0, 2.0)));
        assert_eq!(
            world
                .get_component_store::<Velocity>()
                .expect("Velocity store")
                .get_component(index),
            Some(&Velocity(4.0, 5.0))
        );
        assert_eq!(
            world
                .get_component_store::<Health>()
                .expect("Health store")
                .get_component(index),
            Some(&Health(6))
        );
    }
}
