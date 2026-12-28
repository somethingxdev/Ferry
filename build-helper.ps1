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
$env:PATH = "$PSScriptRoot\.venv\Scripts;$env:PATH"
if (!$env:LIBCLANG_PATH) { $env:LIBCLANG_PATH = Split-Path (Get-Command clang).Source }
Push-Location $source
try {
    cargo build --locked --release --target-dir target --quiet
    if ($LASTEXITCODE) { throw 'Anisette build failed' }
    & .\target\release\anisette-server.exe --backend macos --binary $adi --check
    if ($LASTEXITCODE) { throw 'macOS ADI check failed' }
    Copy-Item .\target\release\anisette-server.exe $runtime -Force
    (Get-FileHash .\target\release\anisette-server.exe).Hash.ToLowerInvariant() | Set-Content (Join-Path $PSScriptRoot 'helper.sha256') -Encoding Ascii
} finally {
    Pop-Location
}
