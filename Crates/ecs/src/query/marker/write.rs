use std::marker::PhantomData;

/// Query-data marker requesting mutable access to component `T`.
pub struct Write<T>(PhantomData<T>);
