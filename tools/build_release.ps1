$ErrorActionPreference = 'Stop'
Set-Location (Split-Path -Parent $PSScriptRoot)
$llvm = Get-Item "$env:LOCALAPPDATA\Microsoft\WinGet\Packages\MartinStorsjo.LLVM-MinGW.MSVCRT*\llvm-mingw-*\bin" | Select-Object -First 1 -ExpandProperty FullName
if(!$llvm){throw "LLVM-MinGW not found"}
$env:PATH="$llvm;$env:PATH"
$env:LIBRARY_PATH="$(rustc --print sysroot)\lib\rustlib\x86_64-pc-windows-gnu\lib\self-contained"
$env:CARGO_ENCODED_RUSTFLAGS = @("--remap-path-prefix=$env:USERPROFILE=/home/build","--remap-path-prefix=$PWD=/src","--remap-path-prefix=$($env:USERPROFILE.Replace('\','/'))=/home/build","--remap-path-prefix=$($PWD.Path.Replace('\','/'))=/src") -join [char]31

Push-Location rust
try {
    cargo build --locked --release -p kt-app --target-dir target/distribution
    if ($LASTEXITCODE) { throw 'Release build failed' }
} finally {
    Pop-Location
}
$dir='rust/target/distribution/release'
$dll=Get-Item "$env:USERPROFILE/.cargo/registry/src/*/webview2-com-sys-0.37.0/x64/WebView2Loader.dll" | Select-Object -First 1
Copy-Item -LiteralPath $dll.FullName -Destination "$dir/WebView2Loader.dll" -Force
python tools/package_release.py
if ($LASTEXITCODE) { throw 'Release signing failed' }
