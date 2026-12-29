// SPDX-License-Identifier: Apache-2.0
//! The person's own order for the app's list of Spaces and folders.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Row keys are `space:<space id>` or `folder:<top-level folder path>`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidebarOrder {
    /// The rows the list shows, top to bottom. `None`: never arranged.
    #[serde(default)]
    pub shown: Option<Vec<String>>,
    /// The rows the person put away under More.
    #[serde(default)]
    pub more: Vec<String>,
    /// A folder's path, and the names of the folders in it, in order.
    #[serde(default)]
    pub inside: BTreeMap<String, Vec<String>>,
}
