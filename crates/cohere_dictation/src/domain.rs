//! Data types that the library returns. The lowest layer: it imports no other layer.

use serde::{Deserialize, Serialize};

/// The two inputs of an addition with the resulting total.
///
/// The type derives the serde traits, so a caller can write it in any format
/// that serde supports.
///
/// This is just an exemplar for Serde JSON.
///
/// # Examples
///
/// ```
/// let sum = cohere_dictation::add(2, 3);
/// assert_eq!(serde_json::to_string(&sum).unwrap(), r#"{"left":2,"right":3,"total":5}"#);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sum {
    /// First number.
    pub left: u64,
    /// Second number.
    pub right: u64,
    /// `left` plus `right`.
    pub total: u64,
}
