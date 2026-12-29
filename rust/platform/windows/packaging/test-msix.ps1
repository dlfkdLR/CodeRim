#requires -Version 7.2
param(
    [Parameter(Mandatory)][ValidateSet('x64','arm64')][string]$Architecture,
    [Parameter(Mandatory)][string]$Layout,
    [string]$SdkArchive,
    [string]$TrustedMsix,
    [switch]$DisposableHost
)
. (Join-Path $PSScriptRoot 'Common.ps1')
$Layout = (Resolve-Path -LiteralPath $Layout).Path
$build = Get-Layout $Layout $Architecture
$unsigned = Join-Path $Layout ($build.packageStem + '.msix')
if ($SdkArchive) {
    if ($TrustedMsix -or $DisposableHost) { throw 'SDK cross-checks cannot install a package.' }
    $unsigned = (Resolve-Path -LiteralPath $SdkArchive).Path
}
Assert-FileDigest $unsigned
$inventory = Get-Content -Raw -LiteralPath (Join-Path $Layout 'msix.inventory.json') | ConvertFrom-Json
[xml]$manifest = Get-Content -Raw -LiteralPath (Join-Path $Layout 'msix/AppxManifest.xml')
$gui = @($manifest.Package.Applications.Application | Where-Object { $_.Executable -ceq 'CodeRim.exe' })
$capabilities = @($manifest.Package.Capabilities.Capability.Name)
if ($gui.Count -ne 1 -or $gui[0].Id -cne 'CodeRim' -or $gui[0].EntryPoint -cne 'Windows.FullTrustApplication' -or
    $manifest.Package.Properties.RegistryWriteVirtualization -cne 'disabled' -or
    $capabilities -cnotcontains 'unvirtualizedResources' -or $capabilities -cnotcontains 'runFullTrust') {
    throw 'The Store package cannot use the expected application identity for login.'
}

function Test-ArchiveContents([string]$Package, [bool]$Signed) {
    $expected = @{}
    foreach ($file in $inventory.files) { $expected[$file.path] = $file }
    $required = @('AppxBlockMap.xml','[Content_Types].xml')
    if ($Signed) { $required += 'AppxSignature.p7x' }
    $allowed = $required + 'AppxMetadata/CodeIntegrity.cat'
    $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    $zip = [IO.Compression.ZipFile]::OpenRead($Package)
    try {
        foreach ($entry in $zip.Entries) {
            $name = [Uri]::UnescapeDataString($entry.FullName.Replace('\','/'))
            if (-not $seen.Add($name)) { throw 'Duplicate MSIX path.' }
            if ($allowed -ccontains $name) { continue }
            if (-not $expected.ContainsKey($name)) { throw "Unexpected Store file $name" }
            $item = $expected[$name]
            $expected.Remove($name)
            if ($name -cne $item.path -or $entry.Length -ne $item.size) { throw 'MSIX file metadata changed.' }
            $stream = $entry.Open()
            try { $hash = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($stream)) }
            finally { $stream.Dispose() }
            if ($hash -ine $item.sha256) { throw 'MSIX inventory mismatch.' }
        }
        foreach ($name in $required) { if (-not $seen.Contains($name)) { throw "Missing $name" } }
        if ($expected.Count -ne 0) { throw 'Missing Store files.' }
    } finally { $zip.Dispose() }
}

Test-ArchiveContents $unsigned $false
if (-not $SdkArchive) {
    [ordered]@{
        package = $build.packageStem
        architecture = $Architecture
        guiSha256 = $build.guiSha256
        msixSha256 = Get-FileDigest $unsigned
        verifiedFiles = $inventory.files.Count
        publisherVerified = $false
        installed = $false
    } | ConvertTo-Json | Set-Content -Encoding utf8NoBOM -LiteralPath (Join-Path $Layout 'unsigned-msix.json')
}
if (-not $TrustedMsix) {
    Write-Host 'Verified unsigned MSIX contents. Installation and Store signature remain unverified.'
    return
}
if (-not $DisposableHost -or $env:CI -ine 'true' -or $build.channel -cne 'preview') {
    throw 'Only install the preview identity on a disposable Windows CI host.'
}
Assert-NativeWindows $Architecture
$TrustedMsix = (Resolve-Path -LiteralPath $TrustedMsix).Path
Test-ArchiveContents $TrustedMsix $true
$auth = Get-AuthenticodeSignature -LiteralPath $TrustedMsix
if ($auth.Status -ne 'Valid' -or $auth.SignerCertificate.Subject -ine $manifest.Package.Identity.Publisher) {
    throw 'A valid signature from an already trusted test identity is required.'
}
$identity = $manifest.Package.Identity.Name
$aliases = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Microsoft/WindowsApps'
$commands = @('coderim-preview.exe', 'CodeRimRustPreviewCLI.exe')
if (Get-AppxPackage -Name $identity) { throw 'Existing AppX registration found.' }
foreach ($name in $commands) {
    if (Test-Path -LiteralPath (Join-Path $aliases $name)) { throw 'Existing CLI alias found.' }
}
$installed = $null
try {
    Add-AppxPackage -Path $TrustedMsix -ErrorAction Stop
    $candidate = @(Get-AppxPackage -Name $identity)
    if ($candidate.Count -ne 1 -or $candidate[0].Version.ToString() -cne $manifest.Package.Identity.Version -or
        $candidate[0].Publisher -ine $manifest.Package.Identity.Publisher) { throw 'Unexpected package registration.' }
    $installed = $candidate[0]
    foreach ($name in $commands) {
        if ((Invoke-Smoke (Join-Path $aliases $name) @('version')) -notlike "*$($build.build)*") {
            throw 'Unexpected Store CLI alias result.'
        }
    }
    $null = Invoke-Smoke (Join-Path $installed.InstallLocation 'CodeRim.exe') @('--self-test') 60 @{
        CODERIM_TEST_MSIX_FAMILY = $installed.PackageFamilyName
    }
    $totals = Invoke-DesktopFlow (Join-Path $installed.InstallLocation 'CodeRim.exe') (Join-Path $aliases 'coderim-preview.exe') $Layout
    Write-Host "Verified Store alias totals for Codex ($($totals.codex)) and Claude ($($totals.claude))."
} finally {
    if ($installed) { Remove-AppxPackage -Package $installed.PackageFullName -ErrorAction Stop }
}
if (Get-AppxPackage -Name $identity) { throw 'Store package remains installed.' }
Write-Host 'Verified the trusted test package and both aliases. Store publisher certification remains separate.'
