//! The command lines that run the package: one place, so the SCCM script, the manifest and
//! the deployment notes cannot disagree.

use adtwrap_types::{DeployMode, DeploymentKind};

/// `Invoke-AppDeployToolkit.exe -DeploymentType Install`, with `-DeployMode` when the
/// package has one. Auto is left out: the toolkit then chooses by session, as the package's
/// own default does.
pub fn line(kind: DeploymentKind, mode: DeployMode) -> String {
    let mut s = format!(
        "Invoke-AppDeployToolkit.exe -DeploymentType {}",
        kind.psadt()
    );
    if mode != DeployMode::Auto {
        s.push_str(" -DeployMode ");
        s.push_str(mode.psadt());
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deploy_mode_is_added_unless_auto() {
        assert_eq!(
            line(DeploymentKind::Install, DeployMode::Auto),
            "Invoke-AppDeployToolkit.exe -DeploymentType Install"
        );
        assert_eq!(
            line(DeploymentKind::Uninstall, DeployMode::Silent),
            "Invoke-AppDeployToolkit.exe -DeploymentType Uninstall -DeployMode Silent"
        );
        assert_eq!(
            line(DeploymentKind::Repair, DeployMode::NonInteractive),
            "Invoke-AppDeployToolkit.exe -DeploymentType Repair -DeployMode NonInteractive"
        );
        assert_eq!(
            line(DeploymentKind::Install, DeployMode::Interactive),
            "Invoke-AppDeployToolkit.exe -DeploymentType Install -DeployMode Interactive"
        );
    }
}
