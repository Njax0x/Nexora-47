param(
    [string]$Work = (Join-Path $PSScriptRoot 'foxhound-work'),
    [string]$Out = (Join-Path $PSScriptRoot '..\launcher\src-tauri\resources\engine')
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$PSDefaultParameterValues['*:ErrorAction'] = 'Stop'

$upstream = 'https://github.com/readmet3xt-lab/foxhound.git'
$base = (Get-Content (Join-Path $PSScriptRoot 'FOXHOUND_BASE') -Raw).Trim()
if ($base -notmatch '^[0-9a-f]{40}$') { throw 'FOXHOUND_BASE must contain a full 40-character commit SHA.' }

if (-not (Test-Path (Join-Path $Work '.git'))) {
    if (Test-Path $Work) { Remove-Item -Recurse -Force $Work }
    git clone --quiet --filter=blob:none --no-checkout $upstream $Work
    if ($LASTEXITCODE -ne 0) { throw 'Could not clone the Foxhound source repository.' }
}

Push-Location $Work
$oldFlags = $env:CARGO_ENCODED_RUSTFLAGS
try {
    git fetch --quiet --depth=1 origin $base
    if ($LASTEXITCODE -ne 0) { throw "Could not fetch Foxhound commit $base." }
    git checkout --quiet --detach FETCH_HEAD
    if ($LASTEXITCODE -ne 0) { throw "Could not check out Foxhound commit $base." }

    $actual = (git rev-parse HEAD).Trim()
    if ($LASTEXITCODE -ne 0 -or $actual -ne $base) { throw "Foxhound source mismatch: expected $base, got $actual." }

    rustup toolchain install 1.98.1 --profile minimal
    if ($LASTEXITCODE -ne 0) { throw 'Could not install the Rust toolchain pinned by Foxhound.' }

    # Match Foxhound's published dist profile: optimized as one unit for x86-64-v3.
    $sep = [char]0x1f
    $env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=" + $env:USERPROFILE + "=~" + $sep + "--remap-path-prefix=" + $Work + "=." + $sep + "-C" + $sep + "target-cpu=x86-64-v3"
    cargo build --profile dist --locked -p victory --target-dir (Join-Path $Work 'target\dist')
    if ($LASTEXITCODE -ne 0) { throw 'Foxhound victory engine build failed.' }
}
finally {
    if ($null -eq $oldFlags) {
        Remove-Item Env:CARGO_ENCODED_RUSTFLAGS -ErrorAction SilentlyContinue
    } else {
        $env:CARGO_ENCODED_RUSTFLAGS = $oldFlags
    }
    Pop-Location
}

$built = Join-Path $Work 'target\dist\dist\victory.exe'
if (-not (Test-Path $built)) { throw "The build did not produce $built." }

# Build-time resources are generated locally and embedded by Tauri; no executable is committed.
if (Test-Path $Out) { Remove-Item -Recurse -Force $Out }
New-Item -ItemType Directory -Force $Out | Out-Null
Copy-Item $built (Join-Path $Out 'victory.exe')
Copy-Item (Join-Path $Work 'LICENSE') (Join-Path $Out 'LICENSE.txt')
Copy-Item (Join-Path $Work 'THIRD_PARTY_NOTICES.md') (Join-Path $Out 'THIRD_PARTY_NOTICES.md')

# FidelityFX runtime files used by Foxhound's FSR 3 frame-generation path.
$fsrTag = 'v2.4.0'
$fsrBase = "https://raw.githubusercontent.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/$fsrTag/Kits/FidelityFX"
$fsr = [ordered]@{
    'amd_fidelityfx_loader_dx12.dll'          = 'E2191D3C0828BE45EB8AFFD4E3EC0378F2293ADC345B772A7170EDCF3B021ECB'
    'amd_fidelityfx_framegeneration_dx12.dll' = 'E6843252F58B0341A0D80F6A20BC0D840643EE95BC48C22CAC08745344577BB6'
}
$fsrDir = Join-Path $Out 'amd'
New-Item -ItemType Directory -Force $fsrDir | Out-Null
foreach ($name in $fsr.Keys) {
    $to = Join-Path $fsrDir $name
    Invoke-WebRequest -Uri "$fsrBase/signedbin/$name" -OutFile $to -UseBasicParsing
    if ((Get-FileHash $to -Algorithm SHA256).Hash -ne $fsr[$name]) {
        Remove-Item $to -Force
        throw "$name does not match its expected SHA-256."
    }
}
Invoke-WebRequest -Uri "$fsrBase/docs/license.md" -OutFile (Join-Path $fsrDir 'LICENSE.md') -UseBasicParsing

$hash = (Get-FileHash (Join-Path $Out 'victory.exe') -Algorithm SHA256).Hash.ToLower()
$translator = & (Join-Path $PSScriptRoot 'translator-key.ps1') -Source $Work
if ($LASTEXITCODE -ne 0 -or -not $translator) { throw 'Could not calculate the Foxhound shader-translator key.' }
$metadata = "$base$([Environment]::NewLine)$hash$([Environment]::NewLine)$translator"
[IO.File]::WriteAllText((Join-Path $Out 'engine.txt'), $metadata, [Text.UTF8Encoding]::new($false))

Write-Host "Foxhound engine built from $base"
Write-Host "SHA-256: $hash"
Write-Host "Resources ready in $((Resolve-Path $Out).Path)"
