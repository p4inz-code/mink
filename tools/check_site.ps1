#Requires -Version 5.1
<#
.SYNOPSIS
    Fails when the built website is not fit to publish.

.DESCRIPTION
    Checks that every language has the same text keys, no page has an unfilled {{token}}, every link and
    file reference inside the site resolves, and the sample programs on the home page still print what the
    site says they print. Run tools\build_site.ps1 first.
#>
[CmdletBinding()]
param([string]$Mink)
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
if (-not $Mink) { $Mink = Join-Path $repo 'target\release\mink.exe' }
$site = Join-Path $repo 'site'
$problems = New-Object System.Collections.Generic.List[string]

# 1. Same keys in every language.
function Get-Keys($file) { @([System.IO.File]::ReadAllLines($file) | ForEach-Object { if ($_ -match '^(T_[A-Z0-9_]+)=') { $Matches[1] } }) }
$english = Get-Keys (Join-Path $site 'src\i18n\en.data')
foreach ($f in Get-ChildItem (Join-Path $site 'src\i18n') -Filter *.data) {
    $keys = Get-Keys $f.FullName
    foreach ($k in $english) { if ($keys -notcontains $k) { $problems.Add("$($f.Name): missing $k") } }
    foreach ($k in $keys) { if ($english -notcontains $k) { $problems.Add("$($f.Name): unknown $k") } }
}

# 2. Tokens and links.
foreach ($page in Get-ChildItem $site -Recurse -Filter *.html | Where-Object { $_.FullName -notlike '*\site\src\*' }) {
    $html = [System.IO.File]::ReadAllText($page.FullName, [System.Text.Encoding]::UTF8)
    $rel = $page.FullName.Substring($site.Length + 1)
    # Anchors inside the same page.
    foreach ($m in [regex]::Matches($html, '\shref="#([^"]+)"')) {
        if ($html -notmatch ('id="' + [regex]::Escape($m.Groups[1].Value) + '"')) { $problems.Add("${rel}: no such section #$($m.Groups[1].Value)") }
    }
    # Code samples may hold any text, so they are left out of both checks.
    $plain = [regex]::Replace($html, '(?s)<pre.*?</pre>|<code>.*?</code>', '')
    foreach ($m in [regex]::Matches($plain, '\{\{[A-Z0-9_]+\}\}')) { $problems.Add("${rel}: unfilled $($m.Value)") }
    foreach ($m in [regex]::Matches($plain, '\s(?:href|src)="([^"]*)"')) {
        $u = $m.Groups[1].Value
        if ($u -match '^(https?:|mailto:|data:|#)' -or $u -eq '') { continue }
        $parts = $u -split '#', 2
        $u = ($parts[0] -split '\?')[0]
        # 404.html is served from any depth, so it uses the address of the published site.
        if ($u.StartsWith('/mink/')) { $target = Join-Path $site $u.Substring(6) } else { $target = Join-Path $page.DirectoryName $u }
        if (Test-Path -PathType Container $target) { $target = Join-Path $target 'index.html' }
        if (-not (Test-Path -PathType Leaf $target)) { $problems.Add("${rel}: broken link $($m.Groups[1].Value)"); continue }
        if ($parts.Count -gt 1 -and $parts[1] -and $target -like '*.html') {
            if ([System.IO.File]::ReadAllText($target) -notmatch ('id="' + [regex]::Escape($parts[1]) + '"')) { $problems.Add("${rel}: no such section $($m.Groups[1].Value)") }
        }
    }
}

# 3. The samples print what the site shows.
$samples = @{
    hello = 'site\src\code\hello.mink'; json = 'examples\json_config\main.mink'
    hash = 'examples\hash_and_compress\main.mink'; web = 'examples\web_loopback\main.mink'
}
foreach ($name in $samples.Keys) {
    $work = Join-Path ([System.IO.Path]::GetTempPath()) ('mink-site-' + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Force -Path $work | Out-Null
    try {
        Copy-Item (Join-Path $repo $samples[$name]) (Join-Path $work 'main.mink')
        $got = (& $Mink run (Join-Path $work 'main.mink')) -join "`n"
        $want = [System.IO.File]::ReadAllText((Join-Path $site "src\code\expected\$name.txt")).Replace("`r", '').TrimEnd()
        if ($LASTEXITCODE -ne 0 -or $got.TrimEnd() -ne $want) { $problems.Add("sample $name prints something else (exit $LASTEXITCODE): $got") }
    }
    finally { Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue }
}

# 4. The winget manifest names the setup file that was really published.
foreach ($release in @(Get-Content (Join-Path $site 'src\gen\releases.json') -Raw | ConvertFrom-Json)) {
    $manifest = Join-Path $repo "packaging\winget\$($release.version)\P4inz.MINK.installer.yaml"
    if (-not (Test-Path $manifest)) { continue }
    $setup = $release.assets | Where-Object { $_.name -like '*Setup*.exe' } | Select-Object -First 1
    if ($setup -and (Get-Content $manifest -Raw) -notmatch "InstallerSha256:\s*$($setup.sha256)") {
        $problems.Add("winget manifest $($release.version): the hash is not the published setup file's")
    }
}

if ($problems.Count) {
    $problems | ForEach-Object { Write-Host "FAIL $_" }
    throw "$($problems.Count) website problem(s)"
}
Write-Host 'website checks passed'
