# Build the setup program: Sift-Setup-<version>-x64.exe.
#
# What a release hands out is one file. This is how it is made, and it is made
# the same way on every run of the workflow, release or not, so that the release
# is not the first time any of it is tried:
#
#   1. sift.exe, the release build.
#   2. A folder holding what gets installed: sift.exe, Sift's licence, and the
#      licences of everything else that is in the program
#      (tools/third-party-notices.mjs writes that one from cargo's own record
#      of the packages it compiled in step 1).
#   3. The setup program, built with that folder inside it. It is made of
#      Sift's own crates and of windows-sys, which step 1 compiled too, so the
#      notices written for the program cover it as well.
#
# The version is the one in package.json, which the rest of the repository is
# checked against (test/version.test.mjs).
#
# -ProgramFrom names a checkout of an earlier release. Its program, its licence
# and its version are used, with this checkout's setup program around them.
# That exists for one purpose: giving a setup program to a release that was
# published before there was one.
#
# Everything that can go wrong is tried before the script gives up, and the
# problems are listed together at the end. A run takes minutes and its log comes
# back over git; stopping at the first of three problems costs two more runs.

param(
    [string]$ProgramFrom = "",
    [string]$Out = ""
)

$ErrorActionPreference = "Stop"
$repo = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
$source = if ($ProgramFrom) { (Resolve-Path $ProgramFrom).Path } else { $repo }
if (-not $Out) { $Out = Join-Path $repo "native\target\installer" }
# Absolute: it is handed to cargo, whose build scripts run in another folder.
$Out = [System.IO.Path]::GetFullPath($Out, (Get-Location).Path)
$target = "x86_64-pc-windows-msvc"
$problems = New-Object System.Collections.Generic.List[string]

function Sha256([string]$path) {
    return (Get-FileHash -Algorithm SHA256 -LiteralPath $path).Hash.ToLowerInvariant()
}

# ---- the version -------------------------------------------------------------
$version = (Get-Content -Raw -LiteralPath (Join-Path $source "package.json") | ConvertFrom-Json).version
if ($version -notmatch '^\d+\.\d+\.\d+$') {
    Write-Host ("FAIL: the version in {0}\package.json is '{1}', not three numbers" -f $source, $version)
    exit 1
}
Write-Host ("=== setup: Sift {0}, program from {1} ===" -f $version, $source)

# ---- 1. the program, and 2. what gets installed --------------------------------
if (Test-Path -LiteralPath $Out) { Remove-Item -Recurse -Force -LiteralPath $Out }
$payload = Join-Path $Out "payload"
New-Item -ItemType Directory -Force -Path $payload | Out-Null
$program = Join-Path $source "native\target\release\sift.exe"
$notices = Join-Path $payload "THIRD-PARTY-NOTICES.txt"

Push-Location (Join-Path $source "native")
try {
    if ($ProgramFrom) {
        # An earlier release has no native/.cargo/config.toml, so the one thing
        # that file asks for is asked for here. See check-pe-imports.ps1.
        #
        # It stays set until the notices are written. They are made by asking
        # cargo what it compiled, and cargo asked under different flags would
        # answer by compiling everything again.
        $env:RUSTFLAGS = "-C target-feature=+crt-static"
    }
    Write-Host "--- cargo build --release --locked (sift.exe)"
    cargo build --release --locked
    if ($LASTEXITCODE -ne 0) {
        Write-Host ("FAIL: sift.exe did not build (cargo exited {0})" -f $LASTEXITCODE)
        exit 1
    }
    if (-not (Test-Path -LiteralPath $program)) {
        Write-Host ("FAIL: the build finished and {0} is not there" -f $program)
        exit 1
    }
    Copy-Item -LiteralPath $program -Destination (Join-Path $payload "sift.exe")
    Copy-Item -LiteralPath (Join-Path $source "LICENSE") -Destination (Join-Path $payload "LICENSE.txt")

    Write-Host "--- third-party notices"
    node (Join-Path $repo "tools\third-party-notices.mjs") `
        --manifest-path (Join-Path $source "native\Cargo.toml") `
        --compiled `
        --target $target `
        --version $version `
        --out $notices
    if ($LASTEXITCODE -ne 0) {
        # The file is written either way, so the build carries on and what it
        # found can be read; the problems above are what has to be settled.
        $problems.Add("the third-party notices are incomplete: see the PROBLEM lines above")
    }
} finally {
    Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue
    Pop-Location
}
if (-not (Test-Path -LiteralPath $notices)) {
    Write-Host "FAIL: no third-party notices were written, and Sift is not handed out without them"
    exit 1
}
# Asking cargo what it compiled must not have changed what it compiled: the
# program in the payload is the one that is still in the build folder.
if ((Sha256 $program) -ne (Sha256 (Join-Path $payload "sift.exe"))) {
    $problems.Add("writing the notices made cargo build sift.exe again, differently: the notices describe a build that is not the one being handed out")
}

# ---- 3. the setup program ------------------------------------------------------
Push-Location (Join-Path $repo "native")
try {
    $env:SIFT_SETUP_PAYLOAD = $payload
    $env:SIFT_SETUP_VERSION = $version
    Write-Host "--- cargo build --release --locked -p sift-setup"
    cargo build --release --locked -p sift-setup
    if ($LASTEXITCODE -ne 0) {
        Write-Host ("FAIL: the setup program did not build (cargo exited {0})" -f $LASTEXITCODE)
        exit 1
    }
} finally {
    Remove-Item Env:SIFT_SETUP_PAYLOAD -ErrorAction SilentlyContinue
    Remove-Item Env:SIFT_SETUP_VERSION -ErrorAction SilentlyContinue
    Pop-Location
}
$built = Join-Path $repo "native\target\release\sift-setup.exe"
$setup = Join-Path $Out ("Sift-Setup-{0}-x64.exe" -f $version)
Copy-Item -LiteralPath $built -Destination $setup

# It must be carrying the program. A setup built without its payload is a
# perfectly good program that installs nothing; its size is the first sign.
$programSize = (Get-Item -LiteralPath $program).Length
$setupSize = (Get-Item -LiteralPath $setup).Length
if ($setupSize -le $programSize) {
    $problems.Add(("the setup program is {0} bytes and sift.exe alone is {1}: the program is not inside it" -f $setupSize, $programSize))
}

Write-Host "--- built"
foreach ($file in @(Get-ChildItem -LiteralPath $payload | Sort-Object Name)) {
    Write-Host ("  carries  {0,-26} {1,10} bytes  sha256 {2}" -f $file.Name, $file.Length, (Sha256 $file.FullName))
}
Write-Host ("  setup    {0,-26} {1,10} bytes  sha256 {2}" -f (Split-Path -Leaf $setup), $setupSize, (Sha256 $setup))

if ($problems.Count -gt 0) {
    foreach ($p in $problems) { Write-Host ("FAIL: {0}" -f $p) }
    exit 1
}
Write-Host ("OK: {0}" -f $setup)
