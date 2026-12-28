//! A company template: a folder in `.adtwrap\templates` with its settings in
//! `template.toml`, its branding images in `branding\` and any other file laid over
//! `Release\PSADT` at build.

use std::path::{Path, PathBuf};

use adtwrap_types::relpath::plain_name_problem;
use adtwrap_types::{
    BRANDING_DIR, TEMPLATE_FILE, TemplateApp, TemplateBehaviour, TemplateBranding,
    TemplateDeployment, TemplatePortal, TemplateSettings,
};

use crate::{Company, Error, Result, io, read_toml};

/// The template a package without one gets when the company names no default.
pub const BUILTIN: &str = "builtin";

#[derive(Debug, Clone)]
pub struct Template {
    pub name: String,
    pub dir: PathBuf,
    /// Empty for a folder from before templates had settings.
    pub settings: TemplateSettings,
}

impl Template {
    /// A branding image, resolved against the template folder; `None` when `rel` is not a
    /// relative path inside it.
    pub fn asset(&self, rel: &str) -> Option<PathBuf> {
        adtwrap_core::join_inside(&self.dir, rel)
    }

    /// The files laid over the release, relative to the folder: everything but the
    /// settings and the branding images.
    pub fn files(&self) -> Vec<String> {
        let mut out: Vec<String> = walkdir::WalkDir::new(&self.dir)
            .min_depth(1)
            .into_iter()
            .filter_entry(|e| !(e.depth() == 1 && e.file_name() == BRANDING_DIR))
            .flatten()
            .filter(|e| e.file_type().is_file())
            .filter(|e| !(e.depth() == 1 && e.file_name() == TEMPLATE_FILE))
            .filter_map(|e| {
                e.path()
                    .strip_prefix(&self.dir)
                    .ok()
                    .map(|p| p.display().to_string())
            })
            .collect();
        out.sort_by_key(|n| n.to_ascii_lowercase());
        out
    }
}

fn check_name(name: &str) -> Result<()> {
    if name == BUILTIN {
        return Err(Error::Invalid(format!(
            "`{BUILTIN}` is adtwrap's own template"
        )));
    }
    match plain_name_problem(name) {
        Some(why) => Err(Error::Invalid(format!("the template name {why}"))),
        None => Ok(()),
    }
}

impl Company {
    /// The template a package uses: its own, else the company's default; `None` for
    /// the built-in one.
    pub fn template_name(&self, chosen: Option<&str>) -> Option<String> {
        chosen
            .map(str::to_string)
            .or_else(|| self.config.default_template.clone())
            .filter(|n| n != BUILTIN)
    }

    /// A template with its settings. A folder without `template.toml` has none.
    pub fn template(&self, name: &str) -> Result<Template> {
        let dir = self.template_dir(name).ok_or_else(|| {
            Error::Invalid(format!(
                "template `{name}` is not in {}",
                self.templates_dir().display()
            ))
        })?;
        let file = dir.join(TEMPLATE_FILE);
        let settings = if file.is_file() {
            read_toml(&file)?
        } else {
            TemplateSettings::default()
        };
        Ok(Template {
            name: name.into(),
            dir,
            settings,
        })
    }

    /// What a template's settings file holds now, as a short mark: it changes when anyone
    /// saves the template. Empty for a template without a settings file.
    pub fn template_version(&self, name: &str) -> String {
        file_mark(&self.templates_dir().join(name).join(TEMPLATE_FILE))
    }

    /// Saves a template's settings. With `read_as`, the mark the settings had when they
    /// were read ([`Company::template_version`]), a template someone else has saved since
    /// is left as it is and the save is refused: the settings come whole from one window,
    /// and would take the other packager's changes with them. Returns the new mark.
    pub fn save_template(
        &self,
        name: &str,
        settings: &TemplateSettings,
        read_as: Option<&str>,
    ) -> Result<String> {
        let _turn = crate::lock::company(&self.root)?;
        if read_as.is_some_and(|mark| mark != self.template_version(name)) {
            return Err(changed_elsewhere(name));
        }
        self.write_template(name, settings)?;
        Ok(self.template_version(name))
    }

    fn write_template(&self, name: &str, settings: &TemplateSettings) -> Result<()> {
        check_name(name)?;
        let text = crate::toml_text(
            settings,
            "# adtwrap template. A package takes these settings when the template is chosen;\n\
             # the other files in this folder are laid over Release\\PSADT at build.",
        );
        self.write_file(
            &self.templates_dir().join(name).join(TEMPLATE_FILE),
            text.as_bytes(),
        )
    }

    /// A new template; `from` is copied (files and all) when given.
    pub fn create_template(
        &self,
        name: &str,
        from: Option<&str>,
        settings: &TemplateSettings,
    ) -> Result<Template> {
        check_name(name)?;
        let _turn = crate::lock::company(&self.root)?;
        let dir = self.templates_dir().join(name);
        if dir.exists() {
            return Err(Error::Exists(format!("template `{name}`")));
        }
        match from {
            Some(src) => {
                let src = self.template(src)?;
                copy_dir(&self.inside(), &src.dir, &dir)?;
            }
            None => self.inside().create_dir_all(&dir).map_err(io(&dir))?,
        }
        if from.is_none() || !settings.is_empty() {
            self.write_template(name, settings)?;
        }
        self.template(name)
    }

    /// The company's settings as they are in the folder now, for a change made while the
    /// company's turn is held: what was read when the window loaded them may be old.
    fn reread(&mut self) -> Result<()> {
        self.config = Self::open(&self.name, &self.root)?.config;
        Ok(())
    }

    /// Renames a template; the company default follows it. Packages naming the old name
    /// keep it until they are changed.
    pub fn rename_template(&mut self, from: &str, to: &str) -> Result<()> {
        check_name(to)?;
        let _turn = crate::lock::company(&self.root)?;
        self.reread()?;
        let src = self.template(from)?.dir;
        let dest = self.templates_dir().join(to);
        if dest.exists() {
            return Err(Error::Exists(format!("template `{to}`")));
        }
        let inside = self.inside();
        inside.check(&src).map_err(io(&src))?;
        inside.check(&dest).map_err(io(&dest))?;
        std::fs::rename(&src, &dest).map_err(io(&src))?;
        if self.config.default_template.as_deref() == Some(from) {
            self.config.default_template = Some(to.into());
            self.save()?;
        }
        Ok(())
    }

    /// Removes a template folder with everything in it.
    pub fn delete_template(&mut self, name: &str) -> Result<()> {
        let _turn = crate::lock::company(&self.root)?;
        self.reread()?;
        let dir = self.template(name)?.dir;
        self.inside().remove_dir_all(&dir).map_err(io(&dir))?;
        if self.config.default_template.as_deref() == Some(name) {
            self.config.default_template = None;
            self.save()?;
        }
        Ok(())
    }

    /// Copies an image into the template's `branding` folder and returns the path to
    /// store, relative to the template folder.
    pub fn add_template_image(&self, name: &str, src: &Path) -> Result<String> {
        let dir = self.template(name)?.dir.join(BRANDING_DIR);
        let file = src
            .file_name()
            .ok_or_else(|| Error::Invalid(format!("{} is not a file", src.display())))?;
        let inside = self.inside();
        inside.create_dir_all(&dir).map_err(io(&dir))?;
        let dest = dir.join(file);
        // The image that is there already, under whatever name for its folder, is left alone:
        // the old file goes before the new one is written.
        let real = |p: &Path| std::fs::canonicalize(p).ok();
        if real(&dest).is_none_or(|d| real(src) != Some(d)) {
            inside.copy_in(src, &dest).map_err(io(src))?;
        }
        Ok(format!(r"{BRANDING_DIR}\{}", file.to_string_lossy()))
    }

    /// Whether `company.toml` still has settings that now belong in a template.
    pub fn has_legacy_defaults(&self) -> bool {
        let c = &self.config;
        !c.package_defaults.is_empty()
            || !c.config.is_empty()
            || c.company_name.is_some()
            || c.branding != Default::default()
            || c.active_setup_prefix.is_some()
    }

    /// Moves the package defaults, `config.psd1` defaults, branding and Active Setup
    /// prefix out of `company.toml` into a template: the company's default template when
    /// it has one, else a new `standard`, which becomes the default. A value the template
    /// already sets stays. Returns the template's name.
    pub fn move_defaults_to_template(&mut self) -> Result<String> {
        let name = self
            .template_name(None)
            .filter(|n| self.template_dir(n).is_some())
            .unwrap_or_else(|| "standard".into());
        let mut t = if self.template_dir(&name).is_some() {
            self.template(&name)?
        } else {
            self.create_template(&name, None, &TemplateSettings::default())?
        };
        let c = self.config.clone();
        let s = &mut t.settings;
        let d = &c.package_defaults;
        fn fill<T>(target: &mut Option<T>, value: Option<T>) {
            if target.is_none() {
                *target = value;
            }
        }
        let a: &mut TemplateApp = &mut s.app;
        fill(&mut a.author, d.author.clone());
        fill(&mut a.lang, d.lang.clone());
        let dep: &mut TemplateDeployment = &mut s.deployment;
        fill(&mut dep.deploy_mode, d.deploy_mode);
        fill(&mut dep.install_as, d.install_as);
        fill(&mut dep.require_admin, d.require_admin);
        fill(&mut dep.success_exit_codes, d.success_exit_codes.clone());
        fill(&mut dep.reboot_exit_codes, d.reboot_exit_codes.clone());
        let b: &mut TemplateBehaviour = &mut s.behaviour;
        fill(&mut b.show_welcome, d.show_welcome);
        fill(&mut b.allow_defer, d.allow_defer);
        fill(&mut b.defer_times, d.defer_times);
        fill(&mut b.defer_days, d.defer_days);
        fill(&mut b.close_countdown, d.close_countdown);
        let p: &mut TemplatePortal = &mut s.portal;
        fill(&mut p.information_url, d.information_url.clone());
        fill(&mut p.categories, d.categories.clone());
        fill(&mut s.active_setup_prefix, c.active_setup_prefix.clone());
        for (section, keys) in &c.config {
            let target = s.config.entry(section.clone()).or_default();
            for (key, value) in keys {
                target.entry(key.clone()).or_insert_with(|| value.clone());
            }
        }
        let br: &mut TemplateBranding = &mut s.branding;
        fill(&mut br.company_name, c.company_name.clone());
        fill(&mut br.accent_color, c.branding.accent_color.clone());
        for (target, rel) in [
            (&mut br.icon, &c.branding.icon),
            (&mut br.icon_dark, &c.branding.icon_dark),
            (&mut br.banner, &c.branding.banner),
        ] {
            if target.is_none()
                && let Some(src) = rel.as_deref().and_then(|r| self.asset(r))
                && src.is_file()
            {
                *target = Some(self.add_template_image(&name, &src)?);
            }
        }
        self.save_template(&name, &t.settings, None)?;

        let cfg = &mut self.config;
        cfg.package_defaults = Default::default();
        cfg.config.clear();
        cfg.company_name = None;
        cfg.branding = Default::default();
        cfg.active_setup_prefix = None;
        cfg.default_template = Some(name.clone());
        self.save()?;
        Ok(name)
    }
}

/// The mark of what the file at `path` holds now; empty when there is no such file. A
/// save that names the mark the file had when it was read can tell that someone else has
/// saved it since.
pub fn file_mark(path: &Path) -> String {
    std::fs::read(path)
        .map(|bytes| mark(&bytes))
        .unwrap_or_default()
}

/// A short mark of what a file holds (FNV-1a), the same in every adtwrap.
fn mark(bytes: &[u8]) -> String {
    let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3)
    });
    format!("{hash:016x}")
}

fn changed_elsewhere(name: &str) -> Error {
    Error::Invalid(format!(
        "the template `{name}` was changed by someone else since it was read here; reload it and make the change again"
    ))
}

/// Copies the folder `src` to `dest`, both in `inside`. Links in it are left out.
fn copy_dir(inside: &adtwrap_core::Inside, src: &Path, dest: &Path) -> Result<()> {
    inside.check(src).map_err(io(src))?;
    for entry in walkdir::WalkDir::new(src) {
        let entry = entry.map_err(|e| Error::Invalid(e.to_string()))?;
        let rel = entry.path().strip_prefix(src).expect("under the walk root");
        let to = dest.join(rel);
        if entry.file_type().is_dir() {
            inside.create_dir_all(&to).map_err(io(&to))?;
        } else if entry.file_type().is_file() {
            inside
                .copy_from(inside, entry.path(), &to)
                .map_err(io(entry.path()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use adtwrap_types::DeployMode;

    /// `templates`, or the settings folder itself, swapped for a junction: nothing is made,
    /// changed or removed where it leads.
    #[cfg(windows)]
    #[test]
    fn templates_and_settings_are_not_changed_through_a_link() {
        let tmp = tempfile::tempdir().unwrap();
        let mut c = Company::init("Contoso", &tmp.path().join("Contoso")).unwrap();
        let s = TemplateSettings::default();
        c.create_template("standard", None, &s).unwrap();
        let image = tmp.path().join("logo.png");
        std::fs::write(&image, "new").unwrap();
        c.add_template_image("standard", &image).unwrap();
        // The image that is already there stays, also named another way.
        let logo = c.templates_dir().join(r"standard\branding\logo.png");
        let upper = PathBuf::from(logo.display().to_string().to_uppercase());
        c.add_template_image("standard", &upper).unwrap();
        assert_eq!(std::fs::read(&logo).unwrap(), b"new");
        std::fs::write(&image, "newer").unwrap();

        let listing = |dir: &Path| -> Vec<(PathBuf, Vec<u8>)> {
            walkdir::WalkDir::new(dir)
                .sort_by_file_name()
                .into_iter()
                .map(|e| e.unwrap().into_path())
                .map(|p| (p.clone(), std::fs::read(&p).unwrap_or_default()))
                .collect()
        };
        for linked in [c.templates_dir(), c.meta_dir()] {
            let elsewhere = tmp.path().join("elsewhere");
            std::fs::rename(&linked, &elsewhere).unwrap();
            crate::package::tests::junction(&linked, &elsewhere);
            let before = listing(&elsewhere);
            let script = c.templates_dir().join(r"standard\x.ps1");
            let results = [
                c.save_template("standard", &s, None).map(drop),
                c.create_template("other", None, &s).map(drop),
                c.create_template("other", Some("standard"), &s).map(drop),
                c.rename_template("standard", "other"),
                c.delete_template("standard"),
                c.add_template_image("standard", &image).map(drop),
                c.write_file(&script, b"x"),
                c.remove_file(&logo),
            ];
            for (i, r) in results.into_iter().enumerate() {
                let e = r.expect_err(&format!("change {i} in {}", linked.display()));
                assert!(e.to_string().contains("is a link"), "{i}: {e}");
            }
            assert_eq!(listing(&elsewhere), before);
            if linked == c.meta_dir() {
                assert!(c.save().is_err() && !c.writable() && c.linked());
                let found = crate::company::discover(&c.root).unwrap();
                assert!(found[0].linked && !found[0].writable);
                assert!(crate::index::Index::default().save(&c.root).is_err());
                assert!(crate::lock::company(&c.root).is_err());
                assert!(Company::init("Contoso", &c.root).is_err());
                assert_eq!(listing(&elsewhere), before);
            }
            std::fs::remove_dir(&linked).unwrap();
            std::fs::rename(&elsewhere, &linked).unwrap();
        }
        assert!(c.writable() && !c.linked());
        c.delete_template("standard").unwrap();
        assert!(!logo.exists());
    }

    #[test]
    fn a_template_saved_by_someone_else_is_not_written_over() {
        let dir = tempfile::tempdir().unwrap();
        let c = Company::init("Contoso", dir.path()).unwrap();
        let mut s = TemplateSettings::default();
        c.create_template("standard", None, &s).unwrap();
        // Two packagers read it; the first one's save moves the mark on.
        let read = c.template_version("standard");
        s.description = Some("first".into());
        let after = c.save_template("standard", &s, Some(&read)).unwrap();
        assert_ne!(after, read);
        s.description = Some("second".into());
        let refused = c.save_template("standard", &s, Some(&read)).unwrap_err();
        assert!(refused.to_string().contains("changed by someone else"));
        assert_eq!(
            c.template("standard")
                .unwrap()
                .settings
                .description
                .as_deref(),
            Some("first")
        );
        // With what it holds now, it is saved.
        c.save_template("standard", &s, Some(&after)).unwrap();
    }

    /// Ten packagers each make a template at the same moment: every one is there after.
    #[test]
    fn templates_made_at_the_same_moment_are_all_made() {
        let dir = tempfile::tempdir().unwrap();
        let c = Company::init("Contoso", dir.path()).unwrap();
        std::thread::scope(|s| {
            for n in 0..10 {
                let c = &c;
                s.spawn(move || {
                    c.create_template(&format!("t{n}"), None, &TemplateSettings::default())
                        .unwrap();
                });
            }
        });
        assert_eq!(c.templates().len(), 10);
        // The same name twice at the same moment: one of the two makes it.
        let made: Vec<bool> = std::thread::scope(|s| {
            let both: Vec<_> = (0..2)
                .map(|_| {
                    let c = &c;
                    s.spawn(move || {
                        c.create_template("same", None, &TemplateSettings::default())
                            .is_ok()
                    })
                })
                .collect();
            both.into_iter().map(|t| t.join().unwrap()).collect()
        });
        assert_eq!(made.iter().filter(|m| **m).count(), 1);
    }

    #[test]
    fn create_save_rename_delete() {
        let dir = tempfile::tempdir().unwrap();
        let mut c = Company::init("Contoso", dir.path()).unwrap();
        let mut s = TemplateSettings {
            description: Some("Silent".into()),
            ..Default::default()
        };
        s.deployment.deploy_mode = Some(DeployMode::Silent);
        let t = c.create_template("silent", None, &s).unwrap();
        assert_eq!(t.settings, s);
        assert!(c.create_template("silent", None, &s).is_err());
        assert!(c.create_template(r"..\x", None, &s).is_err());
        assert!(c.create_template(BUILTIN, None, &s).is_err());

        std::fs::create_dir_all(t.dir.join("Assets")).unwrap();
        std::fs::write(t.dir.join(r"Assets\AppIcon.png"), b"png").unwrap();
        let img = dir.path().join("logo.png");
        std::fs::write(&img, b"logo").unwrap();
        assert_eq!(
            c.add_template_image("silent", &img).unwrap(),
            r"branding\logo.png"
        );
        assert_eq!(
            c.template("silent").unwrap().files(),
            [r"Assets\AppIcon.png"]
        );

        let copy = c
            .create_template("copy", Some("silent"), &TemplateSettings::default())
            .unwrap();
        assert_eq!(copy.settings, s);
        assert!(copy.dir.join(r"branding\logo.png").is_file());

        c.config.default_template = Some("silent".into());
        c.save().unwrap();
        c.rename_template("silent", "quiet").unwrap();
        assert_eq!(c.config.default_template.as_deref(), Some("quiet"));
        assert_eq!(c.templates(), ["copy", "quiet"]);
        c.delete_template("quiet").unwrap();
        assert_eq!(c.config.default_template, None);
        assert_eq!(c.templates(), ["copy"]);
    }

    #[test]
    fn a_folder_without_settings_is_a_template_with_none() {
        let dir = tempfile::tempdir().unwrap();
        let c = Company::init("Contoso", dir.path()).unwrap();
        std::fs::create_dir_all(c.templates_dir().join("old")).unwrap();
        assert!(c.template("old").unwrap().settings.is_empty());
        assert_eq!(c.template_name(Some(BUILTIN)), None);
        assert_eq!(c.template_name(Some("old")).as_deref(), Some("old"));
    }

    #[test]
    fn company_defaults_move_into_a_template() {
        let dir = tempfile::tempdir().unwrap();
        let mut c = Company::init("Contoso", dir.path()).unwrap();
        std::fs::write(c.meta_dir().join(r"assets\logo.png"), b"logo").unwrap();
        c.config.company_name = Some("Contoso IT".into());
        c.config.branding.icon = Some(r"assets\logo.png".into());
        c.config.branding.accent_color = Some("#0B5CAD".into());
        c.config.active_setup_prefix = Some("Contoso".into());
        c.config.package_defaults.deploy_mode = Some(DeployMode::Silent);
        c.config.package_defaults.close_countdown = Some(120);
        c.config
            .config
            .entry("Toolkit".into())
            .or_default()
            .insert("LogPath".into(), r"C:\Logs".into());
        c.save().unwrap();
        assert!(c.has_legacy_defaults());

        let name = c.move_defaults_to_template().unwrap();
        assert_eq!(name, "standard");
        assert!(!c.has_legacy_defaults());
        assert_eq!(c.config.default_template.as_deref(), Some("standard"));
        let t = c.template("standard").unwrap();
        let s = &t.settings;
        assert_eq!(s.deployment.deploy_mode, Some(DeployMode::Silent));
        assert_eq!(s.behaviour.close_countdown, Some(120));
        assert_eq!(s.active_setup_prefix.as_deref(), Some("Contoso"));
        assert_eq!(s.branding.company_name.as_deref(), Some("Contoso IT"));
        assert_eq!(s.branding.icon.as_deref(), Some(r"branding\logo.png"));
        assert!(t.dir.join(r"branding\logo.png").is_file());
        assert_eq!(s.config["Toolkit"]["LogPath"].as_str(), Some(r"C:\Logs"));
        // And company.toml no longer has them.
        let back = Company::open("Contoso", dir.path()).unwrap();
        assert!(!back.has_legacy_defaults());
    }

    #[test]
    fn defaults_move_into_the_existing_default_template_without_overwriting_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut c = Company::init("Contoso", dir.path()).unwrap();
        std::fs::create_dir_all(c.templates_dir().join("contoso")).unwrap();
        let mut s = TemplateSettings::default();
        s.deployment.deploy_mode = Some(DeployMode::Interactive);
        c.save_template("contoso", &s, None).unwrap();
        c.config.default_template = Some("contoso".into());
        c.config.package_defaults.deploy_mode = Some(DeployMode::Silent);
        c.config.package_defaults.defer_times = Some(1);
        assert_eq!(c.move_defaults_to_template().unwrap(), "contoso");
        let t = c.template("contoso").unwrap();
        assert_eq!(
            t.settings.deployment.deploy_mode,
            Some(DeployMode::Interactive)
        );
        assert_eq!(t.settings.behaviour.defer_times, Some(1));
    }
}
