/// Holds either a `Left` or a `Right` value.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Or<Left, Right> {
    /// The left alternative.
    Left(Left),
    /// The right alternative.
    Right(Right),
}
