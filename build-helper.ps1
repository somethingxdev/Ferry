$ErrorActionPreference = 'Stop'
$revision = 'f79e7f43e3bdc27815588d760df126802adbd799'
$source = Join-Path $PSScriptRoot 'target\anisette-source'
$runtime = Split-Path $PSScriptRoot -Parent
$adi = Join-Path $runtime 'CoreADI-26.x86_64'
if ((Get-FileHash $adi).Hash -ne '4B6B320F08EDCF5D65ED1141399B76A8D9323FEE2045C577C5D2F30F35A5DAE1') {
    throw 'Expected CoreADI-26.x86_64 from macOS 26.7.1 (25G241)'
}
if (!(Test-Path $source)) {
    git clone https://github.com/fdkevin0/anisette-server-rs.git $source
    if ($LASTEXITCODE) { throw 'Download failed' }
    git -C $source checkout --detach $revision
    if ($LASTEXITCODE) { throw 'Checkout failed' }
}
if ((git -C $source rev-parse HEAD) -ne $revision -or (git -C $source status --porcelain)) {
    throw 'Local source changed'
}
$oldPath = $env:PATH
$oldFlags = $env:CARGO_ENCODED_RUSTFLAGS
$oldClang = $env:LIBCLANG_PATH
$env:PATH = "$PSScriptRoot\.venv\Scripts;$env:PATH"
if (!$env:LIBCLANG_PATH) { $env:LIBCLANG_PATH = Split-Path (Get-Command clang).Source }
Push-Location $source
$patch = Join-Path $PSScriptRoot 'anisette-v3.patch'
$applied = $false
try {
    git apply --index $patch
    if ($LASTEXITCODE) { throw 'Cannot apply the Ferry V3 patch' }
    $applied = $true
    . "$PSScriptRoot\windows-paths.ps1"
    $deps = cargo tree --locked -p anisette-server --edges normal --prefix none
    if ($LASTEXITCODE -or ($deps -match '^(reqwest|sync_wrapper|ring|aws-lc-sys) ')) {
        throw 'Unexpected dependency in V3 helper'
    }
    cargo --config 'profile.release.strip=true' build --locked --release --target-dir target --quiet
    if ($LASTEXITCODE) { throw 'Anisette build failed' }
    & .\target\release\anisette-server.exe --backend macos --binary $adi --check
    if ($LASTEXITCODE) { throw 'macOS ADI check failed' }
    Copy-Item .\target\release\anisette-server.exe $runtime -Force
    (Get-FileHash .\target\release\anisette-server.exe).Hash.ToLowerInvariant() | Set-Content (Join-Path $PSScriptRoot 'helper.sha256') -Encoding Ascii
} finally {
    $env:PATH = $oldPath
    $env:CARGO_ENCODED_RUSTFLAGS = $oldFlags
    $env:LIBCLANG_PATH = $oldClang
    Pop-Location
    if ($applied) {
        git -C $source apply --index --reverse $patch
        if ($LASTEXITCODE) { throw 'Could not undo the helper patch' }
    }
}
