# Compare reports to the exact three files in the candidate directory.
# A passing command on its own cannot prove which build it exercised.
function Assert-CandidateReports(
    [string]$Directory, [string]$Architecture, [string]$Target,
    [string]$ZipDigest, [string]$InstallerDigest, [string]$StoreDigest
) {
    $data = @{}
    foreach ($name in @('build','process','native','installer','unsigned-msix','collector')) {
        $file = Join-Path $Directory "$name.json"
        Assert-FileDigest $file
        $data[$name] = Get-Content -Raw -LiteralPath $file | ConvertFrom-Json
    }
    $build = $data.build
    if ($build.architecture -ine $Architecture -or $build.channel -cne 'preview' -or
        $build.target -cne $Target -or $build.publisherVerified) {
        throw 'Incorrect preview build descriptor.'
    }
    foreach ($report in @($data.process, $data.native, $data.installer, $data.'unsigned-msix')) {
        if ($report.architecture -ine $Architecture -or $report.package -cne $build.packageStem -or
            $report.publisherVerified) { throw 'Mismatched package identity.' }
    }
    foreach ($report in @($data.process, $data.native)) {
        if ($report.zipSha256 -cne $ZipDigest -or $report.guiSha256 -cne $build.guiSha256 -or
            $report.workerSha256 -cne $build.workerSha256 -or $report.workerCases -ne 6 -or
            -not $report.cliRegression) { throw 'Incorrect ZIP evidence.' }
    }
    if ($data.native.catalogProviders -ne 70 -or $data.native.catalogWindows -lt 70 -or
        $data.native.traySmokeLaunches -ne 2 -or -not $data.native.desktopMigration) {
        throw 'Incomplete desktop evidence.'
    }
    $msi = $data.installer
    if ($msi.zipSha256 -cne $ZipDigest -or $msi.msiSha256 -cne $InstallerDigest -or
        $msi.previousVersion -cne '2.1.40' -or $msi.previousSha256 -cnotmatch '^[0-9a-f]{64}$' -or
        $msi.previousSha256 -ceq $InstallerDigest -or
        $msi.actualLegacyInstaller -or -not $msi.cliPathOptInTested -or
        -not $msi.previousArchitectureVerified -or -not $msi.previousBinariesChanged -or
        -not $msi.startupOwnershipTested -or -not $msi.portableUpgradeTested -or
        -not $msi.managedZipRefusalTested -or -not $msi.unsignedUpdateRefused -or
        -not $msi.foreignPathsPreserved -or -not $msi.revisionReplayRefused -or
        -not $msi.profilePreserved -or $msi.signedManifestVerified -or $msi.restartMode -cne 'manual-smoke' -or $msi.automaticRestartVerified -or
        ($msi.passed -join ',') -cne 'fresh,rollback-after-install-execute,upgrade,repair,relaunch,uninstall') {
        throw 'Incomplete installer evidence.'
    }
    foreach ($totals in @($data.native.flowTotals, $msi.freshFlowTotals, $msi.repairedFlowTotals)) {
        if ($totals.codex -ne 1200 -or $totals.claude -ne 200) { throw 'Different native CLI totals.' }
    }
    $store = $data.'unsigned-msix'
    if ($store.msixSha256 -cne $StoreDigest -or $store.guiSha256 -cne $build.guiSha256 -or
        $store.verifiedFiles -lt 1 -or $store.installed) { throw 'Mismatched unsigned Store evidence.' }
    $performance = $data.collector
    if ($performance.os -cne 'Windows' -or $performance.binaryArchitecture -ine $Architecture -or $performance.runs -lt 5 -or
        ($performance.cases.events -join ',') -cne '10000,100000') {
        throw 'Incorrect native collector workload.'
    }
    foreach ($case in $performance.cases) {
        $expected = $case.events + 1
        if ($case.reopenedTotals.events -ne $expected -or $case.reopenedTotals.input -ne $expected -or
            $case.reopenedTotals.cached -ne [Math]::Floor($expected / 2) -or
            $case.reopenedTotals.output -ne [Math]::Floor($expected / 4) -or
            $case.dotnet.samples.Count -ne $performance.runs -or
            $case.rust.samples.Count -ne $performance.runs) { throw 'Missing collector samples.' }
    }
}
