//! Previews (format freeze spec, step 3a): the table of previews, the gate that runs before
//! parsing, and E036, E037, W153, W154. Filled by build step 5c; wired by step 6.

/// A preview that exists only in test builds (`test-flag`), so the format guard, the fixture and
/// the tests can use one while no real preview ships. Set by build step 6.
#[cfg_attr(not(test), allow(dead_code))]
pub const HAS_TEST_PREVIEW: bool = false;
