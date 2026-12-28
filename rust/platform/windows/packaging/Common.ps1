#requires -Version 7.2
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$Workspace = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../../..')).Path
$Repository = Split-Path -Parent $Workspace

function Assert-NativeWindows([string]$Architecture) {
    $runtime = [System.Runtime.InteropServices.RuntimeInformation]
    if (-not $IsWindows -or [Environment]::OSVersion.Version.Build -lt 22000 -or
        $runtime::OSArchitecture.ToString() -ine $Architecture -or
        $runtime::ProcessArchitecture.ToString() -ine $Architecture) {
        throw "Requires native Windows 11 and native PowerShell on $Architecture."
    }
}

function Invoke-Checked([string]$File, [string[]]$Arguments) {
    & $File @Arguments | Out-Host
    if ($LASTEXITCODE -ne 0) { throw "$File failed with exit code $LASTEXITCODE." }
}

function Invoke-HostPackager([string[]]$Arguments) {
    Push-Location -LiteralPath $Workspace
    try {
        Invoke-Checked 'cargo' (@('run','--locked','--release','--features','packaging','-p',
            'coderim-update-worker','--bin','coderim-windows-package','--') + $Arguments)
    } finally { Pop-Location }
}

function Get-Layout([string]$Directory, [string]$Architecture) {
    Invoke-HostPackager @('verify', $Directory)
    $metadata = Get-Content -Raw -LiteralPath (Join-Path $Directory 'build.json') | ConvertFrom-Json
    if ($Architecture -cne $metadata.architecture) { throw 'Incorrect architecture for this layout.' }
    [xml]$payload = Get-Content -Raw -LiteralPath (Join-Path $Directory 'Payload.wxs')
    [xml]$package = Get-Content -Raw -LiteralPath (Join-Path $Directory 'Package.wxs')
    [xml]$store = Get-Content -Raw -LiteralPath (Join-Path $Directory 'msix/AppxManifest.xml')
    $inventory = Get-Content -Raw -LiteralPath (Join-Path $Directory 'msi.inventory.json') | ConvertFrom-Json
    $components = @($payload.Wix.Fragment.ComponentGroup.Component)
    if ($components.Count -ne $inventory.files.Count -or
        @($components.Guid | Sort-Object -Unique).Count -ne $components.Count -or
        @($components.File.Id | Where-Object { $_ -ceq 'AppExecutable' }).Count -ne 1 -or
        $package.Wix.Package.Scope -cne 'perUser' -or
        $package.Wix.Package.MajorUpgrade.Schedule -cne 'afterInstallInitialize' -or
        $store.Package.Identity.ProcessorArchitecture -cne $Architecture -or
        $store.Package.Identity.Version -cne ($metadata.version + '.0')) {
        throw 'WiX or Store manifest mismatch.'
    }
    return $metadata
}

function Get-FileDigest([string]$Path) {
    return (Get-FileHash -Algorithm SHA256 -LiteralPath $Path).Hash.ToLowerInvariant()
}

function Write-FileDigest([string]$Path) {
    $text = (Get-FileDigest $Path) + '  ' + (Split-Path $Path -Leaf) + [char]10
    [IO.File]::WriteAllText(($Path + '.sha256'), $text)
}

function Assert-FileDigest([string]$Path) {
    $text = (Get-FileDigest $Path) + '  ' + (Split-Path $Path -Leaf) + [char]10
    if ([IO.File]::ReadAllText(($Path + '.sha256')) -cne $text) { throw 'Candidate checksum changed.' }
}

function Get-WixTool {
    $path = (Get-Command wix.exe -CommandType Application -ErrorAction Stop | Select-Object -First 1).Source
    $version = & $path --version
    if ($LASTEXITCODE -ne 0 -or $version -notmatch '^5\.0\.2(?:[+\s]|$)') { throw 'Requires WiX 5.0.2.' }
    return $path
}

function Get-PreviewRevisionOrder([string]$BuildName, [string]$Version) {
    if ($BuildName -cnotmatch '^([0-9]+\.[0-9]+\.[0-9]+)-rust\.([1-9][0-9]*)$' -or $Matches[1] -cne $Version) {
        throw 'Invalid preview build or base version.'
    }
    # MSI compares two non-numeric strings. Keep unsigned revision order
    # across digit boundaries, including values outside signed integer range.
    return 'R' + ([uint32]$Matches[2]).ToString('D10', [Globalization.CultureInfo]::InvariantCulture)
}

function Invoke-WixBuild(
    [string]$Layout, [string]$Template, [string]$Architecture, [string]$Version,
    [string]$ProductCode, [string]$Output, [string]$PublishRoot
) {
    if (Test-Path -LiteralPath $Output) { throw "Output already exists: $Output" }
    $source = Split-Path -Parent $PublishRoot
    $build = Get-Content -Raw -LiteralPath (Join-Path $source 'build.json') | ConvertFrom-Json
    if ($build.version -cne $Version -or $build.architecture -cne $Architecture) { throw 'Mismatched WiX version or architecture.' }
    $parameters = @()
    if ($build.channel -ceq 'preview') {
        $native = if ($Architecture -ceq 'x64') { 'AMD64' } else { 'ARM64' }
        $inventory = Get-FileDigest (Join-Path $source 'msi.inventory.json')
        $order = Get-PreviewRevisionOrder $build.build $Version
        $parameters = @('-d', "PreviewBuild=$($build.build)", '-d', "PreviewInventory=$inventory",
                        '-d', "NativeProcessor=$native", '-d', "PreviewRevisionOrder=$order")
    }
    Invoke-Checked (Get-WixTool) (@('build', $Template, (Join-Path $Layout 'Payload.wxs'),
        '-arch', $Architecture, '-d', "Version=$Version", '-d', "ProductCode=$ProductCode",
        '-d', ('IconFile=' + (Join-Path $PublishRoot 'Assets/CodeRim.ico')),
        '-d', "PublishRoot=$PublishRoot", '-o', $Output) + $parameters)
    Write-FileDigest $Output
}

function Assert-MsiIdentity(
    [string]$TemplateSummary, [hashtable]$Values, [string]$Architecture, [string]$Version,
    [string]$Upgrade, [string]$Code, [string]$Name, [string]$BuildName, [string]$Inventory
) {
    $machine = ($TemplateSummary -split ';')[0]
    if ($machine -ine $Architecture -or
        $Values.ProductVersion -cne $Version -or $Values.ProductName -cne $Name -or
        $Values.UpgradeCode -ine $Upgrade -or $Values.ProductCode -ine $Code -or
        $Code -notmatch '^\{[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\}$') {
        throw 'MSI product, channel, version or architecture mismatch.'
    }
    if ($Name -ceq 'CodeRim Rust Preview' -and
        ($Values.PreviewBuild -cne $BuildName -or $Inventory -cnotmatch '^[0-9a-f]{64}$' -or
         $Values.PreviewRevisionOrder -cne (Get-PreviewRevisionOrder $BuildName $Version) -or
         $Values.PreviewInventory -cne $Inventory)) {
        throw 'The MSI preview version or file inventory does not match the selected image.'
    }
}

function Get-PreviewManifest([string]$Directory, $Build, [string]$Msi) {
    $leaf = Split-Path -Leaf $Msi
    $null = Get-PreviewRevisionOrder $Build.build $Build.version
    if ($Build.channel -cne 'preview' -or $Build.architecture -cnotin @('arm64','x64') -or
        $leaf -cne "CodeRim-Rust-Windows-$($Build.build)-$($Build.architecture)-preview-Setup.msi") {
        throw 'Invalid preview manifest source.'
    }
    $size = (Get-Item -LiteralPath $Msi).Length
    if ($size -lt 1 -or $size -gt 536870912) { throw 'Unexpected preview MSI size.' }
    return [ordered]@{
        schema = 2
        product = 'CodeRim.Windows.RustPreview'
        version = $Build.version
        build = $Build.build
        architecture = $Build.architecture
        file = $leaf
        size = $size
        sha256 = Get-FileDigest $Msi
        productCode = '{' + $Build.productCode.ToUpperInvariant() + '}'
        inventorySha256 = Get-FileDigest (Join-Path $Directory 'msi.inventory.json')
    }
}

# Read the actual Installer database on the build host. This step requires
# neither interactive Explorer nor an installation. File hashes are checked
# separately after extraction by Windows Installer in test-installer.ps1.
function Assert-CompiledMsi([string]$Msi, [string]$Directory, $Build) {
    Assert-FileDigest $Msi
    [xml]$template = Get-Content -Raw -LiteralPath (Join-Path $Directory 'Package.wxs')
    [xml]$payload = Get-Content -Raw -LiteralPath (Join-Path $Directory 'Payload.wxs')
    $spec = Get-Content -Raw -LiteralPath (Join-Path $Directory 'msi.inventory.json') | ConvertFrom-Json
    $items = @{}
    foreach ($item in $spec.files) { $items[$item.path] = $item }
    $expected = @{}
    foreach ($component in $payload.Wix.Fragment.ComponentGroup.Component) {
        $path = $component.File.Source.Replace('$(var.PublishRoot)\','').Replace('\','/')
        if (-not $items.ContainsKey($path)) { throw 'Unknown MSI payload input.' }
        $expected[$component.File.Id] = @{
            id = $component.Id
            name = $path.Split('/')[-1]
            bytes = $items[$path].size
        }
    }
    $engine = New-Object -ComObject WindowsInstaller.Installer
    $database = $engine.OpenDatabase($Msi, 0)
    $summary = $engine.SummaryInformation($Msi, 0)
    if (($summary.Property(7) -split ';')[0] -ine $Build.architecture) {
        throw 'MSI Template Summary has the wrong target architecture.'
    }
    $view = $database.OpenView('SELECT `Property`, `Value` FROM `Property`')
    try {
        $view.Execute()
        $values = @{}
        while ($item = $view.Fetch()) { $values[$item.StringData(1)] = $item.StringData(2) }
        $upgrade = '{' + $template.Wix.Package.UpgradeCode + '}'
        $code = '{' + $Build.productCode + '}'
        $inventory = Get-FileDigest (Join-Path $Directory 'msi.inventory.json')
        Assert-MsiIdentity ($summary.Property(7)) $values $Build.architecture $Build.version $upgrade $code $template.Wix.Package.Name $Build.build $inventory
    } finally { $view.Close() }
    $view = $database.OpenView('SELECT `File`, `Component_`, `FileName`, `FileSize` FROM `File`')
    try {
        $view.Execute()
        while ($item = $view.Fetch()) {
            $key = $item.StringData(1)
            $metadata = $expected[$key]
            if (-not $metadata -or $item.StringData(2) -cne $metadata.id -or
                $item.StringData(3).Split('|')[-1] -cne $metadata.name -or
                $item.IntegerData(4) -ne $metadata.bytes) { throw "Incorrect MSI file row $key." }
            $expected.Remove($key)
        }
        if ($expected.Count) { throw 'Missing compiled MSI payload files.' }
    } finally { $view.Close() }
    $view = $database.OpenView('SELECT `Cabinet` FROM `Media`')
    try {
        $view.Execute()
        $count = 0
        while ($item = $view.Fetch()) {
            if (-not $item.StringData(1).StartsWith('#')) { throw 'External MSI media is not supported.' }
            $count++
        }
        if (-not $count) { throw 'No embedded MSI media.' }
    } finally { $view.Close() }
    Write-Host "Checked compiled MSI identity, architecture, $($items.Count) file rows and embedded cabinets."
}

# Only bounded smoke tests we start ourselves may be stopped. Never terminate MSI.
function Invoke-Smoke(
    [string]$File, [string[]]$Arguments, [int]$Timeout = 60, [hashtable]$Environment = @{},
    [int]$Expected = 0
) {
    $settings = [Diagnostics.ProcessStartInfo]::new($File)
    $settings.UseShellExecute = $false
    foreach ($item in $Arguments) { $settings.ArgumentList.Add($item) }
    foreach ($key in $Environment.Keys) { $settings.Environment[$key] = $Environment[$key] }
    $settings.RedirectStandardOutput = $true
    $settings.RedirectStandardError = $true
    $settings.StandardOutputEncoding = [Text.Encoding]::UTF8
    $settings.StandardErrorEncoding = [Text.Encoding]::UTF8
    $process = [Diagnostics.Process]::Start($settings)
    try {
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit(1000 * $Timeout)) {
            $process.Kill($true)
            throw 'Timed out running the smoke test.'
        }
        if ($process.ExitCode -ne $Expected) {
            throw "Smoke test failed with exit $($process.ExitCode). $($stderr.Result)"
        }
        return $stdout.Result
    } finally { $process.Dispose() }
}

# Exercise the native provider controls. The desktop must create a fresh
# synthetic database, refuse to reuse it, and expose the same totals to CLI.
function Invoke-DesktopFlow([string]$App, [string]$Cli, [string]$Evidence) {
    $flow = Join-Path (Resolve-Path -LiteralPath $Evidence).Path ('flow-' + [guid]::NewGuid().ToString('N'))
    $flowEnv = @{ CODERIM_PREVIEW_DATA_DIR = $flow }
    $null = Invoke-Smoke $App @('--self-test-flow', $flow) 90 $flowEnv
    $snapshot = Join-Path $flow 'snapshot.json'
    $digest = Get-FileDigest $snapshot
    $null = Invoke-Smoke $App @('--self-test-flow', $flow) 30 $flowEnv 1
    if ((Get-FileDigest $snapshot) -cne $digest) { throw 'Desktop rewrote an existing fixture.' }
    $observed = [ordered]@{}
    $expected = [ordered]@{ codex = 1200; claude = 200 }
    foreach ($id in $expected.Keys) {
        $query = @('tokens', '--provider', $id, '--period', 'all-time', '--format', 'json')
        $response = Invoke-Smoke $Cli $query 30 $flowEnv | ConvertFrom-Json
        if ($response.schemaVersion -ne 1 -or $response.providers.Count -ne 1 -or
            $response.providers[0].id -cne $id) { throw "Unexpected CLI snapshot for $id." }
        $observed[$id] = $response.providers[0].localUsage.totals.'all-time'.totalTokens
        if ($observed[$id] -ne $expected[$id]) { throw "Unexpected all-time total for $id." }
    }
    return $observed
}

# Build this only inside the QA directory. InstallExecute applies changes within
# the transaction before this intentional failure tests the MSI rollback log.
function New-RollbackTemplate([string]$Source, [string]$Destination) {
    [xml]$xml = Get-Content -Raw -LiteralPath $Source
    $package = $xml.Wix.Package
    $ns = $package.NamespaceURI
    $action = $xml.CreateElement('CustomAction', $ns)
    $action.SetAttribute('Id','QaFail')
    $action.SetAttribute('Error','Intentional QA rollback fixture')
    $null = $package.AppendChild($action)
    $sequence = $package.SelectSingleNode("./*[local-name()='InstallExecuteSequence']")
    if ($null -eq $sequence) {
        $sequence = $package.AppendChild($xml.CreateElement('InstallExecuteSequence', $ns))
    }
    $execute = $xml.CreateElement('InstallExecute', $ns)
    $execute.SetAttribute('Before','InstallFinalize')
    $null = $sequence.AppendChild($execute)
    $call = $xml.CreateElement('Custom', $ns)
    $call.SetAttribute('Action','QaFail')
    $call.SetAttribute('After','InstallExecute')
    $call.SetAttribute('Condition','1')
    $null = $sequence.AppendChild($call)
    $xml.Save($Destination)
}
