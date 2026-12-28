$ErrorActionPreference = 'Stop'
$oldFlags = $env:CARGO_ENCODED_RUSTFLAGS
Push-Location $PSScriptRoot
try {
    if (!(Test-Path ..\anisette-server.exe)) { & .\build-helper.ps1 }
    . .\windows-paths.ps1
    cargo test --release --locked --quiet
    if ($LASTEXITCODE) { throw 'Tests failed' }
    cargo build --release --locked --quiet
    if ($LASTEXITCODE) { throw 'Build failed' }
    $target = (cargo metadata --locked --format-version 1 --no-deps | ConvertFrom-Json).target_directory
    if ($LASTEXITCODE -or !$target) { throw 'Cannot locate build output' }
    Copy-Item (Join-Path $target 'release\ferry.exe') ..\Ferry.new.exe -Force
    if (Test-Path ..\Ferry.exe) {
        [IO.File]::Replace((Resolve-Path ..\Ferry.new.exe).Path, (Resolve-Path ..\Ferry.exe).Path, [NullString]::Value)
    } else {
        Rename-Item ..\Ferry.new.exe Ferry.exe
    }
    Get-FileHash ..\Ferry.exe
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $oldFlags
    Pop-Location
}
