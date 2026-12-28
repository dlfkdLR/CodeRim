# Only test-installer.ps1 calls the mutating routines, on a disposable VM.
# This file is also sourced on non-Windows hosts for pure policy tests.
function Get-TreeState([string]$Directory) {
    $files = [ordered]@{}
    foreach ($file in (Get-ChildItem -File -LiteralPath $Directory -Recurse -Force | Sort-Object FullName)) {
        if ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Unexpected linked fixture.' }
        $key = [IO.Path]::GetRelativePath($Directory, $file.FullName).Replace('\','/')
        $files[$key] = Get-FileDigest $file.FullName
    }
    return $files
}

function Assert-TrackedFiles([string]$Directory, [string]$Inventory, [hashtable]$Extras = @{}) {
    $files = Get-TreeState $Directory
    $spec = Get-Content -Raw -LiteralPath $Inventory | ConvertFrom-Json
    foreach ($item in $spec.files) {
        if ($files[$item.path] -cne $item.sha256) { throw "Missing or changed installed file $($item.path)" }
        $files.Remove($item.path)
    }
    foreach ($key in $Extras.Keys) {
        if ($files[$key] -cne $Extras[$key]) { throw 'Unrelated file changed during the transaction.' }
        $files.Remove($key)
    }
    if ($files.Count) { throw 'Unexpected leftover file.' }
}

function Assert-ProtectedProfile {
    if ($protectedProfile) {
        $current = (Get-TreeState $protectedProfile) | ConvertTo-Json -Compress
        if ($current -cne $protectedState) { throw 'The synthetic profile changed during installation.' }
    }
}

function Get-OptionalRegistryValue([string]$Key, [string]$Name) {
    # Get-ItemPropertyValue throws for an absent value even with SilentlyContinue.
    # Preserve empty strings as occupied values and propagate registry read errors.
    if (-not (Test-Path -LiteralPath $Key)) { return $null }
    $values = Get-ItemProperty -LiteralPath $Key
    if ($null -eq $values) { return $null }
    $entry = $values.PSObject.Properties[$Name]
    if ($null -eq $entry) { return $null }
    if ($entry.Value -isnot [string]) { throw "Unexpected registry value type for $Name." }
    return $entry.Value
}

function Read-PreviewStartup {
    return Get-OptionalRegistryValue $runKey $previewName
}

function Assert-FixtureHost {
    if (-not $DisposableHost -or $env:CI -ine 'true' -or $lab -or $folderName -cne 'CodeRim-Rust-Preview') {
        throw 'Preview fixture creation requires an isolated disposable preview host.'
    }
}

function New-PreviewStartup([string]$Command) {
    Assert-FixtureHost
    if ($null -ne (Read-PreviewStartup)) { throw 'The preview startup value is occupied.' }
    if (-not (Test-Path -LiteralPath $runKey)) { $null = New-Item -Path $runKey }
    $null = New-ItemProperty -LiteralPath $runKey -Name $previewName -Value $Command -PropertyType String
    if ((Read-PreviewStartup) -cne $Command) { throw 'Startup fixture creation failed.' }
}

function Assert-Startup($Expected) {
    if ((Read-PreviewStartup) -cne $Expected) { throw 'Incorrect preview startup ownership or rollback.' }
}

function Assert-LaunchRefusal([string]$Label, [string]$Reason) {
    $log = Get-Content -Raw -LiteralPath (Join-Path $qa ($Label + '.log'))
    if (-not $log.Contains($Reason) -or $log -match 'Action start [^\r\n]*: InstallInitialize\.') {
        throw "The MSI did not reject $Label at the expected launch condition."
    }
}

function Test-ForeignPaths {
    Assert-FixtureHost
    if ((Test-Path -LiteralPath $target) -or (Test-Path -LiteralPath $shortcut)) {
        throw 'Foreign path checks require an empty disposable fixture.'
    }
    $reason = 'The preview folder or shortcut is already in use.'
    $bin = Join-Path $target 'bin'
    $null = New-Item -ItemType Directory -Path $bin
    $foreign = Join-Path $target 'CodeRim.exe'
    $bootstrap = Join-Path $target 'CodeRim.bootstrap.json'
    $alias = Join-Path $bin 'coderim.cmd'
    [IO.File]::WriteAllText($foreign,'not an executable, not owned by preview')
    [IO.File]::WriteAllText($bootstrap,'{}')
    [IO.File]::WriteAllText($alias,'unrelated alias')
    $expected = (Get-TreeState $target) | ConvertTo-Json -Compress
    Invoke-Msi 'foreign-file-refused' '/i' $installer 1603
    Assert-LaunchRefusal 'foreign-file-refused' $reason
    if (((Get-TreeState $target) | ConvertTo-Json -Compress) -cne $expected -or (Test-Path -LiteralPath $marker) -or
        (Test-Path -LiteralPath $shortcut)) { throw 'Unowned file changed.' }
    [IO.File]::Delete($alias)
    [IO.Directory]::Delete($bin)
    [IO.File]::Delete($bootstrap)
    [IO.File]::Delete($foreign)
    [IO.Directory]::Delete($target)
    [IO.File]::WriteAllText($shortcut,'unrelated start menu shortcut')
    $expected = Get-FileDigest $shortcut
    Invoke-Msi 'foreign-shortcut-refused' '/i' $installer 1603
    Assert-LaunchRefusal 'foreign-shortcut-refused' $reason
    if ((Get-FileDigest $shortcut) -cne $expected -or (Test-Path -LiteralPath $marker) -or
        (Test-Path -LiteralPath $target)) { throw 'Unowned shortcut changed.' }
    [IO.File]::Delete($shortcut)
}

function Test-LegacyReceipt {
    Assert-FixtureHost
    $receipt = Join-Path $target '.coderim-install.json'
    $null = New-Item -ItemType Directory -Path (Join-Path $target 'bin')
    # Keep all portable markers present. The managed ZIP rule must win
    # independently of the refusal of unrecognized installation folders.
    $names = @('CodeRim.exe','CodeRim.bootstrap.json','bin/coderim-preview.cmd')
    foreach ($name in $names) { Copy-Item -LiteralPath (Join-Path $Layout "portable/$name") -Destination (Join-Path $target $name) }
    [IO.File]::WriteAllText($receipt,'synthetic managed ZIP receipt')
    $expected = (Get-TreeState $target) | ConvertTo-Json -Compress
    Invoke-Msi 'signed-zip-refused' '/i' $installer 1603
    Assert-LaunchRefusal 'signed-zip-refused' 'This directory belongs to a managed ZIP installation.'
    if (((Get-TreeState $target) | ConvertTo-Json -Compress) -cne $expected -or
        (Test-Path -LiteralPath $marker) -or (Test-Path -LiteralPath $shortcut) -or
        [string][Environment]::GetEnvironmentVariable('Path','User') -cne $initialPath) {
        throw 'Managed ZIP refusal did not leave the existing installation intact.'
    }
    [IO.File]::Delete($receipt)
    foreach ($name in $names) { [IO.File]::Delete((Join-Path $target $name)) }
    [IO.Directory]::Delete((Join-Path $target 'bin'))
    [IO.Directory]::Delete($target)
}

function Assert-InjectedRollback([string]$Label) {
    $log = Get-Content -Raw -LiteralPath (Join-Path $qa ($Label + '.log'))
    $evidence = @('Intentional QA rollback fixture','Action start [^\r\n]*: QaFail\.',
        'Action ended [^\r\n]*: InstallExecute\. Return value 1\.', 'Action start [^\r\n]*: InstallFiles\.',
        'ScriptType=2','Executing op: FileCopy\(SourceName=[^\r\n]*\.rbf')
    if ($Label -ceq 'rollback') { $evidence += 'Action start [^\r\n]*: RemoveExistingProducts\.' }
    foreach ($needle in $evidence) {
        if ($log -notmatch $needle) { throw "Rollback evidence missing $needle" }
    }
}

function Test-PortableAdoption([string]$PreviousRoot) {
    Assert-FixtureHost
    if ((Test-Path -LiteralPath $target) -or (Test-Path -LiteralPath $shortcut) -or $null -ne (Read-PreviewStartup)) {
        throw 'Portable fixture requires a fresh preview directory.'
    }
    $portable = Join-Path $qa 'previous-portable'
    Copy-Item -LiteralPath (Join-Path $PreviousRoot 'msi') -Destination $portable -Recurse
    [IO.File]::Delete((Join-Path $portable 'CodeRim.install.json'))
    $archive = Join-Path $qa 'previous.zip'
    [IO.Compression.ZipFile]::CreateFromDirectory($portable, $archive)
    [IO.Compression.ZipFile]::ExtractToDirectory($archive, $target)
    $unowned = Join-Path $target 'existing-user-notes.txt'
    [IO.File]::WriteAllText($unowned, 'unowned settings retained across upgrade and uninstall')
    $extras = @{ 'existing-user-notes.txt' = Get-FileDigest $unowned }
    $before = (Get-TreeState $target) | ConvertTo-Json -Compress
    $shell = New-Object -ComObject WScript.Shell
    $link = $shell.CreateShortcut($shortcut)
    $link.TargetPath = Join-Path $target 'CodeRim.exe'
    $link.Save()
    $shortcutHash = Get-FileDigest $shortcut
    New-PreviewStartup $ownedStartup
    $currentPath = [string][Environment]::GetEnvironmentVariable('Path','User')
    if ($currentPath.TrimEnd(';') -cne $initialPath.TrimEnd(';')) { throw 'Unrelated PATH changed.' }
    $portablePath = ($currentPath.TrimEnd(';') + ';' + (Join-Path $target 'bin')).TrimStart(';')
    [Environment]::SetEnvironmentVariable('Path',$portablePath,'User')
    Invoke-Msi 'portable-rollback' '/i' $failure 1603 @('ADDLOCAL=Application,CommandLine')
    Assert-InjectedRollback 'portable-rollback'
    if (((Get-TreeState $target) | ConvertTo-Json -Compress) -cne $before -or
        (Get-FileDigest $shortcut) -cne $shortcutHash -or
        $null -ne (Get-OptionalRegistryValue $marker 'ProductCode') -or
        [string][Environment]::GetEnvironmentVariable('Path','User') -cne $portablePath) {
        throw 'Failed MSI adoption changed a portable file, shortcut, registration or PATH.'
    }
    Assert-Startup $ownedStartup
    Invoke-Msi 'portable-adopt' '/i' $installer 0 @('ADDLOCAL=Application,CommandLine')
    Assert-Installed $true $extras
    Assert-Startup $ownedStartup
    Invoke-Msi 'portable-repair' '/fvamus' $installer
    Assert-Installed $true $extras
    Assert-Startup $ownedStartup
    Uninstall-Candidate 'portable-uninstall' $extras
    Assert-Startup $null
    if ((Get-FileDigest $unowned) -cne $extras['existing-user-notes.txt']) { throw 'User file was not preserved.' }
    # The disposable test owns this single known fixture. Never recursively
    # delete an installation directory or clean up an unrecognized file.
    [IO.File]::Delete($unowned)
    [IO.Directory]::Delete($target)
}

# Optional signed VM journey. The native GUI obtains consent twice through
# its ordinary controls. Never simulate consent or embed a replacement key.
function Invoke-ApprovedPreview([string]$Signature) {
    Assert-FixtureHost
    $approved = Join-Path $qa 'signed-preview'
    $null = New-Item -ItemType Directory -Path $approved
    $candidate = Join-Path $approved (Split-Path $installer -Leaf)
    Copy-Item -LiteralPath $installer -Destination $candidate
    Copy-Item -LiteralPath ($installer + '.manifest.json') -Destination ($candidate + '.manifest.json')
    Copy-Item -LiteralPath $Signature -Destination ($candidate + '.manifest.sig')
    $preflight = Invoke-Smoke $oldWorker @('--verify-preview-msi', $candidate) 60 @{} 0 | ConvertFrom-Json
    if (-not $preflight.publisherVerified -or $preflight.installed) { throw 'Publisher or preview identity check failed.' }
    $updates = Join-Path (Split-Path -Parent $target) '.CodeRimRustPreviewUpdate'
    if (Test-Path -LiteralPath $updates) { throw 'Use a fresh preview handoff VM.' }
    $data = Join-Path $qa 'signed-profile'
    $null = New-Item -ItemType Directory -Path $data
    $start = [Diagnostics.ProcessStartInfo]::new((Join-Path $target 'CodeRim.exe'))
    $start.UseShellExecute = $false
    $start.Environment['CODERIM_PREVIEW_DATA_DIR'] = $data
    $start.Environment['CODERIM_DATA_DIR'] = $data
    Write-Host 'In the isolated preview, open Check for Updates, choose a local MSI, then select the verified MSI and approve restart.'
    Write-Host $candidate
    $parentProcess = [Diagnostics.Process]::Start($start)
    try {
        if (-not $parentProcess.WaitForExit(240000) -or $parentProcess.ExitCode -ne 0) {
            throw 'The previous preview did not complete a clean handoff.'
        }
    } finally { $parentProcess.Dispose() }
    $deadline = [DateTime]::UtcNow.AddMinutes(5)
    $results = Join-Path $updates 'Results'
    do {
        $files = @(Get-ChildItem -LiteralPath $results -Filter 'msi-*.json' -File -ErrorAction SilentlyContinue)
        if ($files.Count -ne 0) { break }
        Start-Sleep -Milliseconds 250
    } while ([DateTime]::UtcNow -lt $deadline)
    if ($files.Count -ne 1 -or $files[0].Name -cnotmatch '^msi-([a-f0-9]{32})\.json$') {
        throw 'Missing or ambiguous preview update results. Do not rerun the installer.'
    }
    $id = $Matches[1]
    $operation = Join-Path $updates "Launchers/$id"
    $report = Get-Content -Raw -LiteralPath $files[0].FullName | ConvertFrom-Json
    $checkpoint = Get-Content -Raw -LiteralPath (Join-Path $operation 'install-result.json') | ConvertFrom-Json
    if ($report.Status -ne 0 -or $report.InstallStatus -ne 0 -or $report.ExitCode -ne 0 -or
        $report.Restart -cne 'Started' -or $checkpoint.Restart -cne 'Pending' -or
        (Get-FileDigest (Join-Path $operation 'completion.json')) -cne (Get-FileDigest $files[0].FullName)) {
        throw 'Installation, restart or receipt verification failed.'
    }
    foreach ($step in @('ready','confirmed','installing')) {
        if ([IO.File]::ReadAllText((Join-Path $operation $step)) -cne $id) { throw 'Unmatched update operation.' }
    }
    $expectedPid = [int][IO.File]::ReadAllText((Join-Path $operation 'started'))
    $running = @(Get-Process -Name 'CodeRim' -ErrorAction SilentlyContinue |
        Where-Object { $_.Path -ieq (Join-Path $target 'CodeRim.exe') })
    if ($running.Count -ne 1 -or $running[0].Id -ne $expectedPid -or $running[0].HasExited -or
        $running[0].MainModule.FileVersionInfo.ProductVersion -cne $build.build) {
        throw 'Exactly one initialized instance of the candidate must have reopened.'
    }
    Assert-Installed $true
    Assert-ProtectedProfile
    Write-Host 'The updated preview initialized. Quit it from the tray to continue the isolated repair and uninstall checks.'
    if (-not $running[0].WaitForExit(120000) -or $running[0].ExitCode -ne 0) { throw 'The reopened preview did not quit cleanly.' }
}
