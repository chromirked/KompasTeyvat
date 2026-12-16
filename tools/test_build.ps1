$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\build_support.ps1"

$bin = 'C:\LLVM Tools\bin'
foreach ($path in @('C:\GNU', "C:\GNU;$bin", "$bin;C:\GNU", "C:\GNU;$bin;$bin", "$bin-old;$bin")) {
    $ordered = (Get-KompasToolPath $bin $path).Split(';')
    if ($ordered[0] -ne $bin -or @($ordered | Where-Object { $_ -eq $bin }).Count -ne 1) {
        throw "LLVM precedence failed for $path"
    }
}
$root = Join-Path ([IO.Path]::GetTempPath()) "kt-deploy-$([guid]::NewGuid())"
[IO.Directory]::CreateDirectory($root) | Out-Null
$src = Join-Path $root 'build.exe'
$dst = Join-Path $root 'demo.exe'
try {
    [IO.File]::WriteAllText($src, 'original')
    Install-KompasBinary $src $dst
    foreach ($n in @(1, 1024, 65537)) {
        $old = [IO.File]::ReadAllText($dst)
        $new = 'X' * $n
        [IO.File]::WriteAllText($src, $new)
        $handle = [IO.File]::Open($dst, 'Open', 'Read', 'None')
        $failed = $false
        try { Install-KompasBinary $src $dst }
        catch [IO.IOException] { $failed = $true }
        finally { $handle.Dispose() }
        if (!$failed -or [IO.File]::ReadAllText($dst) -cne $old) { throw 'Locked file changed' }
        Install-KompasBinary $src $dst
        if ([IO.File]::ReadAllText($dst) -cne $new) { throw 'Replacement failed' }
    }
} finally {
    [IO.File]::Delete($src)
    [IO.File]::Delete($dst)
    [IO.Directory]::Delete($root)
}
Write-Host "Toolchain path and deployment lock cases passed"
