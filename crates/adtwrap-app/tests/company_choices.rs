//! What a company decides for everyone wins over a packager's own settings; what it does
//! not say stays the packager's choice.

use adtwrap_workspace::{Company, Settings};

#[test]
fn the_company_decides_its_tools_and_toolkit_and_leaves_the_rest() {
    let dir = tempfile::tempdir().unwrap();
    let mut company = Company::init("Contoso", dir.path()).unwrap();
    let mut mine = Settings::default();
    mine.features.intune = true;
    mine.features.sccm = true;
    mine.features.workspaceone = false;
    mine.psadt.default_version = "4.1.0".into();

    // A company that says nothing changes nothing.
    assert_eq!(adtwrap_app::effective(&mine, &company), mine);

    company.config.features.sccm = Some(false);
    company.config.features.workspaceone = Some(true);
    company.config.psadt_version = Some(" 4.1.8 ".into());
    company.save().unwrap();
    // As the next packager reads it from the folder.
    let company = Company::join(dir.path()).unwrap();
    let s = adtwrap_app::effective(&mine, &company);
    assert!(
        s.features.intune,
        "not said by the company: the packager's own"
    );
    assert!(!s.features.sccm && s.features.workspaceone);
    assert_eq!(s.psadt.default_version, "4.1.8");
    // The packager's own settings are as they were.
    assert!(mine.features.sccm && mine.psadt.default_version == "4.1.0");
}

#[test]
fn the_name_everyone_gets_survives_moving_the_old_defaults_to_a_template() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("contoso-packages");
    let mut company = Company::init("x", &root).unwrap();
    company.config.name = Some("Contoso Ltd".into());
    // From before templates: the name shown in dialogs lived here too.
    company.config.company_name = Some("Contoso Limited".into());
    company.save().unwrap();
    assert!(company.has_legacy_defaults());
    company.move_defaults_to_template().unwrap();
    assert!(!company.has_legacy_defaults());
    assert_eq!(Company::join(&root).unwrap().name, "Contoso Ltd");
}
