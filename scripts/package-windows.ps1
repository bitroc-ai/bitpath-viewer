param([string]$MakeNsis = "makensis.exe")

$ErrorActionPreference = "Stop"
$PSNativeCommandUseErrorActionPreference = $true
Push-Location (Split-Path $PSScriptRoot)
$Payload = Join-Path ([System.IO.Path]::GetTempPath()) ("bitpath-viewer-" + [guid]::NewGuid().ToString("N"))
$PreviousFlags = $env:RUSTFLAGS
$PreviousTargetDir = $env:CARGO_TARGET_DIR
$PreviousToolchain = $env:CMAKE_TOOLCHAIN_FILE
try {
    $Target = "x86_64-pc-windows-msvc"
    $Version = ((Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value)
    $Dist = (New-Item -ItemType Directory -Force "dist").FullName
    if (-not $env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR = Join-Path $PWD "target" }
    $env:RUSTFLAGS = "$PreviousFlags -C target-feature=+crt-static".Trim()
    $env:CMAKE_TOOLCHAIN_FILE = Join-Path $PSScriptRoot "windows-static-crt.cmake"
    cargo build --release --locked --target $Target
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed ($LASTEXITCODE)" }
    New-Item -ItemType Directory $Payload | Out-Null
    Copy-Item (Join-Path $env:CARGO_TARGET_DIR "$Target/release/bitpath-viewer.exe") $Payload
    Copy-Item "assets/bitpath.ico" $Payload
    python scripts/package-deps.py windows $Target $Payload (Join-Path $Payload "Licenses")
    if ($LASTEXITCODE -ne 0) { throw "Dependency staging failed ($LASTEXITCODE)" }
    $Output = Join-Path $Dist "BitPath-Viewer-$Version-$Target-Setup.exe"
    & $MakeNsis "/WX" "/DPAYLOAD=$Payload" "/DOUTFILE=$Output" "/DVERSION=$Version" "scripts/installer.nsi"
    if ($LASTEXITCODE -ne 0) { throw "NSIS failed ($LASTEXITCODE)" }
    Write-Output $Output
} finally {
    $env:RUSTFLAGS = $PreviousFlags
    $env:CARGO_TARGET_DIR = $PreviousTargetDir
    $env:CMAKE_TOOLCHAIN_FILE = $PreviousToolchain
    Remove-Item -Recurse -Force $Payload -ErrorAction SilentlyContinue
    Pop-Location
}
