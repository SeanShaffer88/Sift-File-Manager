# Prove the built executable actually carries its icon, manifest and version.
#
# build.rs embeds them, but it deliberately downgrades a failure to a cargo warning
# so a developer can still build the app. That means a green build does not prove
# the resources landed, and "the icon is missing" is the kind of bug that survives
# all the way to a release because nobody looks at the .exe's resource table.
#
# This walks the PE's resource directory and asserts on the entry types:
#   3  RT_ICON        the icon images
#   14 RT_GROUP_ICON  the group that Explorer and the taskbar read
#   16 RT_VERSION     the version, description and publisher in the file's properties
#   24 RT_MANIFEST    the DPI-awareness and common-controls manifest
#
# Being there is not the same as being readable. In release 1.1.0 the version
# block was in sift.exe with one key misspelt, and Windows showed none of it; a
# check that only found type 16 in the table would have said OK. So the last
# step asks Windows itself to read the version back, the way Explorer would.
#
# Dependency-free: no dumpbin, no Windows SDK, just the bytes of the file and the
# version API that every Windows has.

param(
    [string]$Exe = "native\target\release\sift.exe",
    # The version the file should report, as 1.2.3. Not checked if empty.
    [string]$Version = ""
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

$required = @{ 3 = "RT_ICON"; 14 = "RT_GROUP_ICON"; 16 = "RT_VERSION"; 24 = "RT_MANIFEST" }
$missing = @()
foreach ($k in $required.Keys) {
    if ($types -notcontains $k) { $missing += ("{0} ({1})" -f $k, $required[$k]) }
}

if ($missing.Count -gt 0) {
    Write-Error ("the executable is missing: {0}" -f ($missing -join ", "))
    exit 1
}

# The group icon is the record Explorer actually reads, so its contents matter as
# much as its presence: a group that points at an id with no RT_ICON record, or that
# lists a different number of images than the .ico has, shows a blank or stretched
# icon while every check above still passes.
$icoImages = 0
if (Test-Path "assets\sift.ico") {
    $ico = [System.IO.File]::ReadAllBytes((Resolve-Path "assets\sift.ico"))
    $icoImages = [BitConverter]::ToUInt16($ico, 4)
    Write-Host ("assets/sift.ico declares {0} images" -f $icoImages)
}

# Walk the resource tree to find the group icon (type 14) and count its entries.
function Find-TypeDir([int]$typeId) {
    for ($i = 0; $i -lt ($named + $ids); $i++) {
        $e = $resOff + 16 + $i * 8
        if ((U32 $e) -eq $typeId) {
            $off = U32 ($e + 4)
            # The high bit says "another directory"; masking it gives the offset.
            return $resOff + ([int64]$off -band 0x7FFFFFFF)
        }
    }
    return -1
}

# The tree is three levels, each an IMAGE_RESOURCE_DIRECTORY, each entry's target an
# offset relative to the resource base with the top bit set: type -> name -> language.
# Following only two levels lands on the language *directory*, whose first bytes are
# a header, not the resource data.
function FirstEntryDir([int]$dir) {
    $n = (U16 ($dir + 12)) + (U16 ($dir + 14))
    if ($n -lt 1) { return -1 }
    $off = U32 ($dir + 20)          # first entry's OffsetToData
    return $resOff + ([int64]$off -band 0x7FFFFFFF)
}

# Read the first data entry under a type directory, as bytes.
function Read-FirstData([int]$typeId) {
    $typeDir = Find-TypeDir $typeId
    if ($typeDir -lt 0) { return $null }
    $nameDir = FirstEntryDir $typeDir       # the name level
    if ($nameDir -lt 0) { return $null }
    $langDir = FirstEntryDir $nameDir       # the language level
    if ($langDir -lt 0) { return $null }

    # Now $langDir points at an IMAGE_RESOURCE_DATA_ENTRY: RVA + size of the data.
    $rva = U32 $langDir
    $size = U32 ($langDir + 4)
    if ($rva -eq 0 -or $size -eq 0) { return $null }
    $fileOff = RvaToOffset $rva
    return $b[$fileOff..($fileOff + $size - 1)]
}

$group = Read-FirstData 14
if ($null -eq $group -or $group.Length -lt 6) {
    # Not a skip: if the group cannot be read, the icon that Explorer draws is the
    # wrong one (or none), and that is exactly what this step exists to catch. Say so
    # rather than printing OK over an unread resource.
    Write-Error ("could not read the RT_GROUP_ICON data (got {0} bytes). The resource exists but its contents could not be located, so the icon Explorer draws is unverified." -f ($group.Length))
    exit 1
}

$entries = [BitConverter]::ToUInt16($group, 4)
$iconDir = Find-TypeDir 3
$iconCount = if ($iconDir -ge 0) { (U16 ($iconDir + 12)) + (U16 ($iconDir + 14)) } else { 0 }
Write-Host ("RT_GROUP_ICON lists {0} images, {1} bytes; the table has {2} RT_ICON records" -f $entries, $group.Length, $iconCount)
if ($iconCount -ne $entries) {
    Write-Error ("{0} RT_ICON records but the group names {1}: some sizes are missing from the table" -f $iconCount, $entries)
    exit 1
}
if ($entries -ne $icoImages) {
    Write-Error ("the group icon lists {0} images but sift.ico has {1}: the build and the asset disagree" -f $entries, $icoImages)
    exit 1
}

# Every entry must name a real RT_ICON id, contiguously from 1. A hole means the
# loader finds nothing for that size and draws a blank square.
for ($i = 0; $i -lt $entries; $i++) {
    $e = 6 + $i * 14
    $id = [BitConverter]::ToUInt16($group, $e + 12)
    if ($id -ne ($i + 1)) {
        Write-Error ("group entry {0} points at RT_ICON id {1}, expected {2}" -f $i, $id, ($i + 1))
        exit 1
    }
    $bytes = [BitConverter]::ToUInt32($group, $e + 8)
    if ($bytes -le 0) {
        Write-Error ("group entry {0} is empty" -f $i)
        exit 1
    }
}
Write-Host "OK: every group entry names a real, non-empty icon image."

# The version, as Windows reads it. Everything above looked at bytes; this is
# the same call Explorer's Properties dialog makes.
$info = [System.Diagnostics.FileVersionInfo]::GetVersionInfo((Resolve-Path $Exe).Path)
$fileVersion = "{0}.{1}.{2}" -f $info.FileMajorPart, $info.FileMinorPart, $info.FileBuildPart
$productVersion = "{0}.{1}.{2}" -f $info.ProductMajorPart, $info.ProductMinorPart, $info.ProductBuildPart
Write-Host ("Windows reads: '{0}', product '{1}', by '{2}', file version {3}, product version {4}, original name '{5}', '{6}'" -f `
    $info.FileDescription, $info.ProductName, $info.CompanyName, $fileVersion, $productVersion, $info.OriginalFilename, $info.LegalCopyright)
$unread = @()
if ([string]::IsNullOrEmpty($info.FileDescription)) { $unread += "the description" }
if ([string]::IsNullOrEmpty($info.ProductName)) { $unread += "the product name" }
if ([string]::IsNullOrEmpty($info.LegalCopyright)) { $unread += "the copyright line" }
if ($unread.Count -gt 0) {
    Write-Error ("the version resource is in the file and Windows cannot read {0} from it. The block is malformed in some way the linker does not mind." -f ($unread -join ", "))
    exit 1
}
if ($info.CompanyName -cne "Sean Shaffer") {
    Write-Error ("the publisher reads '{0}', not 'Sean Shaffer'" -f $info.CompanyName)
    exit 1
}
if ($Version -ne "" -and ($fileVersion -ne $Version -or $productVersion -ne $Version)) {
    Write-Error ("the file reports version {0} (product {1}); it was built as {2}" -f $fileVersion, $productVersion, $Version)
    exit 1
}
Write-Host "OK: Windows can read the version, and it names the publisher."

Write-Host "OK: the executable carries its icon, its icon group, its manifest and its version."
