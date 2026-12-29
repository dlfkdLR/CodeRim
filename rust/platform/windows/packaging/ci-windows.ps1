#requires -Version 7.2
# Disposable native CI only. All products, test inputs and reports live in
# the runner's temporary directory, away from the legacy release pipeline.
param(
    [Parameter(Mandatory)][ValidateSet('x64','arm64')][string]$Architecture,
    [switch]$DisposableHost
)
. (Join-Path $PSScriptRoot 'Common.ps1')
. (Join-Path $PSScriptRoot 'ci-reports.ps1')
if (-not $DisposableHost -or $env:CI -ine 'true' -or -not $env:RUNNER_TEMP) {
    throw 'Requires a disposable Windows CI host with a temporary workspace.'
}
Assert-NativeWindows $Architecture
$root = Join-Path (Resolve-Path -LiteralPath $env:RUNNER_TEMP).Path "CodeRim-Rust-$Architecture"
if (Test-Path -LiteralPath $root) { throw 'Use a fresh runner for every candidate.' }
$results = Join-Path $root 'evidence'
$null = New-Item -ItemType Directory -Path $results
$layout = Join-Path $root 'candidate'
$collector = Join-Path $root 'measurement'
$wix = Join-Path $root 'wix'
$target = if ($Architecture -eq 'x64') { 'x86_64-pc-windows-msvc' } else { 'aarch64-pc-windows-msvc' }
$checks = [ordered]@{
    tools = 'pending'
    workspace = 'pending'
    collector = 'pending'
    package = 'pending'
    unsignedMsix = 'pending'
    native = 'pending'
    installer = 'pending'
    evidence = 'pending'
}

function Invoke-Validation([string]$Name, [scriptblock]$Run) {
    Write-Host "Checking $Name on $Architecture."
    $checks[$Name] = 'running'
    try {
        & $Run
        $checks[$Name] = 'passed'
    } catch {
        # Keep independent measurements and diagnostics available. The gate
        # below rejects every failed, interrupted or missing stage.
        $checks[$Name] = 'failed'
        $scriptName = [IO.Path]::GetFileName($_.InvocationInfo.ScriptName)
        Write-Warning "$Name failed. $($_.Exception.Message) ($scriptName line $($_.InvocationInfo.ScriptLineNumber))"
    }
}

function Save-Report([string]$Directory, [string]$Name, [string]$RequiredBy) {
    $report = Join-Path $Directory $Name
    if (Test-Path -LiteralPath $report -PathType Leaf) {
        $null = Get-Content -Raw -LiteralPath $report | ConvertFrom-Json
        $copy = Join-Path $results $Name
        Copy-Item -LiteralPath $report -Destination $copy
        Write-FileDigest $copy
    } elseif ($checks[$RequiredBy] -eq 'passed') {
        throw "Missing expected evidence $Name."
    }
}

# Hosted images can start the worker without the Windows shell. Check the
# calling desktop, not just whether some other session runs explorer.exe.
function Initialize-RunnerTaskbar {
    Add-Type -Namespace CodeRimCI -Name Taskbar -MemberDefinition @'
[System.Runtime.InteropServices.DllImport("user32.dll", CharSet = System.Runtime.InteropServices.CharSet.Unicode)]
public static extern System.IntPtr FindWindow(string className, string title);
public static bool Ready() => FindWindow("Shell_TrayWnd", null) != System.IntPtr.Zero;
'@
    $session = [Diagnostics.Process]::GetCurrentProcess().SessionId
    Write-Host "Runner session $session, interactive=$([Environment]::UserInteractive), taskbar=$([CodeRimCI.Taskbar]::Ready())."
    if ([CodeRimCI.Taskbar]::Ready()) { return }
    Write-Host 'Starting Windows Explorer for the native tray checks.'
    Start-Process -FilePath (Join-Path $env:SystemRoot 'explorer.exe') -WorkingDirectory $env:SystemRoot
    $timer = [Diagnostics.Stopwatch]::StartNew()
    while ($timer.Elapsed.TotalSeconds -lt 30) {
        Start-Sleep -Milliseconds 250
        if ([CodeRimCI.Taskbar]::Ready()) {
            Write-Host 'Windows taskbar ready.'
            return
        }
    }
    # Run the independent checks and let the real Shell_NotifyIconW calls
    # decide the outcome. A process launch alone is never a passing smoke.
    Write-Warning "No Windows taskbar detected in session $session after starting Explorer."
}

$env:PYTHONUTF8 = '1'
$env:DOTNET_NOLOGO = '1'
$env:DOTNET_CLI_TELEMETRY_OPTOUT = '1'
$env:CARGO_TARGET_DIR = Join-Path $root 'target'
# Use the same native target directory for the workspace, collector, host
# packager and candidate. Otherwise Cargo builds the release graph twice.
$env:CARGO_BUILD_TARGET = $target
$env:CARGO_INCREMENTAL = '0'
$env:CARGO_PROFILE_DEV_DEBUG = '0'
$env:CARGO_PROFILE_TEST_DEBUG = '0'
$env:CARGO_BUILD_JOBS = [Math]::Min(4, [Environment]::ProcessorCount).ToString()
Invoke-Validation 'tools' {
    $config = Get-Content -Raw -LiteralPath (Join-Path $Workspace 'rust-toolchain.toml')
    if ($config -notmatch '(?m)^channel\s*=\s*"(\d+\.\d+\.\d+)"') { throw 'Missing pinned Rust version.' }
    $env:RUSTUP_TOOLCHAIN = "$($Matches[1])-$target"
    Invoke-Checked 'rustup.exe' @('toolchain','install',$env:RUSTUP_TOOLCHAIN,'--profile','minimal',
        '--component','rustfmt,clippy','--no-self-update')
    $compiler = rustc.exe -vV
    if ($LASTEXITCODE -ne 0 -or $compiler -cnotcontains "host: $target") { throw 'Wrong Rust host toolchain.' }
    Invoke-Checked 'python.exe' @('-c','import sys; assert sys.version_info >= (3, 10)')
    Invoke-Checked 'dotnet.exe' @('--version')
}
if ($checks.tools -eq 'passed') {
    Invoke-Validation 'workspace' {
        Initialize-RunnerTaskbar
        & (Join-Path $PSScriptRoot 'test-policies.ps1')
        Invoke-Checked 'python.exe' @('-B', (Join-Path $Repository 'Scripts/verify_rust.py'))
    }
    Invoke-Validation 'collector' {
        & (Join-Path $PSScriptRoot 'test-collector.ps1') -Architecture $Architecture -Output $collector
        Assert-FileDigest (Join-Path $collector 'collector.json')
    }
    Invoke-Validation 'package' {
        Invoke-Checked 'dotnet.exe' @('tool','install','wix','--version','5.0.2',
            '--allow-roll-forward','--tool-path',$wix)
        $env:PATH = "$wix;$env:PATH"
        & (Join-Path $PSScriptRoot 'package.ps1') -Architecture $Architecture -Output $layout
    }
}
if ($checks.package -eq 'passed') {
    Invoke-Validation 'unsignedMsix' {
        & (Join-Path $PSScriptRoot 'test-msix.ps1') -Architecture $Architecture -Layout $layout
    }
    Invoke-Validation 'native' {
        & (Join-Path $PSScriptRoot 'test-native.ps1') -Architecture $Architecture -Layout $layout
    }
    Invoke-Validation 'installer' {
        & (Join-Path $PSScriptRoot 'test-installer.ps1') -Architecture $Architecture -Layout $layout -DisposableHost
    }
}

# No raw MSI logs, user paths, serialized provider data, databases, artifacts
# for distribution, signing inputs or process environments enter this set.
Invoke-Validation 'evidence' {
    Save-Report $collector 'collector.json' 'collector'
    Save-Report $layout 'build.json' 'package'
    Save-Report $layout 'unsigned-msix.json' 'unsignedMsix'
    if (Test-Path -LiteralPath $layout -PathType Container) {
        foreach ($key in @('native','installer')) {
            $pattern = if ($key -eq 'native') { 'native-*' } else { 'msi-test-*' }
            $dirs = @(Get-ChildItem -LiteralPath $layout -Filter $pattern -Directory)
            if ($dirs.Count -gt 1 -or ($checks[$key] -eq 'passed' -and $dirs.Count -ne 1)) {
                throw "Missing or ambiguous $key report directory."
            }
            if ($dirs.Count -eq 1) {
                if ($key -eq 'native') { Save-Report $dirs[0].FullName 'process.json' $key }
                Save-Report $dirs[0].FullName "$key.json" $key
            }
        }
    }
    $descriptor = Get-Content -Raw -LiteralPath (Join-Path $results 'build.json') | ConvertFrom-Json
    $stem = Join-Path $layout $descriptor.packageStem
    Assert-CandidateReports $results $Architecture $target (Get-FileDigest "$stem.zip") (Get-FileDigest "$stem-Setup.msi") (Get-FileDigest "$stem.msix")
}
[ordered]@{
    architecture = $Architecture
    osBuild = [Environment]::OSVersion.Version.Build
    target = $target
    checks = $checks
    publisherVerified = $false
    storeInstalled = $false
} | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath (Join-Path $results 'checks.json') -Encoding utf8NoBOM
Write-FileDigest (Join-Path $results 'checks.json')
$failed = @($checks.Keys | Where-Object { $checks[$_] -ne 'passed' })
if ($failed.Count) { throw "Incomplete Windows candidate checks. $($failed -join ', ')" }
Write-Host "Verified unsigned candidate and isolated installation on $Architecture."
