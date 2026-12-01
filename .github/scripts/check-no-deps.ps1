# Hold the line on the architecture directive: no dependencies, no unsafe.
#
# The rule is "maximize custom-written code, avoid third-party libraries", and the
# way that rule dies is silently: someone adds a crate that compiles the resource
# table, or a helper that "just" does the I/O, and the next reader cannot tell which
# code is ours. This asserts the two things that are cheap to check and expensive to
# unwind:
#
#   1. `sift-resgen` has no dependencies at all. It exists precisely because a
#      resource-table implementation should be ours and testable, so a dependency
#      here is a contradiction rather than a judgement call.
#   2. No `unsafe` block outside the platform module. `src/shell.rs` is the FFI
#      quarantine; everything else is meant to be safe code.
#
# A failure names the file and what to do, because a check that only says "no" gets
# deleted rather than fixed.

$ErrorActionPreference = "Stop"
$root = Resolve-Path "native"

# --- 1. resgen must stay dependency-free -------------------------------------
$manifest = Get-Content (Join-Path $root "resgen/Cargo.toml") -Raw
$inDeps = $false
$found = @()
foreach ($line in $manifest -split "`n") {
    $trim = $line.Trim()
    if ($trim -match '^\[(.*)\]$') {
        $inDeps = $Matches[1] -match 'dependencies'
        continue
    }
    if ($inDeps -and $trim -and -not $trim.StartsWith("#")) {
        $found += $trim
    }
}
if ($found.Count -gt 0) {
    Write-Error ("native/resgen declares dependencies: {0}. That crate replaces rc.exe by owning the format; add the code there instead." -f ($found -join ", "))
    exit 1
}
Write-Host "OK: native/resgen has no dependencies."

# --- 2. unsafe stays inside the FFI quarantine -------------------------------
$allowed = @("shell.rs")
$offenders = @()
Get-ChildItem -Path (Join-Path $root "src"), (Join-Path $root "resgen/src") -Recurse -Filter *.rs |
    Where-Object { $allowed -notcontains $_.Name } |
    ForEach-Object {
        $text = Get-Content $_.FullName -Raw
        if ($text -match '\bunsafe\b') {
            $offenders += $_.FullName.Replace((Get-Location).Path + "\", "")
        }
    }

if ($offenders.Count -gt 0) {
    Write-Error ("unsafe outside the platform adapter: {0}. Move the raw call into src/shell.rs and expose a typed wrapper." -f ($offenders -join ", "))
    exit 1
}
Write-Host "OK: unsafe appears only in the platform adapter."

# --- 3. list the real dependencies, for the log ---------------------------------
# Parsing only the [dependencies] and [target.*.dependencies] sections. The previous
# version matched any `key = "value"` line and so printed the package metadata
# (name, version, lto, strip) as if those were crates.
$deps = @()
$section = ""
foreach ($line in (Get-Content (Join-Path $root "Cargo.toml"))) {
    $trim = $line.Trim()
    if ($trim -match '^\[(.*)\]$') { $section = $Matches[1]; continue }
    # Only lines that *start* a key. A multi-line feature list continues with
    # `"wgpu",` or `]`, which are not dependencies and used to be printed as if they
    # were — in a check whose entire value is being readable.
    if ($section -match 'dependencies$' -and $trim -match '^([A-Za-z0-9_-]+)\s*=') {
        $deps += $Matches[1]
    }
}
if ($deps.Count -eq 0) {
    Write-Error "no dependencies were found, which means this parser is broken rather than that the crate has none"
    exit 1
}
Write-Host ("sift-native depends on: {0}" -f ($deps -join ", "))
