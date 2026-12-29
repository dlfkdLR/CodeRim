#requires -Version 7.2
[CmdletBinding(DefaultParameterSetName='Build')]
param(
    [Parameter(Mandatory)][ValidateSet('x64','arm64')][string]$Architecture,
    [Parameter(Mandatory,ParameterSetName='Build')][string]$Output,
    [Parameter(Mandatory,ParameterSetName='Layout')][string]$Layout,
    [Parameter(ParameterSetName='Layout')][switch]$ValidateOnly,
    [switch]$MigrationLab
)
. (Join-Path $PSScriptRoot 'Common.ps1')
$channel = if ($MigrationLab) { 'migration-lab' } else { 'preview' }

if (-not $ValidateOnly) { Assert-NativeWindows $Architecture }
if ($PSCmdlet.ParameterSetName -ceq 'Build') {
    $Layout = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Output)
    if (Test-Path -LiteralPath $Layout) { throw 'Choose a new output directory.' }
    $target = if ($Architecture -eq 'x64') { 'x86_64-pc-windows-msvc' } else { 'aarch64-pc-windows-msvc' }
    Push-Location -LiteralPath $Workspace
    try {
        Invoke-Checked 'cargo' @('build','--locked','--release','--target',$target,
            '-p','coderim-desktop','-p','coderim-cli','-p','coderim-claude-bridge','-p','coderim-update-worker')
        $paths = cargo metadata --locked --format-version 1 --no-deps | ConvertFrom-Json
        if ($LASTEXITCODE -ne 0) { throw 'Failed to determine Cargo build directory.' }
        $release = Join-Path $paths.target_directory "$target/release"
        Invoke-HostPackager @($channel, $target, $release, $Layout)
    } finally { Pop-Location }
}
$Layout = (Resolve-Path -LiteralPath $Layout).Path
$build = Get-Layout $Layout $Architecture
if ($build.channel -cne $channel) { throw 'Migration-lab packages require an explicit -MigrationLab.' }
if ($ValidateOnly) {
    Write-Host "Checked $($build.packageStem) layout and manifests. No installer was built."
    return
}

$kits = Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'Windows Kits/10/bin'
$tool = Get-ChildItem -Directory -LiteralPath $kits | Where-Object { $_.Name -match '^10\.' } |
    Sort-Object { [version]$_.Name } -Descending |
    ForEach-Object { Join-Path $_.FullName "$Architecture/makeappx.exe" } |
    Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | Select-Object -First 1
if (-not $tool) { throw 'Windows SDK MakeAppx was not found.' }
$msi = Join-Path $Layout ($build.packageStem + '-Setup.msi')
$msix = Join-Path $Layout ($build.packageStem + '.msix')
if (Test-Path -LiteralPath $msix) { throw 'Choose a new build directory.' }
Invoke-WixBuild $Layout (Join-Path $Layout 'Package.wxs') $Architecture $build.version $build.productCode $msi (Join-Path $Layout 'msi')
Assert-CompiledMsi $msi $Layout $build
if ($channel -ceq 'preview') {
    # Produce the exact unsigned bytes for separate publisher review. There
    # is no signing key in the packager, test suite or runtime configuration.
    $path = $msi + '.manifest.json'
    if ((Test-Path -LiteralPath $path) -or (Test-Path -LiteralPath ($msi + '.manifest.sig'))) {
        throw 'Refusing to replace existing update metadata.'
    }
    $manifest = Get-PreviewManifest $Layout $build $msi
    $manifest | ConvertTo-Json -Compress | Set-Content -LiteralPath $path -Encoding utf8NoBOM -NoNewline
    Write-FileDigest $path
}
Invoke-Checked $tool @('pack','/d',(Join-Path $Layout 'msix'),'/p',$msix,'/no')
Write-FileDigest $msix
Write-Host "Created ZIP, unsigned MSI and unsigned MSIX for $($build.packageStem). No publisher signature was applied."
