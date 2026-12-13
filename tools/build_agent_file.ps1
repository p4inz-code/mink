#Requires -Version 5.1
<#
.SYNOPSIS
    Writes the one file to hand to a coding agent: the guide plus every built-in and library signature.

.DESCRIPTION
    docs\ai\MINK_AGENT_GUIDE.md is written by hand and its programs are run by the test suite. The lists of
    functions are read from the compiler's intrinsic table and from stdlib\*.mink, so they cannot go stale.
    The result goes to docs\ai\MINK_FOR_AGENTS.md and site\llms-full.txt. Called by build_site.ps1.
#>
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$utf8 = New-Object System.Text.UTF8Encoding($false)
function Read-Text($path) { [System.IO.File]::ReadAllText($path, [System.Text.Encoding]::UTF8).Replace("`r", '') }

$out = New-Object System.Text.StringBuilder
[void]$out.Append((Read-Text (Join-Path $repo 'docs\ai\MINK_AGENT_GUIDE.md')).TrimEnd() + "`n`n")

[void]$out.Append("## Built-in functions (no ``mod`` needed)`n`nThese are read from the compiler. ``VecOfElem``, ``Elem`` and similar stand for the collection's own types.`n`n``````text`n")
$table = Read-Text (Join-Path $repo 'src\runtime\intrinsics.rs')
foreach ($m in [regex]::Matches($table, 'name:\s*"(rt_[a-z0-9_]+)",\s*params:\s*&\[([^\]]*)\],\s*result:\s*([^,\n]+),')) {
    $params = ($m.Groups[2].Value -replace 'IntrinsicType::', '' -replace '\s+', ' ').Trim().TrimEnd(',')
    $result = ($m.Groups[3].Value -replace 'IntrinsicType::', '').Trim()
    [void]$out.Append("$($m.Groups[1].Value)($params) -> $result`n")
}
[void]$out.Append("```````n`n## Standard library (``mod name;``)`n`n")
[void]$out.Append("Parameters typed ``Str`` take ownership; ``&Str`` borrows. A returned ``Str`` is yours to free. Modules marked *next release* are not in MINK 1.0.5.`n")
$new = @('cli', 'clip', 'html', 'ini', 'ui', 'winreg')
foreach ($file in Get-ChildItem (Join-Path $repo 'stdlib') -Filter *.mink | Sort-Object Name) {
    $name = $file.BaseName
    $signatures = @([regex]::Matches((Read-Text $file.FullName), '(?m)^(?:pub )?(?:async )?fn ([a-zA-Z][^\n{]*)') | ForEach-Object { 'fn ' + $_.Groups[1].Value.Trim() })
    if ($signatures.Count -eq 0) { continue }
    $mark = if ($new -contains $name) { ' (*next release*)' } else { '' }
    [void]$out.Append("`n### mod $name$mark`n`n``````text`n$($signatures -join "`n")`n```````n")
}
$text = $out.ToString()
[System.IO.File]::WriteAllText((Join-Path $repo 'docs\ai\MINK_FOR_AGENTS.md'), $text, $utf8)
[System.IO.File]::WriteAllText((Join-Path $repo 'site\llms-full.txt'), $text, $utf8)
Write-Host "wrote the agent file ($($text.Length) characters)"
