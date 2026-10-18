<#
.SYNOPSIS
    Exports the PSAppDeployToolkit command catalog that adtwrap embeds.

.DESCRIPTION
    Imports one version of the PSAppDeployToolkit module and writes every exported
    command with its synopsis, parameter sets and parameters (type, mandatory, switch,
    ValidateSet values, help text) to a JSON file, UTF-8 without a BOM.

    The catalog drives the action picker, parameter forms, IntelliSense and validation.
    It is committed, so building adtwrap never needs the module installed.

.EXAMPLE
    .\tools\Export-PsadtCatalog.ps1 -Version 4.1.8 -OutputPath .\catalog\psadt-4.1.8.json
#>
[CmdletBinding()]
param (
    [Parameter(Mandatory)]
    [string]$Version,

    [Parameter(Mandatory)]
    [string]$OutputPath
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 3

$module = Import-Module -Name PSAppDeployToolkit -RequiredVersion $Version -PassThru -Force
$common = [System.Management.Automation.PSCmdlet]::CommonParameters + [System.Management.Automation.PSCmdlet]::OptionalCommonParameters

function Get-HelpText($value) {
    if ($null -eq $value) { return $null }
    $text = ($value | ForEach-Object { if ($_ -is [string]) { $_ } else { $_.Text } }) -join "`n"
    $text = $text.Trim()
    if ($text) { $text } else { $null }
}

function Get-TypeName([type]$type) {
    if ($type -eq [System.Management.Automation.SwitchParameter]) { return 'switch' }
    # Nullable[int] and friends: the value is what matters.
    $inner = [System.Nullable]::GetUnderlyingType($type)
    if ($inner) { return Get-TypeName $inner }
    # Generic types carry assembly-qualified arguments; the short name is enough here.
    $name = if ($type.IsGenericType) { $type.Namespace + '.' + $type.Name } else { $type.FullName }
    if ($name -like 'System.*' -and $name.IndexOf('.', 7) -lt 0) { $name = $name.Substring(7) }
    $name
}

# Some dynamic parameters are declared `Mandatory = !$adtSession`: required only without an
# open session. This export runs without one, but generated scripts always have one, so
# those parameters count as optional. Returns their names, read from the dynamicparam block.
function Get-SessionOptionalParameter($cmd) {
    $names = @{}
    $ast = if ($cmd.ScriptBlock) { $cmd.ScriptBlock.Ast } else { $null }
    if (-not $ast -or -not $ast.PSObject.Properties['Body'] -or -not $ast.Body.DynamicParamBlock) { return $names }
    $news = $ast.Body.DynamicParamBlock.FindAll({
            param($n)
            $n -is [System.Management.Automation.Language.InvokeMemberExpressionAst] -and
            $n.Static -and $n.Member.Extent.Text -eq 'new' -and
            $n.Expression.TypeName.FullName -match '(^|\.)RuntimeDefinedParameter$'
        }, $true)
    foreach ($new in $news) {
        $first = @($new.Arguments)[0]
        if ($first -isnot [System.Management.Automation.Language.StringConstantExpressionAst]) { continue }
        $sessionOnly = $new.FindAll({
                param($n)
                if ($n -isnot [System.Management.Automation.Language.HashtableAst]) { return $false }
                foreach ($pair in $n.KeyValuePairs) {
                    if ($pair.Item1.Extent.Text -eq 'Mandatory' -and $pair.Item2.Extent.Text -match '^!\$adtSession(\s+-and\s.*)?$') { return $true }
                }
                $false
            }, $true)
        if (@($sessionOnly).Count) { $names[$first.Value] = $true }
    }
    $names
}

$commands = foreach ($cmd in (Get-Command -Module $module | Sort-Object Name)) {
    $sessionOptional = Get-SessionOptionalParameter $cmd
    $help = Get-Help -Name $cmd.Name -Full -ErrorAction SilentlyContinue
    $paramHelp = @{}
    if ($help -and $help.PSObject.Properties['parameters'] -and $help.parameters -and $help.parameters.PSObject.Properties['parameter']) {
        foreach ($p in @($help.parameters.parameter)) { $paramHelp[$p.name] = Get-HelpText $p.description }
    }

    $sets = foreach ($set in $cmd.ParameterSets) {
        [ordered]@{
            name       = $set.Name
            is_default = $set.IsDefault
            parameters = @($set.Parameters | Where-Object { $common -notcontains $_.Name } | ForEach-Object {
                    [ordered]@{ name = $_.Name; mandatory = $_.IsMandatory -and -not $sessionOptional[$_.Name]; position = $(if ($_.Position -ge 0) { $_.Position } else { $null }) }
                })
        }
    }

    $params = foreach ($p in ($cmd.Parameters.Values | Where-Object { $common -notcontains $_.Name } | Sort-Object Name)) {
        $validateSet = $p.Attributes | Where-Object { $_ -is [System.Management.Automation.ValidateSetAttribute] } | Select-Object -First 1
        [ordered]@{
            name         = $p.Name
            type         = Get-TypeName $p.ParameterType
            is_array     = $p.ParameterType.IsArray
            aliases      = @($p.Aliases)
            validate_set = $(if ($validateSet) { @($validateSet.ValidValues) } else { $null })
            help         = $paramHelp[$p.Name]
        }
    }

    [ordered]@{
        name           = $cmd.Name
        synopsis       = $(if ($help) { Get-HelpText $help.Synopsis } else { $null })
        description    = $(if ($help -and $help.PSObject.Properties['description']) { Get-HelpText $help.description } else { $null })
        parameter_sets = @($sets)
        parameters     = @($params)
    }
}

# One compact line per command keeps the file small and still diffable.
$lines = @($commands | ForEach-Object { '    ' + ($_ | ConvertTo-Json -Depth 10 -Compress) })
$json = "{`n" +
    "  `"schema`": 1,`n" +
    "  `"module`": `"PSAppDeployToolkit`",`n" +
    "  `"version`": `"$($module.Version)`",`n" +
    "  `"commands`": [`n" + ($lines -join ",`n") + "`n  ]`n}`n"
$full = [System.IO.Path]::GetFullPath((Join-Path (Get-Location) $OutputPath))
[System.IO.File]::WriteAllText($full, $json, (New-Object System.Text.UTF8Encoding($false)))
Write-Host "wrote $($commands.Count) commands to $full"
