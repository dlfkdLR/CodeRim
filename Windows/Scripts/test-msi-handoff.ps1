param([ValidateSet('x64','arm64')][string]$Architecture='x64',[Parameter(Mandatory)][string]$ReleaseDirectory,
    [ValidatePattern('^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$')][string]$PreviousVersion='2.1.10')
$ErrorActionPreference='Stop'
$windowsRoot=Split-Path -Parent $PSScriptRoot
$version=& (Join-Path $PSScriptRoot 'package.ps1') -CheckVersionOnly
if ($version -notmatch '^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$' -or
    [version]$PreviousVersion -ge [version]$version) { throw 'Handoff requires a canonical release version newer than the previous fixture version.' }
if($env:CI -ne 'true'){throw 'Requires a disposable CI runner.'}
$ReleaseDirectory=(Resolve-Path -LiteralPath $ReleaseDirectory).Path
$manifestPath=Join-Path $ReleaseDirectory "CodeRim-Windows-$version-$Architecture-Setup.msi.manifest.json"
if((Get-Item -LiteralPath $manifestPath).Length -gt 4096){throw 'Release manifest is too large.'}
$manifest=Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json
if($manifest.version -cne $version -or $manifest.architecture -cne $Architecture){throw 'The manifest does not describe the requested release version and architecture.'}
$qa=Join-Path $env:TEMP ('CodeRim-Handoff-'+[Guid]::NewGuid().ToString('N'))
$publish=Join-Path $qa 'publish';$worker=Join-Path $qa 'worker'
$app=Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Programs\CodeRim'
if(Test-Path (Join-Path $app 'CodeRim.exe')){throw 'Existing app cannot be used by CI.'}
New-Item -ItemType Directory -Force $publish,$worker | Out-Null
$env:CODERIM_DATA_DIR=Join-Path $qa 'Data 한글'
New-Item -ItemType Directory $env:CODERIM_DATA_DIR | Out-Null
$settingsPath = Join-Path $env:CODERIM_DATA_DIR 'settings.json'
[IO.File]::WriteAllText($settingsPath,'{"CheckForUpdates":false,"EnabledProviders":[]}')
$sentinel=Join-Path $env:CODERIM_DATA_DIR 'preserve-sentinel';[IO.File]::WriteAllText($sentinel,'settings and credentials stay outside MSI')
$argsCommon=@('--configuration','Release','--runtime',"win-$Architecture",'--self-contained','true',"-p:Version=$PreviousVersion","-p:AssemblyVersion=$PreviousVersion.0","-p:FileVersion=$PreviousVersion.0",'-p:DebugType=None','-p:DebugSymbols=false','-p:CodeRimPublisherSpkiSha256=','-p:CodeRimUpdateWin32Resource=')
# QA source uses the same production worker; only the old GUI/Core fixture includes the test entry.
dotnet publish (Join-Path $windowsRoot 'src\CodeRim.UpdateWorker\CodeRim.UpdateWorker.csproj') @argsCommon --output $worker
if($LASTEXITCODE -ne 0){throw 'Old worker fixture publish failed.'}
$pin=(Get-FileHash (Join-Path $worker 'CodeRim.UpdateWorker.exe') -Algorithm SHA256).Hash.ToLowerInvariant()
dotnet publish (Join-Path $windowsRoot 'src\CodeRim.Windows\CodeRim.Windows.csproj') @argsCommon --output $publish -p:CodeRimMsiQa=true "-p:CodeRimInstallerWorkerSha256=$pin"
if($LASTEXITCODE -ne 0){throw 'Old GUI fixture publish failed.'}
dotnet publish (Join-Path $windowsRoot 'src\CodeRim.CLI\CodeRim.CLI.csproj') @argsCommon --output $publish
if($LASTEXITCODE -ne 0){throw 'Old CLI fixture publish failed.'}
Copy-Item (Join-Path $worker 'CodeRim.UpdateWorker.exe') $publish
New-Item -ItemType Directory (Join-Path $publish 'bin') | Out-Null
Copy-Item (Join-Path $PSScriptRoot 'coderim.cmd') (Join-Path $publish 'bin')
[IO.File]::WriteAllText((Join-Path $publish 'CodeRim.install.json'),(@{product='CodeRim.Windows';version=$PreviousVersion;format='msi'} | ConvertTo-Json -Compress))
$tools=Join-Path $qa 'tools';dotnet tool install wix --version 5.0.2 --allow-roll-forward --tool-path $tools
if($LASTEXITCODE -ne 0){throw 'WiX restore failed.'}
$payload=Join-Path $qa 'payload.wxs';python (Join-Path $PSScriptRoot 'generate_msi_payload.py') $publish $payload
if($LASTEXITCODE -ne 0){throw 'Payload generation failed.'}
$code=python -c 'import uuid,sys;print(uuid.uuid5(uuid.UUID("ab0d9f06-26bd-4cae-9d30-de386b872e81"),sys.argv[1]+"-"+sys.argv[2]))' $PreviousVersion $Architecture
if($LASTEXITCODE -ne 0){throw 'Old MSI product identity generation failed.'}
$oldMsi=Join-Path $qa 'old.msi'
& (Join-Path $tools 'wix.exe') build (Join-Path $windowsRoot 'Installer\Package.wxs') $payload -arch $Architecture -d "Version=$PreviousVersion" -d "ProductCode=$code" -d "IconFile=$windowsRoot\src\CodeRim.Windows\Assets\CodeRim.ico" -o $oldMsi
if($LASTEXITCODE -ne 0){throw 'Old MSI fixture build failed.'}
$msi=Join-Path $env:WINDIR 'System32\msiexec.exe'
$install=Start-Process $msi -ArgumentList @('/i',('"'+$oldMsi+'"'),'/qn','/norestart','LAUNCHAPP=0',('/l*v "'+(Join-Path $ReleaseDirectory 'old-install.log')+'"')) -PassThru
if(-not $install.WaitForExit(180000) -or $install.ExitCode -ne 0){throw 'Old MSI installation failed.'}
# Preserve the actual known-folder ACL boundary when diagnosing native handoff failures.
$local=[Environment]::GetFolderPath('LocalApplicationData')
$securityEvidence=@{userSid=[Security.Principal.WindowsIdentity]::GetCurrent().User.Value;paths=@()}
foreach($path in @($local,(Join-Path $local 'Programs'),$app)) {
    $acl=Get-Acl $path
    $securityEvidence.paths+=@{path=$path;owner=$acl.Owner;sddl=$acl.Sddl}
}
$securityEvidence | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $ReleaseDirectory 'handoff-path-security.json')
$parent=Start-Process (Join-Path $app 'CodeRim.exe') -ArgumentList '--qa-msi-update',('"'+$ReleaseDirectory+'"') -PassThru
if(-not $parent.WaitForExit(90000)){throw 'Original GUI did not exit after the worker became ready.'}
if($parent.ExitCode -ne 0){Get-Content (Join-Path $ReleaseDirectory 'handoff-error.txt') -ErrorAction SilentlyContinue;throw 'GUI handoff failed.'}
$id=(Get-Content (Join-Path $ReleaseDirectory 'handoff-operation.txt') -Raw).Trim()
$private=Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Programs\.CodeRimUpdate'
$result=Join-Path $private "Results\msi-$id.json"
$deadline=[DateTime]::UtcNow.AddMinutes(4)
while(-not(Test-Path $result) -and [DateTime]::UtcNow -lt $deadline){Start-Sleep -Milliseconds 250}
Copy-Item (Join-Path $private "Launchers\$id\install.log") (Join-Path $ReleaseDirectory 'worker-install.log') -ErrorAction SilentlyContinue
if(-not(Test-Path $result)){throw 'Worker did not finish; no success or rollback is assumed.'}
Copy-Item $result (Join-Path $ReleaseDirectory 'worker-result.json')
$outcome=Get-Content $result -Raw | ConvertFrom-Json
if($outcome.Status -ne 0 -or $outcome.ExitCode -ne 0){throw 'Worker did not verify an applied update.'}
$deadline=[DateTime]::UtcNow.AddSeconds(30);$relaunched=$null
$database=Join-Path $env:CODERIM_DATA_DIR 'usage.sqlite'
while([DateTime]::UtcNow -lt $deadline){
    $running=@(Get-Process CodeRim -ErrorAction SilentlyContinue | Where-Object {$_.Path -eq (Join-Path $app 'CodeRim.exe')})
    if($running.Count -gt 1){throw 'More than one installed app was relaunched.'}
    if($running.Count -eq 1 -and -not $running[0].HasExited -and (Test-Path $database)){$relaunched=$running[0];break}
    Start-Sleep -Milliseconds 250
}
if(-not $relaunched -or $relaunched.HasExited){throw 'The automatically relaunched app did not finish initializing its isolated data directory.'}
if([Diagnostics.FileVersionInfo]::GetVersionInfo($relaunched.Path).FileVersion -cne "$version.0"){throw 'Relaunch used the old binary.'}
if((Get-ItemProperty 'HKCU:\Software\CodeRim\Installer').Version -cne $version){throw 'Registration was not upgraded.'}
if([IO.File]::ReadAllText($sentinel) -cne 'settings and credentials stay outside MSI'){throw 'User data was changed.'}
if(-not(Test-Path (Join-Path $env:CODERIM_DATA_DIR 'usage.sqlite'))){throw 'Relaunched app did not retain the isolated data-directory environment.'}
# This is the process started by this test on an ephemeral runner, not a user application.
$relaunched | Stop-Process
# AppSettingsStore may expand and reformat this file. Check the original values after relaunch.
$settingsDocument = $null
try {
    $text = [IO.File]::ReadAllText($settingsPath, [Text.UTF8Encoding]::new($false, $true))
    $settingsDocument = [System.Text.Json.JsonDocument]::Parse($text)
    $root = $settingsDocument.RootElement
    $keys = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($field in $root.EnumerateObject()) {
        if (-not $keys.Add($field.Name)) { throw 'Ambiguous settings.' }
    }
    $providers = $root.GetProperty('EnabledProviders')
    if ($root.GetProperty('CheckForUpdates').ValueKind -ne [System.Text.Json.JsonValueKind]::False -or
        $providers.ValueKind -ne [System.Text.Json.JsonValueKind]::Array -or $providers.GetArrayLength() -ne 0) {
        throw 'Unexpected settings.'
    }
} catch {
    throw 'The MSI handoff did not preserve settings.json with updates disabled and no enabled providers.'
} finally {
    if ($null -ne $settingsDocument) { $settingsDocument.Dispose() }
}
$receipt=@{architecture=$Architecture;previousFixtureVersion=$PreviousVersion;version=$version;sha256=$manifest.sha256;operation=$id;verified=@('real-release-Ed25519-signature','cached-MSI-rehash','compiled-worker-pin','anonymous-pipe-environment','parent-ready-confirm-exit','MSI-service-completion','registered-version-and-product','automatic-new-version-relaunch','separate-user-data-preserved','settings-values-preserved');status='PASS'}
$receipt | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $ReleaseDirectory 'handoff-result.json')
