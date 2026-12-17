use std::marker::PhantomData;

/// Query-data marker requesting shared access to component `T`.
pub struct Read<T>(PhantomData<T>);
