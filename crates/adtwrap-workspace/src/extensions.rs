//! A company's own `PSAppDeployToolkit.Extensions` module: the functions its packagers
//! add to the toolkit, kept in the company folder so that everyone builds with the same
//! ones.
//!
//! The company's copy is `.adtwrap\extensions\`, laid over the toolkit's
//! `PSAppDeployToolkit.Extensions` folder in every release. A template may carry its own
//! in `<template>\PSAppDeployToolkit.Extensions\`, which is laid over after it and so wins
//! for the packages that use that template.

use std::path::PathBuf;

use crate::Company;

/// The toolkit's folder for extension modules, in a release and in a template.
pub const DIR: &str = "PSAppDeployToolkit.Extensions";
/// The module file in it.
pub const MODULE: &str = "PSAppDeployToolkit.Extensions.psm1";
/// The company's folder for it, in `.adtwrap`.
pub const COMPANY_DIR: &str = "extensions";

impl Company {
    /// `.adtwrap\extensions`: the company's own files for the toolkit's extension folder.
    pub fn extensions_dir(&self) -> PathBuf {
        self.meta_dir().join(COMPANY_DIR)
    }

    /// Where the extension module of `template` is kept, or the company's own with `None`.
    /// The file need not exist; `None` for a template name that is not a template.
    pub fn extensions_module(&self, template: Option<&str>) -> Option<PathBuf> {
        match template {
            None => Some(self.extensions_dir().join(MODULE)),
            Some(t) => Some(self.template_dir(t)?.join(DIR).join(MODULE)),
        }
    }

    /// The extension module a package built with `template` gets: the template's own when
    /// it has one, else the company's, else none (the toolkit's example stays).
    pub fn extensions_in_use(&self, template: Option<&str>) -> Option<PathBuf> {
        let own = template
            .filter(|t| *t != crate::template::BUILTIN)
            .and_then(|t| self.extensions_module(Some(t)))
            .filter(|p| p.is_file());
        own.or_else(|| self.extensions_module(None).filter(|p| p.is_file()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_template_wins_over_the_company_and_both_over_none() {
        let dir = tempfile::tempdir().unwrap();
        let c = Company::init("Contoso", dir.path()).unwrap();
        std::fs::create_dir_all(c.templates_dir().join("standard")).unwrap();
        assert_eq!(c.extensions_in_use(Some("standard")), None);

        let company = c.extensions_module(None).unwrap();
        std::fs::create_dir_all(company.parent().unwrap()).unwrap();
        std::fs::write(&company, "function A {}").unwrap();
        assert_eq!(c.extensions_in_use(Some("standard")), Some(company.clone()));
        assert_eq!(c.extensions_in_use(None), Some(company.clone()));

        let own = c.extensions_module(Some("standard")).unwrap();
        std::fs::create_dir_all(own.parent().unwrap()).unwrap();
        std::fs::write(&own, "function B {}").unwrap();
        assert_eq!(c.extensions_in_use(Some("standard")), Some(own));
        assert_eq!(c.extensions_in_use(Some("builtin")), Some(company));
        assert_eq!(c.extensions_module(Some("missing")), None);
    }
}
