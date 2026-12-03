# Build the portable installer: SiftPortable_<version>.paf.exe.
#
# What a release hands out is two files: the setup program
# (build-installer.ps1) and this one, a PortableApps.com Format installer of
# the same payload — run it and Sift is put where you say, as a portable app,
# with nothing written outside the folder it lands in and no administrator
# rights asked for. It is made on every run of the workflow, right after the
# setup program, from the payload folder that script filled:
#
#   1. The PortableApps.com Installer, the release named as
#      portableapps_installer in native/crimsoninstall.json. It is
#      downloaded, and it is used only if its size and SHA-256 are the ones
#      written there. What is downloaded is an NSIS package of the builder,
#      not the builder: PortableApps.comInstaller.exe is taken out of it
#      with 7-Zip (which a windows-latest runner carries) and the package
#      itself is never run.
#   2. `paf-tree`: CrimsonInstall — the same pinned copy build-installer.ps1
#      downloaded and checked — reads native/installer.toml (its [paf]
#      section is Sift's part of it) and the payload folder, makes the
#      PortableApps tree, and runs the builder from step 1 on it. The
#      builder names what it makes: <AppID>_<version>.paf.exe, next to the
#      tree, the version as written — three parts, not the four-part
#      PackageVersion paf-tree derives. That is not a guess: the first run
#      of this script (workflow run 47045573719) had paf-tree's JSON report
#      SiftPortable_1.9.0.0.paf.exe while the file on disk was
#      SiftPortable_1.9.0.paf.exe. The file on disk is the authority; what
#      paf-tree reports is a claim, and a claim that disagrees with the
#      disk by only the trailing .0 is said, not failed.
#   3. What paf-tree reports is read back: that it said ok, that its
#      package version is the padded one, and that the tree holds every
#      payload file. The produced file itself is found on disk, not taken
#      from the report: exactly one SiftPortable_*.paf.exe must be beside
#      the tree. Then the file's own line is added to SHA256SUMS.txt, under
#      the setup program's.
#
# The version is the one in package.json, as in build-installer.ps1; -Version
# names another, for the workflow's earlier-release build, whose payload was
# packed from that release's checkout.
#
# -Package names a copy of the PortableApps.com Installer package that is
# already on this machine, to use instead of downloading one. It is held to
# the same size and SHA-256.
#
# Everything that can go wrong is tried before the script gives up, and the
# problems are listed together at the end, as in build-installer.ps1.

param(
    [string]$Out = "",
    [string]$Version = "",
    [string]$Package = ""
)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"
$repo = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
if (-not $Out) { $Out = Join-Path $repo "native\target\installer" }
$Out = [System.IO.Path]::GetFullPath($Out, (Get-Location).Path)
$problems = New-Object System.Collections.Generic.List[string]

function Sha256([string]$path) {
    return (Get-FileHash -Algorithm SHA256 -LiteralPath $path).Hash.ToLowerInvariant()
}

# Run a program to the end, with its output captured. The same helper as
# build-installer.ps1: CrimsonInstall is a windowed program, and PowerShell
# does not wait for one unless it is made to.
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

# Download one pinned file, or take the copy that is already here, and hold
# it to the pin either way. A file that is not the pinned one is deleted and
# the script stops: it is somebody else's program, and it is not run.
function Get-Pinned([string]$name, [string]$url, [long]$size, [string]$sha256, [string]$dest, [string]$local) {
    if ($local) {
        Copy-Item -LiteralPath (Resolve-Path $local).Path -Destination $dest
        Write-Host ("  taken from {0}" -f $local)
    } else {
        for ($attempt = 1; $attempt -le 4 -and -not (Test-Path -LiteralPath $dest); $attempt++) {
            try {
                Invoke-WebRequest -Uri $url -OutFile $dest -UseBasicParsing -MaximumRedirection 5
                Write-Host ("  downloaded from {0}" -f $url)
            } catch {
                Write-Host ("  attempt {0}: {1}" -f $attempt, $_.Exception.Message)
                Remove-Item -LiteralPath $dest -Force -ErrorAction SilentlyContinue
                Start-Sleep -Seconds (5 * $attempt)
            }
        }
    }
    if (-not (Test-Path -LiteralPath $dest)) {
        Write-Host ("FAIL: {0} could not be downloaded from {1}" -f $name, $url)
        exit 1
    }
    $gotSize = (Get-Item -LiteralPath $dest).Length
    $gotSum = Sha256 $dest
    Write-Host ("  {0} bytes, sha256 {1}" -f $gotSize, $gotSum)
    if ($gotSize -ne $size -or $gotSum -ne $sha256) {
        Remove-Item -LiteralPath $dest -Force -ErrorAction SilentlyContinue
        Write-Host ("FAIL: that is not the file native/crimsoninstall.json names ({0} bytes, sha256 {1}). It was not run." -f $size, $sha256)
        exit 1
    }
}

# ---- the version, and what build-installer.ps1 left ---------------------------
if (-not $Version) {
    $Version = (Get-Content -Raw -LiteralPath (Join-Path $repo "package.json") | ConvertFrom-Json).version
}
if ($Version -notmatch '^\d+\.\d+\.\d+$') {
    Write-Host ("FAIL: the version is '{0}', not three numbers" -f $Version)
    exit 1
}
# PackageVersion is the version padded to four parts, as paf-tree derives it
# and reports it. It is not the file's name: the builder names what it makes
# with the version as written, three parts.
$padded = "{0}.0" -f $Version
$pafName = "SiftPortable_{0}.paf.exe" -f $Version
Write-Host ("=== portable installer: Sift {0} ===" -f $Version)

$payload = Join-Path $Out "payload"
if (-not (Test-Path -LiteralPath (Join-Path $payload "sift.exe"))) {
    Write-Host ("FAIL: {0} holds no payload. Run build-installer.ps1 first; this script packs the folder it filled." -f $Out)
    exit 1
}
$sums = Join-Path $Out "SHA256SUMS.txt"
$setupName = "Sift-v{0}-x64-Setup.exe" -f $Version
if (-not (Test-Path -LiteralPath $sums)) {
    Write-Host ("FAIL: {0} is not there. build-installer.ps1 writes the setup program's line in it, and this script adds the portable installer's under it." -f $sums)
    exit 1
}
$carried = @(Get-ChildItem -LiteralPath $payload -Recurse -File -Force).Count

$pins = Get-Content -Raw -LiteralPath (Join-Path $repo "native\crimsoninstall.json") | ConvertFrom-Json

# ---- CrimsonInstall, the copy build-installer.ps1 checked ---------------------
$tools = Join-Path $Out "crimsoninstall"
New-Item -ItemType Directory -Force -Path $tools | Out-Null
$packer = Join-Path $tools $pins.crimsoninstall.asset
Write-Host ("--- CrimsonInstall {0}: {1}" -f $pins.crimsoninstall.version, $pins.crimsoninstall.asset)
if (Test-Path -LiteralPath $packer) {
    $gotSize = (Get-Item -LiteralPath $packer).Length
    $gotSum = Sha256 $packer
    Write-Host ("  already here: {0} bytes, sha256 {1}" -f $gotSize, $gotSum)
    if ($gotSize -ne [long]$pins.crimsoninstall.size -or $gotSum -ne $pins.crimsoninstall.sha256) {
        Remove-Item -LiteralPath $packer -Force
        Write-Host "  not the pinned file; downloading it again"
        Get-Pinned $pins.crimsoninstall.asset $pins.crimsoninstall.url ([long]$pins.crimsoninstall.size) $pins.crimsoninstall.sha256 $packer ""
    }
} else {
    Get-Pinned $pins.crimsoninstall.asset $pins.crimsoninstall.url ([long]$pins.crimsoninstall.size) $pins.crimsoninstall.sha256 $packer ""
}

# ---- 1. the PortableApps.com Installer, out of its package --------------------
$pin = $pins.portableapps_installer
$pkgDir = Join-Path $Out "portableapps"
if (Test-Path -LiteralPath $pkgDir) { Remove-Item -Recurse -Force -LiteralPath $pkgDir }
New-Item -ItemType Directory -Force -Path $pkgDir | Out-Null
$pkg = Join-Path $pkgDir $pin.asset
Write-Host ("--- PortableApps.com Installer {0}: {1}" -f $pin.version, $pin.asset)
Get-Pinned $pin.asset $pin.url ([long]$pin.size) $pin.sha256 $pkg $Package

$sevenZip = $null
foreach ($candidate in @("C:\Program Files\7-Zip\7z.exe", "C:\Program Files (x86)\7-Zip\7z.exe")) {
    if (Test-Path -LiteralPath $candidate) { $sevenZip = $candidate; break }
}
if (-not $sevenZip) {
    $found = Get-Command "7z.exe" -ErrorAction SilentlyContinue
    if ($found) { $sevenZip = $found.Source }
}
if (-not $sevenZip) {
    Write-Host "FAIL: 7-Zip is not on this machine, and the PortableApps.com Installer is taken out of its package with nothing else. A windows-latest runner carries it."
    exit 1
}
$builderDir = Join-Path $pkgDir "builder"
Write-Host ("--- take the builder out of its package: {0}" -f $sevenZip)
$r = Invoke-Program $sevenZip @("x", "-y", ("-o{0}" -f $builderDir), $pkg) 120
if ($r.Code -ne 0) {
    Write-Host ("FAIL: 7-Zip could not open the package (exit {0}): {1} {2}" -f $r.Code, $r.Out.Trim(), $r.Err.Trim())
    exit 1
}
$builder = Join-Path $builderDir "PortableApps.comInstaller.exe"
if (-not (Test-Path -LiteralPath $builder)) {
    Write-Host ("FAIL: the package holds no PortableApps.comInstaller.exe at its root. What came out: {0}" -f (@(Get-ChildItem -LiteralPath $builderDir -Recurse -File -Force | ForEach-Object { $_.FullName.Substring($builderDir.Length + 1) }) -join ", "))
    exit 1
}
Write-Host ("  builder: {0} bytes" -f (Get-Item -LiteralPath $builder).Length)

# ---- 2. the tree, and the builder run on it -----------------------------------
$tree = Join-Path $Out "SiftPortable"
if (Test-Path -LiteralPath $tree) { Remove-Item -Recurse -Force -LiteralPath $tree }
# What the run makes is found on disk afterwards, so nothing stale may be
# beside the tree when it starts. $pafName stays the three-part name the
# builder is expected to give it, so a failure still names the file it looked
# for.
$paf = Join-Path $Out $pafName
if (Test-Path -LiteralPath $Out) {
    foreach ($stale in @(Get-ChildItem -LiteralPath $Out -Filter "SiftPortable_*.paf.exe" -File -Force)) {
        Remove-Item -LiteralPath $stale.FullName -Force
    }
}
$manifest = Join-Path $repo "native\installer.toml"
Write-Host "--- paf-tree"
$r = Invoke-Program $packer @(
    "paf-tree", "--manifest", $manifest, "--payload", $payload, "--out", $tree,
    "--invoke-installer", $builder, "--json") 1500
$made = Read-Json $r.Out
if ($r.Code -ne 0 -or $null -eq $made) {
    Write-Host ("FAIL: the portable installer was not built (exit {0}): {1} {2}" -f $r.Code, $r.Out.Trim(), $r.Err.Trim())
    exit 1
}

# ---- 3. read back --------------------------------------------------------------
if ($made.ok -ne $true) { $problems.Add("paf-tree did not say ok") }
if ($made.appid -cne "SiftPortable") { $problems.Add(("paf-tree built appid '{0}', not SiftPortable" -f $made.appid)) }
if ($made.package_version -cne $padded) {
    $problems.Add(("paf-tree reports package version '{0}'; {1} was packed for {2}" -f $made.package_version, $pafName, $padded))
}
if ([int]$made.payload_files -ne $carried) {
    $problems.Add(("paf-tree reports {0} payload files; the folder holds {1}" -f $made.payload_files, $carried))
}
# The produced file is found on disk. paf-tree's report is cross-checked
# against it, not trusted for it: the first run of this script had the
# report claim SiftPortable_1.9.0.0.paf.exe while the disk held
# SiftPortable_1.9.0.paf.exe, and the run was rightly failed over it.
$onDisk = @(Get-ChildItem -LiteralPath $Out -Filter "SiftPortable_*.paf.exe" -File -Force)
if ($onDisk.Count -ne 1) {
    $problems.Add(("the builder left {0} portable installers in {1} ({2}); one was expected" -f $onDisk.Count, $Out, (($onDisk | ForEach-Object { $_.Name }) -join ", ")))
} else {
    $paf = $onDisk[0].FullName
    $pafName = $onDisk[0].Name
}
$produced = @($made.paf_files)
if ($produced.Count -ne 1) {
    $problems.Add(("paf-tree reports {0} files produced ({1}); one was expected" -f $produced.Count, ($produced -join ", ")))
} else {
    $leaf = Split-Path -Leaf ([string]$produced[0])
    if ($leaf -cne $pafName) {
        # The only disagreement the builder is known to make: the report
        # pads the version to four parts, the file on disk has three. That
        # is said in the log, and the disk is what the sums name.
        if ($leaf -ceq ("SiftPortable_{0}.paf.exe" -f $padded) -and $pafName -ceq ("SiftPortable_{0}.paf.exe" -f $Version)) {
            Write-Host ("  NOTE: paf-tree reported '{0}' and the builder made '{1}': the file on disk is the one the sums and the release name" -f $leaf, $pafName)
        } else {
            $problems.Add(("paf-tree reported '{0}' and the builder made '{1}': the sums and the release would name a file that is not there" -f $leaf, $pafName))
        }
    }
    if ($leaf -ceq $pafName -and -not (Test-Path -LiteralPath ([string]$produced[0]))) {
        $problems.Add(("paf-tree reports {0}, and it is not on disk" -f $produced[0]))
    }
}
if (-not (Test-Path -LiteralPath $paf)) {
    $problems.Add(("{0} is not in {1}" -f $pafName, $Out))
    $pafSize = 0; $pafSum = ""
} else {
    $bytes = [System.IO.File]::ReadAllBytes($paf)
    if ($bytes.Length -lt 2 -or $bytes[0] -ne 0x4D -or $bytes[1] -ne 0x5A) {
        $problems.Add(("{0} does not start with MZ: it is not a Windows program" -f $pafName))
    }
    $pafSize = (Get-Item -LiteralPath $paf).Length
    $pafSum = Sha256 $paf
    Write-Host ("  paf    {0,-28} {1,10} bytes  sha256 {2}" -f $pafName, $pafSize, $pafSum)
}

# The portable installer's line goes under the setup program's, in the form
# sha256sum reads: the hash, two spaces, the name.
if ($pafSum) {
    $first = @(Get-Content -LiteralPath $sums | Where-Object { $_ -ne "" })
    if ($first.Count -ne 1 -or $first[0] -notmatch ("  " + [regex]::Escape($setupName) + "$")) {
        $problems.Add(("SHA256SUMS.txt holds '{0}'; its one line should be the setup program's, for {1}" -f ($first -join " / "), $setupName))
    } else {
        [System.IO.File]::WriteAllText($sums, ("{0}`n{1}  {2}`n" -f $first[0], $pafSum, $pafName), [System.Text.Encoding]::ASCII)
        $both = @(Get-Content -LiteralPath $sums | Where-Object { $_ -ne "" })
        if ($both.Count -ne 2 -or $both[1] -cne ("{0}  {1}" -f $pafSum, $pafName)) {
            $problems.Add("SHA256SUMS.txt does not hold the portable installer's line under the setup program's after writing it")
        }
    }
}

if ($problems.Count -gt 0) {
    foreach ($p in $problems) { Write-Host ("FAIL: {0}" -f $p) }
    exit 1
}
Write-Host ("OK: {0}" -f $paf)
