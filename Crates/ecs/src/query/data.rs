use crate::World;

/// Describes what a query fetches from the world.
///
/// Implemented for [`Read<T>`](crate::Read), [`Write<T>`](crate::Write), and
/// tuples of query-data items. The query initializes per-run state up front,
/// picks a dense slot list as its iteration pivot, and fetches each item by
/// entity index.
pub trait QueryData: Sized {
    /// The item yielded for each matching entity.
    type Item<'a>;
    /// The state held by the query for the duration of a run.
    type State<'a>;
    /// Initializes query state from the world.
    fn init_state<'a>(world: &'a World) -> Self::State<'a>;
    /// The dense entity-index list used to drive iteration.
    fn pivot_dense<'a, 'b>(state: &'a Self::State<'b>) -> &'a [usize];
    /// Fetches the item for `entity_id`, or `None` if the components are
    /// absent.
    fn get_item<'a, 'b>(state: &'a Self::State<'b>, entity_id: usize) -> Option<Self::Item<'a>>;
}
