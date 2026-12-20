param(
    [switch]$Dev,
    [switch]$Check,
    [switch]$Test
)

$ErrorActionPreference = "Stop"
. "$PSScriptRoot\tools\build_support.ps1"

$llvmBin = Get-Item "$env:LOCALAPPDATA\Microsoft\WinGet\Packages\MartinStorsjo.LLVM-MinGW.MSVCRT*\llvm-mingw-*\bin" -ErrorAction SilentlyContinue | Select-Object -First 1 -ExpandProperty FullName
$env:PATH = Get-KompasToolPath $llvmBin $env:PATH
$sysroot = (& rustc --print sysroot).Trim()
$scLib = Join-Path $sysroot "lib\rustlib\x86_64-pc-windows-gnu\lib\self-contained"
if (Test-Path $scLib) {
    $env:LIBRARY_PATH = if ($env:LIBRARY_PATH) { "$scLib;$env:LIBRARY_PATH" } else { $scLib }
}

Push-Location (Join-Path $PSScriptRoot "rust")
try {
    if ($Check) {
        cargo check --workspace
    } elseif ($Test) {
        & "$PSScriptRoot\tools\test_build.ps1"
        if (Get-Command node -ErrorAction SilentlyContinue) {
            node "$PSScriptRoot\tools\test_bridge.mjs"
            if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        } else {
            Write-Warning "Skipping offline bridge tests because Node.js is unavailable."
        }
        cargo test --workspace --lib --exclude kt-win32 -- --test-threads=3
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        cargo test -p kt-app --bin KompasTeyvat
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        cargo test -p kt-win32 --lib -- --test-threads=1
    } elseif ($Dev) {
        cargo build -p kt-app
    } else {
        cargo build --release -p kt-app
    }
    if ($LASTEXITCODE -ne 0) {
        exit $LASTEXITCODE
    }
    if ($Dev -or (-not $Check -and -not $Test)) {
        $profile = if ($Dev) { "debug" } else { "release" }
        $distDir = Join-Path $PSScriptRoot "dist"
        New-Item -ItemType Directory -Force -Path $distDir | Out-Null
        Install-KompasBinary (Join-Path $PSScriptRoot "rust\target\$profile\KompasTeyvat.exe") (Join-Path $distDir "KompasTeyvat.exe")
        $wvDll = Get-ChildItem -Recurse -Path "$env:USERPROFILE\.cargo\registry\src" -Filter "WebView2Loader.dll" -ErrorAction SilentlyContinue | Where-Object { $_.FullName -match "x64" } | Select-Object -First 1
        if ($wvDll) {
            $loader = Join-Path $distDir "WebView2Loader.dll"
            if (!(Test-Path -LiteralPath $loader) -or
                (Get-FileHash -LiteralPath $loader).Hash -ne (Get-FileHash -LiteralPath $wvDll.FullName).Hash) {
                Copy-Item -Force -LiteralPath $wvDll.FullName -Destination $loader
            }
        }
        Write-Host "`nBuild ($profile) selesai: dist\KompasTeyvat.exe" -ForegroundColor Green
    }
} finally {
    Pop-Location
}
