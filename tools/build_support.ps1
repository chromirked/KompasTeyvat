function Get-KompasToolPath([string]$LlvmBin, [string]$CurrentPath) {
    if (!$LlvmBin) { return $CurrentPath }
    return (@($LlvmBin) + @($CurrentPath.Split(';') | Where-Object { $_ -ne $LlvmBin })) -join ';'
}

function Install-KompasBinary([string]$Source, [string]$Destination) {
    $stage = "$Destination.$([guid]::NewGuid()).tmp"
    try {
        [IO.File]::Copy($Source, $stage)
        if ([IO.File]::Exists($Destination)) {
            [IO.File]::Replace($stage, $Destination, [NullString]::Value)
        } else {
            [IO.File]::Move($stage, $Destination)
        }
    } finally {
        if ([IO.File]::Exists($stage)) { [IO.File]::Delete($stage) }
    }
}
