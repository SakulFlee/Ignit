use crate::World;

/// A predicate limiting which entities a [`Query`](crate::Query) yields.
///
/// Implemented for [`With<T>`](crate::With), [`Without<T>`](crate::Without),
/// and tuples of filters. `NoFilter` accepts every entity.
pub trait QueryFilter: Sized {
    /// The state held by the filter for the duration of a query.
    type State<'a>;
    /// Initializes filter state from the world.
    fn init_state<'a>(world: &'a World) -> Self::State<'a>;
    /// Whether `entity_id` passes the filter.
    fn matches<'a, 'b>(state: &'a Self::State<'b>, entity_id: usize) -> bool;
}

/// A filter that matches every entity.
pub struct NoFilter;

impl QueryFilter for NoFilter {
    type State<'a> = ();
    fn init_state<'a>(_world: &'a World) -> Self::State<'a> {}
    fn matches<'a, 'b>(_state: &'a Self::State<'b>, _entity_id: usize) -> bool {
        true
    }
}
