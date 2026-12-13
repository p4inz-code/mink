#Requires -Version 5.1
<#
.SYNOPSIS
    Builds the MINK website with a MINK program (testapps\sitegen).

.DESCRIPTION
    Pages in site\src\pages are built once per language in site\src\i18n: English into site\, the others into
    site\<code>\. The documentation, FAQ, benchmarks and brand pages are English only. Also writes the release
    list, latest.json, the example downloads and sitemap.xml. Run tools\update_site_data.ps1 first when a
    release or the benchmarks changed, and tools\check_site.ps1 afterwards.

.PARAMETER Mink
    The mink.exe to use. Defaults to target\release\mink.exe.
#>
[CmdletBinding()]
param([string]$Mink)
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
if (-not $Mink) { $Mink = Join-Path $repo 'target\release\mink.exe' }
$utf8 = New-Object System.Text.UTF8Encoding($false)
$base = 'https://p4inz-code.github.io/mink/'
$gen = Join-Path $repo 'site\src\gen'
New-Item -ItemType Directory -Force -Path $gen | Out-Null

function Write-Text($path, $text) { [System.IO.File]::WriteAllText($path, $text, $utf8) }
function Read-Text($path) { [System.IO.File]::ReadAllText($path, [System.Text.Encoding]::UTF8) }
function Protect-Html([string]$s) { $s.Replace('&', '&amp;').Replace('<', '&lt;').Replace('>', '&gt;').Replace('"', '&quot;') }

# Release notes are Markdown. Headings, lists, code and inline code are enough for them.
function ConvertFrom-Notes([string]$md) {
    $out = New-Object System.Text.StringBuilder
    $inList = $false; $inCode = $false
    foreach ($line in ($md -replace "`r", '').Split("`n")) {
        if ($line -match '^\s*```') {
            if ($inList) { [void]$out.Append('</ul>'); $inList = $false }
            if ($inCode) { [void]$out.Append("</pre>`n") } else { [void]$out.Append('<pre class="plain">') }
            $inCode = -not $inCode
            continue
        }
        if ($inCode) { [void]$out.Append((Protect-Html $line) + "`n"); continue }
        $text = Protect-Html $line
        $text = [regex]::Replace($text, '\[([^\]]+)\]\((https?://[^)\s]+)\)', '<a href="$2">$1</a>')
        $text = [regex]::Replace($text, '`([^`]+)`', '<code>$1</code>')
        $text = [regex]::Replace($text, '\*\*([^*]+)\*\*', '<b>$1</b>')
        if ($text -match '^\s*[-*]\s+(.*)$') {
            if (-not $inList) { [void]$out.Append('<ul>'); $inList = $true }
            [void]$out.Append("<li>$($Matches[1])</li>")
            continue
        }
        if ($inList) { [void]$out.Append("</ul>`n"); $inList = $false }
        if ($text -match '^#{1,6}\s+(.*)$') { [void]$out.Append("<h4>$($Matches[1])</h4>`n") }
        elseif ($text.Trim()) { [void]$out.Append("<p>$text</p>`n") }
    }
    if ($inList) { [void]$out.Append('</ul>') }
    if ($inCode) { [void]$out.Append('</pre>') }
    return $out.ToString()
}

function Read-Strings($code) {
    $map = [ordered]@{}
    foreach ($line in [System.IO.File]::ReadAllLines((Join-Path $repo "site\src\i18n\$code.data"), [System.Text.Encoding]::UTF8)) {
        if ($line -match '^(T_[A-Z0-9_]+)=(.*)$') { $map[$Matches[1]] = $Matches[2] }
    }
    return $map
}

$languages = [ordered]@{ en = 'English'; zh = ([string][char]0x4E2D + [char]0x6587); es = ('Espa' + [char]0xF1 + 'ol'); fr = ('Fran' + [char]0xE7 + 'ais'); de = 'Deutsch'; ja = ([string][char]0x65E5 + [char]0x672C + [char]0x8A9E); pt = ('Portugu' + [char]0xEA + 's') }
$pages = Get-ChildItem (Join-Path $repo 'site\src\pages') -Filter *.tpl.html | ForEach-Object { $_.Name -replace '\.tpl\.html$', '' }
$releases = @(Read-Text (Join-Path $gen 'releases.json') | ConvertFrom-Json)
if ($releases.Count -eq 1 -and $releases[0] -is [array]) { $releases = $releases[0] }
$scalars = @([System.IO.File]::ReadAllLines((Join-Path $repo 'site\src\site.data'), [System.Text.Encoding]::UTF8) | Where-Object { $_ -match '^[A-Z]' })

# The option list of the report form.
$options = ($releases | ForEach-Object { "<option>mink $($_.version)</option>" }) -join ''

# Example programs: their source for the Examples page, and a zip of each for download.
$downloads = Join-Path $repo 'site\downloads'
if (Test-Path $downloads) { Remove-Item -Recurse -Force $downloads }
New-Item -ItemType Directory -Force -Path $downloads | Out-Null
$sources = @()
foreach ($app in @('sitegen', 'jsonq', 'fgrep', 'dupfind', 'serve', 'todo', 'paste', 'livelog', 'mini', 'snake', 'widget', 'bench')) {
    $dir = Join-Path $repo "testapps\$app"
    $tracked = @(& git -C $repo ls-files "testapps/$app" | ForEach-Object { Join-Path $repo $_ })
    if ($tracked.Count -eq 0) { throw "no tracked files for example $app" }
    $code_files = @($tracked | Where-Object { $_ -like '*.mink' })
    $text = ($code_files | ForEach-Object { $(if ($code_files.Count -gt 1) { "// ---- $(Split-Path -Leaf $_)`n" }) + (Read-Text $_).TrimEnd() }) -join "`n`n"
    Write-Text (Join-Path $gen "src_$app.html") (Protect-Html $text)
    Compress-Archive -Path $tracked -DestinationPath (Join-Path $downloads "$app.zip") -Force
    $sources += "SRC_$($app.ToUpper())=@@site/src/gen/src_$app.html"
}

Push-Location $repo
try {
    & $Mink build testapps\sitegen\main.mink | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'sitegen did not build' }

    $samples = @(
        'CODE_HELLO=@site/src/code/hello.mink', 'CODE_JSON=@examples/json_config/main.mink',
        'CODE_HASH=@examples/hash_and_compress/main.mink', 'CODE_WEB=@examples/web_loopback/main.mink',
        'CODE_WIN=@site/src/code/winapi.mink', 'OUT_HELLO=@site/src/code/expected/hello.txt',
        'OUT_JSON=@site/src/code/expected/json.txt', 'OUT_HASH=@site/src/code/expected/hash.txt',
        'OUT_WEB=@site/src/code/expected/web.txt')

    foreach ($code in $languages.Keys) {
        $strings = Read-Strings $code
        $root = if ($code -eq 'en') { '' } else { '../' }
        $dir = if ($code -eq 'en') { '' } else { "$code/" }
        New-Item -ItemType Directory -Force -Path (Join-Path $repo "site\$dir") | Out-Null

        # The release list in this language.
        $list = New-Object System.Text.StringBuilder
        for ($i = 0; $i -lt $releases.Count; $i++) {
            $r = $releases[$i]
            $badge = if ($i -eq 0) { $strings['T_REL_LATEST'] } else { $strings['T_REL_OLDER'] }
            [void]$list.AppendLine("<article class=""card release"" id=""v$($r.version)""><header><h2>MINK $($r.version)</h2><span class=""badge"">$badge</span><time datetime=""$($r.date)"">$($r.date)</time></header>")
            foreach ($a in $r.assets) {
                $name = Protect-Html $a.name; $url = Protect-Html $a.url; $sha = Protect-Html $a.sha256
                $size = [string]::Format([cultureinfo]::InvariantCulture, '{0:N1} MB', $a.size / 1e6)
                [void]$list.AppendLine("<div class=""asset""><div><b>$name</b> <span class=""dim"">$size</span><div class=""hash"">SHA-256 $sha</div></div><a class=""btn glass"" href=""$url"">$($strings['T_REL_DOWNLOAD'])</a></div>")
            }
            if ($r.notes) { [void]$list.AppendLine("<details><summary>$($strings['T_REL_NOTES'])</summary><div class=""notes"" lang=""en"">$(ConvertFrom-Notes $r.notes)</div></details>") }
            [void]$list.AppendLine('</article>')
        }
        Write-Text (Join-Path $gen "releases_$code.html") $list.ToString()

        foreach ($page in $pages) {
            $file = if ($page -eq 'index') { '' } else { "$page.html" }
            $links = foreach ($other in $languages.Keys) {
                $href = if ($other -eq 'en') { "$root$file" } else { "$root$other/$file" }
                if (-not $href) { $href = './' }
                $current = if ($other -eq $code) { ' aria-current="true"' } else { '' }
                "<a href=""$href"" lang=""$other""$current>$($languages[$other])</a>"
            }
            $switcher = "<details class=""lang""><summary aria-label=""$($strings['T_NAV_LANGUAGE'])"">$($code.ToUpper())</summary><div>$($links -join '')</div></details>"
            # Order matters: included files first, then the words, then the values the words mention.
            $data = @(
                'HEADER=@@site/src/partials/header.html', 'FOOTER=@@site/src/partials/footer.html',
                "RELEASES_LIST=@@site/src/gen/releases_$code.html", "SWITCHER=$switcher", "VERSION_OPTIONS=$options"
            ) + ($strings.Keys | ForEach-Object { "$_=$($strings[$_])" }) + $samples + $scalars + @("R=$root", "DIR=$dir", "LANG=$code") + $sources  # last, so tokens in shown source stay as written
            $dataFile = Join-Path $gen 'page.data'
            Write-Text $dataFile (($data -join "`n") + "`n")
            & .\testapps\sitegen\main.exe "site\src\pages\$page.tpl.html" site\src\gen\page.data "site\$dir$page.html" | Out-Null
            if ($LASTEXITCODE -ne 0) { throw "sitegen failed on $dir$page" }
        }
        Write-Host "built $code ($($pages.Count) pages)"
        if ($code -ne 'en') { Write-Text (Join-Path $gen "course_$code.data") (($data -join "`n") + "`n") }
    }

    # English-only pages share the English header and footer. Their data file is also used by build_docs.ps1.
    $strings = Read-Strings 'en'
    # The hex strip is the first bytes of a real hello.exe built by this compiler right now.
    $helloDir = Join-Path ([System.IO.Path]::GetTempPath()) ('mink-site-hello-' + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Force -Path $helloDir | Out-Null
    try {
        Copy-Item (Join-Path $repo 'site\src\code\hello.mink') (Join-Path $helloDir 'hello.mink')
        & $Mink build (Join-Path $helloDir 'hello.mink') | Out-Null
        if ($LASTEXITCODE -ne 0) { throw 'hello.mink did not build' }
        $bytes = [System.IO.File]::ReadAllBytes((Join-Path $helloDir 'hello.exe'))
    }
    finally { Remove-Item -Recurse -Force $helloDir -ErrorAction SilentlyContinue }
    $english = @(
        'HEADER=@@site/src/partials/header.html', 'FOOTER=@@site/src/partials/footer.html',
        'BENCH_ROWS=@@site/src/gen/bench_rows.html', 'DOCCARDS=@@site/src/gen/doccards.html', 'SWITCHER=',
        ('HELLO_BYTES=' + [string]::Format([cultureinfo]::InvariantCulture, '{0:N0}', $bytes.Length))
    ) + ($strings.Keys | ForEach-Object { "$_=$($strings[$_])" }) + $samples + $scalars + @('R=', 'DIR=', 'LANG=en')
    Write-Text (Join-Path $gen 'site.en.data') (($english -join "`n") + "`n")

    & (Join-Path $PSScriptRoot 'build_docs.ps1') -Mink $Mink
    & (Join-Path $PSScriptRoot 'build_agent_file.ps1')
    foreach ($code in @($languages.Keys | Where-Object { $_ -ne 'en' })) {
        # The page's own words, with a language menu that points at the same chapter in the others.
        $file = Join-Path $gen "course_$code.data"
        & (Join-Path $PSScriptRoot 'build_course.ps1') -Code $code -DataFile $file
        Remove-Item $file -Force
        Write-Host "built the course in $code"
    }
    foreach ($tpl in Get-ChildItem site\src -Filter *.tpl.html) {
        $name = $tpl.Name -replace '\.tpl\.html$', '.html'
        & .\testapps\sitegen\main.exe "site\src\$($tpl.Name)" site\src\gen\site.en.data "site\$name" | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "sitegen failed on $($tpl.Name)" }
        Write-Host "built site\$name"
    }
    Remove-Item (Join-Path $gen 'page.data') -Force

    # A machine-readable pointer to the newest release.
    $latest = [ordered]@{ version = $releases[0].version; date = $releases[0].date; assets = $releases[0].assets }
    Write-Text (Join-Path $repo 'site\latest.json') (ConvertTo-Json $latest -Depth 5)

    # Sitemap: every page that exists.
    $siteDir = (Join-Path $repo 'site') + '\'
    $urls = Get-ChildItem site -Recurse -Filter *.html | Where-Object { $_.FullName -notlike '*\site\src\*' -and $_.Name -ne '404.html' } |
        ForEach-Object { $_.FullName.Substring($siteDir.Length).Replace('\', '/') -replace '(^|/)index\.html$', '$1' } | Sort-Object
    $map = "<?xml version=""1.0"" encoding=""UTF-8""?>`n<urlset xmlns=""http://www.sitemaps.org/schemas/sitemap/0.9"">`n" +
        (($urls + 'llms.txt' | ForEach-Object { "  <url><loc>$base$_</loc></url>" }) -join "`n") + "`n</urlset>`n"
    Write-Text (Join-Path $repo 'site\sitemap.xml') $map
}
finally { Pop-Location }
