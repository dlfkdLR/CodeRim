param([Parameter(Mandatory)][string]$Target, [Parameter(Mandatory)][string]$Output)
$ErrorActionPreference = 'Stop'
$zoneIds = @('UTC','Eastern Standard Time','Pacific Standard Time','GMT Standard Time',
    'Lord Howe Standard Time','New Zealand Standard Time','Chatham Islands Standard Time',
    'India Standard Time','Nepal Standard Time','Morocco Standard Time','Samoa Standard Time')
$days = @('2006-04-02','2006-10-29','2007-03-11','2007-11-04','2011-12-29','2011-12-30','2011-12-31','2018-05-13','2018-06-17',
    '2024-02-29','2024-03-10','2024-03-31','2024-04-07','2024-09-29','2024-10-06',
    '2024-10-27','2024-11-03','2038-01-19','2100-03-14','2100-11-07')
$rows = [Collections.Generic.List[string]]::new()
$summary = [ordered]@{}
$file = [IO.Path]::GetTempFileName()
$observed = [IO.Path]::GetTempFileName()
try {
    foreach ($id in $zoneIds) {
        $zone = [TimeZoneInfo]::FindSystemTimeZoneById($id)
        $ambiguous = 0
        $invalid = 0
        foreach ($day in $days) {
            $start = [datetime]::ParseExact($day, 'yyyy-MM-dd', [CultureInfo]::InvariantCulture)
            for ($minute = 0; $minute -le 360; $minute += 15) {
                $wall = $start.AddMinutes($minute).AddTicks(9876543)
                if ($zone.IsAmbiguousTime($wall)) { $ambiguous++ }
                if ($zone.IsInvalidTime($wall)) { $invalid++ }
                $offset = [int]$zone.GetUtcOffset($wall).TotalMinutes
                $rows.Add("$id`t$($wall.Ticks)`t$offset")
            }
        }
        $summary[$id] = @{ ambiguous = $ambiguous; invalid = $invalid; rows = $days.Count * 25 }
    }
    if ($summary['Eastern Standard Time'].ambiguous -lt 4 -or $summary['Lord Howe Standard Time'].invalid -lt 2) {
        throw 'The Windows reference did not cover a repeated hour and a half-hour gap'
    }
    [IO.File]::WriteAllLines($file, $rows)
    $env:CODERIM_QA_WALL_CLOCK_ROWS = $file
    $env:CODERIM_QA_WALL_CLOCK_RESULT = $observed
    cargo test --locked --release --manifest-path Rust/Cargo.toml -p coderim-windows-companion --target $Target -- windows_regional_wall_clock_offsets --ignored
    if ($LASTEXITCODE) { throw "Rust regional comparison failed with exit code $LASTEXITCODE" }
    $passed = $true
} finally {
    $comparison = $null
    if ((Get-Item $observed).Length -gt 0) { $comparison = Get-Content -Raw $observed | ConvertFrom-Json }
    [ordered]@{ comparison = $comparison; target = $Target; runtime = [Environment]::Version.ToString(); windows = [Environment]::OSVersion.VersionString
        rows = $rows.Count; zones = $summary; passed = $passed -eq $true } | ConvertTo-Json -Depth 6 | Set-Content -Encoding utf8 $Output
    Remove-Item Env:CODERIM_QA_WALL_CLOCK_ROWS -ErrorAction SilentlyContinue
    Remove-Item Env:CODERIM_QA_WALL_CLOCK_RESULT -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath $file, $observed
}
