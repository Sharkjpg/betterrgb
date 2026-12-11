//! BetterRGB preset system: sandboxed Luau runtime, schema, validator and hot-reloading library.
//!
//! See `PRESET_AUTHORING.md` at the repository root for the file format.

pub mod library;
pub mod runtime;
pub mod schema;
pub mod validate;

pub use library::{is_valid_id, LibraryChange, PresetEntry, PresetLibrary};
pub use runtime::{ErrorKind, PresetError, PresetInstance, PresetModule, PresetRuntime};
pub use schema::{Control, ParamMap, ParamValue, PresetMeta, Rgb, CATEGORIES};
pub use validate::{validate_source, ValidateOptions, ValidationReport};

/// Template used by `betterrgb-cli new-preset` and the Preset Studio "New preset" button.
pub const PRESET_TEMPLATE: &str = include_str!("template.lua");

include!(concat!(env!("OUT_DIR"), "/builtin.rs"));

/// The preset authoring specification (served to the UI for the "Copy AI Prompt Template" button).
pub const AUTHORING_SPEC: &str = include_str!("../../../PRESET_AUTHORING.md");
