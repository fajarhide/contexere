//! Values read from this machine's credential sources. Filled in by the next task.

pub struct Known;

impl Known {
    pub fn empty() -> Self {
        Known
    }

    /// The variable name a known value came from, when `value` is one.
    pub fn contains(&self, _value: &str) -> Option<&str> {
        None
    }
}
