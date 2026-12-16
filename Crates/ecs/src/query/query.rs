use crate::World;
use crate::query::data::QueryData;
use crate::query::filter::{NoFilter, QueryFilter};
use crate::query::iter::QueryIter;

/// A borrow of a world that iterates entities matching query data `D` and
/// filter `F`.
///
/// Create it with [`Query::new`], then call [`iter`](Self::iter) to walk every
/// entity that has the requested components and passes the filter.
///
/// ```
/// use ignit_ecs::{Query, Read, With, World};
///
/// #[derive(Debug)]
/// struct Position(f32);
/// #[derive(Debug)]
/// struct Player;
///
/// let mut world = World::new();
/// let entity = world.spawn_bundle((Position(1.0), Player));
/// let _ = entity;
///
/// let mut query: Query<(Read<Position>,), With<Player>> = Query::new(&world);
/// assert_eq!(query.iter().count(), 1);
/// ```
pub struct Query<'w, D: QueryData, F: QueryFilter = NoFilter> {
    state: D::State<'w>,
    filter: F::State<'w>,
}

impl<'w, D: QueryData, F: QueryFilter> Query<'w, D, F> {
    /// Creates a query borrowing `world` for its component stores and filters.
    pub fn new(world: &'w World) -> Self {
        Self {
            state: D::init_state(world),
            filter: F::init_state(world),
        }
    }

    /// Returns an iterator over all entities matching the data and filter.
    pub fn iter<'a>(&'a mut self) -> QueryIter<'a, 'w, D, F> {
        let pivot = D::pivot_dense(&self.state);
        QueryIter {
            state: &self.state,
            filter: &self.filter,
            pivot,
            cursor: 0,
        }
    }
}
