# Prove the built executable actually carries its icon and manifest.
#
# build.rs embeds them, but it deliberately downgrades a failure to a cargo warning
# so a developer can still build the app. That means a green build does not prove
# the resources landed, and "the icon is missing" is the kind of bug that survives
# all the way to a release because nobody looks at the .exe's resource table.
#
# This walks the PE's resource directory and asserts on the entry types:
#   3  RT_ICON        the icon images
#   14 RT_GROUP_ICON  the group that Explorer and the taskbar read
#   24 RT_MANIFEST    the DPI-awareness and common-controls manifest
#
# Dependency-free: no dumpbin, no Windows SDK, just the bytes of the file.

param(
    [string]$Exe = "native\target\release\sift.exe"
)

$ErrorActionPreference = "Stop"

if (-not (Test-Path $Exe)) {
    Write-Error "not found: $Exe (build it first)"
    exit 1
}

$b = [System.IO.File]::ReadAllBytes((Resolve-Path $Exe))

function U16($o) { [BitConverter]::ToUInt16($b, $o) }
function U32($o) { [BitConverter]::ToUInt32($b, $o) }

if ((U16 0) -ne 0x5A4D) {
    Write-Error "not a PE file: no MZ header"
    exit 1
}

$peOff = [int](U32 0x3C)
if ((U32 $peOff) -ne 0x00004550) {
    Write-Error "not a PE file: no PE\0\0 signature at $peOff"
    exit 1
}

$numSections = U16 ($peOff + 6)
$optSize = U16 ($peOff + 20)
$optOff = $peOff + 24
$magic = U16 $optOff
if ($magic -eq 0x20B) {
    $dataDirOff = $optOff + 112        # PE32+
    $format = "PE32+"
} elseif ($magic -eq 0x10B) {
    $dataDirOff = $optOff + 96         # PE32
    $format = "PE32"
} else {
    Write-Error ("unknown optional header magic 0x{0:X}" -f $magic)
    exit 1
}

# Data directory index 2 is the resource table.
$resRva = U32 ($dataDirOff + 2 * 8)
$resSize = U32 ($dataDirOff + 2 * 8 + 4)
Write-Host ("{0}: {1}, {2} sections, resource table RVA 0x{3:X} ({4} bytes)" -f `
    $Exe, $format, $numSections, $resRva, $resSize)

if ($resRva -eq 0 -or $resSize -eq 0) {
    Write-Error "the executable has no resource table at all — no icon, no manifest"
    exit 1
}

# Section headers follow the optional header; use them to map RVA to file offset.
$sections = @()
$secOff = $optOff + $optSize
for ($i = 0; $i -lt $numSections; $i++) {
    $o = $secOff + $i * 40
    $name = [System.Text.Encoding]::ASCII.GetString($b, $o, 8).TrimEnd([char]0)
    $sections += [pscustomobject]@{
        Name    = $name
        Virtual = U32 ($o + 12)
        RawSize = U32 ($o + 16)
        RawPtr  = U32 ($o + 20)
    }
}

function RvaToOffset([uint32]$rva) {
    foreach ($s in $sections) {
        if ($rva -ge $s.Virtual -and $rva -lt ($s.Virtual + $s.RawSize)) {
            return [int]($rva - $s.Virtual + $s.RawPtr)
        }
    }
    throw ("RVA 0x{0:X} is not inside any section" -f $rva)
}

$resOff = RvaToOffset $resRva

# IMAGE_RESOURCE_DIRECTORY: 16 byte header, then 8-byte entries.
# Each entry's low 31 bits of the offset field are relative to $resOff, and the
# high bit means "this is another directory".
$named = U16 ($resOff + 12)
$ids = U16 ($resOff + 14)
Write-Host ("top-level resource directory: {0} named, {1} id entries" -f $named, $ids)

$types = @()
for ($i = 0; $i -lt ($named + $ids); $i++) {
    $e = $resOff + 16 + $i * 8
    $typeId = U32 $e
    $types += $typeId
}

$names = @{ 3 = "RT_ICON"; 14 = "RT_GROUP_ICON"; 24 = "RT_MANIFEST"; 16 = "RT_VERSION" }
foreach ($t in $types) {
    $label = if ($names.ContainsKey([int]$t)) { $names[[int]$t] } else { "(type $t)" }
    Write-Host ("  found {0} = {1}" -f $t, $label)
}

$required = @{ 3 = "RT_ICON"; 14 = "RT_GROUP_ICON"; 24 = "RT_MANIFEST" }
$missing = @()
foreach ($k in $required.Keys) {
    if ($types -notcontains $k) { $missing += ("{0} ({1})" -f $k, $required[$k]) }
}

if ($missing.Count -gt 0) {
    Write-Error ("the executable is missing: {0}" -f ($missing -join ", "))
    exit 1
}

Write-Host "OK: the executable carries its icon, its icon group and its manifest."
