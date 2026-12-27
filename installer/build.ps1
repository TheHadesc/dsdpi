param(
    [string]$ResourceCompiler,
    [string]$MakeNSIS,
    [ValidatePattern('^[a-z0-9_-]+$')][string]$PreviousId
)

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
Push-Location $root
try {
    New-Item -ItemType Directory -Force .build, dist | Out-Null

    # Allow the project-local Rust installation as well as a standard Rust installation.
    $cargo = Get-Command cargo -ErrorAction SilentlyContinue
    if ($cargo) {
        $cargo = $cargo.Source
    } else {
        $env:CARGO_HOME = Join-Path $root '.build/cargo'
        $env:RUSTUP_HOME = Join-Path $root '.build/rustup'
        $cargo = Join-Path $env:CARGO_HOME 'bin/cargo.exe'
        if (-not (Test-Path -LiteralPath $cargo)) { throw 'Install Rust before building.' }
    }

    function Get-VerifiedArchive($Name, $Url, $Hash, $Destination) {
        $archive = Join-Path '.build' $Name
        if (-not (Test-Path $archive)) {
            Invoke-WebRequest $Url -OutFile "$archive.part"
            Move-Item -LiteralPath "$archive.part" -Destination $archive
        }
        if ((Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash -ne $Hash) {
            throw "SHA-256 mismatch: $archive"
        }
        Expand-Archive -LiteralPath $archive -DestinationPath $Destination -Force
    }

    Get-VerifiedArchive 'goodbyedpi-0.2.3rc3-2.zip' `
        'https://github.com/ValdikSS/GoodbyeDPI/releases/download/0.2.3rc3/goodbyedpi-0.2.3rc3-2.zip' `
        '37f96b32d050dadcc930a639eba68e1ccd57ed5c04a5f77dfca908f01905a4c5' '.build/goodbyedpi-0.2.3rc3'
    Get-VerifiedArchive 'zapret2-v1.0.9.zip' `
        'https://github.com/bol-van/zapret2/releases/download/v1.0.9/zapret2-v1.0.9.zip' `
        'e0c9bcc6044e285717bab15a2d32f9cb2ea1c266f51bcea03277d6509e47789f' '.build/zapret2-v1.0.9'

    if (-not $ResourceCompiler) {
        $sdk = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits/10/bin'
        $ResourceCompiler = Get-ChildItem "$sdk/*/x64/rc.exe" | Sort-Object FullName -Descending |
            Select-Object -First 1 -ExpandProperty FullName
    }
    if (-not $MakeNSIS) {
        $MakeNSIS = Join-Path ${env:ProgramFiles(x86)} 'NSIS/makensis.exe'
    }

    $resource = Join-Path $root '.build/zdpi-resource.res'
    Push-Location $PSScriptRoot
    try {
        & $ResourceCompiler /nologo /c65001 /fo $resource zdpi.rc
        if ($LASTEXITCODE -ne 0) { throw 'Resource compilation failed.' }
    } finally {
        Pop-Location
    }

    $resourceHash = (Get-FileHash $resource).Hash
    $hashedResource = Join-Path $root ".build/zdpi-resource-$resourceHash.res"
    Move-Item -LiteralPath $resource -Destination $hashedResource -Force
    & $cargo rustc --locked --release --target x86_64-pc-windows-msvc -- -C "link-arg=$hashedResource" -C 'link-arg=/MANIFEST:NO'
    if ($LASTEXITCODE -ne 0) { throw 'Rust compilation failed.' }

    $metadata = & $cargo metadata --locked --format-version 1 --filter-platform x86_64-pc-windows-msvc
    if ($LASTEXITCODE -ne 0) { throw 'Dependency metadata failed.' }
    Set-Content -LiteralPath .build/rust-metadata.json -Value $metadata -Encoding utf8
    python installer/rust-notices.py .build/rust-metadata.json .build/RUST-DEPENDENCIES.txt
    if ($LASTEXITCODE -ne 0) { throw 'Dependency license notices failed.' }

    $appExe = Join-Path $root 'target/x86_64-pc-windows-msvc/release/zdpi.exe'
    if (-not (Test-Path -LiteralPath $appExe)) { throw "Compiled application is missing: $appExe" }
    Push-Location $PSScriptRoot
    try {
        $options = @()
        if ($PreviousId) { $options += "/DPreviousId=$PreviousId" }
        & $MakeNSIS /V2 /INPUTCHARSET UTF8 "/DAPP_EXE=$appExe" @options setup.nsi
        if ($LASTEXITCODE -ne 0) { throw 'Installer compilation failed.' }
    } finally {
        Pop-Location
    }
} finally {
    Pop-Location
}
