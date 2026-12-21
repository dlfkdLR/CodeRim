param(
    [Parameter(Mandatory)][ValidateSet('x64', 'arm64')][string]$Architecture,
    [Parameter(Mandatory)][ValidateSet('native', 'parity')][string]$Source
)
$ErrorActionPreference = 'Stop'
if ([System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture -ne $Architecture) {
    throw 'Unexpected OS architecture for packaged quota ABI tests.'
}
if ($env:ZIP_SHA256 -cnotmatch '^[0-9a-f]{64}\z') { throw 'Missing verified archive hash.' }

$bridge = 'coderim_accounting_bridge.dll'
if ($Source -eq 'native') {
    # The ordinary workflow has already extracted this ZIP for UI and installer checks.
    # Read only its bridge entry, using the archive hash captured before those checks.
    $dll = Join-Path $PWD "Windows/artifacts/publish/win-$Architecture/$bridge"
    $archives = @(Get-ChildItem 'Artifacts/packaged' -File -Filter "CodeRim-Windows-*-$Architecture.zip" -Recurse)
    if ($archives.Count -ne 1) { throw 'Expected a single Windows package for the test architecture.' }
    $file = [IO.File]::OpenRead($archives[0].FullName)
    try {
        if ((Get-FileHash -Algorithm SHA256 -InputStream $file).Hash.ToLowerInvariant() -cne $env:ZIP_SHA256) {
            throw 'Archive changed after extraction.'
        }
        $file.Position = 0
        $zip = [IO.Compression.ZipArchive]::new($file, [IO.Compression.ZipArchiveMode]::Read, $true)
        try {
            $entries = @($zip.Entries | Where-Object { $_.Name -eq $bridge })
            if ($entries.Count -ne 1 -or $entries[0].FullName -cne $bridge -or
                $entries[0].Length -ne (Get-Item -LiteralPath $dll).Length) {
                throw 'Expected one matching bridge at the ZIP root.'
            }
            $stream = $entries[0].Open()
            try { $expected = (Get-FileHash -Algorithm SHA256 -InputStream $stream).Hash.ToLowerInvariant() }
            finally { $stream.Dispose() }
        } finally { $zip.Dispose() }
    } finally { $file.Dispose() }
} else {
    # Parity already compared the extracted DLL with the Cargo build input.
    $dll = Join-Path $env:RUNNER_TEMP "coderim-migration-zip/$bridge"
    $expected = $env:ZIP_BRIDGE_SHA256
}

$project = 'Windows/tests/CodeRim.UsageCore.Tests'
$output = Join-Path $project 'bin/Release/net10.0'
$copy = Join-Path $output $bridge
$suite = 'CodeRim.UsageCore.Tests.RustQuotaProjectionTests'
$receipt = 'Artifacts/windows-zip-quota-abi.json'
if (Test-Path -LiteralPath $receipt) { throw 'Unexpected existing quota receipt.' }
if ((Get-Item -LiteralPath $dll).Attributes -band [IO.FileAttributes]::ReparsePoint) {
    throw 'Unexpected linked ZIP bridge.'
}
$digest = (Get-FileHash -LiteralPath $dll -Algorithm SHA256).Hash.ToLowerInvariant()
if ($digest -cne $expected) { throw 'ZIP bridge changed after verification.' }
if (Test-Path -LiteralPath $copy) { throw 'Unexpected existing quota test bridge.' }
dotnet build $project -c Release -p:CodeRimRustAccounting=true "-p:CodeRimRustAccountingLibrary=$dll"
if ($LASTEXITCODE) { exit $LASTEXITCODE }
# The resolver loads this exact sibling of the test assembly. Keep the verified bytes open for reading.
$pin = [IO.File]::Open((Resolve-Path -LiteralPath $copy).Path, 'Open', 'Read', 'Read')
try {
    if ((Get-FileHash -Algorithm SHA256 -InputStream $pin).Hash.ToLowerInvariant() -cne $digest) {
      throw 'Quota test bridge differs from ZIP.'
    }
    $results = Join-Path $env:RUNNER_TEMP 'coderim-zip-quota'
    New-Item -ItemType Directory -Path $results | Out-Null
    dotnet (Join-Path $output 'CodeRim.UsageCore.Tests.dll') --filter-class $suite --minimum-expected-tests 6 --fail-skips on --fail-warns on --report-xunit --report-xunit-filename quota.xml --results-directory $results
    if ($LASTEXITCODE) { exit $LASTEXITCODE }
    [xml]$report = Get-Content -LiteralPath (Join-Path $results 'quota.xml') -Raw
    $cases = @($report.SelectNodes('//test'))
    $methods = @($cases.method | Sort-Object -Unique)
    $required = @(
      'BothReadersHonorTheExactInputByteLimit'
      'BothReadersRequireSpaceForTheCompleteProjection'
      'CopilotReturnsBorrowedIdsAndDatesRelativeToTheInputSlice'
      'InvalidOrUnsupportedDocumentsDeferTheWholeBodyAndDoNotDisableLaterCalls'
      'OllamaSeparatesFractionRowsFromZeroAndWideModelCounts'
      'ParallelCallsKeepRowsAndDatesWithTheirOwnInput'
    )
    if (@($required | Where-Object { $_ -cnotin $methods }).Count -or @($cases | Where-Object { !$_.method -or $_.type -cne $suite -or $_.result -cne 'Pass' }).Count) {
      throw 'Missing or unsuccessful packaged quota ABI tests.'
    }
    [ordered]@{
        commit = $env:GITHUB_SHA
        architecture = $Architecture
        source = $Source
        runId = $env:GITHUB_RUN_ID
        runAttempt = $env:GITHUB_RUN_ATTEMPT
        zipSha256 = $env:ZIP_SHA256
        zipBridgeSha256 = $digest
        suite = $suite
        passed = $methods
    } | ConvertTo-Json | Set-Content -LiteralPath $receipt
} finally { $pin.Dispose() }
