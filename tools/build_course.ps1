#Requires -Version 5.1
<#
.SYNOPSIS
    Builds the translated course pages, site\<language>\doc-learn-NN.html.

.DESCRIPTION
    The English chapters are in docs\learn. A translation (docs\learn-i18n\<code>.md) holds only the prose, in
    blocks headed "@@ <chapter> <position>", so the programs and their output are the English ones, the ones the
    test suite runs. A translation with a missing or extra block stops the build. Called by build_site.ps1.
#>
[CmdletBinding()]
param([string]$Code, [string]$DataFile)
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$utf8 = New-Object System.Text.UTF8Encoding($false)
function Read-Text($path) { [System.IO.File]::ReadAllText($path, [System.Text.Encoding]::UTF8).Replace("`r", '') }
function Write-Text($path, $text) { [System.IO.File]::WriteAllText($path, $text, $utf8) }

$blocks = @{}
foreach ($m in [regex]::Matches((Read-Text (Join-Path $repo "docs\learn-i18n\$Code.md")), '(?ms)^@@ (\d+) (\d+)\n(.*?)(?=^@@ |\z)')) {
    $blocks["$($m.Groups[1].Value) $($m.Groups[2].Value)"] = $m.Groups[3].Value.Trim("`n")
}

$work = Join-Path $repo "site\src\gen\learn\$Code"
New-Item -ItemType Directory -Force -Path $work | Out-Null
$chapters = @(Get-ChildItem (Join-Path $repo 'docs\learn') -Filter *.md | Sort-Object Name)
$used = 0
$pages = @()
$number = 0
foreach ($chapter in $chapters) {
    $number++
    $parts = [regex]::Split((Read-Text $chapter.FullName), '(?ms)^(```[^\n]*\n.*?^```)[ \t]*$')
    $out = New-Object System.Text.StringBuilder
    for ($i = 0; $i -lt $parts.Count; $i++) {
        if ($i % 2 -eq 1) { [void]$out.Append($parts[$i] + "`n`n"); continue }
        if (-not $parts[$i].Trim("`n")) { continue }
        $key = "$number $($i / 2)"
        if (-not $blocks.ContainsKey($key)) { throw "$Code.md: no translation for block $key" }
        [void]$out.Append($blocks[$key] + "`n`n")
        $used++
    }
    $id = $chapter.BaseName.Substring(0, 2)
    $md = Join-Path $work "$id.md"
    Write-Text $md $out.ToString()
    $body = Join-Path $work "$id.body.html"
    & (Join-Path $repo 'testapps\mdgen\main.exe') $md $body (Join-Path $work 'index.txt') "learn-$id" | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "mdgen failed on $Code chapter $id" }
    $html = Read-Text $body
    foreach ($other in $chapters) { $html = $html.Replace("href=""$($other.Name)""", "href=""doc-learn-$($other.BaseName.Substring(0, 2)).html""") }
    Write-Text $body $html
    $title = [regex]::Replace([regex]::Match($html, '(?s)<h1[^>]*>(.*?)</h1>').Groups[1].Value, '<[^>]+>', '')
    $pages += @{ id = $id; title = $title; body = "site/src/gen/learn/$Code/$id.body.html" }
}
if ($used -ne $blocks.Count) { throw "$Code.md has $($blocks.Count) blocks but the course has $used" }

$nav = '<ul>' + (($pages | ForEach-Object { "<li><a href=""doc-learn-$($_.id).html"">$($_.title)</a></li>" }) -join '') + '</ul>'
foreach ($page in $pages) {
    $data = (Read-Text $DataFile) + "DOC_ID=learn-$($page.id)`nDOC_TITLE=$($page.title)`nCOURSENAV=$nav`nDOC_BODY=@@$($page.body)`n"
    $file = Join-Path $work 'page.data'
    # The body has to be named before the words are filled in, so that it goes into the page first.
    Write-Text $file ("DOC_BODY=@@$($page.body)`n" + $data)
    & (Join-Path $repo 'testapps\sitegen\main.exe') 'site\src\templates\course.tpl.html' "site\src\gen\learn\$Code\page.data" "site\$Code\doc-learn-$($page.id).html" | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "sitegen failed on $Code chapter $($page.id)" }
}
Remove-Item (Join-Path $work '*') -Force
