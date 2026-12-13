#Requires -Version 5.1
<#
.SYNOPSIS
    Builds the documentation pages and the search index for the website, with two MINK programs.

.DESCRIPTION
    1. Compiles testapps\mdgen and runs it on each document listed below: Markdown in, an HTML fragment and
       a list of headings out.
    2. Rewrites relative links: links between published documents point at the site's pages, anything else in
       the repository points at GitHub.
    3. Compiles testapps\sitegen and builds one page per document (site\doc-<id>.html), plus the search index
       (site\search-index.json) and the document map (site\docs-map.json).
    Run tools\update_site_data.ps1 first. build_site.ps1 calls this script.

.PARAMETER Mink
    The mink.exe to use. Defaults to target\release\mink.exe.
#>
[CmdletBinding()]
param([string]$Mink)
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
if (-not $Mink) { $Mink = Join-Path $repo 'target\release\mink.exe' }

# The published documents, in the order they appear in the sidebar.
$docs = @(
    @{ id = 'learn-01'; desc = 'Install MINK, write and run a first program, read an error.'; path = 'docs/learn/01-first-program.md'; group = 'Course' },
    @{ id = 'learn-02'; desc = 'Values, arithmetic, decisions, loops and functions.'; path = 'docs/learn/02-basics.md'; group = 'Course' },
    @{ id = 'learn-03'; desc = 'Text, ownership, borrowing and defer: the rule that surprises people.'; path = 'docs/learn/03-memory.md'; group = 'Course' },
    @{ id = 'learn-04'; desc = 'Arrays, structs, tuples, enums, match, generics and closures.'; path = 'docs/learn/04-data.md'; group = 'Course' },
    @{ id = 'learn-05'; desc = 'Lists, maps, sets, your own files and the standard library.'; path = 'docs/learn/05-collections-modules.md'; group = 'Course' },
    @{ id = 'learn-06'; desc = 'Text, maths, files, JSON, arguments, random numbers, other programs.'; path = 'docs/learn/06-standard-library.md'; group = 'Course' },
    @{ id = 'learn-07'; desc = 'Threads, async, a web server, a database and calling Windows.'; path = 'docs/learn/07-advanced.md'; group = 'Course' },
    @{ id = 'learn-08'; desc = 'Tools, tests, habits, what comes next and a cheat sheet.'; path = 'docs/learn/08-professional.md'; group = 'Course' },
    @{ id = 'language-basics'; desc = 'Values, functions, ownership, modules and how a program runs.'; path = 'docs/language/LANGUAGE_BASICS.md'; group = 'Language' },
    @{ id = 'type-system'; desc = 'The types MINK has and how they are checked.'; path = 'docs/language/TYPE_SYSTEM.md'; group = 'Language' },
    @{ id = 'error-system'; desc = 'Error codes and what each one means.'; path = 'docs/language/ERROR_SYSTEM.md'; group = 'Language' },
    @{ id = 'standard-library'; desc = 'Every module and function, marked by how it was verified.'; path = 'docs/language/STANDARD_LIBRARY_REFERENCE.md'; group = 'Standard library' },
    @{ id = 'windows-installation'; desc = 'Install, first run and removal on Windows.'; path = 'docs/language/WINDOWS_INSTALLATION.md'; group = 'Tools' },
    @{ id = 'vscode-extension'; desc = 'Errors as you type, completion, hover and rename.'; path = 'docs/toolchain/VSCODE_EXTENSION.md'; group = 'Tools' },
    @{ id = 'language-server'; desc = 'What the language server offers any editor.'; path = 'docs/toolchain/LANGUAGE_SERVER.md'; group = 'Tools' },
    @{ id = 'formatter'; desc = 'The one layout mink fmt produces.'; path = 'docs/toolchain/FORMATTER.md'; group = 'Tools' },
    @{ id = 'why-mink'; desc = 'The problem MINK goes after, and what it does not claim.'; path = 'docs/WHY_MINK.md'; group = 'Project' },
    @{ id = 'known-limitations'; desc = 'What does not work yet.'; path = 'docs/KNOWN_LIMITATIONS.md'; group = 'Project' },
    @{ id = 'positioning'; desc = 'Where MINK fits, and when to choose something else.'; path = 'docs/strategy/POSITIONING.md'; group = 'Project' },
    @{ id = 'roadmap-1-1-0'; desc = 'What is planned for the next release.'; path = 'docs/roadmap/V1_1_0_PLAN.md'; group = 'Project' },
    @{ id = 'governance'; desc = 'How the language changes and how releases are numbered.'; path = 'docs/governance/GOVERNANCE_VERSIONING.md'; group = 'Project' }
)
$byPath = @{}
foreach ($d in $docs) { $byPath[$d.path] = $d }

$data = @{}
foreach ($line in Get-Content (Join-Path $repo 'site\src\gen\site.en.data')) {
    if ($line -match '^([A-Z0-9_]+)=(.*)$') { $data[$Matches[1]] = $Matches[2] }
}
$ref = $data['REPO_REF']
if (-not $ref) { $ref = 'main' }

$gen = Join-Path $repo 'site\src\gen\docs'
New-Item -ItemType Directory -Force -Path $gen | Out-Null
Get-ChildItem $gen -File | Remove-Item -Force
$idxFile = Join-Path $repo 'site\src\gen\search-index.txt'
if (Test-Path $idxFile) { Remove-Item $idxFile -Force }

Push-Location $repo
try {
    & $Mink build testapps\mdgen\main.mink | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'mdgen did not build' }
    & $Mink build testapps\sitegen\main.mink | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'sitegen did not build' }

    function Resolve-RepoPath([string]$baseDir, [string]$rel) {
        $parts = New-Object System.Collections.Generic.List[string]
        foreach ($p in ($baseDir + '/' + $rel).Split('/')) {
            if ($p -eq '' -or $p -eq '.') { continue }
            if ($p -eq '..') { if ($parts.Count -gt 0) { $parts.RemoveAt($parts.Count - 1) } } else { $parts.Add($p) }
        }
        return ($parts -join '/')
    }

    $titles = @{}
    $descs = @{}
    foreach ($d in $docs) {
        $body = Join-Path $gen "$($d.id).body.html"
        & .\testapps\mdgen\main.exe $d.path $body $idxFile $d.id | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "mdgen failed on $($d.path)" }
        $html = [System.IO.File]::ReadAllText($body, [System.Text.Encoding]::UTF8)
        # The repository's records number the working sessions. Readers of the site do not need them.
        $html = [regex]::Replace($html, '(?i)\bbefore\s+session\s+\d+', 'Previously')
        $html = [regex]::Replace($html, '(?i)\s*\((?:M\d+\s+)?sessions?\s+\d+[^)<]*\)', '')
        $html = [regex]::Replace($html, '(?i)(?:\bM\d+\s+)?\bsessions?\s+\d+(?:\s*(?:,|and|to)\s*\d+)*\s*(?::|,)?[ \t]*', '')
        $dir = ($d.path -replace '/[^/]+$', '')
        $html = [regex]::Replace($html, 'href="([^"]*)"', {
            param($m)
            $u = $m.Groups[1].Value
            if ($u -match '^(https?:|mailto:|#)' -or $u -eq '') { return $m.Value }
            $frag = ''
            if ($u.Contains('#')) { $frag = '#' + $u.Substring($u.IndexOf('#') + 1); $u = $u.Substring(0, $u.IndexOf('#')) }
            $full = Resolve-RepoPath $dir ($u -replace '&amp;', '&')
            if ($byPath.ContainsKey($full)) { return "href=""doc-$($byPath[$full].id).html$frag""" }
            $kind = if ($full -match '\.[A-Za-z0-9]+$') { 'blob' } else { 'tree' }
            return "href=""https://github.com/p4inz-code/mink/$kind/$ref/$full$frag"""
        })
        [System.IO.File]::WriteAllText($body, $html, (New-Object System.Text.UTF8Encoding($false)))
        $t = [regex]::Match($html, '<h1[^>]*>(.*?)</h1>', 'Singleline').Groups[1].Value
        $titles[$d.id] = [regex]::Replace($t, '<[^>]+>', '')
        $p = [regex]::Match($html, '<p>(.*?)</p>', 'Singleline').Groups[1].Value
        $p = [regex]::Replace($p, '<[^>]+>', '') -replace '"', "'"
        if ($p.Length -gt 170) { $p = $p.Substring(0, 167) + '...' }
        $descs[$d.id] = if ($d.desc) { $d.desc } else { $p }
    }

    # The sidebar, shared by every document page.
    $nav = New-Object System.Text.StringBuilder
    foreach ($g in ($docs | ForEach-Object { $_.group } | Select-Object -Unique)) {
        [void]$nav.AppendLine("<h4>$g</h4><ul>")
        foreach ($d in ($docs | Where-Object { $_.group -eq $g })) {
            [void]$nav.AppendLine("<li><a href=""doc-$($d.id).html"">$($titles[$d.id])</a></li>")
        }
        [void]$nav.AppendLine('</ul>')
    }
    [System.IO.File]::WriteAllText((Join-Path $repo 'site\src\gen\docnav.html'), $nav.ToString(), (New-Object System.Text.UTF8Encoding($false)))

    # Cards for the documentation home page.
    $cards = New-Object System.Text.StringBuilder
    foreach ($g in ($docs | ForEach-Object { $_.group } | Select-Object -Unique)) {
        [void]$cards.AppendLine("<div class=""kicker"" style=""margin-top:40px"">$g</div><div class=""grid"" style=""margin-top:16px"">")
        foreach ($d in ($docs | Where-Object { $_.group -eq $g })) {
            [void]$cards.AppendLine("<a class=""card feature"" href=""doc-$($d.id).html""><h3>$($titles[$d.id])</h3><p>$($descs[$d.id])</p></a>")
        }
        [void]$cards.AppendLine('</div>')
    }
    [System.IO.File]::WriteAllText((Join-Path $repo 'site\src\gen\doccards.html'), $cards.ToString(), (New-Object System.Text.UTF8Encoding($false)))

    # One page per document.
    $global = Get-Content (Join-Path $repo 'site\src\gen\site.en.data')
    foreach ($d in $docs) {
        $tmp = Join-Path $repo 'site\src\gen\doc.data'
        $lines = @($global) + @(
            "DOC_ID=$($d.id)",
            "DOC_TITLE=$($titles[$d.id])",
            "DOC_DESC=$($descs[$d.id])",
            "DOC_GROUP=$($d.group)",
            "DOC_SOURCE=https://github.com/p4inz-code/mink/blob/$ref/$($d.path)",
            "DOC_BODY=@@site/src/gen/docs/$($d.id).body.html",
            'DOCNAV=@@site/src/gen/docnav.html'
        )
        [System.IO.File]::WriteAllText($tmp, ($lines -join "`n") + "`n", (New-Object System.Text.UTF8Encoding($false)))
        & .\testapps\sitegen\main.exe site\src\templates\doc.tpl.html $tmp "site\doc-$($d.id).html" | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "sitegen failed on $($d.id)" }
    }
    Remove-Item (Join-Path $repo 'site\src\gen\doc.data') -Force

    # Search index and document map.
    $idx = [System.IO.File]::ReadAllText($idxFile, [System.Text.Encoding]::UTF8).TrimEnd(',')
    [System.IO.File]::WriteAllText((Join-Path $repo 'site\search-index.json'), "[$idx]", (New-Object System.Text.UTF8Encoding($false)))
    $map = ($docs | ForEach-Object { '"{0}":{{"title":{1},"file":"doc-{0}.html"}}' -f $_.id, ($titles[$_.id] | ConvertTo-Json -Compress) }) -join ','
    [System.IO.File]::WriteAllText((Join-Path $repo 'site\docs-map.json'), "{$map}", (New-Object System.Text.UTF8Encoding($false)))
    Write-Host "built $($docs.Count) documentation pages and the search index"
}
finally { Pop-Location }
