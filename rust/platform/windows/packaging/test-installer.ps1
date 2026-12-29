#requires -Version 7.2
# Disposable Windows CI only. Aborted runs leave the VM and logs for inspection.
param(
    [Parameter(Mandatory)][ValidateSet('x64','arm64')][string]$Architecture,
    [Parameter(Mandatory)][string]$Layout,
    [switch]$DisposableHost,
    [string]$PreviousMsi,
    [string]$PreviousSha256,
    [string]$InteractivePreviewSignature
)
. (Join-Path $PSScriptRoot 'Common.ps1')
. (Join-Path $PSScriptRoot 'installer-fixtures.ps1')
if (-not $DisposableHost -or $env:CI -ine 'true') { throw 'MSI lifecycle tests require an isolated disposable CI host.' }
Assert-NativeWindows $Architecture
$Layout = (Resolve-Path -LiteralPath $Layout).Path
$build = Get-Layout $Layout $Architecture
$installer = Join-Path $Layout ($build.packageStem + '-Setup.msi')
Assert-CompiledMsi $installer $Layout $build
$lab = $build.channel -ceq 'migration-lab'
if ($lab) {
    if (-not $PreviousMsi -or $PreviousSha256 -notmatch '^[0-9a-fA-F]{64}$') {
        throw 'Migration lab requires a trusted local 2.1.41 MSI and its independent SHA-256.'
    }
    $PreviousMsi = (Resolve-Path -LiteralPath $PreviousMsi).Path
    if ((Get-FileDigest $PreviousMsi) -ine $PreviousSha256) { throw 'The reference MSI differs from the supplied hash.' }
} elseif ($PreviousMsi -or $PreviousSha256) {
    throw 'Do not combine a production installer with the isolated preview identity.'
}
if ($InteractivePreviewSignature) {
    if ($lab) { throw 'Signed preview handoffs must never use the migration lab.' }
    $InteractivePreviewSignature = (Resolve-Path -LiteralPath $InteractivePreviewSignature).Path
    if ((Get-Item -LiteralPath $InteractivePreviewSignature).Length -notin (1..128)) { throw 'Invalid preview signature size.' }
}
$folderName = if ($lab) { 'CodeRim' } else { 'CodeRim-Rust-Preview' }
$marker = if ($lab) { 'HKCU:\Software\CodeRim\Installer' } else { 'HKCU:\Software\CodeRim\RustPreview\Installer' }
$shortcutName = if ($lab) { 'CodeRim.lnk' } else { 'CodeRim Rust Preview.lnk' }
$target = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) "Programs/$folderName"
$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) $shortcutName
$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$previewName = 'CodeRim Rust Preview'
$ownedStartup = '"' + (Join-Path $target 'CodeRim.exe') + '"'
$protectedProfile = $null
$protectedState = $null
$initialPath = [string][Environment]::GetEnvironmentVariable('Path', 'User')
$startup = $null -ne (Get-OptionalRegistryValue $runKey 'CodeRim') -or $null -ne (Read-PreviewStartup)
if ((Test-Path -LiteralPath $target) -or (Test-Path -LiteralPath $marker) -or (Test-Path -LiteralPath $shortcut) -or $startup -or
    ($initialPath -split ';' | Where-Object { $_.TrimEnd('\') -ieq (Join-Path $target 'bin') })) {
    throw 'Existing installation or startup configuration found. Use a clean VM.'
}
$qa = Join-Path $Layout ('msi-test-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $qa
$sentinel = Join-Path $qa 'preserve.txt'
[IO.File]::WriteAllText($sentinel, 'synthetic settings and history')
$msiexec = Join-Path ([Environment]::SystemDirectory) 'msiexec.exe'

# PowerShell can report the COM StringList wrapper itself as one item.
# Ask Windows Installer directly about installed and advertised products.
Add-Type -Namespace CodeRim.InstallerTests -Name Msi -MemberDefinition @'
[System.Runtime.InteropServices.DllImport("msi.dll", ExactSpelling = true,
    CharSet = System.Runtime.InteropServices.CharSet.Unicode)]
public static extern uint MsiEnumRelatedProductsW(string upgradeCode, uint reserved,
    uint index, System.Text.StringBuilder productCode);
'@

function Assert-RelatedProduct([string]$ExpectedCode = '') {
    $product = [Text.StringBuilder]::new(39)
    $result = [CodeRim.InstallerTests.Msi]::MsiEnumRelatedProductsW($upgrade, 0, 0, $product)
    if ($ExpectedCode) {
        if ($result -ne 0 -or $product.ToString() -ine $ExpectedCode) {
            throw "Expected exactly the registered fixture product. Windows Installer returned $result."
        }
        $result = [CodeRim.InstallerTests.Msi]::MsiEnumRelatedProductsW($upgrade, 0, 1, $product)
    }
    if ($result -eq 0) { throw 'An unexpected related product is registered.' }
    # ERROR_NO_MORE_ITEMS is the only successful end of an enumeration.
    if ($result -ne 259) { throw "Windows Installer product enumeration failed with code $result." }
}

function Invoke-Msi([string]$Name, [string]$Action, [string]$Package, [int]$Expected = 0, [string[]]$Properties = @()) {
    Write-Host "Checking MSI step $Name."
    $log = Join-Path $qa ($Name + '.log')
    $start = [Diagnostics.ProcessStartInfo]::new($msiexec)
    $start.UseShellExecute = $false
    $start.Environment['CODERIM_PREVIEW_DATA_DIR'] = $qa
    $start.Environment['CODERIM_DATA_DIR'] = $qa
    foreach ($arg in @($Action, $Package, '/qn', '/norestart', 'REBOOT=ReallySuppress', 'LAUNCHAPP=0',
            'MSIRESTARTMANAGERCONTROL=Disable', '/l*v', $log)) {
        $start.ArgumentList.Add($arg)
    }
    foreach ($property in $Properties) { $start.ArgumentList.Add($property) }
    $process = [Diagnostics.Process]::Start($start)
    try {
        if (-not $process.WaitForExit(240000)) { throw 'Installer still running. Do not infer rollback or restart.' }
        if ($process.ExitCode -ne $Expected) { throw "Installer returned $($process.ExitCode). Inspect $log." }
        Assert-ProtectedProfile
        if ([IO.File]::ReadAllText($sentinel) -cne 'synthetic settings and history') { throw 'Profile fixture changed.' }
    } finally { $process.Dispose() }
}

function Read-MsiState {
    $item = Get-ItemProperty -LiteralPath $marker
    Assert-RelatedProduct $item.ProductCode
    $files = Get-TreeState $target
    return [ordered]@{
        version = $item.Version
        product = $item.ProductCode
        previewBuild = if (-not $lab) { $item.Build }
        revisionOrder = if (-not $lab) { $item.RevisionOrder }
        inventory = if (-not $lab) { $item.InventorySha256 }
        files = $files
        path = [string][Environment]::GetEnvironmentVariable('Path','User')
        shortcut = Get-FileDigest $shortcut
        startup = Read-PreviewStartup
    }
}

function Assert-SameState([object]$Before) {
    if (($Before | ConvertTo-Json -Depth 5 -Compress) -cne ((Read-MsiState) | ConvertTo-Json -Depth 5 -Compress)) {
        throw 'Installer did not preserve files, registration, shortcut and PATH.'
    }
}

function Assert-Installed([bool]$ExpectPath = $lab, [hashtable]$Extras = @{}) {
    $state = Read-MsiState
    if ($state.product -ine ('{' + $build.productCode + '}') -or $state.version -cne $build.version) {
        throw 'Unexpected MSI registration.'
    }
    $inventory = Join-Path $Layout 'msi.inventory.json'
    if (-not $lab) {
        if ($state.previewBuild -cne $build.build -or $state.inventory -cne (Get-FileDigest $inventory) -or
            $state.revisionOrder -cne (Get-PreviewRevisionOrder $build.build $build.version)) {
            throw 'Wrong registered preview build or release inventory.'
        }
    }
    Assert-TrackedFiles $target $inventory $Extras
    if (-not $Extras.Count) {
        $check = Invoke-Smoke (Join-Path $Layout 'portable/CodeRim.UpdateWorker.exe') @('--inspect-payload', $inventory, $target) |
            ConvertFrom-Json
        if (-not $check.matchesInventory) { throw 'Installed files differ from the candidate.' }
    }
    $entries = @($state.path -split ';' | Where-Object { $_.TrimEnd('\') -ieq (Join-Path $target 'bin') })
    if ($entries.Count -ne [int]$ExpectPath) { throw 'Incorrect preview or migration PATH registration.' }
    $foreignEntries = @($state.path -split ';' | Where-Object { $_.TrimEnd('\') -ine (Join-Path $target 'bin') }) -join ';'
    if ($foreignEntries.TrimEnd(';') -cne $initialPath.TrimEnd(';')) { throw 'Unrelated PATH entry changed.' }
}

function Uninstall-Candidate([string]$Name, [hashtable]$Extras = @{}) {
    $code = '{' + $build.productCode + '}'
    if ((Get-ItemPropertyValue -LiteralPath $marker -Name ProductCode) -ine $code) {
        throw 'A different installer owns the target.'
    }
    Invoke-Msi $Name '/x' $code
    Assert-RelatedProduct
    $path = [string][Environment]::GetEnvironmentVariable('Path','User')
    if ($Extras.Count) {
        $remaining = Get-TreeState $target
        if ($remaining.Count -ne $Extras.Count) { throw 'Unrelated files missing or unexpected leftovers.' }
        foreach ($key in $Extras.Keys) { if ($remaining[$key] -cne $Extras[$key]) { throw 'Unrelated file changed.' } }
    } elseif (Test-Path -LiteralPath $target) { throw 'Installation directory was not removed.' }
    if ((Test-Path -LiteralPath $shortcut) -or
        $null -ne (Get-OptionalRegistryValue $marker 'ProductCode') -or
        $path.TrimEnd(';') -cne $initialPath.TrimEnd(';')) { throw 'Incomplete uninstall.' }
}

$template = Join-Path $Layout 'Package.wxs'
$payload = Join-Path $Layout 'msi'
$failureTemplate = Join-Path $qa 'failure.wxs'
$failure = Join-Path $qa 'failure.msi'
New-RollbackTemplate $template $failureTemplate
$failCode = [guid]::NewGuid().ToString('D').ToUpperInvariant()
Invoke-WixBuild $Layout $failureTemplate $Architecture $build.version $failCode $failure $payload
$python = (Get-Command python.exe -CommandType Application | Select-Object -First 1).Source
if (-not $lab) {
    $old = Join-Path $qa 'previous'
    $PreviousMsi = Join-Path $qa 'previous.msi'
    $priorTarget = if ($Architecture -eq 'x64') { 'x86_64-pc-windows-msvc' } else { 'aarch64-pc-windows-msvc' }
    Invoke-Checked $python @('-B', (Join-Path $PSScriptRoot 'previous.py'), $Layout, $priorTarget, $old)
    $priorCode = [guid]::NewGuid().ToString('D').ToUpperInvariant()
    Invoke-WixBuild $Layout $template $Architecture '2.1.40' $priorCode $PreviousMsi (Join-Path $old 'msi')
    $manifestFile = $installer + '.manifest.json'
    Assert-FileDigest $manifestFile
    $manifest = Get-PreviewManifest $Layout $build $installer
    if ([IO.File]::ReadAllText($manifestFile) -cne ($manifest | ConvertTo-Json -Compress)) {
        throw 'Update metadata disagrees with the compiled preview MSI.'
    }
    $oldWorker = Join-Path $old 'msi/CodeRim.UpdateWorker.exe'
    $negative = Join-Path $qa 'unsigned-refusal'
    $null = New-Item -ItemType Directory -Path $negative
    $unsignedFile = Join-Path $negative (Split-Path $installer -Leaf)
    Copy-Item -LiteralPath $installer -Destination $unsignedFile
    Copy-Item -LiteralPath $manifestFile -Destination ($unsignedFile + '.manifest.json')
    $unsigned = Invoke-Smoke $oldWorker @('--verify-preview-msi',$unsignedFile) 60 @{} 1 | ConvertFrom-Json
    if ($unsigned.publisherVerified -or $unsigned.installed) { throw 'An unsigned preview was accepted.' }
} else {
    # The archived legacy packager names each product by version and machine.
    $priorCode = & $python -c 'import uuid,sys; print(uuid.uuid5(uuid.UUID("ab0d9f06-26bd-4cae-9d30-de386b872e81"),"2.1.41-"+sys.argv[1]))' $Architecture
    if ($LASTEXITCODE -ne 0) { throw 'Could not calculate the archived MSI product code.' }
}

[xml]$wix = Get-Content -Raw -LiteralPath $template
$upgrade = '{' + $wix.Wix.Package.UpgradeCode + '}'
Assert-RelatedProduct
$engine = New-Object -ComObject WindowsInstaller.Installer
$previousVersion = if ($lab) { '2.1.41' } else { '2.1.40' }
foreach ($path in @($installer,$PreviousMsi,$failure)) {
    $database = $engine.OpenDatabase($path, 0)
    $summary = $engine.SummaryInformation($path, 0)
    $view = $database.OpenView('SELECT `Property`, `Value` FROM `Property`')
    $view.Execute()
    $values = @{}
    while ($entry = $view.Fetch()) { $values[$entry.StringData(1)] = $entry.StringData(2) }
    $view.Close()
    $version = if ($path -eq $PreviousMsi) { $previousVersion } else { $build.version }
    $code = if ($path -eq $PreviousMsi) { $priorCode } elseif ($path -eq $failure) { $failCode } else { $build.productCode }
    $reference = if ($path -eq $PreviousMsi -and -not $lab) { $old } else { $Layout }
    $metadata = Get-Content -Raw -LiteralPath (Join-Path $reference 'build.json') | ConvertFrom-Json
    $inventoryHash = Get-FileDigest (Join-Path $reference 'msi.inventory.json')
    Assert-MsiIdentity ($summary.Property(7)) $values $Architecture $version $upgrade ('{' + $code + '}') $wix.Wix.Package.Name $metadata.build $inventoryHash
}

if (-not $lab) {
    Test-ForeignPaths
    Test-LegacyReceipt
}
Invoke-Msi 'fresh' '/i' $installer
Assert-Installed
$null = Invoke-Smoke (Join-Path $target 'CodeRim.exe') @('--self-test') 30 @{ CODERIM_PREVIEW_DATA_DIR = $qa }
$freshTotals = Invoke-DesktopFlow (Join-Path $target 'CodeRim.exe') (Join-Path $target 'CodeRimCLI.exe') $qa
$profiles = @(Get-ChildItem -LiteralPath $qa -Directory -Filter 'flow-*')
if ($profiles.Count -ne 1) { throw 'Missing isolated user profile.' }
$protectedProfile = $profiles[0].FullName
$protectedState = (Get-TreeState $protectedProfile) | ConvertTo-Json -Compress
if (-not $lab) { New-PreviewStartup $ownedStartup }
Uninstall-Candidate 'remove-fresh'
Assert-Startup $null
if (-not $lab) {
    Invoke-Msi 'path-opt-in' '/i' $installer 0 @('ADDLOCAL=Application,CommandLine')
    Assert-Installed $true
    # The registry assertion above checks the real user PATH. Limit this
    # child's PATH to the verified preview installation directory.
    $aliasEnv = @{ PATH = Join-Path $target 'bin'; PATHEXT = '.CMD'; CODERIM_PREVIEW_DATA_DIR = $qa }
    $cmd = Join-Path ([Environment]::SystemDirectory) 'cmd.exe'
    if ((Invoke-Smoke $cmd @('/D','/C','coderim-preview','version') 30 $aliasEnv) -notlike "*$($build.build)*") {
        throw 'The opt-in CLI alias did not launch the packaged binary.'
    }
    $foreignStartup = '"' + (Join-Path $qa 'other-application.exe') + '"'
    New-PreviewStartup $foreignStartup
    Uninstall-Candidate 'remove-path-opt-in'
    Assert-Startup $foreignStartup
    Remove-ItemProperty -LiteralPath $runKey -Name $previewName
}
if ($lab) {
    Invoke-Msi 'previous' '/i' $PreviousMsi
} else {
    # Opt in only on the previous MSI. Upgrading through the same command
    # as the worker must migrate the choice without a second ADDLOCAL.
    Invoke-Msi 'previous' '/i' $PreviousMsi 0 @('ADDLOCAL=Application,CommandLine')
}
if (-not $lab) {
    $prior = Join-Path $old 'msi.inventory.json'
    $priorCheck = Invoke-Smoke $oldWorker @('--inspect-payload',$prior,$target) | ConvertFrom-Json
    if (-not $priorCheck.matchesInventory) { throw 'Unexpected previous installation or architecture.' }
    $versionInfo = [Diagnostics.FileVersionInfo]::GetVersionInfo((Join-Path $target 'CodeRim.exe'))
    if ($versionInfo.FileVersion -cne '2.1.40.0' -or $versionInfo.ProductVersion -cne '2.1.40-rust.1') {
        throw 'The old GUI did not contain the previous file and product versions.'
    }
    New-PreviewStartup $ownedStartup
}
$before = Read-MsiState
if ($before.version -cne $previousVersion) { throw 'Incorrect initial fixture registration.' }
if (-not $lab -and @($before.path -split ';' | Where-Object { $_.TrimEnd('\') -ieq (Join-Path $target 'bin') }).Count -ne 1) {
    throw 'The previous fixture did not opt in to the CLI path.'
}
Invoke-Msi 'rollback' '/i' $failure 1603
Assert-InjectedRollback 'rollback'
Assert-SameState $before
if ($InteractivePreviewSignature) {
    Invoke-ApprovedPreview $InteractivePreviewSignature
} else {
    Invoke-Msi 'upgrade' '/i' $installer
}
Assert-Installed $true
$current = Read-MsiState
if (-not $lab) {
    Assert-Startup $ownedStartup
    foreach ($name in @('CodeRim.exe','CodeRimCLI.exe','coderim-claude-bridge.exe','CodeRim.UpdateWorker.exe','CodeRim.install.json','CodeRim.bootstrap.json')) {
        if ($before.files[$name] -ceq $current.files[$name]) { throw "Previous fixture was not replaced: $name" }
    }
    Invoke-Msi 'downgrade-rejected' '/i' $PreviousMsi 1603
    Assert-SameState $current
    # This has another ProductCode at the exact same X.Y.Z-rust.N. It must
    # fail before InstallInitialize, not at the later injected QaFail.
    Invoke-Msi 'same-revision-refused' '/i' $failure 1603
    Assert-LaunchRefusal 'same-revision-refused' 'Another build of this preview version is installed.'
    Assert-SameState $current
}
# Remove one verified fixture-owned file to require a real repair.
$cli = Join-Path $target 'CodeRimCLI.exe'
if ((Get-FileDigest $cli) -cne (Get-FileDigest (Join-Path $payload 'CodeRimCLI.exe'))) {
    throw 'A foreign executable occupies the fixture path.'
}
Remove-Item -LiteralPath $cli
Invoke-Msi 'repair' '/fvamus' $installer
Assert-Installed $true
1..2 | ForEach-Object {
    $null = Invoke-Smoke (Join-Path $target 'CodeRim.exe') @('--self-test') 30 @{ CODERIM_PREVIEW_DATA_DIR = $qa }
    if ((Invoke-Smoke $cli @('version')) -notlike "*$($build.build)*") { throw 'Wrong installed CLI.' }
}
$repairedTotals = Invoke-DesktopFlow (Join-Path $target 'CodeRim.exe') $cli $qa
Uninstall-Candidate 'uninstall'
Assert-Startup $null
if (-not $lab) { Test-PortableAdoption $old }
Assert-ProtectedProfile
[ordered]@{
    package = $build.packageStem
    architecture = $Architecture
    osBuild = [Environment]::OSVersion.Version.Build
    msiSha256 = Get-FileDigest $installer
    zipSha256 = Get-FileDigest (Join-Path $Layout ($build.packageStem + '.zip'))
    previousVersion = $previousVersion
    previousSha256 = Get-FileDigest $PreviousMsi
    actualLegacyInstaller = $lab
    cliPathOptInTested = -not $lab
    previousArchitectureVerified = $true
    previousBinariesChanged = -not $lab
    startupOwnershipTested = -not $lab
    portableUpgradeTested = -not $lab
    managedZipRefusalTested = -not $lab
    foreignPathsPreserved = -not $lab
    revisionReplayRefused = -not $lab
    unsignedUpdateRefused = -not $lab
    profilePreserved = $true
    restartMode = if ($InteractivePreviewSignature) { 'approved-handoff' } else { 'manual-smoke' }
    automaticRestartVerified = [bool]$InteractivePreviewSignature
    signedManifestVerified = [bool]$InteractivePreviewSignature
    freshFlowTotals = $freshTotals
    repairedFlowTotals = $repairedTotals
    passed = @('fresh','rollback-after-install-execute','upgrade','repair','relaunch','uninstall')
    publisherVerified = $false
} | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $qa 'installer.json') -Encoding utf8NoBOM
Write-Host "Completed isolated MSI test. Keep installer.json and restrict raw logs to the test machine."
