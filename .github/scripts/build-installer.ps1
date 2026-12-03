# Build the setup program: Sift-v<version>-x64-Setup.exe.
#
# What a release hands out is two files: this one, and the portable installer
# build-paf.ps1 makes from the payload folder below, right after this script
# in the workflow. This one is made the same way on every run of the workflow,
# release or not, so that the release is not the first time any of it is tried.
#
# The setup program is CrimsonInstall (github.com/SeanShaffer88/CrimsonInstall)
# with Sift packed into it. Until 1.7.0 it was a program of Sift's own, built
# here; docs/NATIVE.md says what changed with it. So nothing is compiled for it
# any more:
#
#   1. sift.exe, the release build.
#   2. A folder holding what gets installed: sift.exe, Sift's licence, and the
#      licences of everything else that is in the program
#      (tools/third-party-notices.mjs writes that one from cargo's own record
#      of the packages it compiled in step 1).
#   3. CrimsonInstall's own setup program, the release named in
#      native/crimsoninstall.json. It is downloaded, and it is run only if its
#      size and SHA-256 are the ones written there.
#   4. `pack`: a copy of that program with Sift's name, version and icon
#      written into it and the folder from step 2 added to its end, as
#      native/installer.toml describes.
#   5. The result is read back three ways before anything is installed with it:
#      by CrimsonInstall (`inspect`), by unpacking it and comparing every file
#      with the folder byte for byte, and by Windows, which is asked what the
#      file says it is.
#   6. SHA256SUMS.txt, which goes on the release beside it.
#
# The version is the one in package.json, which the rest of the repository is
# checked against (test/version.test.mjs).
#
# -ProgramFrom names a checkout of an earlier release. Its program, its licence
# and its version are used, with this checkout's way of packing them. That
# exists for one purpose: giving a setup program to a release that was published
# before there was one.
#
# -Stub names a copy of CrimsonInstall's setup program that is already on this
# machine, to pack with instead of downloading one. It is held to the same size
# and SHA-256.
#
# Everything that can go wrong is tried before the script gives up, and the
# problems are listed together at the end. A run takes minutes and its log comes
# back over git; stopping at the first of three problems costs two more runs.

param(
    [string]$ProgramFrom = "",
    [string]$Out = "",
    [string]$Stub = ""
)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"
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

# Run a program to the end, with its output captured. CrimsonInstall is a
# windowed program: it has no output unless it is handed somewhere to put it,
# and PowerShell does not wait for one unless it is made to. This does both.
function Invoke-Program([string]$file, [string[]]$arguments, [int]$seconds = 300) {
    $psi = [System.Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $file
    foreach ($a in $arguments) { $psi.ArgumentList.Add($a) }
    $psi.UseShellExecute = $false
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.StandardOutputEncoding = [System.Text.Encoding]::UTF8
    $psi.StandardErrorEncoding = [System.Text.Encoding]::UTF8
    $psi.CreateNoWindow = $true
    $process = [System.Diagnostics.Process]::Start($psi)
    $stdout = $process.StandardOutput.ReadToEndAsync()
    $stderr = $process.StandardError.ReadToEndAsync()
    $finished = $process.WaitForExit($seconds * 1000)
    if (-not $finished) {
        try { $process.Kill($true) } catch { }
        Write-Host ("  > {0} {1}  ->  still running after {2} s; stopped" -f (Split-Path -Leaf $file), ($arguments -join " "), $seconds)
        return [pscustomobject]@{ Code = -1; Out = ""; Err = "timed out" }
    }
    $process.WaitForExit()
    $result = [pscustomobject]@{ Code = $process.ExitCode; Out = $stdout.Result; Err = $stderr.Result }
    Write-Host ("  > {0} {1}  ->  exit {2}" -f (Split-Path -Leaf $file), ($arguments -join " "), $result.Code)
    foreach ($line in @(($result.Err -split "\r?\n") | Where-Object { $_ -ne "" })) { Write-Host ("      err: {0}" -f $line) }
    return $result
}

# What a program printed, as JSON, or nothing if it is not JSON.
function Read-Json([string]$text) {
    try { return ($text | ConvertFrom-Json) } catch { return $null }
}

# A folder's files as "path size" lines, the way CrimsonInstall lists a payload.
function Get-Listing([string]$folder) {
    $root = (Resolve-Path -LiteralPath $folder).Path.TrimEnd('\')
    return @(Get-ChildItem -LiteralPath $folder -Recurse -File -Force | ForEach-Object {
            "{0} {1}" -f ($_.FullName.Substring($root.Length + 1) -replace '\\', '/'), $_.Length
        } | Sort-Object)
}

function Format-Listing($entries) {
    return @($entries | ForEach-Object { "{0} {1}" -f $_.path, $_.size } | Sort-Object)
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

# ---- 3. CrimsonInstall ---------------------------------------------------------
$pin = (Get-Content -Raw -LiteralPath (Join-Path $repo "native\crimsoninstall.json") | ConvertFrom-Json).crimsoninstall
$tools = Join-Path $Out "crimsoninstall"
New-Item -ItemType Directory -Force -Path $tools | Out-Null
$packer = Join-Path $tools $pin.asset
Write-Host ("--- CrimsonInstall {0}: {1}" -f $pin.version, $pin.asset)
if ($Stub) {
    Copy-Item -LiteralPath (Resolve-Path $Stub).Path -Destination $packer
    Write-Host ("  taken from {0}" -f $Stub)
} else {
    for ($attempt = 1; $attempt -le 4 -and -not (Test-Path -LiteralPath $packer); $attempt++) {
        try {
            Invoke-WebRequest -Uri $pin.url -OutFile $packer -UseBasicParsing -MaximumRedirection 5
            Write-Host ("  downloaded from {0}" -f $pin.url)
        } catch {
            Write-Host ("  attempt {0}: {1}" -f $attempt, $_.Exception.Message)
            Remove-Item -LiteralPath $packer -Force -ErrorAction SilentlyContinue
            Start-Sleep -Seconds (5 * $attempt)
        }
    }
}
if (-not (Test-Path -LiteralPath $packer)) {
    Write-Host ("FAIL: {0} could not be downloaded from {1}, and there is no setup program without it" -f $pin.asset, $pin.url)
    exit 1
}
$packerSize = (Get-Item -LiteralPath $packer).Length
$packerSum = Sha256 $packer
Write-Host ("  {0} bytes, sha256 {1}" -f $packerSize, $packerSum)
if ($packerSize -ne [long]$pin.size -or $packerSum -ne $pin.sha256) {
    # Not run, and not kept: a file that is not the one that was read and pinned
    # is somebody else's program.
    Remove-Item -LiteralPath $packer -Force -ErrorAction SilentlyContinue
    Write-Host ("FAIL: that is not the file native/crimsoninstall.json names ({0} bytes, sha256 {1}). It was not run." -f $pin.size, $pin.sha256)
    exit 1
}
$r = Invoke-Program $packer @("inspect", $packer, "--json")
$stubSeen = Read-Json $r.Out
if ($r.Code -ne 0 -or $null -eq $stubSeen) {
    Write-Host ("FAIL: CrimsonInstall did not run here (exit {0}): {1} {2}" -f $r.Code, $r.Out.Trim(), $r.Err.Trim())
    exit 1
}
if ($stubSeen.bundle -ne $false) {
    $problems.Add("CrimsonInstall's own setup program already has something packed into it; a setup program is packed from one that has not")
}

# ---- 4. pack -------------------------------------------------------------------
$manifest = Join-Path $repo "native\installer.toml"
$setupName = "Sift-v{0}-x64-Setup.exe" -f $version
$setup = Join-Path $Out $setupName
Write-Host ("--- pack: {0}" -f $setupName)
$r = Invoke-Program $packer @(
    "pack", "--manifest", $manifest, "--payload", $payload, "--stub", $packer, "--out", $setup,
    # From the place the version is written, not from the manifest, which is
    # only kept in step with it; and the licence of the program being packed.
    "--version", $version, "--license", (Join-Path $source "LICENSE"), "--json")
$packed = Read-Json $r.Out
if ($r.Code -ne 0 -or $null -eq $packed -or -not (Test-Path -LiteralPath $setup)) {
    Write-Host ("FAIL: the setup program was not packed (exit {0}): {1} {2}" -f $r.Code, $r.Out.Trim(), $r.Err.Trim())
    exit 1
}
$carried = Get-Listing $payload
$setupSize = (Get-Item -LiteralPath $setup).Length
$setupSum = Sha256 $setup
if ($packed.ok -ne $true) { $problems.Add("pack did not say ok") }
if ($packed.program_name -cne "Sift" -or $packed.version -cne $version) {
    $problems.Add(("pack says it packed '{0}' {1}, not Sift {2}" -f $packed.program_name, $packed.version, $version))
}
if ($packed.stamped.version -ne $true) { $problems.Add("the version details were not written into the setup program: it would call itself CrimsonInstall's sample") }
if ($packed.stamped.icon -ne $true) { $problems.Add("Sift's icon was not written into the setup program: it would wear CrimsonInstall's") }
if ([long]$packed.size -ne $setupSize -or $packed.sha256 -cne $setupSum) {
    $problems.Add(("pack reported {0} bytes, sha256 {1}; the file is {2} bytes, sha256 {3}" -f $packed.size, $packed.sha256, $setupSize, $setupSum))
}
if (((Format-Listing $packed.payload) -join "|") -cne ($carried -join "|")) {
    $problems.Add(("pack lists a payload that is not the folder it was given. Listed: {0}. Folder: {1}" -f ((Format-Listing $packed.payload) -join ", "), ($carried -join ", ")))
}

# ---- 5. read back --------------------------------------------------------------
Write-Host "--- read back: inspect"
$r = Invoke-Program $packer @("inspect", $setup, "--json")
$seen = Read-Json $r.Out
if ($r.Code -ne 0 -or $null -eq $seen) {
    $problems.Add(("inspect could not read the setup program (exit {0}): {1} {2}" -f $r.Code, $r.Out.Trim(), $r.Err.Trim()))
} else {
    Write-Host ("      {0}" -f $r.Out.Trim())
    if ($seen.bundle -ne $true) { $problems.Add("inspect finds nothing packed into the setup program") }
    if ($seen.crc_ok -ne $true) { $problems.Add("inspect finds what is packed into the setup program damaged") }
    if ($seen.program_name -cne "Sift" -or $seen.version -cne $version -or $seen.exe_name -cne "sift.exe") {
        $problems.Add(("inspect reads '{0}' {1} starting '{2}'; it should be Sift {3} starting sift.exe" -f $seen.program_name, $seen.version, $seen.exe_name, $version))
    }
    if ($seen.compression -cne "deflate") { $problems.Add(("the payload is stored as '{0}', not compressed as native/installer.toml asks" -f $seen.compression)) }
    if (((Format-Listing $seen.payload) -join "|") -cne ($carried -join "|")) {
        $problems.Add(("inspect lists a payload that is not the folder. Listed: {0}. Folder: {1}" -f ((Format-Listing $seen.payload) -join ", "), ($carried -join ", ")))
    }
    $details = $seen.version_info
    if ($null -eq $details) {
        $problems.Add("inspect reads no version details in the setup program")
    } else {
        $want = [ordered]@{ ProductName = "Sift"; FileDescription = "Sift Setup"; CompanyName = "Sean Shaffer"; OriginalFilename = $setupName }
        foreach ($name in $want.Keys) {
            if ($details.$name -cne $want[$name]) { $problems.Add(("the setup program's {0} is '{1}', not '{2}'" -f $name, $details.$name, $want[$name])) }
        }
    }
    if ($seen.icon.custom -ne $true) { $problems.Add(("inspect does not find Sift's icon in the setup program (custom: {0})" -f $seen.icon.custom)) }
    Write-Host ("  icon sizes: {0}" -f (@($seen.icon.sizes) -join ", "))
}

Write-Host "--- read back: unpack, and compare with the folder"
$unpacked = Join-Path $Out "unpacked"
$r = Invoke-Program $packer @("extract", $setup, "--to", $unpacked, "--json")
if ($r.Code -ne 0) {
    $problems.Add(("the setup program could not be unpacked again (exit {0}): {1} {2}" -f $r.Code, $r.Out.Trim(), $r.Err.Trim()))
} else {
    $back = Get-Listing $unpacked
    if (($back -join "|") -cne ($carried -join "|")) {
        $problems.Add(("unpacked, the setup program holds {0}; the folder holds {1}" -f ($back -join ", "), ($carried -join ", ")))
    }
    foreach ($file in @(Get-ChildItem -LiteralPath $payload -Recurse -File -Force)) {
        $rel = $file.FullName.Substring($payload.Length + 1)
        $twin = Join-Path $unpacked $rel
        if (-not (Test-Path -LiteralPath $twin) -or (Sha256 $twin) -ne (Sha256 $file.FullName)) {
            $problems.Add(("{0} does not come back out of the setup program byte for byte" -f $rel))
        } else {
            Write-Host ("  same  {0}" -f $rel)
        }
    }
}
Remove-Item -Recurse -Force -LiteralPath $unpacked -ErrorAction SilentlyContinue

Write-Host "--- read back: what Windows says the file is"
$info = [System.Diagnostics.FileVersionInfo]::GetVersionInfo($setup)
$fileVersion = "{0}.{1}.{2}" -f $info.FileMajorPart, $info.FileMinorPart, $info.FileBuildPart
$productVersion = "{0}.{1}.{2}" -f $info.ProductMajorPart, $info.ProductMinorPart, $info.ProductBuildPart
Write-Host ("  '{0}', product '{1}', by '{2}', file version {3}, product version {4}, original name '{5}'" -f `
        $info.FileDescription, $info.ProductName, $info.CompanyName, $fileVersion, $productVersion, $info.OriginalFilename)
if ($info.ProductName -cne "Sift") { $problems.Add(("Windows reads the product as '{0}', not 'Sift'" -f $info.ProductName)) }
if ($info.FileDescription -cne "Sift Setup") { $problems.Add(("Windows reads the description as '{0}', not 'Sift Setup'" -f $info.FileDescription)) }
if ($info.CompanyName -cne "Sean Shaffer") { $problems.Add(("Windows reads the publisher as '{0}', not 'Sean Shaffer'" -f $info.CompanyName)) }
if ($fileVersion -ne $version -or $productVersion -ne $version) {
    $problems.Add(("Windows reads file version {0} and product version {1}; it was packed as {2}" -f $fileVersion, $productVersion, $version))
}

# It must be carrying the program, and carrying it smaller than it is.
$programSize = (Get-Item -LiteralPath $program).Length
if ($setupSize -le $packerSize) {
    $problems.Add(("the setup program is {0} bytes and CrimsonInstall alone is {1}: nothing is inside it" -f $setupSize, $packerSize))
}
if ($setupSize -ge ($packerSize + $programSize)) {
    $problems.Add(("the setup program is {0} bytes, no smaller than CrimsonInstall ({1}) and sift.exe ({2}) laid end to end: the payload was not compressed" -f $setupSize, $packerSize, $programSize))
}

# ---- 6. the sums ---------------------------------------------------------------
# The first of two lines, in the form sha256sum reads: the hash, two spaces,
# the name. build-paf.ps1 adds the portable installer's line under it.
$sums = Join-Path $Out "SHA256SUMS.txt"
[System.IO.File]::WriteAllText($sums, ("{0}  {1}`n" -f $setupSum, $setupName), [System.Text.Encoding]::ASCII)

Write-Host "--- built"
foreach ($file in @(Get-ChildItem -LiteralPath $payload | Sort-Object Name)) {
    Write-Host ("  carries  {0,-28} {1,10} bytes  sha256 {2}" -f $file.Name, $file.Length, (Sha256 $file.FullName))
}
Write-Host ("  with     {0,-28} {1,10} bytes  sha256 {2}" -f $pin.asset, $packerSize, $packerSum)
Write-Host ("  setup    {0,-28} {1,10} bytes  sha256 {2}" -f $setupName, $setupSize, $setupSum)

if ($problems.Count -gt 0) {
    foreach ($p in $problems) { Write-Host ("FAIL: {0}" -f $p) }
    exit 1
}
Write-Host ("OK: {0}" -f $setup)
