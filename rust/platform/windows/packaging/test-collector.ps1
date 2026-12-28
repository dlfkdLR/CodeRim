#requires -Version 7.2
param(
    [Parameter(Mandatory)][ValidateSet('x64','arm64')][string]$Architecture,
    [Parameter(Mandatory)][string]$Output
)
. (Join-Path $PSScriptRoot 'Common.ps1')
Assert-NativeWindows $Architecture
$Output = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Output)
if (Test-Path -LiteralPath $Output) { throw 'Choose a fresh collector evidence directory.' }
$null = New-Item -ItemType Directory -Path $Output
$baseline = Join-Path $Workspace 'compat/baseline/windows'
$dotnet = Join-Path $Output 'dotnet'
Invoke-Checked 'dotnet' @('build', (Join-Path $baseline 'Collector.csproj'),
    '-c','Release','--artifacts-path',$dotnet)
$reference = Join-Path $dotnet 'bin/Collector/release/CodeRim.Core.Tests.exe'
$target = if ($Architecture -eq 'x64') { 'x86_64-pc-windows-msvc' } else { 'aarch64-pc-windows-msvc' }
Push-Location -LiteralPath $Workspace
try {
    Invoke-Checked 'cargo' @('build','--locked','--release','--target',$target,
        '-p','coderim-storage','--example','collect')
    $metadata = cargo metadata --locked --no-deps --format-version 1 | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0) { throw 'Failed to determine Cargo target directory.' }
    $rust = Join-Path $metadata.target_directory "$target/release/examples/collect.exe"
} finally { Pop-Location }

# Require a native apphost and collector, including on ARM64 runners which
# may also have emulated .NET SDKs on PATH.
$machine = if ($Architecture -eq 'x64') { 0x8664 } else { 0xaa64 }
foreach ($binary in @($reference, $rust)) {
    $reader = [IO.BinaryReader]::new([IO.File]::OpenRead($binary))
    try {
        $reader.BaseStream.Position = 60
        $offset = $reader.ReadUInt32()
        $reader.BaseStream.Position = $offset
        if ($reader.ReadUInt32() -ne 0x4550 -or $reader.ReadUInt16() -ne $machine) {
            throw "Wrong collector architecture for $Architecture."
        }
    } finally { $reader.Dispose() }
}
$report = Join-Path $Output 'collector.json'
Invoke-Checked 'python.exe' @('-B', (Join-Path $baseline 'compare.py'), $reference, $rust, '--output', $report)
# The Python host can be emulated on ARM. Record the architecture of the
# two PE images checked above, after matching their measured file hashes.
$measurement = Get-Content -LiteralPath $report -Raw | ConvertFrom-Json
if ($measurement.executables.dotnet -cne (Get-FileDigest $reference) -or
    $measurement.executables.rust -cne (Get-FileDigest $rust)) {
    throw 'The collector report names different executables.'
}
$measurement | Add-Member -NotePropertyName binaryArchitecture -NotePropertyValue $Architecture
$measurement | ConvertTo-Json -Depth 12 | Set-Content -LiteralPath $report -Encoding utf8NoBOM
Write-FileDigest $report
Write-Host "Verified 10,000 and 100,000 synthetic events on native $Architecture. Report at $report."
