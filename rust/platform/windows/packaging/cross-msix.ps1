#requires -Version 7.2
# Cross-check with Microsoft's open-source packaging SDK. This leaves the
# Windows MakeAppx input and output locations untouched.
param(
    [Parameter(Mandatory)][ValidateSet('x64','arm64')][string]$Architecture,
    [Parameter(Mandatory)][string]$Layout,
    [Parameter(Mandatory)][string]$MakeMsix
)
. (Join-Path $PSScriptRoot 'Common.ps1')
$Layout = (Resolve-Path -LiteralPath $Layout).Path
$MakeMsix = (Resolve-Path -LiteralPath $MakeMsix).Path
$build = Get-Layout $Layout $Architecture
if ($build.channel -cne 'preview') { throw 'Only isolated preview layouts are supported.' }
$output = Join-Path $Layout 'msix-sdk'
if (Test-Path -LiteralPath $output) { throw 'SDK output already exists.' }
$stage = Join-Path $Layout ('msix-test-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $stage
$package = Join-Path $stage ($build.packageStem + '.msix')
$unpack = Join-Path $stage 'unpack'
Invoke-Checked $MakeMsix @('pack','-d',(Join-Path $Layout 'msix'),'-p',$package)
Write-FileDigest $package
& (Join-Path $PSScriptRoot 'test-msix.ps1') -Layout $Layout -Architecture $Architecture -SdkArchive $package
# -ss is specific to this freshly built, deliberately unsigned test archive.
Invoke-Checked $MakeMsix @('unpack','-p',$package,'-d',$unpack,'-ss')
[xml]$map = Get-Content -Raw -LiteralPath (Join-Path $unpack 'AppxBlockMap.xml')
if ($map.BlockMap.HashMethod -cne 'http://www.w3.org/2001/04/xmlenc#sha256') {
    throw 'Expected SHA-256 block map.'
}
$files = @{}
$inventory = Get-Content -Raw -LiteralPath (Join-Path $Layout 'msix.inventory.json') | ConvertFrom-Json
foreach ($file in $inventory.files) { $files[$file.path] = $file }
$buffer = [byte[]]::new(65536)
$blocks = 0
$sha = [Security.Cryptography.SHA256]::Create()
try {
    foreach ($item in $map.BlockMap.File) {
        $path = $item.Name.Replace('\','/')
        if (-not $files.ContainsKey($path) -or $files[$path].path -cne $path) { throw 'Unknown block-map path.' }
        $expected = $files[$path]
        $files.Remove($path)
        $file = Join-Path $unpack $path
        if ([long]$item.Size -ne $expected.size -or (Get-FileDigest $file) -cne $expected.sha256) {
            throw "SDK unpack did not preserve $path."
        }
        $stream = [IO.File]::OpenRead($file)
        try {
            foreach ($block in $item.Block) {
                $needed = [int][Math]::Min([long]$buffer.Length, $stream.Length - $stream.Position)
                if ($needed -le 0) { throw 'Extra block in the MSIX block map.' }
                $used = 0
                while ($used -lt $needed) {
                    $n = $stream.Read($buffer, $used, $needed - $used)
                    if (-not $n) { throw 'Truncated MSIX payload.' }
                    $used += $n
                }
                if ([Convert]::ToBase64String($sha.ComputeHash($buffer, 0, $used)) -cne $block.Hash) {
                    throw "Mismatched MSIX block for $path."
                }
                $blocks++
            }
            if ($stream.Position -ne $stream.Length) { throw 'Missing MSIX blocks.' }
        } finally { $stream.Dispose() }
    }
} finally { $sha.Dispose() }
if ($files.Count -ne 0) { throw 'Incomplete MSIX block map.' }
Assert-FileDigest $package
[ordered]@{
    architecture = $Architecture
    packerSha256 = Get-FileDigest $MakeMsix
    archiveSha256 = Get-FileDigest $package
    guiSha256 = $build.guiSha256
    files = $inventory.files.Count
    blocks = $blocks
    publisherVerified = $false
    installed = $false
} | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $stage 'sdk.json') -Encoding utf8NoBOM
Remove-Item -LiteralPath $unpack -Recurse
[IO.Directory]::Move($stage, $output)
Write-Host "Verified SDK pack, unpack, $($inventory.files.Count) files and $blocks blocks in $output."
