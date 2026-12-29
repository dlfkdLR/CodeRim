#requires -Version 7.2
param(
    [Parameter(Mandatory)][ValidateSet('x64','arm64')][string]$Architecture,
    [Parameter(Mandatory)][string]$Layout
)
. (Join-Path $PSScriptRoot 'Common.ps1')
Assert-NativeWindows $Architecture
$Layout = (Resolve-Path -LiteralPath $Layout).Path
$build = Get-Layout $Layout $Architecture
$evidence = Join-Path $Layout ('native-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $evidence
$archive = Join-Path $Layout ($build.packageStem + '.zip')
$portable = Join-Path $evidence 'archive'
[IO.Compression.ZipFile]::ExtractToDirectory($archive, $portable)
$worker = Join-Path $portable 'CodeRim.UpdateWorker.exe'
$cli = Join-Path $portable 'CodeRimCLI.exe'
$app = Join-Path $portable 'CodeRim.exe'
$python = (Get-Command python.exe -CommandType Application | Select-Object -First 1).Source
$tests = Join-Path $Repository 'Windows/tests'
$smokeEnv = @{ CODERIM_PREVIEW_DATA_DIR = Join-Path $evidence 'data' }
$result = Invoke-Smoke $worker @('--inspect-payload', (Join-Path $Layout 'portable.inventory.json'), $portable) | ConvertFrom-Json
if (-not $result.matchesInventory -or $result.publisherVerified) { throw 'Unexpected portable inventory response.' }
if ((Get-FileDigest $app) -cne $build.guiSha256 -or (Get-FileDigest $worker) -cne $build.workerSha256) {
    throw 'Extracted executable digest mismatch.'
}
if ((Invoke-Smoke $cli @('version')) -notlike "*$($build.build)*") { throw 'CLI reported a different build.' }
foreach ($binary in @($app, $worker)) {
    $version = [Diagnostics.FileVersionInfo]::GetVersionInfo($binary)
    if ($version.ProductVersion -cne $build.build -or $version.FileVersion -cne ($build.version + '.0')) {
        throw 'Wrong or missing product version resource.'
    }
}
$workerReport = Join-Path $evidence 'worker.json'
Invoke-Checked $python @('-B', (Join-Path $tests 'update_worker_regression_tests.py'), $worker, '--output', $workerReport)
$checks = Get-Content -Raw -LiteralPath $workerReport | ConvertFrom-Json
if ($checks.passed -ne 6 -or $checks.expected -ne 6) { throw 'Missing unsigned worker checks.' }
Invoke-Checked $python @('-B', (Join-Path $tests 'cli_regression_tests.py'), $cli, '--profile', 'windows')
Invoke-Checked $python @('-B', (Join-Path $Workspace 'compat/baseline/windows/check.py'), $cli)
# Preserve process-only evidence even on a CI host without an interactive
# shell. Neither missing Explorer nor a failed native flow is a passing smoke.
$record = [ordered]@{
    package = $build.packageStem
    architecture = $Architecture
    osBuild = [Environment]::OSVersion.Version.Build
    zipSha256 = Get-FileDigest $archive
    guiSha256 = $build.guiSha256
    workerSha256 = $build.workerSha256
    workerCases = $checks.passed
    cliRegression = $true
    publisherVerified = $false
}
$record | ConvertTo-Json | Set-Content -Encoding utf8NoBOM -LiteralPath (Join-Path $evidence 'process.json')
Write-Host "Process checks passed in $evidence. Starting the interactive tray and provider checks."
1..2 | ForEach-Object { $null = Invoke-Smoke $app @('--self-test') 30 $smokeEnv }
$flowTotals = Invoke-DesktopFlow $app $cli $evidence
# Run the complete synthetic adapter catalog with the actual GUI extracted
# from this ZIP. Only aggregate counts enter the uploadable report.
$catalog = Join-Path $evidence 'catalog'
Invoke-Checked $python @('-B', (Join-Path $Workspace 'compat/catalog.py'), $app, '--output', $catalog)
$rows = Get-Content -Raw -LiteralPath (Join-Path $catalog 'native/verified.json') | ConvertFrom-Json
if ($rows.Count -ne 70 -or @($rows | Where-Object { $_.windows -lt 1 }).Count -ne 0) {
    throw 'The packaged GUI did not display all 70 services.'
}
# The shared suite expects Cargo names and resolves the Claude callback
# executable relative to the copied CLI. Keep all three from this exact ZIP.
$testBin = Join-Path $evidence 'compat'
$null = New-Item -ItemType Directory -Path $testBin
Copy-Item -LiteralPath $app -Destination (Join-Path $testBin 'coderim-desktop.exe')
Copy-Item -LiteralPath $cli -Destination (Join-Path $testBin 'coderim-preview.exe')
$bridge = Join-Path $portable 'coderim-claude-bridge.exe'
Copy-Item -LiteralPath $bridge -Destination $testBin
Invoke-Checked $python @('-B', (Join-Path $Workspace 'compat/desktop.py'), $testBin)
$record.traySmokeLaunches = 2
$record.flowTotals = $flowTotals
$record.catalogProviders = $rows.Count
$record.catalogWindows = ($rows | Measure-Object -Property windows -Sum).Sum
$record.desktopMigration = $true
$record.interactiveAccessibility = 'pending'
$record.multiMonitor = 'pending'
$record | ConvertTo-Json | Set-Content -Encoding utf8NoBOM -LiteralPath (Join-Path $evidence 'native.json')
Write-Host "Passed packaged smoke and process tests. Evidence is in $evidence"
