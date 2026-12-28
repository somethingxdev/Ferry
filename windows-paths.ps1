# Keep Windows build directories out of Rust panic messages and source locations.
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME '.cargo' }
$paths = @($HOME, $cargoHome, $PSScriptRoot, $env:CARGO_TARGET_DIR) | Where-Object { $_ }
$flags = if ($env:CARGO_ENCODED_RUSTFLAGS) {
    $env:CARGO_ENCODED_RUSTFLAGS.Split([char]31)
} elseif ($env:RUSTFLAGS) {
    $env:RUSTFLAGS -split ' +'
}
$maps = foreach ($path in $paths) {
    "--remap-path-prefix=$path=."
}
$env:CARGO_ENCODED_RUSTFLAGS = (@($flags) + $maps) -join [char]31
