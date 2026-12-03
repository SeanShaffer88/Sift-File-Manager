# Hold the line on the architecture: which code may use a third-party crate, and
# which code may use `unsafe`.
#
# The rule is "write it ourselves unless there is a reason not to", and the way a
# rule like that dies is silently: someone adds a crate that "just" parses the
# arguments, or an `unsafe` block that "just" skips a bounds check, and the next
# reader cannot tell which code is ours or which code can corrupt memory. Each
# check below is cheap to run and names exactly what moved.
#
#   1. The std-only workspace (native/nodeps) has no third-party dependency. Its
#      lockfile names no registry, and every dependency in its manifests is a
#      path to a sibling. (The build proves the same thing a second way, by
#      succeeding offline with an empty cargo home.)
#   2. The outer workspace depends on exactly the crates on the list below. A new
#      one fails this check until the list is changed — which makes adding a
#      dependency a decision someone has to write down, not a side effect.
#   3. `unsafe` is switched off by the compiler in every package, and switched
#      back on in exactly one place: the Win32 module of the platform crate.
#
# About check 3: this script does not search the sources for the word "unsafe".
# The compiler already rejects an `unsafe` block wherever the `unsafe_code` lint
# is `forbid` or `deny`, and it is not fooled by comments or strings. What the
# compiler cannot notice is the lint being removed, or a second exemption being
# added. So that is what is checked here: that the lint is on everywhere, and that
# there is one `allow`, where it is expected.
#
# A failure names the file and what to do, because a check that only says "no"
# gets deleted rather than fixed.

$ErrorActionPreference = "Stop"
$root = (Resolve-Path "native").Path
$problems = New-Object System.Collections.Generic.List[string]

# The third-party crates the outer workspace may name, and why each is there.
$allowed = [ordered]@{
    "eframe"      = "the window and the GPU surface (root crate only)"
    "egui"        = "shapes to triangles, input events, fonts"
    "windows-sys" = "raw Win32 declarations (platform crate, Windows only)"
}

function Rel([string]$path) {
    return $path.Substring($root.Length).TrimStart('\', '/').Replace('\', '/')
}

# Every manifest under native/, skipping build output.
$manifests = Get-ChildItem -Path $root -Recurse -Filter Cargo.toml |
    Where-Object { $_.FullName -notmatch '[\\/]target[\\/]' }

# Read one manifest into: the dependencies it declares, whether it is a package,
# and what it says about the unsafe_code lint.
function Read-Manifest([string]$file) {
    $info = [pscustomobject]@{
        File          = $file
        IsPackage     = $false
        Deps          = New-Object System.Collections.Generic.List[object]
        LintsInherit  = $false   # [lints] workspace = true
        LintOwn       = ""       # [lints.rust] unsafe_code = "..."
        LintWorkspace = ""       # [workspace.lints.rust] unsafe_code = "..."
    }
    $section = ""
    foreach ($line in @(Get-Content $file)) {
        $trim = $line.Trim()
        if ($trim -eq "" -or $trim.StartsWith("#")) { continue }
        if ($trim -match '^\[\[?([^\]]+)\]\]?$') {
            $section = $Matches[1].Trim()
            if ($section -eq "package") { $info.IsPackage = $true }
            continue
        }
        # Only lines that *start* a key. A multi-line feature list continues with
        # `"wgpu",` or `] }`, which are not keys.
        if ($trim -notmatch '^([A-Za-z0-9_-]+)\s*=\s*(.*)$') { continue }
        $key = $Matches[1]
        $value = $Matches[2]
        if ($section -match '(^|\.)(dev-|build-)?dependencies$') {
            $info.Deps.Add([pscustomobject]@{
                Name    = $key
                Section = $section
                IsPath  = ($value -match '\bpath\s*=')
                Value   = $value
            })
        } elseif ($section -eq "lints" -and $key -eq "workspace" -and $value -match '^true\b') {
            $info.LintsInherit = $true
        } elseif ($section -eq "lints.rust" -and $key -eq "unsafe_code") {
            $info.LintOwn = $value.Trim('"', ' ')
        } elseif ($section -eq "workspace.lints.rust" -and $key -eq "unsafe_code") {
            $info.LintWorkspace = $value.Trim('"', ' ')
        }
    }
    return $info
}

$all = @($manifests | ForEach-Object { Read-Manifest $_.FullName })
if ($all.Count -lt 7) {
    # Two workspace roots (one of them also a package) and five more packages. Fewer
    # means the search is broken, not that crates were removed.
    Write-Error ("found only {0} manifests under native/; this script is looking in the wrong place" -f $all.Count)
    exit 1
}

$nodepsDir = Join-Path $root "nodeps"
function In-Nodeps([string]$file) {
    return $file.StartsWith($nodepsDir + [System.IO.Path]::DirectorySeparatorChar)
}

# --- 1. the std-only workspace ---------------------------------------------------
$lockPath = Join-Path $nodepsDir "Cargo.lock"
if (-not (Test-Path $lockPath)) {
    $problems.Add("native/nodeps/Cargo.lock is missing. It is committed on purpose: a lockfile that names no registry is the record that this workspace has no third-party code.")
} else {
    $lock = @(Get-Content $lockPath)
    $sourced = @($lock | Where-Object { $_ -match '^\s*(source|checksum)\s*=' })
    if ($sourced.Count -gt 0) {
        $problems.Add(("native/nodeps/Cargo.lock names a package source ({0}). A package with a source comes from outside the repository; this workspace must not have one." -f $sourced[0].Trim()))
    }
    $names = @($lock | Where-Object { $_ -match '^name\s*=\s*"([^"]+)"' } | ForEach-Object { $_ -replace '^name\s*=\s*"([^"]+)".*$', '$1' })
    $foreign = @($names | Where-Object { $_ -notmatch '^sift-' })
    if ($foreign.Count -gt 0) {
        $problems.Add(("native/nodeps/Cargo.lock lists packages that are not ours: {0}." -f ($foreign -join ", ")))
    }
    Write-Host ("nodeps lockfile: {0} packages ({1}), no registry source." -f $names.Count, ($names -join ", "))
}

$nodepsCount = 0
foreach ($m in $all) {
    if (-not (In-Nodeps $m.File)) { continue }
    $nodepsCount++
    foreach ($d in $m.Deps) {
        if (-not $d.IsPath) {
            $problems.Add(("{0} declares the dependency '{1}', which is not a path to a sibling crate. Nothing under native/nodeps may depend on code from outside it; put the code there instead, or move the crate that needs it out to the outer workspace." -f (Rel $m.File), $d.Name))
        } elseif ($d.Value -match '\bpath\s*=\s*"([^"]*)"' -and $Matches[1] -notmatch '^\.\./[A-Za-z0-9_-]+/?$') {
            $problems.Add(("{0} depends on '{1}' at path '{2}', which leaves native/nodeps. A std-only crate may only depend on its siblings." -f (Rel $m.File), $d.Name, $Matches[1]))
        }
    }
}
# core, fs and resgen. There was a fourth until 1.7.0, what installing meant;
# the setup program is CrimsonInstall now.
if ($nodepsCount -lt 4) {
    $problems.Add(("expected the workspace manifest and three crates under native/nodeps, found {0} manifests" -f $nodepsCount))
}

# --- 2. the outer workspace's third-party crates -----------------------------------
$declared = @{}
foreach ($m in $all) {
    if (In-Nodeps $m.File) { continue }
    foreach ($d in $m.Deps) {
        if ($d.IsPath) { continue }
        if (-not $declared.ContainsKey($d.Name)) { $declared[$d.Name] = New-Object System.Collections.Generic.List[string] }
        $declared[$d.Name].Add((Rel $m.File))
    }
}
foreach ($name in ($declared.Keys | Sort-Object)) {
    if (-not $allowed.Contains($name)) {
        $problems.Add(("'{0}' is a new third-party dependency (declared in {1}). If it is really needed, add it to the list at the top of .github/scripts/check-no-deps.ps1 with the reason, and to the dependency table in docs/NATIVE.md." -f $name, (($declared[$name] | Select-Object -Unique) -join ", ")))
    }
}
foreach ($name in $allowed.Keys) {
    if ($declared.ContainsKey($name)) {
        Write-Host ("third-party: {0,-12} {1}  [{2}]" -f $name, $allowed[$name], (($declared[$name] | Select-Object -Unique) -join ", "))
    } else {
        $problems.Add(("'{0}' is on the allowed list but nothing declares it any more. Remove it from the list in this script and from docs/NATIVE.md, so the list keeps meaning what it says." -f $name))
    }
}
if ($declared.Count -eq 0) {
    $problems.Add("no third-party dependency was found in the outer workspace at all, which means this parser is broken rather than that there are none")
}

# --- 3. unsafe ---------------------------------------------------------------------
# The level each workspace root sets for its members.
$workspaceLevel = @{}
foreach ($m in $all) {
    if ($m.LintWorkspace -ne "") { $workspaceLevel[(Split-Path $m.File -Parent)] = $m.LintWorkspace }
}
function Workspace-Level([string]$file) {
    $dir = Split-Path $file -Parent
    while ($dir -and $dir.Length -ge $root.Length) {
        if ($workspaceLevel.ContainsKey($dir)) {
            # native/ is the root for everything except what sits under nodeps/,
            # which finds its own root first because it is nearer.
            return $workspaceLevel[$dir]
        }
        $dir = Split-Path $dir -Parent
    }
    return ""
}

$platformManifest = Join-Path (Join-Path $root "platform") "Cargo.toml"
$packages = 0
foreach ($m in $all) {
    if (-not $m.IsPackage) { continue }
    $packages++
    $rel = Rel $m.File
    if ($m.File -eq $platformManifest) {
        if ($m.LintOwn -ne "deny") {
            $problems.Add(("{0} must set unsafe_code = `"deny`" under [lints.rust] (found '{1}'). That is what makes unsafe an error in the platform crate outside its one exempted module." -f $rel, $m.LintOwn))
        }
        continue
    }
    $level = if ($m.LintsInherit) { Workspace-Level $m.File } else { $m.LintOwn }
    if ($level -ne "forbid") {
        $problems.Add(("{0} does not forbid unsafe code (found '{1}'). Add `"[lints]`" with `"workspace = true`"; the workspace sets unsafe_code = `"forbid`"." -f $rel, $level))
    }
}
if ($packages -lt 7) {
    $problems.Add(("expected at least 7 packages under native/, found {0}" -f $packages))
}

# The one exemption. Looked for in every Rust source file, so a second one cannot
# be added anywhere without failing here.
$exemptions = @()
Get-ChildItem -Path $root -Recurse -Filter *.rs |
    Where-Object { $_.FullName -notmatch '[\\/]target[\\/]' } |
    ForEach-Object {
        $file = $_.FullName
        $lines = @(Get-Content $file)
        for ($i = 0; $i -lt $lines.Count; $i++) {
            if ($lines[$i] -match '^\s*#!?\[\s*(allow|expect|warn)\s*\(([^)]*\bunsafe_code\b[^)]*)\)\s*\]') {
                $next = if ($i + 1 -lt $lines.Count) { $lines[$i + 1].Trim() } else { "" }
                $exemptions += [pscustomobject]@{ File = (Rel $file); Line = $i + 1; Text = $lines[$i].Trim(); Next = $next }
            }
        }
    }
$expectedFile = "platform/src/lib.rs"
if ($exemptions.Count -ne 1) {
    $where = ($exemptions | ForEach-Object { "{0}:{1}" -f $_.File, $_.Line }) -join ", "
    $problems.Add(("expected exactly one exemption from the unsafe_code lint, on the Win32 module; found {0} ({1}). Raw calls belong in native/platform/src/win32.rs behind a safe function." -f $exemptions.Count, $where))
} else {
    $e = $exemptions[0]
    if ($e.File -ne $expectedFile -or $e.Text -ne "#[allow(unsafe_code)]" -or $e.Next -ne "mod win32;") {
        $problems.Add(("the exemption from the unsafe_code lint must be `"#[allow(unsafe_code)]`" directly above `"mod win32;`" in native/{0}; found `"{1}`" above `"{2}`" at native/{3}:{4}." -f $expectedFile, $e.Text, $e.Next, $e.File, $e.Line))
    } else {
        Write-Host ("unsafe: forbidden in {0} packages; allowed in one module, native/platform/src/win32.rs." -f ($packages - 1))
    }
}

# --- the outer lockfile --------------------------------------------------------------
# "Committed" has to mean tracked by git. Asking whether the file exists would
# always say yes: a build writes it when it is missing, and this runs after one.
# `git ls-files` prints the path when it is tracked and nothing when it is not,
# and succeeds either way.
$trackedLock = @(& git ls-files -- "native/Cargo.lock")
if ($trackedLock.Count -gt 0) {
    Write-Host "outer lockfile: committed."
} else {
    # Not yet an error: the graph can only be resolved where crates.io is reachable,
    # so the first run produces the file and publishes it with the log.
    Write-Host "NOTE: native/Cargo.lock is not committed. This run resolved the graph fresh; commit the published file so later builds are reproducible."
}

if ($problems.Count -gt 0) {
    foreach ($p in $problems) { Write-Host ("FAIL: {0}" -f $p) }
    Write-Error ("{0} boundary check(s) failed" -f $problems.Count)
    exit 1
}
Write-Host "OK: the dependency and unsafe boundaries hold."
