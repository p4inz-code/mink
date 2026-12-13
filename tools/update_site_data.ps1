#Requires -Version 5.1
<#
.SYNOPSIS
    Writes site\src\site.data and site\src\gen\releases.json from the real files and published releases.

.DESCRIPTION
    The version, dates, file sizes and SHA-256 values come from the GitHub releases (through gh), so the
    site can only offer what has really been published. The benchmark numbers come from
    testapps\bench\results.json. When GitHub cannot be reached the old values are kept, unless -Strict.

.EXAMPLE
    PS> .\tools\update_site_data.ps1
    PS> .\tools\build_site.ps1
#>
[CmdletBinding()]
param([switch]$Strict)
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$dataPath = Join-Path $repo 'site\src\site.data'
$genDir = Join-Path $repo 'site\src\gen'
$utf8 = New-Object System.Text.UTF8Encoding($false)
New-Item -ItemType Directory -Force -Path $genDir | Out-Null

# Keep what is already there unless a fresh value is available.
$old = @{}
if (Test-Path $dataPath) {
    foreach ($line in Get-Content $dataPath -Encoding UTF8) {
        if ($line -match '^([A-Z0-9_]+)=(.*)$') { $old[$Matches[1]] = $Matches[2] }
    }
}
$old['REPO_REF'] = 'main'

# Releases.
try {
    $raw = & gh api 'repos/p4inz-code/mink/releases?per_page=100'
    if ($LASTEXITCODE -ne 0) { throw 'gh api failed' }
    $list = @()
    foreach ($r in ($raw -join "`n" | ConvertFrom-Json)) {
        if ($r.draft -or $r.prerelease) { continue }
        $assets = @()
        foreach ($a in $r.assets) {
            if ($a.name -like '*.sha256') { continue }
            $assets += [ordered]@{
                name = $a.name; size = [long]$a.size
                sha256 = ([string]$a.digest) -replace '^sha256:', ''
                url = $a.browser_download_url
            }
        }
        $list += [ordered]@{
            tag = $r.tag_name; version = $r.tag_name -replace '^v', ''
            date = ([datetime]$r.published_at).ToUniversalTime().ToString('yyyy-MM-dd')
            notes = [string]$r.body; assets = $assets
        }
    }
    if ($list.Count -eq 0) { throw 'no published release was found' }
    [System.IO.File]::WriteAllText((Join-Path $genDir 'releases.json'), (ConvertTo-Json @($list) -Depth 6), $utf8)
    $latest = $list[0]
    $old['VERSION'] = $latest.version
    $old['LATEST_DATE'] = $latest.date
    foreach ($pair in @(@('SETUP', '*Setup*.exe'), @('ZIP', '*portable*.zip'))) {
        $asset = $latest.assets | Where-Object { $_.name -like $pair[1] } | Select-Object -First 1
        if (-not $asset -or $asset.sha256 -notmatch '^[0-9a-f]{64}$') { throw "release $($latest.tag) has no usable $($pair[0]) file" }
        $old["$($pair[0])_SHA"] = $asset.sha256
        $old["$($pair[0])_SIZE"] = [string]::Format([cultureinfo]::InvariantCulture, '{0:N1} MB', $asset.size / 1e6)
    }
}
catch {
    if ($Strict) { throw }
    Write-Warning "Could not read the releases from GitHub; keeping the old values. $_"
}

# Benchmarks.
$resPath = Join-Path $repo 'testapps\bench\results.json'
if (Test-Path $resPath) {
    $res = Get-Content $resPath -Raw | ConvertFrom-Json
    $benches = @(
        @{ key = 'fib'; what = 'Recursive Fibonacci of 32 (function calls)' },
        @{ key = 'loop'; what = '30 million iterations of integer arithmetic' },
        @{ key = 'sieve'; what = 'Sieve of Eratosthenes to 2 million (array reads and writes)' },
        @{ key = 'collatz'; what = 'Longest Collatz chain under 100,000 (branches and division)' }
    )
    $langs = @('MINK', 'Python', 'Go', 'Rust')
    $html = New-Object System.Text.StringBuilder
    [void]$html.AppendLine('      <div class="bench">')
    $py = @(); $go = @()
    foreach ($b in $benches) {
        $ms = @{}
        foreach ($l in $langs) { $ms[$l] = [double]$res.median_ms."$l/$($b.key)" }
        $max = ($ms.Values | Measure-Object -Maximum).Maximum
        [void]$html.AppendLine('        <div class="row">')
        [void]$html.AppendLine("          <h3>$($b.what)</h3>")
        foreach ($l in $langs) {
            $w = [math]::Max(2, [math]::Round($ms[$l] / $max * 100))
            $cls = if ($l -eq 'MINK') { 'line mink' } else { 'line' }
            [void]$html.AppendLine("          <div class=""$cls""><span>$l</span><span class=""track""><span class=""fill"" style=""width:$w%""></span></span><span class=""ms"">$([math]::Round($ms[$l])) ms</span></div>")
        }
        [void]$html.AppendLine('        </div>')
        $py += $ms['Python'] / $ms['MINK']
        $go += $ms['MINK'] / $ms['Go']
    }
    [void]$html.AppendLine('      </div>')
    [System.IO.File]::WriteAllText((Join-Path $genDir 'bench_rows.html'), $html.ToString(), $utf8)
    $minPy = [math]::Floor(($py | Measure-Object -Minimum).Minimum)
    $maxPy = [math]::Round(($py | Measure-Object -Maximum).Maximum)
    $old['RANGE_PY'] = "$minPy to $maxPy"
    $old['RANGE_GO'] = [string]::Format([cultureinfo]::InvariantCulture, '{0:N1} to {1:N1}', ($go | Measure-Object -Minimum).Minimum, ($go | Measure-Object -Maximum).Maximum)
    $old['RUNS'] = "$($res.info.runs)"
    $old['CPU'] = $res.info.cpu
    $old['MINK_VERSION'] = $res.info.mink
    $old['PY_VERSION'] = $res.info.python
    $old['GO_VERSION'] = $res.info.go
    $old['RUST_VERSION'] = $res.info.rust
}

$lines = @('# Values for the MINK website. Written by tools\update_site_data.ps1; sitegen replaces {{NAME}} in the templates.')
foreach ($k in @('VERSION', 'REPO_REF', 'LATEST_DATE', 'SETUP_SHA', 'ZIP_SHA', 'SETUP_SIZE', 'ZIP_SIZE', 'RANGE_PY', 'RANGE_GO', 'RUNS', 'CPU', 'MINK_VERSION', 'PY_VERSION', 'GO_VERSION', 'RUST_VERSION')) {
    if ($old.ContainsKey($k)) { $lines += "$k=$($old[$k])" }
}
[System.IO.File]::WriteAllText($dataPath, ($lines -join "`n") + "`n", $utf8)
Write-Host "Wrote $dataPath for MINK $($old['VERSION'])"
