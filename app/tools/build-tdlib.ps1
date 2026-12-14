# Builds TDLib from source into .\tdlib on Windows, the folder cargo links against.
# Needs Visual Studio with "Desktop development with C++", git, cmake and vcpkg (VCPKG_ROOT, or VCPKG_INSTALLATION_ROOT
# on GitHub runners). OpenSSL and zlib are linked statically into tdjson.dll, so only tdjson.dll ships with the app.
# The commit and version are read from build-tdlib.sh, so both systems build the same TDLib.
$ErrorActionPreference = "Stop"
$PSNativeCommandUseErrorActionPreference = $true

$root = Split-Path -Parent $PSScriptRoot
$linux = Get-Content (Join-Path $PSScriptRoot "build-tdlib.sh") -Raw
$commit = [regex]::Match($linux, '(?m)^TDLIB_COMMIT=(\w+)').Groups[1].Value
$version = [regex]::Match($linux, '(?m)^TDLIB_VERSION=([\d.]+)').Groups[1].Value
if (-not $commit -or -not $version) { throw "TDLIB_COMMIT or TDLIB_VERSION is missing from build-tdlib.sh." }

$vcpkg = if ($env:VCPKG_ROOT) { $env:VCPKG_ROOT } else { $env:VCPKG_INSTALLATION_ROOT }
if (-not $vcpkg -or -not (Test-Path (Join-Path $vcpkg "vcpkg.exe"))) {
    throw "vcpkg not found. Install it (https://learn.microsoft.com/vcpkg/get_started/get-started) and set VCPKG_ROOT."
}
foreach ($tool in "git", "cmake") {
    if (-not (Get-Command $tool -ErrorAction SilentlyContinue)) { throw "Missing $tool." }
}

# Static libraries with the dynamic C runtime, the same runtime TDLib and Rust use.
$triplet = "x64-windows-static-md"
& (Join-Path $vcpkg "vcpkg.exe") install --triplet $triplet gperf openssl zlib

$source = Join-Path $root ".tdlib-build\td"
$install = Join-Path $root "tdlib"
if (-not (Test-Path (Join-Path $source ".git"))) { git clone https://github.com/tdlib/td.git $source }
git -C $source fetch --quiet origin $commit
git -C $source checkout --quiet $commit
if (-not (Select-String -Path (Join-Path $source "CMakeLists.txt") -SimpleMatch "project(TDLib VERSION $version " -Quiet)) {
    throw "Commit $commit is not TDLib $version."
}

cmake -S $source -B (Join-Path $source "build") -A x64 `
    "-DCMAKE_INSTALL_PREFIX:PATH=$install" `
    "-DCMAKE_TOOLCHAIN_FILE:FILEPATH=$vcpkg\scripts\buildsystems\vcpkg.cmake" `
    "-DVCPKG_TARGET_TRIPLET=$triplet"
cmake --build (Join-Path $source "build") --target install --config Release --parallel
Write-Output "TDLib $version installed in $install"
