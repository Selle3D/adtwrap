//! Serde types shared by the backend and the Leptos front end.
//!
//! Everything here is plain data: no file system, no processes, nothing that would stop
//! the crate compiling to `wasm32-unknown-unknown`.

pub mod catalog;
pub mod diag;
pub mod exit_codes;
pub mod footprint;
pub mod preview;
pub mod project;
pub mod relpath;
pub mod template;
pub mod version;

pub use catalog::{Catalog, CommandInfo, ParamInfo, ParameterSet, SetParameter};
pub use diag::{Diagnostic, Severity};
pub use project::*;
pub use template::{
    BRANDING_DIR, Change, TEMPLATE_FILE, TemplateApp, TemplateBehaviour, TemplateBranding,
    TemplateDeployment, TemplatePortal, TemplateSettings,
};
