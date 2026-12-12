# Development helper: every check runs on a copy of the real library, never on the library itself.
# Keep this file ASCII: Windows PowerShell 5.1 reads a script without BOM in the ANSI code page.
#
#   .\tools\dev.ps1 home       copy the real library into .demolens-dev\home (no API key, no watched folder)
#   .\tools\dev.ps1 check      encoding scan, clippy, all tests
#   .\tools\dev.ps1 baseline   BEFORE changing the analysis: compute and remember the current results
#   .\tools\dev.ps1 compare    AFTER the change: recompute and list which numbers moved
#   .\tools\dev.ps1 faceit     recompute and compare K/D/A and ADR with FACEIT's numbers (offline)
#   .\tools\dev.ps1 export     export all matches and the series, then check the files for contradictions
#   .\tools\dev.ps1 shots      screenshots of every screen into .demolens-dev\shots
#
# Debug builds are used on purpose: the user may have target\release\demolens.exe open, which locks it.

param(
    [Parameter(Mandatory = $true, Position = 0)]
    [ValidateSet('home', 'check', 'baseline', 'compare', 'faceit', 'export', 'shots')]
    [string]$Action,
    # shots: give up after this many seconds
    [int]$Timeout = 240
)

$ErrorActionPreference = 'Continue'
$utf8 = New-Object System.Text.UTF8Encoding $false
[Console]::OutputEncoding = $utf8
$env:PYTHONIOENCODING = 'utf-8'

$root = Split-Path $PSScriptRoot -Parent
$dev = Join-Path $root '.demolens-dev'
$devHome = Join-Path $dev 'home'
$base = Join-Path $dev 'baseline'
$shots = Join-Path $dev 'shots'
$empty = Join-Path $dev 'watch'
$cli = Join-Path $root 'target\debug\demolens-cli.exe'
$app = Join-Path $root 'target\debug\demolens.exe'
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) { $env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH" }

function Stop-WithError([string]$text) { Write-Output "FAILED: $text"; exit 1 }

# Runs cargo from the project root and prints only what matters. Returns nothing; see $LASTEXITCODE.
function Invoke-Cargo([string[]]$CargoArgs, [string]$Show) {
    Push-Location $root
    try { & cargo @CargoArgs 2>&1 | ForEach-Object { "$_" } | Where-Object { $_ -match $Show } }
    finally { Pop-Location }
}

function Build-Debug([string]$package) {
    Invoke-Cargo @('build', '-p', $package, '--message-format', 'short') '^(error|warning)|: (error|warning)'
    if ($LASTEXITCODE -ne 0) { Stop-WithError "cargo build -p $package" }
}

function New-DevHome {
    $real = Join-Path $env:APPDATA 'demolens'
    if (-not (Test-Path (Join-Path $real 'library.json'))) { Stop-WithError "no real library in $real" }
    if (Test-Path $devHome) { Remove-Item $devHome -Recurse -Force -Confirm:$false }
    New-Item -ItemType Directory -Force $devHome, $empty | Out-Null
    foreach ($n in 'matches', 'maps', 'library.json') {
        $p = Join-Path $real $n
        if (Test-Path $p) { Copy-Item $p (Join-Path $devHome $n) -Recurse }
    }
    # Only harmless settings are carried over. The file must exist: without it the app imports the old
    # tool's API key and watches the real Downloads folder.
    $cfg = [ordered]@{ nick = ''; party = @(); mouse_dpi = 0; sensitivity = 0.0 }
    $old = Join-Path $real 'config.json'
    if (Test-Path $old) {
        $c = [IO.File]::ReadAllText($old, $utf8) | ConvertFrom-Json
        if ($c.nick) { $cfg.nick = $c.nick }
        if ($c.party) { $cfg.party = @($c.party) }
        if ($c.mouse_dpi) { $cfg.mouse_dpi = $c.mouse_dpi }
        if ($c.sensitivity) { $cfg.sensitivity = $c.sensitivity }
    }
    $cfg.api_key = ''
    $cfg.downloads_token = ''
    $cfg.watch_dirs = @($empty)
    $cfg.auto_open_room = $false
    $cfg.poll_minutes = 0
    $cfg.delete_demo_after = $false
    [IO.File]::WriteAllText((Join-Path $devHome 'config.json'), ($cfg | ConvertTo-Json), $utf8)
    Write-Output "dev home: $devHome, analysed matches: $(@(Get-DoneKeys).Count)"
}

function Get-DoneKeys {
    $l = [IO.File]::ReadAllText((Join-Path $devHome 'library.json'), $utf8) | ConvertFrom-Json
    $l.entries | Where-Object { $_.stage -eq 'Done' } | ForEach-Object { $_.key }
}

function Confirm-DevHome { if (-not (Test-Path (Join-Path $devHome 'library.json'))) { New-DevHome } }

# Exports every match and the series into $devHome\exports; a missing analysis.json is computed on the way.
function Export-All {
    $out = Join-Path $devHome 'exports'
    if (Test-Path $out) { Remove-Item (Join-Path $out '*.json') -Confirm:$false }
    $bad = 0
    foreach ($k in Get-DoneKeys) {
        $log = & $cli --data-dir $devHome export $k 2>&1 | ForEach-Object { "$_" }
        if ($LASTEXITCODE -ne 0) { $bad++; Write-Output "$k"; Write-Output $log }
    }
    $log = & $cli --data-dir $devHome export 2>&1 | ForEach-Object { "$_" }
    if ($LASTEXITCODE -ne 0) { $bad++; Write-Output $log }
    if ($bad) { Stop-WithError "$bad exports" }
}

function Update-Analyses {
    Get-ChildItem (Join-Path $devHome 'matches') -Recurse -Filter analysis.json | Remove-Item -Confirm:$false
    Export-All
}

switch ($Action) {
    'home' { New-DevHome }

    'check' {
        $fail = @()
        # UTF-8 read as cp1251 turns every Cyrillic letter into a pair that starts with U+0420 or U+0421
        $ranges = (0xA0, 0xBF), (0x402, 0x40F), (0x452, 0x45F), (0x2013, 0x203A), (0x20AC, 0x20AC), (0x2116, 0x2122)
        $second = -join ($ranges | ForEach-Object { "$([char]$_[0])-$([char]$_[1])" })
        $pair = "[$([char]0x420)$([char]0x421)][$second]"
        $files = @(Get-ChildItem (Join-Path $root 'crates'), (Join-Path $root 'tools') -Recurse -File -Include *.rs, *.toml, *.py, *.ps1)
        foreach ($f in $files) {
            $b = [IO.File]::ReadAllBytes($f.FullName)
            $t = $utf8.GetString($b)
            $why = @()
            if ($b.Length -ge 3 -and $b[0] -eq 0xEF -and $b[1] -eq 0xBB -and $b[2] -eq 0xBF) { $why += 'BOM' }
            if ($t.Contains([string][char]0xFFFD)) { $why += 'invalid UTF-8' }
            if ($t -match "$pair$pair") { $why += 'mojibake' }
            if ($why) { $fail += 'encoding'; Write-Output "$($f.FullName): $($why -join ', ')" }
        }
        Write-Output "encoding: $($files.Count) files scanned"
        Invoke-Cargo @('clippy', '-p', 'demolens_core', '-p', 'demolens', '-p', 'demolens-cli', '--all-targets', '--no-deps', '--message-format', 'short', '--', '-D', 'warnings') 'error|warning|Finished'
        if ($LASTEXITCODE -ne 0) { $fail += 'clippy' }
        Invoke-Cargo @('test', '--message-format', 'short') 'test result: .* [1-9]\d* (passed|failed)|FAILED|panicked|^error|: error|left:|right:'
        if ($LASTEXITCODE -ne 0) { $fail += 'tests' }
        if ($fail) { Stop-WithError (($fail | Select-Object -Unique) -join ', ') }
        Write-Output 'check: OK'
    }

    'baseline' {
        New-DevHome
        Build-Debug 'demolens-cli'
        Update-Analyses
        if (Test-Path $base) { Remove-Item $base -Recurse -Force -Confirm:$false }
        Copy-Item (Join-Path $devHome 'matches') $base -Recurse -Filter analysis.json
        Write-Output "baseline: $(@(Get-ChildItem $base -Recurse -Filter analysis.json).Count) analyses in $base"
    }

    'compare' {
        if (-not (Test-Path $base)) { Stop-WithError 'no baseline: run "baseline" on the code before the change' }
        Confirm-DevHome
        Build-Debug 'demolens-cli'
        Update-Analyses
        & python -I (Join-Path $PSScriptRoot 'compare_analysis.py') $base (Join-Path $devHome 'matches')
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    }

    'faceit' {
        Confirm-DevHome
        Build-Debug 'demolens-cli'
        Update-Analyses
        & python -I (Join-Path $PSScriptRoot 'check_faceit.py') $devHome
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    }

    'export' {
        Confirm-DevHome
        Build-Debug 'demolens-cli'
        Export-All
        & python -I (Join-Path $PSScriptRoot 'check_export.py') (Join-Path $devHome 'exports')
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    }

    'shots' {
        Confirm-DevHome
        Build-Debug 'demolens'
        if (Test-Path $shots) { Remove-Item $shots -Recurse -Force -Confirm:$false }
        $err = Join-Path $dev 'shots.log'
        $p = Start-Process $app -ArgumentList '--data-dir', "`"$devHome`"", '--shots', "`"$shots`"" -PassThru -RedirectStandardError $err
        $null = $p.Handle # without it ExitCode stays empty
        if (-not $p.WaitForExit($Timeout * 1000)) {
            Stop-Process -Id $p.Id -Confirm:$false # our own process only
            Get-Content $err -Tail 15 -Encoding UTF8
            Stop-WithError "still running after $Timeout s; saved: $(@(Get-ChildItem $shots -ErrorAction SilentlyContinue).Count)"
        }
        $n = @(Get-ChildItem $shots -Filter *.png -ErrorAction SilentlyContinue)
        if (-not $n -or $p.ExitCode -ne 0) { Get-Content $err -Tail 15 -Encoding UTF8; Stop-WithError "exit code $($p.ExitCode), screenshots: $($n.Count)" }
        $n | ForEach-Object { $_.FullName }
    }
}
exit 0
