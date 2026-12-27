# Per-user installation: copies the portable app to %LOCALAPPDATA%\Programs\SKUYCODE,
# creates Start menu and Desktop shortcuts, and optionally launches it.
# No administrator rights and no development tools are required.
[CmdletBinding()]
param([switch]$Launch)
$ErrorActionPreference = 'Stop'
$dst = Join-Path $env:LOCALAPPDATA 'Programs/SKUYCODE'
$exe = Join-Path $dst 'SKUYCODE.exe'
$files = @('SKUYCODE.exe','SKUYCODE Connect.exe','gh.exe','GitHub-CLI-LICENSE.txt','Go-LICENSE.txt','opencode-cli.exe','opencode-cli.version','LICENSE','THIRD_PARTY_NOTICES.md','START-HERE.txt','Superpowers-LICENSE.txt','OpenCode-CLI-LICENSE.txt','SKUYCODE.profile.md','Browser/index.json','Browser/engine.tar.zst')
foreach ($file in $files) {
    if (!(Test-Path -LiteralPath (Join-Path $PSScriptRoot $file) -PathType Leaf)) { throw "Missing $file. Extract the whole ZIP first." }
}
foreach ($required in @('Bundled/skills','Bundled/word/package.json','Bundled/office/uv.lock')) {
    if (!(Test-Path -LiteralPath (Join-Path $PSScriptRoot $required))) { throw "Missing $required. Extract the whole ZIP first." }
}
if (Get-Process -Name 'SKUYCODE' -ErrorAction SilentlyContinue) {
    throw 'SKUYCODE is currently running. Close it first, then run Install.bat again.'
}
# Remove Windows "downloaded from the internet" marks so the installed unsigned
# app does not trigger SmartScreen. (A code-signing certificate is the permanent
# fix; this only clears the download mark on files you already chose to run.)
Get-ChildItem -LiteralPath $PSScriptRoot -Recurse -File -ErrorAction SilentlyContinue | Unblock-File -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path $dst | Out-Null
foreach ($file in $files) {
    $to = Join-Path $dst $file
    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $to) | Out-Null
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot $file) -Destination $to -Force
}
function Copy-SKUYCODETree([string]$From, [string]$To) {
    New-Item -ItemType Directory -Force -Path $To | Out-Null
    Get-ChildItem -LiteralPath $From -Force | ForEach-Object {
        $target = Join-Path $To $_.Name
        if ($_.PSIsContainer) { Copy-SKUYCODETree $_.FullName $target }
        else { Copy-Item -LiteralPath $_.FullName -Destination $target -Force }
    }
}
Copy-SKUYCODETree (Join-Path $PSScriptRoot 'Bundled') (Join-Path $dst 'Bundled')
function New-SKUYCODEShortcut([string]$Path) {
    $link = (New-Object -ComObject WScript.Shell).CreateShortcut($Path)
    $link.TargetPath = $exe
    $link.WorkingDirectory = $dst
    $link.IconLocation = "$exe,0"
    $link.Save()
}
New-SKUYCODEShortcut (Join-Path ([Environment]::GetFolderPath('Programs')) 'SKUYCODE.lnk')
New-SKUYCODEShortcut (Join-Path ([Environment]::GetFolderPath('Desktop')) 'SKUYCODE.lnk')
Write-Host "Installed SKUYCODE at $dst. Open it from Start or your Desktop."
if ($Launch) {
    Start-Process -FilePath $exe -WorkingDirectory $dst
}
