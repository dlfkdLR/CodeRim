#requires -Version 7.2
# Host-only. All inputs live in a new scratch directory. No registry, installer
# service, Windows executable, network request or signing key is involved.
. (Join-Path $PSScriptRoot 'Common.ps1')
. (Join-Path $PSScriptRoot 'installer-fixtures.ps1')
. (Join-Path $PSScriptRoot 'ci-reports.ps1')
function Require-Rejection([scriptblock]$Case) {
    try { & $Case } catch { return }
    throw 'The validation unexpectedly accepted an invalid fixture.'
}

function Test-RegistryChecks([string]$Directory) {
    $runKey = $Directory
    $previewName = 'CodeRim Rust Preview'
    # Exercise a missing key, missing value, occupied value and read failure
    # without consulting the user's actual startup configuration.
    function Get-ItemProperty([string]$LiteralPath) {
        if ($LiteralPath -cne $Directory -or $null -eq $values) { throw 'Unexpected registry read.' }
        return $values
    }
    $values = $null
    Assert-Startup $null
    $null = New-Item -ItemType Directory -Path $Directory
    Require-Rejection { Read-PreviewStartup }
    $values = [pscustomobject]@{ Unrelated = 'preserve' }
    Assert-Startup $null
    $values = [pscustomobject]@{ CodeRim = ''; 'CodeRim Rust Preview' = '"other.exe"' }
    if ($null -eq (Get-OptionalRegistryValue $runKey 'CodeRim')) { throw 'Ignored an occupied startup value.' }
    Assert-Startup '"other.exe"'
    Require-Rejection { Assert-Startup $null }
}

function Test-CandidateReports([string]$Directory, [string]$Arch) {
    $null = New-Item -ItemType Directory -Path $Directory
    $zip = 'a' * 64; $installer = 'b' * 64; $store = 'c' * 64
    $target = if ($Arch -ceq 'x64') { 'x86_64-pc-windows-msvc' } else { 'aarch64-pc-windows-msvc' }
    $base = @{ package='fixture'; architecture=$Arch; publisherVerified=$false; guiSha256='d'*64; workerSha256='e'*64 }
    $process = $base + @{ zipSha256=$zip; workerCases=6; cliRegression=$true }
    $totals = @{ codex=1200; claude=200 }
    $cases = foreach ($events in @(10000,100000)) {
        @{ events=$events; reopenedTotals=@{ events=$events+1; input=$events+1; cached=$events/2; output=$events/4 };
           rust=@{samples=1..5}; dotnet=@{samples=1..5} }
    }
    $reports = @{
        build=$base + @{ target=$target; channel='preview'; packageStem='fixture' }
        process=$process
        native=$process + @{ catalogProviders=70; catalogWindows=161; traySmokeLaunches=2; desktopMigration=$true; flowTotals=$totals }
        installer=$base + @{
            zipSha256=$zip; msiSha256=$installer; previousVersion='2.1.40'; previousSha256='f'*64
            actualLegacyInstaller=$false; cliPathOptInTested=$true; previousArchitectureVerified=$true
            previousBinariesChanged=$true; startupOwnershipTested=$true; portableUpgradeTested=$true
            managedZipRefusalTested=$true; unsignedUpdateRefused=$true; foreignPathsPreserved=$true
            revisionReplayRefused=$true; profilePreserved=$true; signedManifestVerified=$false
            restartMode='manual-smoke'; automaticRestartVerified=$false
            freshFlowTotals=$totals; repairedFlowTotals=$totals
            passed=@('fresh','rollback-after-install-execute','upgrade','repair','relaunch','uninstall')
        }
        'unsigned-msix'=$base + @{ installed=$false; msixSha256=$store; verifiedFiles=88 }
        collector=@{ os='Windows'; binaryArchitecture=$Arch; runs=5; cases=$cases }
    }
    function Save-Fixture([string]$Name) {
        $path = Join-Path $Directory "$Name.json"
        $reports[$Name] | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $path -Encoding utf8NoBOM
        Write-FileDigest $path
    }
    $verify = { Assert-CandidateReports $Directory $Arch $target $zip $installer $store }
    foreach ($name in $reports.Keys) { Save-Fixture $name }
    & $verify
    foreach ($field in @('profilePreserved','foreignPathsPreserved','revisionReplayRefused','unsignedUpdateRefused')) {
        $reports.installer[$field] = $false
        Save-Fixture 'installer'
        Require-Rejection $verify
        $reports.installer[$field] = $true
    }
    Save-Fixture 'installer'
    $reports.collector.binaryArchitecture = if ($Arch -ceq 'x64') { 'arm64' } else { 'x64' }
    Save-Fixture 'collector'
    Require-Rejection $verify
    $reports.collector.binaryArchitecture = $Arch
    $reports.collector.cases[0].reopenedTotals.cached++
    Save-Fixture 'collector'
    Require-Rejection $verify
    $reports.collector.cases[0].reopenedTotals.cached--
    Save-Fixture 'collector'
    & $verify
    [IO.File]::Delete((Join-Path $Directory 'native.json'))
    Require-Rejection $verify
}

$scratch = Join-Path ([IO.Path]::GetTempPath()) ('coderim-preview-policy-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $scratch
try {
    # RC embeds even malformed XML. Windows parses it before either binary can start.
    [xml]$application = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'CodeRim.manifest')
    $level = $application.assembly.trustInfo.security.requestedPrivileges.requestedExecutionLevel
    if ($level.level -cne 'asInvoker' -or $level.uiAccess -cne 'false') { throw 'Unexpected execution privileges.' }
    Test-RegistryChecks (Join-Path $scratch 'registry')
    $tree = Join-Path $scratch 'owned'
    $null = New-Item -ItemType Directory -Path $tree
    foreach ($name in @('CodeRim.exe','coderim-claude-bridge.exe','bin-alias.cmd','pricing.json')) {
        [IO.File]::WriteAllText((Join-Path $tree $name),$name)
    }
    $files = Get-TreeState $tree
    $list = foreach ($name in $files.Keys) { [ordered]@{ path = $name; sha256 = $files[$name] } }
    $inventory = Join-Path $scratch 'msi.inventory.json'
    @{ files = $list } | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $inventory -Encoding utf8NoBOM
    $hash = Get-FileDigest $inventory
    Assert-TrackedFiles $tree $inventory
    $extras = Join-Path $tree 'user-data.txt'
    [IO.File]::WriteAllText($extras,'existing settings')
    $allowed = @{ 'user-data.txt' = Get-FileDigest $extras }
    Require-Rejection { Assert-TrackedFiles $tree $inventory }
    Assert-TrackedFiles $tree $inventory $allowed
    $protectedProfile = $tree
    $protectedState = (Get-TreeState $tree) | ConvertTo-Json -Compress
    Assert-ProtectedProfile
    foreach ($name in @('coderim-claude-bridge.exe','bin-alias.cmd','pricing.json','user-data.txt')) {
        $path = Join-Path $tree $name
        $before = [IO.File]::ReadAllBytes($path)
        [IO.File]::AppendAllText($path,'different')
        Require-Rejection { Assert-TrackedFiles $tree $inventory $allowed }
        Require-Rejection { Assert-ProtectedProfile }
        [IO.File]::WriteAllBytes($path,$before)
        Assert-TrackedFiles $tree $inventory $allowed
    }
    Assert-ProtectedProfile
    foreach ($architecture in @('x64','arm64')) {
        Test-CandidateReports (Join-Path $scratch $architecture) $architecture
        $other = if ($architecture -eq 'x64') { 'Arm64' } else { 'x64' }
        $code = [guid]::NewGuid().ToString('D').ToUpperInvariant()
        $build = [pscustomobject]@{ channel='preview'; build='2.1.41-rust.1'; version='2.1.41'; productCode=$code; architecture=$architecture }
        $leaf = "CodeRim-Rust-Windows-$($build.build)-$architecture-preview-Setup.msi"
        $msi = Join-Path $scratch $leaf
        [IO.File]::WriteAllText($msi,'non-executable fixture')
        $manifest = Get-PreviewManifest $scratch $build $msi
        if ($manifest.product -cne 'CodeRim.Windows.RustPreview' -or $manifest.schema -ne 2 -or
            $manifest.inventorySha256 -cne $hash -or $manifest.sha256 -cne (Get-FileDigest $msi)) {
            throw 'Invalid preview update metadata.'
        }
        $build.channel = 'migration-lab'
        Require-Rejection { Get-PreviewManifest $scratch $build $msi }
        $build.channel = 'preview'
        $build.architecture = $other.ToLowerInvariant()
        Require-Rejection { Get-PreviewManifest $scratch $build $msi }
        $build.architecture = $architecture
        $title = 'CodeRim Rust Preview'
        $upgrade = '{DE2A69C7-B8F6-4B48-9D0E-0673ABF3875F}'
        $properties = @{ ProductCode=$manifest.productCode; ProductVersion=$build.version; ProductName=$title;
            UpgradeCode=$upgrade; PreviewBuild=$build.build; PreviewInventory=$hash; PreviewRevisionOrder='R0000000001' }
        Assert-MsiIdentity "$architecture;1033" $properties $architecture $build.version $upgrade $manifest.productCode $title $build.build $hash
        Require-Rejection { Assert-MsiIdentity "$other;1033" $properties $architecture $build.version $upgrade $manifest.productCode $title $build.build $hash }
        foreach ($key in $properties.Keys) {
            $copy = $properties.Clone()
            $copy[$key] = 'different'
            Require-Rejection { Assert-MsiIdentity "$architecture;1033" $copy $architecture $build.version $upgrade $manifest.productCode $title $build.build $hash }
        }
    }
    $qa = $scratch
    $log = Join-Path $qa 'launch.log'
    [IO.File]::WriteAllText($log, 'Refused the synthetic operation.')
    Assert-LaunchRefusal 'launch' 'Refused the synthetic operation.'
    Require-Rejection { Assert-LaunchRefusal 'launch' 'different rejection' }
    [IO.File]::AppendAllText($log, 'Action start 11:00:02: InstallInitialize.')
    Require-Rejection { Assert-LaunchRefusal 'launch' 'Refused the synthetic operation.' }
    $previous = ''
    foreach ($revision in @('1','2','9','10','99','100','2147483647','4294967295')) {
        $order = Get-PreviewRevisionOrder "2.1.41-rust.$revision" '2.1.41'
        if ($order -cnotmatch '^R[0-9]{10}$' -or [string]::CompareOrdinal($previous, $order) -ge 0) {
            throw 'Preview revision ordering is incorrect.'
        }
        $previous = $order
    }
    foreach ($bad in @('2.1.41','2.1.40-rust.1','2.1.41-rust.0','2.1.41-rust.01','2.1.41-rust.4294967296')) {
        Require-Rejection { Get-PreviewRevisionOrder $bad '2.1.41' }
    }
    $template = Join-Path $PSScriptRoot 'Preview.wxs'
    $out = Join-Path $scratch 'failure.wxs'
    New-RollbackTemplate $template $out
    [xml]$wix = Get-Content -Raw -LiteralPath $out
    $guards = @($wix.Wix.Package.Launch.Condition)
    foreach ($guard in @('REGISTEREDPREVIEWORDER < PreviewRevisionOrder',
                         'NOT PREVIEWEXISTINGROOT AND NOT PREVIEWEXISTINGSHORTCUT',
                         'PREVIEWPORTABLEMARKER AND PREVIEWPORTABLEAPP AND PREVIEWPORTABLECLI', 'NOT PREVIEWLEGACYRECEIPT')) {
        if (@($guards | Where-Object { $_.Contains($guard) }).Count -ne 1) {
            throw "Missing MSI ownership or revision guard $guard."
        }
    }
    if ($wix.Wix.Package.UpgradeCode -ine $upgrade.Trim('{}') -or $wix.Wix.Package.Name -cne $title -or
        @($wix.Wix.Package.InstallExecuteSequence.Custom | Where-Object { $_.Action -ceq 'QaFail' }).Count -ne 1) {
        throw 'Unexpected rollback injection.'
    }
    Write-Host 'Passed x64 and ARM64 preview identities, unsigned metadata, revision, ownership, rollback, complete file set and profile checks.'
} finally {
    Remove-Item -LiteralPath $scratch -Recurse
}
