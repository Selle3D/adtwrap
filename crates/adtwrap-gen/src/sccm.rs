//! `Release\SCCM\Publish-SCCM.ps1`: creates the package in Configuration Manager.
//!
//! The script is run by someone with the Configuration Manager console installed. It copies
//! `Release\PSADT` to the company's content share, creates the application with a script
//! deployment type that runs the toolkit and uses the package's detection script, and
//! distributes the content. `-WhatIf` shows what it would do.

use adtwrap_types::relpath::folder_part;
use adtwrap_types::{DeploymentKind, Project};

use crate::ps::{BOM, comment, quote};

/// What the script needs besides the project.
pub struct SccmInfo<'a> {
    pub package_name: &'a str,
    pub site_server: Option<&'a str>,
    pub site_code: Option<&'a str>,
    pub content_share: Option<&'a str>,
    pub dp_groups: &'a [String],
    pub detect_script: &'a str,
    pub generator: &'a str,
    /// The console folder under Applications, already checked with [`folder_path`].
    pub folder: Option<&'a str>,
}

/// The console folder `template` names for the package, as `A\B` under Applications:
/// `{vendor}` and `{name}` filled in, `/` read as `\`, empty parts dropped. `None` for an
/// empty template. A part that is `.` or `..`, or holds a character the console refuses
/// in a folder name, is an error.
pub fn folder_path(template: &str, vendor: &str, name: &str) -> Result<Option<String>, String> {
    let filled = template.replace("{vendor}", vendor).replace("{name}", name);
    let mut parts = Vec::new();
    for part in filled.split(['\\', '/']).map(str::trim) {
        if part.is_empty() {
            continue;
        }
        if part == "." || part == ".." {
            return Err(format!("the folder {filled} has a part {part}"));
        }
        if let Some(c) = part
            .chars()
            .find(|c| c.is_control() || matches!(c, '*' | '?' | '"' | '<' | '>' | '|' | ':'))
        {
            return Err(format!(
                "the folder name {part} has a character Configuration Manager refuses: {c:?}"
            ));
        }
        parts.push(part);
    }
    Ok((!parts.is_empty()).then(|| parts.join("\\")))
}

/// Checks every deployment's collection before anything is copied: one the site lacks must
/// be one to make, limited to a collection that is there.
const COLLECTIONS_CHECK: &str = r#"
    if (-not $NoDeployment) {
        foreach ($d in $deployments) {
            $d.Exists = [bool](Get-CMCollection -Name $d.Collection)
            if ($d.Exists) { continue }
            if (-not $d.New) {
                throw "No collection named $($d.Collection) in Configuration Manager. Nothing was copied."
            }
            if (-not (Get-CMCollection -Name $d.New.Limiting)) {
                throw "No collection named $($d.New.Limiting) to limit the new collection $($d.Collection) to. Nothing was copied."
            }
        }
    }"#;

/// Makes each missing collection and then each deployment, after the application is
/// distributed and moved.
const DEPLOY: &str = r#"
    if ($NoDeployment) {
        Write-Output 'The deployments were left out (-NoDeployment): deploy the application in the console.'
    }
    else {
        # The times count from now, as the package's deployments are set in days.
        $now = Get-Date
        foreach ($d in $deployments) {
            # A collection the site did not have when it was checked, made as the package says.
            if (-not $d.Exists -and $PSCmdlet.ShouldProcess($d.Collection, "Create the $($d.New.Kind.ToLower()) collection")) {
                try {
                    Write-Step "Creating the $($d.New.Kind.ToLower()) collection $($d.Collection), limited to $($d.New.Limiting)..."
                    $made = & "New-CM$($d.New.Kind)Collection" -Name $d.Collection -LimitingCollectionName $d.New.Limiting `
                        -RefreshType Periodic -RefreshSchedule (New-CMSchedule -RecurInterval Days -RecurCount 1)
                    Write-Output "Created the collection $($d.Collection)."
                    foreach ($g in $d.New.Groups) {
                        # A WQL string: backslash and quote escaped.
                        $value = $g.Replace('\', '\\').Replace('"', '\"')
                        if ($d.New.Kind -eq 'User') {
                            $wql = "select SMS_R_USER.ResourceID,SMS_R_USER.ResourceType,SMS_R_USER.Name,SMS_R_USER.UniqueUserName,SMS_R_USER.WindowsNTDomain from SMS_R_User where SMS_R_User.SecurityGroupName = `"$value`""
                        }
                        else {
                            $wql = "select SMS_R_SYSTEM.ResourceID,SMS_R_SYSTEM.ResourceType,SMS_R_SYSTEM.Name,SMS_R_SYSTEM.SMSUniqueIdentifier,SMS_R_SYSTEM.ResourceDomainORWorkgroup,SMS_R_SYSTEM.Client from SMS_R_System where SMS_R_System.SystemGroupName = `"$value`""
                        }
                        & "Add-CM$($d.New.Kind)CollectionQueryMembershipRule" -CollectionName $d.Collection -RuleName $g -QueryExpression $wql
                        Write-Output "Added the members of $g to $($d.Collection)."
                    }
                    $parts = @($d.New.Folder -split '[\\/]' | ForEach-Object { $_.Trim() } | Where-Object { $_ })
                    if ($parts.Count) {
                        $path = "$($SiteCode):\$($d.New.Kind)Collection"
                        foreach ($part in $parts) {
                            if (-not (Test-Path -LiteralPath "$path\$part")) {
                                New-Item -Path $path -Name $part -ItemType Directory | Out-Null
                                Write-Output "Made the folder $path\$part."
                            }
                            $path = "$path\$part"
                        }
                        Move-CMObject -FolderPath $path -InputObject $made
                        Write-Output "Moved the collection $($d.Collection) to $path."
                    }
                    Invoke-CMCollectionUpdate -Name $d.Collection
                }
                catch {
                    Write-Warning "The collection $($d.Collection) was not made in full ($($_.Exception.Message)). Check it in the console."
                    if (-not (Get-CMCollection -Name $d.Collection)) { continue }
                }
            }
            if ($PSCmdlet.ShouldProcess($d.Collection, "Deploy the application as $($d.Purpose)")) {
                try {
                    Write-Step "Deploying to $($d.Collection) as $($d.Purpose)..."
                    $deploy = @{
                        Name = $ApplicationName; CollectionName = $d.Collection; DeployAction = 'Install'
                        DeployPurpose = $d.Purpose; UserNotification = $d.Notification
                        AvailableDateTime = $now; TimeBaseOn = 'LocalTime'
                    }
                    if ($d.Purpose -eq 'Required') {
                        $deploy.DeadlineDateTime = $now.AddDays($d.Deadline)
                        $deploy.OverrideServiceWindow = $d.Override
                        $deploy.RebootOutsideServiceWindow = $d.Reboot
                    }
                    New-CMApplicationDeployment @deploy | Out-Null
                    Write-Output "Deployed $ApplicationName to $($d.Collection) as $($d.Purpose)."
                }
                catch {
                    Write-Warning "$ApplicationName was created, but not deployed to $($d.Collection) ($($_.Exception.Message)). Deploy it in the console."
                }
            }
        }
    }"#;

/// A deployment's collection to make, as the script's data: `$null` for none. The folder
/// takes `{vendor}` and `{name}` as the application's does; one it cannot use is left out,
/// as validation says.
fn new_collection(
    new: Option<&adtwrap_types::CmNewCollection>,
    vendor: &str,
    name: &str,
) -> String {
    let Some(n) = new else {
        return "$null".into();
    };
    let folder = n
        .folder
        .as_deref()
        .and_then(|f| folder_path(f, vendor, name).ok().flatten());
    let groups: Vec<String> = n
        .ad_groups
        .iter()
        .map(|g| g.trim())
        .filter(|g| !g.is_empty())
        .map(quote)
        .collect();
    format!(
        "@{{ Kind = '{}'; Folder = {}; Limiting = {}; Groups = @({}) }}",
        n.kind.cmdlet(),
        opt(folder.as_deref()),
        quote(n.limiting()),
        groups.join(", ")
    )
}

fn opt(v: Option<&str>) -> String {
    v.filter(|s| !s.trim().is_empty())
        .map(|s| quote(s.trim()))
        .unwrap_or_else(|| "''".into())
}

/// The return codes of the package that Configuration Manager does not know by itself, as
/// `3011 (soft reboot)`: the cmdlets cannot add them, so they are entered in the console.
fn extra_return_codes(p: &Project) -> Vec<String> {
    // Configuration Manager knows 0 and 1707 as success, 3010 as a soft and 1641 as a hard
    // restart and 1618 as a fast retry; the cmdlets cannot add others, so the script names
    // them for the console.
    use adtwrap_types::ReturnCodeKind as K;
    p.deployment
        .return_codes()
        .into_iter()
        .filter(|(code, kind)| {
            !matches!(
                (code, kind),
                (0 | 1707, K::Success)
                    | (3010, K::SoftReboot)
                    | (1641, K::HardReboot)
                    // The toolkit's own deferral code: the console has always been left to it.
                    | (1618 | 1602, K::Retry)
            )
        })
        .map(|(code, kind)| {
            let what = match kind {
                K::Success => "success",
                K::SoftReboot => "soft reboot",
                K::HardReboot => "hard reboot",
                K::Retry => "fast retry",
                K::Failed => "failure",
            };
            format!("{code} ({what})")
        })
        .collect()
}

pub fn render(p: &Project, info: &SccmInfo<'_>) -> String {
    let a = &p.app;
    let groups = if info.dp_groups.is_empty() {
        "@()".to_string()
    } else {
        format!(
            "@({})",
            info.dp_groups
                .iter()
                .map(|g| quote(g))
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    let description = a.description.as_deref().unwrap_or_default();
    let d = &p.deployment;
    let extra = extra_return_codes(p);
    let return_codes = if extra.is_empty() {
        String::new()
    } else {
        format!(
            "\n    Write-Warning {}",
            quote(&format!(
                "Add these return codes to the deployment type in the console: {}.",
                extra.join(", ")
            ))
        )
    };
    let cm = &p.configmgr;
    // The applications it depends on and supersedes must be in the site before anything
    // is copied; the script names them as data.
    let depends_on = cm
        .dependencies
        .iter()
        .filter(|d| !d.application.trim().is_empty())
        .map(|d| {
            format!(
                "@{{ Name = {}; Auto = ${} }}",
                quote(d.application.trim()),
                d.auto_install
            )
        })
        .collect::<Vec<_>>();
    let supersedes = cm
        .supersedes
        .iter()
        .filter(|s| !s.application.trim().is_empty())
        .map(|s| {
            format!(
                "@{{ Name = {}; Uninstall = ${} }}",
                quote(s.application.trim()),
                s.uninstall
            )
        })
        .collect::<Vec<_>>();
    let deployments = cm
        .deployments
        .iter()
        .filter(|d| !d.collection.trim().is_empty())
        .map(|d| {
            let required = d.purpose == adtwrap_types::CmPurpose::Required;
            format!(
                "@{{ Collection = {}; Purpose = '{}'; Notification = '{}'; Deadline = {}; Override = ${}; Reboot = ${}; New = {} }}",
                quote(d.collection.trim()),
                d.purpose.cmdlet(),
                d.notification.cmdlet(),
                if required { d.deadline_days.unwrap_or(0) } else { 0 },
                required && d.override_service_window,
                required && d.reboot_outside_service_window,
                new_collection(d.create.as_ref(), &p.app.vendor, &p.app.name),
            )
        })
        .collect::<Vec<_>>();
    let lists = format!(
        "$dependsOn = @({})\n$supersedes = @({})\n$deployments = @({})\n",
        depends_on.join(", "),
        supersedes.join(", "),
        deployments.join(", ")
    );
    let others_check = if depends_on.is_empty() && supersedes.is_empty() {
        String::new()
    } else {
        "\n    foreach ($name in @($dependsOn | ForEach-Object { $_.Name }) + @($supersedes | ForEach-Object { $_.Name })) {\n        if (-not (Get-CMApplication -Name $name -Fast)) {\n            throw \"Application $name is not in Configuration Manager. Nothing was copied.\"\n        }\n    }".to_string()
    };
    let collections_check = if deployments.is_empty() {
        String::new()
    } else {
        COLLECTIONS_CHECK.to_string()
    };
    let deploy = if deployments.is_empty() {
        String::new()
    } else {
        DEPLOY.to_string()
    };
    let mut rules = Vec::new();
    if let Some(mb) = cm.min_free_disk_mb {
        rules.push(format!(
            "Get-CMGlobalCondition -Name 'Disk space' | New-CMRequirementRuleFreeDiskSpaceValue -PartitionOption System -RuleOperator GreaterEquals -Value1 {mb}"
        ));
    }
    if let Some(mb) = cm.min_memory_mb {
        rules.push(format!(
            "Get-CMGlobalCondition -Name 'Total physical memory' | New-CMRequirementRuleCommonValue -RuleOperator GreaterEquals -Value1 {mb}"
        ));
    }
    if let Some(n) = cm.min_processors {
        rules.push(format!(
            "Get-CMGlobalCondition -Name 'Number of processors' | New-CMRequirementRuleCommonValue -RuleOperator GreaterEquals -Value1 {n}"
        ));
    }
    let requirements = rules
        .iter()
        .map(|r| format!("        $requirements += {r}\n"))
        .collect::<String>();
    let requirements = if rules.is_empty() {
        String::new()
    } else {
        format!("        $requirements = @()\n{requirements}")
    };
    let add_requirements = if rules.is_empty() {
        ""
    } else {
        " -AddRequirement $requirements"
    };
    let relations = if depends_on.is_empty() && supersedes.is_empty() {
        String::new()
    } else {
        let mut s = String::from("\n        $dtName = \"$ApplicationName (PSADT)\"");
        if !depends_on.is_empty() {
            s.push_str(
                "\n        $group = Get-CMDeploymentType -ApplicationName $ApplicationName -DeploymentTypeName $dtName |\n            New-CMDeploymentTypeDependencyGroup -GroupName 'Dependencies'\n        foreach ($d in $dependsOn) {\n            $group | Add-CMDeploymentTypeDependency -DeploymentTypeDependency (Get-CMDeploymentType -ApplicationName $d.Name) `\n                -IsAutoInstall $d.Auto | Out-Null\n        }",
            );
        }
        if !supersedes.is_empty() {
            s.push_str(
                "\n        $dt = Get-CMDeploymentType -ApplicationName $ApplicationName -DeploymentTypeName $dtName\n        foreach ($s in $supersedes) {\n            foreach ($old in Get-CMDeploymentType -ApplicationName $s.Name) {\n                Add-CMDeploymentTypeSupersedence -SupersedingDeploymentType $dt -SupersededDeploymentType $old `\n                    -IsUninstall $s.Uninstall | Out-Null\n            }\n        }",
            );
        }
        s
    };
    let user_interaction = if cm.user_interaction {
        " -RequireUserInteraction"
    } else {
        ""
    };
    let mut content_options = String::new();
    if let Some(mode) = cm
        .slow_network
        .filter(|m| *m != adtwrap_types::CmSlowNetwork::DoNothing)
    {
        content_options.push_str(&format!(" -SlowNetworkDeploymentMode {}", mode.cmdlet()));
    }
    if cm.content_fallback {
        content_options.push_str(" -ContentFallback");
    }
    if cm.branch_cache {
        content_options.push_str(" -EnableBranchCache");
    }
    let script = format!(
        r#"<#
.SYNOPSIS
    Creates {name} {version_plain} in Configuration Manager.
.DESCRIPTION
    Generated by {generator}. Copies Release\PSADT to the content share, creates the
    application and a script deployment type that runs PSAppDeployToolkit, and distributes
    the content. Needs the Configuration Manager console on this machine. Use -WhatIf first.
#>
[CmdletBinding(SupportsShouldProcess)]
param(
    [string]$SiteServer = {site_server},
    [string]$SiteCode = {site_code},
    [string]$ContentShare = {content_share},
    [string[]]$DistributionPointGroup = {groups},
    [string]$ApplicationName = {package_name},
    # The package's Release folder. adtwrap runs a fresh copy of this script from a private
    # folder and passes it; run by hand, it is the folder this script sits in.
    [string]$Release = (Split-Path -Parent $PSScriptRoot),
    # The toolkit folder to copy and the detection script to use. adtwrap passes copies it
    # checked against the build, in a folder only the packager can write.
    [string]$Content = (Join-Path $Release 'PSADT'),
    [string]$Detection = (Join-Path $Release ('Detection\' + {detect_script})),
    # The application's icon in Software Center, from the Project folder beside Release.
    [string]$Icon = {icon},
    # The console folder under Software Library > Applications to move the new application
    # to, such as 'Vendors\Contoso'; missing folders are made. Empty leaves it in the root.
    [string]$Folder = {folder},
    # The distribution point groups as one value, names separated by ';', for a caller that
    # cannot pass a list (powershell.exe -File). Given, it replaces -DistributionPointGroup;
    # empty distributes to none.
    [string]$DistributionPointGroupList,
    # Makes the application without the package's deployments to collections.
    [switch]$NoDeployment
)

$ErrorActionPreference = 'Stop'
# A line as each step starts, so whoever runs it sees where it is while it works.
function Write-Step([string]$Text) {{ Write-Output "[$(Get-Date -Format 'yyyy-MM-dd HH:mm:ss')] $Text" }}
if (-not $SiteCode -or -not $ContentShare) {{
    throw 'Set the site code and the content share (company settings in adtwrap, or -SiteCode and -ContentShare).'
}}
if ($PSBoundParameters.ContainsKey('DistributionPointGroupList')) {{
    $DistributionPointGroup = @($DistributionPointGroupList -split ';' | ForEach-Object {{ $_.Trim() }} | Where-Object {{ $_ }})
}}
$source = $Content
$detection = $Detection
{lists}# A folder per application: another revision, architecture or language of the same version
# is another application, and mirroring into its folder would change what it distributes.
if (-not $ApplicationName.Trim('. ') -or $ApplicationName -match '[\\/:*?"<>|]' -or $ApplicationName -match '[. ]$') {{
    throw "$ApplicationName cannot be the name of a folder, and the content gets one of that name."
}}
$content = Join-Path $ContentShare ({vendor_folder} + '\' + {app_folder} + '\' + $ApplicationName)

if (-not $env:SMS_ADMIN_UI_PATH) {{ throw 'The Configuration Manager console is not installed on this machine.' }}
Write-Step "Connecting to site $SiteCode on $SiteServer..."
# Loading the module changes nothing in the site, but under -WhatIf its own aliases would
# each print a What if line; it is loaded with the dry run set aside.
$dryRun = $WhatIfPreference
$WhatIfPreference = $false
try {{
    Import-Module (Join-Path (Split-Path -Parent $env:SMS_ADMIN_UI_PATH) 'ConfigurationManager.psd1')
}}
finally {{
    $WhatIfPreference = $dryRun
}}
if (-not (Get-PSDrive -Name $SiteCode -PSProvider CMSite -ErrorAction SilentlyContinue)) {{
    # Only a connection to the site, so it is made under -WhatIf too: without it the check
    # below has no drive to look in and a dry run can never get past it.
    New-PSDrive -Name $SiteCode -PSProvider CMSite -Root $SiteServer -WhatIf:$false -Confirm:$false | Out-Null
}}
# Before anything is copied: mirroring over the content of an application already in
# production would change what its distribution points send next.
Write-Step "Checking that no application named $ApplicationName exists..."
Push-Location "$($SiteCode):"
try {{
    if (Get-CMApplication -Name $ApplicationName -Fast) {{
        throw "An application named $ApplicationName already exists. Nothing was copied."
    }}{others_check}{collections_check}
}}
finally {{
    Pop-Location
}}

if ($PSCmdlet.ShouldProcess($content, 'Copy the package content')) {{
    $files = @(Get-ChildItem -LiteralPath $source -Recurse -File)
    $mb = [math]::Round((($files | Measure-Object Length -Sum).Sum) / 1MB, 1)
    Write-Step "Copying $($files.Count) files ($mb MB) to $content..."
    New-Item -ItemType Directory -Path $content -Force | Out-Null
    & robocopy.exe $source $content /MIR /R:2 /W:5 /NP /NFL /NDL | Out-Null
    if ($LASTEXITCODE -ge 8) {{ throw "robocopy failed with exit code $LASTEXITCODE" }}
    Write-Step 'Content copied.'
}}

Push-Location "$($SiteCode):"
try {{
    if ($PSCmdlet.ShouldProcess($ApplicationName, 'Create the application')) {{
        Write-Step "Creating the application $ApplicationName..."
{requirements}        $iconArg = @{{}}
        if ($Icon -and (Test-Path -LiteralPath $Icon -PathType Leaf)) {{ $iconArg.IconLocationFile = $Icon }}
        New-CMApplication -Name $ApplicationName -Publisher {vendor} -SoftwareVersion {version} `
            -Description {description} -LocalizedApplicationName {display} @iconArg | Out-Null
        Write-Step 'Adding the PSADT deployment type with the detection script...'
        Add-CMScriptDeploymentType -ApplicationName $ApplicationName -DeploymentTypeName "$ApplicationName (PSADT)" `
            -ContentLocation $content `
            -InstallCommand {install} `
            -UninstallCommand {uninstall} `
            -RepairCommand {repair} `
            -ScriptLanguage PowerShell -ScriptText (Get-Content -LiteralPath $detection -Raw) `
            -InstallationBehaviorType {behaviour} `
            -UserInteractionMode {visibility}{user_interaction} -RebootBehavior {restart}{content_options} `
            -MaximumRuntimeMins {max_run} -EstimatedRuntimeMins {estimated_run}{add_requirements} | Out-Null{relations}
    }}
    if (-not $DistributionPointGroup) {{
        Write-Warning 'No distribution point group: the content is not distributed. Distribute it in the console.'
    }}
    foreach ($group in $DistributionPointGroup) {{
        if ($PSCmdlet.ShouldProcess($group, 'Distribute the content')) {{
            Write-Step "Distributing the content to $group..."
            Start-CMContentDistribution -ApplicationName $ApplicationName -DistributionPointGroupName $group
        }}
    }}
    # A new application always lands in the Applications root; it is moved from there.
    $parts = @($Folder -split '[\\/]' | ForEach-Object {{ $_.Trim() }} | Where-Object {{ $_ }})
    if ($parts.Count -and $PSCmdlet.ShouldProcess("Application\$($parts -join '\')", 'Move the application to the folder')) {{
        try {{
            if ($parts | Where-Object {{ $_ -in '.', '..' }}) {{ throw "the folder $Folder has a part . or .." }}
            Write-Step "Moving the application to Applications\$($parts -join '\')..."
            $path = "$($SiteCode):\Application"
            foreach ($part in $parts) {{
                if (-not (Test-Path -LiteralPath "$path\$part")) {{
                    New-Item -Path $path -Name $part -ItemType Directory | Out-Null
                    Write-Output "Made the folder $path\$part."
                }}
                $path = "$path\$part"
            }}
            Move-CMObject -FolderPath $path -InputObject (Get-CMApplication -Name $ApplicationName -Fast)
            Write-Output "Moved $ApplicationName to $path."
        }}
        catch {{
            Write-Warning "$ApplicationName was created, but stays in the Applications root: it could not be moved to $Folder ($($_.Exception.Message)). Move it in the console."
        }}
    }}{deploy}
    if ($WhatIfPreference) {{
        Write-Output "Dry run: nothing was created in site $SiteCode."
    }} else {{
        Write-Output "Created $ApplicationName in site $SiteCode."
    }}{return_codes}
}}
finally {{
    Pop-Location
}}
"#,
        name = comment(&a.name),
        version_plain = comment(&a.version),
        generator = comment(info.generator),
        site_server = opt(info.site_server),
        site_code = opt(info.site_code),
        content_share = opt(info.content_share),
        folder = opt(info.folder),
        groups = groups,
        package_name = quote(info.package_name),
        detect_script = quote(info.detect_script),
        vendor = quote(&a.vendor),
        vendor_folder = quote(&folder_part(&a.vendor)),
        app_folder = quote(&folder_part(&a.name)),
        version = quote(&a.version),
        description = quote(description),
        icon = match a.icon.as_deref() {
            Some(rel) => format!(
                "(Join-Path (Split-Path -Parent $Release) {})",
                quote(&format!("Project\\{}", rel.replace('/', "\\")))
            ),
            None => "''".to_string(),
        },
        install = quote(&crate::commands::line(
            DeploymentKind::Install,
            d.deploy_mode
        )),
        uninstall = quote(&crate::commands::line(
            DeploymentKind::Uninstall,
            d.deploy_mode
        )),
        repair = quote(&crate::commands::line(
            DeploymentKind::Repair,
            d.deploy_mode
        )),
        return_codes = return_codes,
        lists = lists,
        others_check = others_check,
        collections_check = collections_check,
        deploy = deploy,
        requirements = requirements,
        add_requirements = add_requirements,
        relations = relations,
        user_interaction = user_interaction,
        content_options = content_options,
        visibility = cm.visibility.unwrap_or_default().cmdlet(),
        restart = cm.restart.unwrap_or_default().cmdlet(),
        max_run = cm.max_run_minutes.unwrap_or(60),
        estimated_run = cm.estimated_run_minutes.unwrap_or(15),
        display = quote(&format!("{} {}", a.name, a.version)),
        // A per-user package installs in the signed-in user's context, so only then.
        behaviour = if p.deployment.install_as.is_system() {
            "InstallForSystem -LogonRequirementType WhetherOrNotUserLoggedOn"
        } else {
            "InstallForUser -LogonRequirementType OnlyWhenUserLoggedOn"
        },
    );
    format!("{BOM}{}", script.replace('\n', "\r\n"))
}

/// What Publish-SCCM.ps1 gives the application in Configuration Manager, field by field as
/// the console names them, in the order of its pages: the same facts as the script, for
/// reading before a publish or entering by hand. `p` has its shared delivery resolved, as
/// for [`render`].
pub fn values(p: &Project, info: &SccmInfo<'_>) -> Vec<crate::docs::IntuneValue> {
    let a = &p.app;
    let d = &p.deployment;
    let cm = &p.configmgr;
    let mut out = Vec::new();
    let mut add = |page: &str, label: &str, value: String| {
        out.push(crate::docs::IntuneValue {
            page: page.into(),
            label: label.into(),
            value,
        })
    };
    let app = "Application";
    add(app, "Name", info.package_name.to_string());
    add(
        app,
        "Localized application name",
        format!("{} {}", a.name, a.version),
    );
    add(app, "Publisher", a.vendor.clone());
    add(app, "Software version", a.version.clone());
    if let Some(text) = a.description.as_deref().filter(|t| !t.trim().is_empty()) {
        add(app, "Description", text.to_string());
    }
    if let Some(icon) = &a.icon {
        add(app, "Icon", format!("Project\\{}", icon.replace('/', "\\")));
    }
    let dt = "Deployment type";
    add(dt, "Name", format!("{} (PSADT)", info.package_name));
    add(dt, "Technology", "Script Installer".into());
    add(
        dt,
        "Content location",
        format!(
            "{}\\{}\\{}\\{}",
            info.content_share
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("(the company's content share)"),
            folder_part(&a.vendor),
            folder_part(&a.name),
            info.package_name
        ),
    );
    for (label, kind) in [
        ("Installation program", DeploymentKind::Install),
        ("Uninstall program", DeploymentKind::Uninstall),
        ("Repair program", DeploymentKind::Repair),
    ] {
        add(dt, label, crate::commands::line(kind, d.deploy_mode));
    }
    add(
        dt,
        "Detection method",
        format!(
            "PowerShell script: Release\\Detection\\{}",
            info.detect_script
        ),
    );
    let ux = "User experience";
    let system = d.install_as.is_system();
    add(
        ux,
        "Installation behavior",
        if system {
            "Install for system"
        } else {
            "Install for user"
        }
        .into(),
    );
    add(
        ux,
        "Logon requirement",
        if system {
            "Whether or not a user is logged on"
        } else {
            "Only when a user is logged on"
        }
        .into(),
    );
    add(
        ux,
        "Installation program visibility",
        cm.visibility.unwrap_or_default().cmdlet().into(),
    );
    add(
        ux,
        "Allow users to view and interact",
        if cm.user_interaction { "Yes" } else { "No" }.into(),
    );
    add(
        ux,
        "Maximum allowed run time (minutes)",
        cm.max_run_minutes.unwrap_or(60).to_string(),
    );
    add(
        ux,
        "Estimated installation time (minutes)",
        cm.estimated_run_minutes.unwrap_or(15).to_string(),
    );
    add(
        ux,
        "Restart behavior",
        match cm.restart.unwrap_or_default() {
            adtwrap_types::CmRestart::BasedOnExitCode => "Determine behavior based on return codes",
            adtwrap_types::CmRestart::NoAction => "No specific action",
            adtwrap_types::CmRestart::ProgramReboot => {
                "The software install program might force a device restart"
            }
            adtwrap_types::CmRestart::ForceReboot => {
                "Configuration Manager client will force a mandatory device restart"
            }
        }
        .into(),
    );
    let content = "Content";
    if cm.slow_network == Some(adtwrap_types::CmSlowNetwork::Download) {
        add(
            content,
            "Slow network",
            "Download content from the distribution point and run locally".into(),
        );
    }
    if cm.content_fallback {
        add(content, "Fallback source location", "Allowed".into());
    }
    if cm.branch_cache {
        add(
            content,
            "Share content on the same subnet",
            "Allowed".into(),
        );
    }
    let req = "Requirements";
    if let Some(v) = cm.min_free_disk_mb {
        add(req, "Disk space (system drive)", format!("At least {v} MB"));
    }
    if let Some(v) = cm.min_memory_mb {
        add(req, "Total physical memory", format!("At least {v} MB"));
    }
    if let Some(v) = cm.min_processors {
        add(req, "Number of processors", format!("At least {v}"));
    }
    let extra = extra_return_codes(p);
    if !extra.is_empty() {
        add("Return codes", "To add in the console", extra.join("\n"));
    }
    for dep in cm
        .dependencies
        .iter()
        .filter(|x| !x.application.trim().is_empty())
    {
        add(
            "Dependencies",
            "Application",
            format!(
                "{}; install automatically: {}",
                dep.application.trim(),
                if dep.auto_install { "Yes" } else { "No" }
            ),
        );
    }
    for sup in cm
        .supersedes
        .iter()
        .filter(|x| !x.application.trim().is_empty())
    {
        add(
            "Supersedence",
            "Supersedes",
            format!(
                "Every deployment type of {}; uninstall it first: {}",
                sup.application.trim(),
                if sup.uninstall { "Yes" } else { "No" }
            ),
        );
    }
    for dep in cm
        .deployments
        .iter()
        .filter(|x| !x.collection.trim().is_empty())
    {
        let value = match dep.purpose {
            adtwrap_types::CmPurpose::Available => {
                format!("Available to {}", dep.collection.trim())
            }
            adtwrap_types::CmPurpose::Required => format!(
                "Required to {}, deadline {}",
                dep.collection.trim(),
                match dep.deadline_days.unwrap_or(0) {
                    0 => "as soon as possible".to_string(),
                    1 => "1 day after the publish".to_string(),
                    n => format!("{n} days after the publish"),
                }
            ),
        };
        add("Deployments", "Deployment", value);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info<'a>(groups: &'a [String]) -> SccmInfo<'a> {
        SccmInfo {
            package_name: "V_A_1_x64_EN_01",
            site_server: Some("cm"),
            site_code: Some("CON"),
            content_share: Some(r"\\cm\src"),
            dp_groups: groups,
            detect_script: "Detect-A.ps1",
            generator: "adtwrap test",
            folder: None,
        }
    }

    #[test]
    fn deployments_are_checked_first_and_made_last() {
        use adtwrap_types::{CmDeployment, CmPurpose};
        let mut p = Project::new(App::new("V", "A", "1"));
        let none = render(&p, &info(&[]));
        assert!(none.contains("$deployments = @()"));
        assert!(
            !none.contains("Get-CMCollection") && !none.contains("New-CMApplicationDeployment")
        );
        p.configmgr.deployments = vec![
            CmDeployment {
                collection: "Pilot's devices".into(),
                ..Default::default()
            },
            CmDeployment {
                collection: "All Workstations".into(),
                purpose: CmPurpose::Required,
                deadline_days: Some(3),
                override_service_window: true,
                ..Default::default()
            },
            CmDeployment::default(),
        ];
        let s = render(&p, &info(&[]));
        assert!(s.contains("$deployments = @(@{ Collection = 'Pilot''s devices'; Purpose = 'Available'; Notification = 'DisplayAll'; Deadline = 0; Override = $false; Reboot = $false; New = $null }, @{ Collection = 'All Workstations'; Purpose = 'Required'; Notification = 'DisplayAll'; Deadline = 3; Override = $true; Reboot = $false; New = $null })"));
        // Every collection is looked for before anything is copied.
        let check = s.find("Get-CMCollection -Name $d.Collection").unwrap();
        assert!(check < s.find("Copy the package content").unwrap());
        // Made after the distribution and the move, a deadline only when required.
        let deploy = s.find("New-CMApplicationDeployment @deploy").unwrap();
        assert!(s.find("Start-CMContentDistribution").unwrap() < deploy);
        assert!(s.find("Move-CMObject -FolderPath").unwrap() < deploy);
        assert!(s.contains("if ($d.Purpose -eq 'Required') {\r\n                        $deploy.DeadlineDateTime = $now.AddDays($d.Deadline)"));
        assert!(s.contains("[switch]$NoDeployment"));
        assert!(s.contains("if (-not $NoDeployment) {"));
        assert!(s.contains(
            "if ($NoDeployment) {\r\n        Write-Output 'The deployments were left out"
        ));
        assert!(!s.contains("{{") && !s.contains("}}"));
    }

    #[test]
    fn a_missing_collection_is_made_with_its_groups_and_folder() {
        use adtwrap_types::{CmCollectionKind, CmDeployment, CmNewCollection};
        let mut p = Project::new(App::new("Contoso", "Tool", "1"));
        p.configmgr.deployments = vec![
            CmDeployment {
                collection: "Tool users".into(),
                create: Some(CmNewCollection {
                    kind: CmCollectionKind::User,
                    folder: Some("Apps/{vendor}".into()),
                    limiting: None,
                    ad_groups: vec!["CORP\\App-Tool".into(), " ".into()],
                }),
                ..Default::default()
            },
            CmDeployment {
                collection: "Tool devices".into(),
                create: Some(CmNewCollection {
                    folder: Some("..".into()),
                    limiting: Some("Workstations".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
        ];
        let s = render(&p, &info(&[]));
        assert!(s.contains("New = @{ Kind = 'User'; Folder = 'Apps\\Contoso'; Limiting = 'All Users'; Groups = @('CORP\\App-Tool') }"));
        assert!(s.contains(
            "New = @{ Kind = 'Device'; Folder = ''; Limiting = 'Workstations'; Groups = @() }"
        ));
        // Missing and not to be made stops it; the limiting collection must be there.
        let check = s.find("if (-not $d.New) {").unwrap();
        assert!(s.find("No collection named $($d.New.Limiting)").unwrap() > check);
        assert!(check < s.find("Copy the package content").unwrap());
        // Made, given members and moved before its deployment.
        let made = s.find("& \"New-CM$($d.New.Kind)Collection\"").unwrap();
        let rule = s
            .find("& \"Add-CM$($d.New.Kind)CollectionQueryMembershipRule\"")
            .unwrap();
        let moved = s
            .find("Move-CMObject -FolderPath $path -InputObject $made")
            .unwrap();
        let deployed = s.find("New-CMApplicationDeployment @deploy").unwrap();
        assert!(made < rule && rule < moved && moved < deployed);
        assert!(s.contains("SMS_R_User.SecurityGroupName = `\"$value`\""));
        assert!(s.contains("SMS_R_System.SystemGroupName = `\"$value`\""));
        assert!(s.contains("$path = \"$($SiteCode):\\$($d.New.Kind)Collection\""));
    }

    #[test]
    fn content_options_go_to_the_deployment_type_only_when_set() {
        let mut p = Project::new(App::new("V", "A", "1"));
        let s = render(&p, &info(&[]));
        assert!(!s.contains("-SlowNetworkDeploymentMode"));
        assert!(!s.contains("-ContentFallback") && !s.contains("-EnableBranchCache"));
        p.configmgr.slow_network = Some(adtwrap_types::CmSlowNetwork::Download);
        p.configmgr.content_fallback = true;
        p.configmgr.branch_cache = true;
        let s = render(&p, &info(&[]));
        assert!(s.contains(
            "-RebootBehavior BasedOnExitCode -SlowNetworkDeploymentMode Download -ContentFallback -EnableBranchCache `"
        ));
    }

    #[test]
    fn a_group_list_replaces_the_groups_and_none_is_said() {
        let groups = vec!["Corp DPs".to_string()];
        let s = render(&Project::new(App::new("V", "A", "1")), &info(&groups));
        assert!(s.contains("[string]$DistributionPointGroupList,"));
        assert!(s.contains("if ($PSBoundParameters.ContainsKey('DistributionPointGroupList')) {"));
        assert!(s.contains("$DistributionPointGroupList -split ';'"));
        let warn = s.find("No distribution point group").unwrap();
        assert!(warn < s.find("Start-CMContentDistribution").unwrap());
    }
    use adtwrap_types::{App, DeployMode};

    #[test]
    fn script_names_the_package_and_parses() {
        let p = Project::new(App::new("Igor Pavlov", "7-Zip", "24.09"));
        let groups = vec!["All DPs".to_string(), "Branch's DPs".to_string()];
        let s = render(
            &p,
            &SccmInfo {
                package_name: "Igor_Pavlov_7-Zip_24.09_x64_EN_01",
                site_server: Some("cm01.contoso.local"),
                site_code: Some("CON"),
                content_share: Some(r"\\cm01\Sources\Applications"),
                dp_groups: &groups,
                detect_script: "Detect-7-Zip.ps1",
                generator: "adtwrap test",
                folder: None,
            },
        );
        assert!(s.contains("[string]$SiteCode = 'CON'"));
        assert!(s.contains("@('All DPs', 'Branch''s DPs')"));
        assert!(s.contains("-Publisher 'Igor Pavlov'"));
        assert!(s.contains(
            r"[string]$Detection = (Join-Path $Release ('Detection\' + 'Detect-7-Zip.ps1'))"
        ));
        assert!(s.contains("$source = $Content\r\n$detection = $Detection\r\n"));
        // Rev 02 must not mirror over rev 01's content: the folder is the application's.
        assert!(s.contains(
            r"$content = Join-Path $ContentShare ('Igor Pavlov' + '\' + '7-Zip' + '\' + $ApplicationName)"
        ));
        // An application that exists already is refused before its content is touched.
        assert!(s.find("Get-CMApplication").unwrap() < s.find("robocopy.exe").unwrap());
        // A -WhatIf run still connects, or the check above fails on a missing drive.
        assert!(s.contains("-Root $SiteServer -WhatIf:$false -Confirm:$false"));
        assert!(s.contains("Dry run: nothing was created"));
        // No icon in the project: Software Center keeps its default one.
        assert!(s.contains("[string]$Icon = ''"));
        let mut with_icon = p.clone();
        with_icon.app.icon = Some("Assets/AppIcon.png".into());
        let s2 = render_for(&with_icon);
        assert!(s2.contains(
            r"[string]$Icon = (Join-Path (Split-Path -Parent $Release) 'Project\Assets\AppIcon.png')"
        ));
        assert!(s2.contains("@iconArg | Out-Null"));
        assert!(s.starts_with('\u{feff}'));
        if cfg!(windows) {
            let dir = tempfile::tempdir().unwrap();
            let f = dir.path().join("Publish-SCCM.ps1");
            std::fs::write(&f, &s).unwrap();
            let check = format!(
                "$e=$null; [void][System.Management.Automation.Language.Parser]::ParseFile('{}', [ref]$null, [ref]$e); $e.Count",
                f.display()
            );
            let out = std::process::Command::new("powershell.exe")
                .args(["-NoProfile", "-NonInteractive", "-Command", &check])
                .output()
                .unwrap();
            assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "0");
        }
    }

    fn render_for(p: &Project) -> String {
        render(
            p,
            &SccmInfo {
                package_name: "P",
                site_server: None,
                site_code: Some("CON"),
                content_share: Some(r"\\cm01\Sources"),
                dp_groups: &[],
                detect_script: "Detect-P.ps1",
                generator: "adtwrap test",
                folder: None,
            },
        )
    }

    #[test]
    fn commands_follow_deploy_mode_and_install_as() {
        let mut p = Project::new(App::new("V", "A", "1.0"));
        let s = render_for(&p);
        assert!(s.contains("'Invoke-AppDeployToolkit.exe -DeploymentType Install' `"));
        assert!(!s.contains("-DeployMode"));
        assert!(s.contains("-InstallationBehaviorType InstallForSystem"));
        assert!(
            !s.contains("Write-Warning 'Add these return codes"),
            "default return codes need no note"
        );

        p.deployment.deploy_mode = DeployMode::Silent;
        p.deployment.install_as = adtwrap_types::InstallAs::User;
        p.deployment.success_exit_codes = vec![0, 5];
        p.deployment.reboot_exit_codes = vec![3010, 42];
        let s = render_for(&p);
        for k in ["Install", "Uninstall", "Repair"] {
            assert!(
                s.contains(&format!(
                    "'Invoke-AppDeployToolkit.exe -DeploymentType {k} -DeployMode Silent'"
                )),
                "{s}"
            );
        }
        assert!(s.contains("-InstallationBehaviorType InstallForUser"));
        assert!(s.contains(
            "Write-Warning 'Add these return codes to the deployment type in the console: 5 (success), 42 (soft reboot).'"
        ));
        p.deployment.reboot_exit_codes.push(194);
        p.deployment.hard_reboot_exit_codes.push(194);
        p.deployment.failure_exit_codes = vec![1];
        let s = render_for(&p);
        assert!(
            s.contains("42 (soft reboot), 194 (hard reboot), 1 (failure)."),
            "{s}"
        );
        p.deployment.deploy_mode = DeployMode::NonInteractive;
        assert!(render_for(&p).contains("-DeploymentType Install -DeployMode NonInteractive'"));
        if let Some(parsed) = crate::ps::parsed::parse(&render_for(&p)) {
            assert_eq!(parsed.errors, Vec::<String>::new());
        }
    }

    #[test]
    fn hostile_values_stay_data() {
        let evil = "X’;iex('calc');’ #>\r\niex('calc')\n<#";
        let mut p = Project::new(App::new(evil, evil, evil));
        p.app.description = Some("McDonald‘s ‚x‛".into());
        let groups = vec!["X‛;iex('calc');‛".to_string()];
        let s = render(
            &p,
            &SccmInfo {
                package_name: "X‘;iex('calc');‘",
                site_server: Some("cm01’;iex('calc');’"),
                site_code: Some("CON"),
                content_share: Some(r"\\cm01\Sources"),
                dp_groups: &groups,
                detect_script: "Detect-X‚;iex('calc');‚.ps1",
                generator: "adtwrap #> test",
                folder: Some(r"Vendors\F‛;iex('calc');‛"),
            },
        );
        let synopsis = s.lines().nth(2).unwrap();
        assert!(
            synopsis.starts_with("    Creates X’;iex('calc');’"),
            "{synopsis}"
        );
        assert!(!synopsis.contains("#>") && !synopsis.contains("<#"));
        // The help block ends where the template ends it.
        assert_eq!(s.lines().find(|l| l.contains("#>")), Some("#>"));
        let Some(parsed) = crate::ps::parsed::parse(&s) else {
            return;
        };
        assert_eq!(parsed.errors, Vec::<String>::new());
        assert!(
            !parsed
                .commands
                .iter()
                .any(|c| c.eq_ignore_ascii_case("iex")),
            "{:?}",
            parsed.commands
        );
        for v in [
            evil,
            "McDonald‘s ‚x‛",
            "X‛;iex('calc');‛",
            "X‘;iex('calc');‘",
            "cm01’;iex('calc');’",
            "Detect-X‚;iex('calc');‚.ps1",
            r"Vendors\F‛;iex('calc');‛",
        ] {
            // The script's line endings become CRLF, inside strings too; that only
            // changes the line breaks.
            let found = parsed
                .strings
                .iter()
                .any(|s| s.replace('\r', "") == v.replace('\r', ""));
            assert!(found, "{v}: {:?}", parsed.strings);
        }
    }

    #[test]
    fn the_folder_is_filled_in_and_checked() {
        let f = |t| folder_path(t, "Igor Pavlov", "7-Zip");
        assert_eq!(f(""), Ok(None));
        assert_eq!(f(r" \ / "), Ok(None));
        assert_eq!(
            f(r"Vendors\{vendor}"),
            Ok(Some(r"Vendors\Igor Pavlov".into()))
        );
        assert_eq!(
            f(r"/Apps//{vendor}/{name}\ "),
            Ok(Some(r"Apps\Igor Pavlov\7-Zip".into()))
        );
        assert!(f(r"Apps\..\Other").is_err());
        assert!(f(r"Apps\.").is_err());
        assert!(f("Apps\\A:B").is_err());
        assert!(f("Apps\\A\nB").is_err());
        assert!(folder_path("{vendor}", "Bad|Vendor", "x").is_err());
    }

    #[test]
    fn the_application_is_moved_to_its_folder_after_it_is_made() {
        let p = Project::new(App::new("V", "A", "1.0"));
        let none = render_for(&p);
        assert!(none.contains("[string]$Folder = ''"));
        let s = render(
            &p,
            &SccmInfo {
                package_name: "V_A_1.0",
                site_server: Some("cm01"),
                site_code: Some("CON"),
                content_share: Some(r"\\cm01\Sources"),
                dp_groups: &[],
                detect_script: "Detect-A.ps1",
                generator: "adtwrap test",
                folder: Some(r"Vendors\V"),
            },
        );
        assert!(s.contains(r"[string]$Folder = 'Vendors\V'"));
        // Made and distributed first; only then moved, and a failed move is a warning.
        let made = s.find("New-CMApplication -Name").unwrap();
        let moved = s.find("Move-CMObject -FolderPath").unwrap();
        assert!(made < moved && s.find("Start-CMContentDistribution").unwrap() < moved);
        assert!(s.contains("'Move the application to the folder'"));
        // Each step says when it starts, in order, for the log in the window.
        let steps = [
            "Write-Step \"Connecting to site",
            "Write-Step \"Checking that no application",
            "Write-Step \"Copying $($files.Count) files",
            "Write-Step \"Creating the application",
            "Write-Step 'Adding the PSADT deployment type",
            "Write-Step \"Distributing the content",
            "Write-Step \"Moving the application",
        ];
        // The module is loaded with -WhatIf set aside, and the dry run put back after.
        let load = s.find("Import-Module").unwrap();
        assert!(s[..load].contains("$WhatIfPreference = $false"));
        assert!(s[load..].contains("$WhatIfPreference = $dryRun"));
        let at: Vec<usize> = steps.iter().map(|t| s.find(t).expect(t)).collect();
        assert!(at.windows(2).all(|w| w[0] < w[1]), "{at:?}");
        assert!(s.contains("stays in the Applications root"));
    }

    #[test]
    fn delivery_settings_reach_the_deployment_type() {
        use adtwrap_types::{CmDependency, CmRestart, CmSupersedence, CmVisibility};
        let mut p = Project::new(App::new("V", "A", "1.0"));
        let s = render_for(&p);
        assert!(s.contains(
            "-UserInteractionMode Hidden -RebootBehavior BasedOnExitCode `\r\n            -MaximumRuntimeMins 60 -EstimatedRuntimeMins 15 | Out-Null\r\n"
        ), "{s}");
        assert!(!s.contains("$requirements") && !s.contains("Add-CMDeploymentType"));

        let cm = &mut p.configmgr;
        cm.max_run_minutes = Some(120);
        cm.estimated_run_minutes = Some(30);
        cm.visibility = Some(CmVisibility::Normal);
        cm.user_interaction = true;
        cm.restart = Some(CmRestart::ForceReboot);
        cm.min_free_disk_mb = Some(2048);
        cm.min_memory_mb = Some(4096);
        cm.min_processors = Some(2);
        cm.dependencies = vec![
            CmDependency {
                application: "Microsoft VC Redist 2022".into(),
                auto_install: true,
            },
            CmDependency {
                application: "O'Brien Tools".into(),
                auto_install: false,
            },
        ];
        cm.supersedes = vec![CmSupersedence {
            application: "V A 0.9".into(),
            uninstall: true,
        }];
        let s = render_for(&p);
        assert!(s.contains(
            "-UserInteractionMode Normal -RequireUserInteraction -RebootBehavior ForceReboot `\r\n            -MaximumRuntimeMins 120 -EstimatedRuntimeMins 30 -AddRequirement $requirements | Out-Null"
        ), "{s}");
        assert!(s.contains("New-CMRequirementRuleFreeDiskSpaceValue -PartitionOption System -RuleOperator GreaterEquals -Value1 2048"));
        assert!(s.contains("-Name 'Total physical memory' | New-CMRequirementRuleCommonValue -RuleOperator GreaterEquals -Value1 4096"));
        assert!(s.contains("-Name 'Number of processors' | New-CMRequirementRuleCommonValue -RuleOperator GreaterEquals -Value1 2"));
        assert!(s.contains(
            "$dependsOn = @(@{ Name = 'Microsoft VC Redist 2022'; Auto = $true }, @{ Name = 'O''Brien Tools'; Auto = $false })"
        ));
        assert!(s.contains("$supersedes = @(@{ Name = 'V A 0.9'; Uninstall = $true })"));
        // The applications are looked up before anything is copied.
        assert!(
            s.find("is not in Configuration Manager").unwrap() < s.find("robocopy.exe").unwrap()
        );
        assert!(
            s.contains("Add-CMDeploymentTypeDependency")
                && s.contains("Add-CMDeploymentTypeSupersedence")
        );
        if let Some(parsed) = crate::ps::parsed::parse(&s) {
            assert_eq!(parsed.errors, Vec::<String>::new());
        }
    }

    #[test]
    fn values_follow_the_script() {
        let mut p = Project::new(App::new("Contoso", "Widget", "1.2.3"));
        p.configmgr.min_memory_mb = Some(4096);
        let groups = Vec::new();
        let v = values(&p, &info(&groups));
        let get = |page: &str, label: &str| {
            v.iter()
                .find(|x| x.page == page && x.label == label)
                .map(|x| x.value.clone())
        };
        let script = render(&p, &info(&groups));
        assert_eq!(get("Application", "Publisher").as_deref(), Some("Contoso"));
        let install = get("Deployment type", "Installation program").unwrap();
        assert!(script.contains(&install), "{install}");
        assert_eq!(
            get("Requirements", "Total physical memory").as_deref(),
            Some("At least 4096 MB")
        );
        assert!(get("Deployments", "Deployment").is_none());
    }
}
