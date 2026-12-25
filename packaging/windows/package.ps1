# Builds Ferrum on Windows and packs it. The results appear in dist\:
#
#   ferrum-VERSION-windows-x86_64.zip         unpack anywhere and start ferrum.exe
#   ferrum-VERSION-windows-x86_64-setup.exe   installer, if NSIS is installed
#                                             (https://nsis.sourceforge.io)
#
# Run it with:  powershell -ExecutionPolicy Bypass -File packaging\windows\package.ps1

$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "..\..")

function Invoke-Checked {
    param([string] $Program, [string[]] $Arguments)
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Program failed with exit code $LASTEXITCODE" }
}

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.*)"').Matches[0].Groups[1].Value
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "target" }
$name = "ferrum-$version-windows-x86_64"
$folder = "dist\$name"

Invoke-Checked cargo @("build", "--locked", "--profile", "dist", "-p", "ferrum", "-p", "ferrum-engine")

if (Test-Path $folder) { Remove-Item -Recurse $folder }
New-Item -ItemType Directory -Force $folder | Out-Null
Copy-Item "$target\dist\ferrum.exe", "$target\dist\ferrum-uci.exe" $folder
Copy-Item docs\GUIDE.md $folder
Invoke-Checked cargo @("run", "--locked", "--quiet", "-p", "ferrum-tools", "--",
    "notices", "--out", "$folder\THIRD-PARTY-LICENSES.txt")

Compress-Archive -Force -Path $folder -DestinationPath "dist\$name.zip"
Write-Output "dist\$name.zip"

$makensis = Get-Command makensis -ErrorAction SilentlyContinue
if (-not $makensis) {
    $makensis = Get-Item "${env:ProgramFiles(x86)}\NSIS\makensis.exe" -ErrorAction SilentlyContinue
}
if ($makensis) {
    $source = (Resolve-Path $folder).Path
    $out = Join-Path (Resolve-Path dist).Path "$name-setup.exe"
    Invoke-Checked "$makensis" @("/V2", "/DVERSION=$version", "/DSOURCE=$source", "/DOUT=$out",
        "packaging\windows\installer.nsi")
    Write-Output "dist\$name-setup.exe"
} else {
    Write-Output "NSIS was not found, so there is no installer."
}
Remove-Item -Recurse $folder
