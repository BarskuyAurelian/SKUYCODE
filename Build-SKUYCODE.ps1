# Build the native x64 Windows client and stage a matching OpenCode v2 server.
[CmdletBinding()]
param([switch]$Optimized, [string]$CliFile)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if ($env:OS -ne 'Windows_NT') { throw 'Run this script on Windows x64.' }
$root = $PSScriptRoot
Push-Location $root
try {
    $env:OPENCODE_RUNE_EMBED_PLUGINS = '1'
    $env:OPENCODE_RUNE_WINDOW_TITLE = 'SKUYCODE'
    $env:OPENCODE_RUNE_BUNDLE_ID = 'dev.skuycode.app'
    $env:OPENCODE_RUNE_URL_SCHEME = 'skuycode'
    $env:OPENCODE_RUNE_VERSION = '1.9.0'
    if (-not $env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR = Join-Path $root 'target' }
    $target = 'x86_64-pc-windows-msvc'
    $profile = if ($Optimized) { 'release-quick' } else { 'dev-fast' }
    $out = Join-Path $root 'target/SKUYCODE'
    New-Item -ItemType Directory -Path $out -Force | Out-Null
    $cli = Join-Path $out 'opencode-cli.exe'
    if ($CliFile) {
        if ((Resolve-Path $CliFile).Path -ne $cli) { Copy-Item -LiteralPath $CliFile -Destination $cli }
    } elseif (!(Test-Path $cli)) {
        node scripts/fetch-cli.mjs --target windows-x64 --dest $out --version 2.6.3
        if ($LASTEXITCODE) { throw 'Could not download the pinned OpenCode CLI. Use -CliFile with the portable copy.' }
    }
    if ((Get-FileHash $cli -Algorithm SHA256).Hash -ne 'fa835dbab886b31ae05fd706e1a603131024d3a7c8abd9ab9ab0330074506080') {
        throw 'The CLI does not match the pinned Windows x64 baseline package.'
    }
    Set-Content -LiteralPath (Join-Path $out 'opencode-cli.version') -Encoding ascii -Value '2.6.3'
    $compileArgs = @('build','--locked','--target',$target,'-p','opencode-desktop','--profile',$profile,'--no-default-features')
    if ($Optimized) {
        $compileArgs += @('--config','profile.release-quick.opt-level=2','--config','profile.release-quick.codegen-units=64')
    }
    # Cargo's `[patch]` table cannot be target-scoped, so the Wayland/Linux-only
    # `sctk-adwaita` patch is unused on Windows and Cargo prints one benign
    # `warning: patch ... was not used in the crate graph` block. Drop only that
    # warning and its help lines; every other Cargo diagnostic is printed as-is.
    $skipPatchHelp = 0
    cargo @compileArgs 2>&1 | ForEach-Object {
        $line = "$_"
        if ($skipPatchHelp -gt 0 -and $line -match '^(help:|      )') {
            $skipPatchHelp--
            return
        }
        $skipPatchHelp = 0
        if ($line -match '^warning: patch `.*` was not used in the crate graph$') {
            $skipPatchHelp = 4
            return
        }
        $line
    }
    if ($LASTEXITCODE) { throw 'Cargo build failed. Check the first error above.' }
    Copy-Item (Join-Path $env:CARGO_TARGET_DIR "$target/$profile/opencode-desktop.exe") "$out/SKUYCODE.exe"
    foreach ($file in @('LICENSE','THIRD_PARTY_NOTICES.md','Install.bat','skuycode/START-HERE.txt','skuycode/Install-SKUYCODE.ps1','skuycode/OpenCode-CLI-LICENSE.txt')) {
        Copy-Item $file $out
    }
    Copy-Item 'skuycode/skills/LICENSE' "$out/Superpowers-LICENSE.txt"
    $bundle = Join-Path $out 'Bundled'
    foreach ($name in @('skills','word','office')) {
        $dir = Join-Path $bundle $name
        if (Test-Path -LiteralPath $dir) { Remove-Item -LiteralPath $dir -Recurse -Force }
    }
    New-Item -ItemType Directory -Force -Path "$bundle/skills" | Out-Null
    Get-ChildItem 'skills' -Directory | Where-Object { $_.Name -ne 'rune-ui' -and $_.Name -notlike '.*' } | ForEach-Object {
        Copy-Item -LiteralPath $_.FullName -Destination (Join-Path "$bundle/skills" $_.Name) -Recurse -Force
    }
    Get-ChildItem "$bundle/skills" -Recurse -Directory | Where-Object { $_.Name -eq '__pycache__' } | Remove-Item -Recurse -Force
    Get-ChildItem "$bundle/skills" -Recurse -File | Where-Object { $_.Extension -eq '.pyc' -or $_.Name -eq '.DS_Store' } | Remove-Item -Force
    Copy-Item 'skuycode/bundled/word' "$bundle/word" -Recurse -Force
    Copy-Item 'skuycode/bundled/office' "$bundle/office" -Recurse -Force
    if (!(Test-Path "$out/SKUYCODE.profile.md")) { Copy-Item 'skuycode/SKUYCODE.profile.md' "$out/SKUYCODE.profile.md" }
    Push-Location 'skuycode/connect'
    try {
        go build -trimpath -ldflags="-H windowsgui -s -w" -o "$out/SKUYCODE Connect.exe" .
        if ($LASTEXITCODE) { throw 'Install Go 1.24.5 or newer and rebuild.' }
    } finally { Pop-Location }
    foreach ($name in @('GitHub-CLI-LICENSE.txt','Go-LICENSE.txt')) { Copy-Item "skuycode/$name" $out }
    $browser = Join-Path $out 'Browser'
    New-Item -ItemType Directory -Force -Path $browser | Out-Null
    Copy-Item 'skuycode/index.json' $browser
    $sha = '9740af60994bc837d44d85633caedbd0561598cd2e688b31bdc5a34cf5caf254'
    $bundle = Join-Path $browser 'engine.tar.zst'
    if (!(Test-Path $bundle)) { Invoke-WebRequest -UseBasicParsing "https://anoma.ly/release/opencode-rune/files/$sha/OpenCode-Browser-Engine-158.0.7.58-windows-x64.tar.zst" -OutFile $bundle }
    if ((Get-FileHash $bundle -Algorithm SHA256).Hash -ne $sha) { throw 'Invalid browser archive hash.' }
    $ghzip = Join-Path $root 'target/gh.zip'
    if (!(Test-Path $ghzip)) { Invoke-WebRequest -UseBasicParsing 'https://github.com/cli/cli/releases/download/v2.108.0/gh_2.108.0_windows_amd64.zip' -OutFile $ghzip }
    if ((Get-FileHash $ghzip -Algorithm SHA256).Hash -ne 'fbf16c540c4c167fd0b55da15e52cd62ee47a36bdb54e3092583699eff301ef7') { throw 'Invalid GitHub CLI archive hash.' }
    Expand-Archive -Path $ghzip -DestinationPath 'target/gh' -Force
    Copy-Item 'target/gh/bin/gh.exe' $out
    Write-Host "Ready in $out"
} finally { Pop-Location }
