#Requires -Version 5.1
<#
.SYNOPSIS
    Builds the MINK website with a MINK program (testapps\sitegen).

.DESCRIPTION
    Compiles testapps\sitegen with the given mink.exe, then fills every site\src\*.tpl.html from
    site\src\site.data and writes the page next to it in site\. Run tools\update_site_data.ps1 first when
    the release or the benchmarks changed. Run it from anywhere.

.PARAMETER Mink
    The mink.exe to use. Defaults to target\release\mink.exe.
#>
[CmdletBinding()]
param([string]$Mink)
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
if (-not $Mink) { $Mink = Join-Path $repo 'target\release\mink.exe' }
Push-Location $repo
try {
    & $Mink build testapps\sitegen\main.mink | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'sitegen did not build' }
    # The hex strip on the home page is the first bytes of a real hello.exe built by this compiler right now.
    $helloSrc = Join-Path $repo 'site\src\code\hello.mink'
    $helloDir = Join-Path ([System.IO.Path]::GetTempPath()) ("mink-site-hello-" + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Force -Path $helloDir | Out-Null
    try {
        Copy-Item $helloSrc (Join-Path $helloDir 'hello.mink')
        & $Mink build (Join-Path $helloDir 'hello.mink') | Out-Null
        if ($LASTEXITCODE -ne 0) { throw 'hello.mink did not build' }
        $bytes = [System.IO.File]::ReadAllBytes((Join-Path $helloDir 'hello.exe'))
        $rows = New-Object System.Text.StringBuilder
        for ($off = 0; $off -lt 192; $off += 16) {
            $hex = (($bytes[$off..($off + 15)] | ForEach-Object { $_.ToString('x2') }) -join ' ')
            $asc = -join ($bytes[$off..($off + 15)] | ForEach-Object { if ($_ -ge 32 -and $_ -lt 127 -and $_ -ne 60 -and $_ -ne 62 -and $_ -ne 38) { [char]$_ } else { '.' } })
            [void]$rows.AppendLine(('{0:x4}  {1}  {2}' -f $off, $hex, $asc))
        }
        $block = "<pre class=""hex"" aria-hidden=""true"">" + $rows.ToString().TrimEnd() + "</pre>`n"
        $genDir = Join-Path $repo 'site\src\gen'
        New-Item -ItemType Directory -Force -Path $genDir | Out-Null
        [System.IO.File]::WriteAllText((Join-Path $genDir 'hello_hex.html'), $block, (New-Object System.Text.UTF8Encoding($false)))
        [System.IO.File]::WriteAllText((Join-Path $genDir 'hello_bytes.txt'), ('{0:N0}' -f $bytes.Length), (New-Object System.Text.UTF8Encoding($false)))
    }
    finally { Remove-Item -Recurse -Force $helloDir -ErrorAction SilentlyContinue }
    & (Join-Path $PSScriptRoot 'build_docs.ps1') -Mink $Mink
    foreach ($tpl in Get-ChildItem site\src -Filter *.tpl.html) {
        $name = $tpl.Name -replace '\.tpl\.html$', '.html'
        & .\testapps\sitegen\main.exe "site\src\$($tpl.Name)" site\src\site.data "site\$name" | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "sitegen failed on $($tpl.Name)" }
        Write-Host "built site\$name"
    }
}
finally { Pop-Location }
