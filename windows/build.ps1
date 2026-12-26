<#
.SYNOPSIS
    Build the reEnergyse desktop app for Windows.

.DESCRIPTION
    Default mode produces a release NSIS installer (.exe) under
    target\x86_64-pc-windows-msvc\release\bundle\nsis\ — the same
    artefact the GitHub release workflow attaches to a tag, minus the
    SHA256SUMS upload step. Use this when you want to test the actual
    installer locally before tagging a release.

.PARAMETER Dev
    Run `cargo run` for fast local iteration. No installer is produced.

.PARAMETER Debug
    Use debug profile. Only meaningful with -Dev; bundle always uses release.

.PARAMETER SkipUi
    Reuse ui\dist from a previous build (faster repeat builds).

.PARAMETER NoRun
    Build the dev binary without launching. Only meaningful with -Dev.

.PARAMETER Help
    Show this help text.

.EXAMPLE
    .\build.ps1                     # build the NSIS installer (release)
    .\build.ps1 -Dev                # cargo run (fast iteration; devtools on)
    .\build.ps1 -Dev -Debug         # ... in debug profile
    .\build.ps1 -SkipUi             # reuse ui\dist (faster repeat builds)
    .\build.ps1 -Dev -NoRun         # build dev binary without launching

.NOTES
    Two `cargo tauri build` flags are non-negotiable:

    1. --target x86_64-pc-windows-msvc
       Pins the build to 64-bit Windows. Explicit so a cross-arch
       host never silently produces an unintended target.

    2. -- --no-default-features
       Even though `default = []` today, a future default-feature
       addition must not slip into a shipped binary. DevTools is a
       security boundary skip (the renderer can call any registered
       Tauri command). The release workflow passes this flag too.
#>

[CmdletBinding()]
param(
    [switch]$Dev,
    [switch]$DebugProfile,
    [switch]$SkipUi,
    [switch]$NoRun,
    [switch]$Help
)

$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $MyInvocation.MyCommand.Path)

if ($Help) {
    Get-Help $MyInvocation.MyCommand.Path -Detailed
    exit 0
}

# Reject incompatible flag combinations.
if (-not $Dev -and $DebugProfile) {
    Write-Error "-DebugProfile only applies in -Dev mode (bundle always uses release profile)."
    exit 1
}
if (-not $Dev -and $NoRun) {
    Write-Error "-NoRun is meaningless in bundle mode (it never auto-launches)."
    exit 1
}

$Mode    = if ($Dev) { 'dev' } else { 'bundle' }
$Profile = if ($Debug) { 'debug' } else { 'release' }
$Run     = $Dev -and (-not $NoRun)

Write-Host "==> mode: $Mode / profile: $Profile"

# Verify build prerequisites BEFORE the slow UI build so a fresh
# clone without the Tauri CLI installed fails in milliseconds rather
# than burning minutes on npm ci first.
if ($Mode -eq 'bundle') {
    if (-not (Get-Command cargo-tauri -ErrorAction SilentlyContinue)) {
        Write-Error "tauri-cli missing. Install with:`n  cargo install tauri-cli --version '^2.0.0'"
        exit 1
    }
    # Ensure the x86_64-pc-windows-msvc target is installed.
    # `rustup target add` is idempotent and fast on a cache hit.
    if (Get-Command rustup -ErrorAction SilentlyContinue) {
        $installed = & rustup target list --installed
        if ($installed -notmatch 'x86_64-pc-windows-msvc') {
            Write-Host "==> installing x86_64-pc-windows-msvc target via rustup"
            & rustup target add x86_64-pc-windows-msvc
        }
    }
}

# UI build is required for both modes — the Tauri binary loads its
# frontend from ui\dist\ (see frontendDist in tauri.conf.json).
if (-not $SkipUi) {
    Write-Host "==> building UI bundle (ui\dist)"
    Push-Location ui
    try {
        if (-not (Test-Path node_modules)) {
            # npm ci enforces lockfile parity; if the lock has drifted
            # from package.json we want a hard failure, not a silent
            # regenerate.
            & npm ci
            if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        }
        & npm run build
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    } finally {
        Pop-Location
    }
} else {
    Write-Host "==> skipping UI build (-SkipUi)"
}

if ($Mode -eq 'dev') {
    # Quick local iteration. DevTools is genuinely useful here (the
    # crate's default feature set is empty so shipped builds never
    # expose the inspector).
    $cargoArgs = @('-p', 'reenergyse-app', '--features', 'devtools')
    if ($Profile -eq 'release') { $cargoArgs += '--release' }

    if ($Run) {
        Write-Host "==> cargo run $cargoArgs"
        & cargo run @cargoArgs
    } else {
        Write-Host "==> cargo build $cargoArgs"
        & cargo build @cargoArgs
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        $binPath = "target\$Profile\reenergyse-app.exe"
        Write-Host "==> built: $binPath"
    }
    exit $LASTEXITCODE
}

# ===== Bundle path =====

$bundleDir = "target\x86_64-pc-windows-msvc\release\bundle\nsis"

Write-Host "==> cargo tauri build (--no-default-features, x86_64-pc-windows-msvc)"
& cargo tauri build `
    --target x86_64-pc-windows-msvc `
    --bundles nsis `
    -- --no-default-features

if ($LASTEXITCODE -ne 0) {
    Write-Error "cargo tauri build failed (exit $LASTEXITCODE)."
    exit $LASTEXITCODE
}

# Hard assertion: verify the bundle path actually produced an installer.
# `cargo tauri build` exits 0 for some packaging failures, so without an
# explicit check the script would print "==> bundle complete" with no .exe.
$exeItem = Get-ChildItem -Path $bundleDir -Filter '*-setup.exe' -ErrorAction SilentlyContinue |
           Sort-Object LastWriteTime -Descending |
           Select-Object -First 1

if (-not $exeItem -or $exeItem.Length -eq 0) {
    Write-Error "Installer missing or zero bytes under $bundleDir\`n(cargo tauri build reported success but produced no usable .exe)"
    exit 1
}

$exePath = $exeItem.FullName

Write-Host ""
Write-Host "==> bundle complete"
Write-Host "    EXE: $exePath"

# SHA256 the installer so a local build can be compared against what
# CI would attach to a tag. Matches the format used in SHA256SUMS.
$hash = (Get-FileHash -Algorithm SHA256 -Path $exePath).Hash.ToLower()
Write-Host ""
Write-Host "==> sha256:"
Write-Host "    $hash  $($exeItem.Name)"
