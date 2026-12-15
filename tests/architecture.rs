use std::fs;
use std::path::Path;

#[path = "architecture/guard.rs"]
mod guard;

use guard::{
    scan_brain_layer_dependencies, scan_brain_layer_source, scan_crate_root_aliases,
    scan_harness_layer_dependencies, scan_harness_layer_source, scan_module_file, scan_source,
    scan_source_at_depth, scan_source_with_root_exports, scan_tools_module_from_crate_root,
};

// Keep these behavior groups in the existing architecture integration-test target.
#[path = "architecture/brain_dependencies.rs"]
mod brain_dependencies;
#[path = "architecture/crate_root_facades.rs"]
mod crate_root_facades;
#[path = "architecture/harness_dependencies.rs"]
mod harness_dependencies;
#[path = "architecture/module_resolution.rs"]
mod module_resolution;
#[path = "architecture/tools_core.rs"]
mod tools_core;
