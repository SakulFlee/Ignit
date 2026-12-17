/// Returns the number of mip levels for a `size × size` texture, including the
/// base level.
///
/// For example a size of `1` has one level and `8` has four.
pub fn max_mip_level(size: u32) -> u32 {
    size.ilog2() + 1
}
