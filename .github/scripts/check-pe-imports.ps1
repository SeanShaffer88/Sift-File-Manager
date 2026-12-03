# Prove that a built program needs nothing a clean Windows does not have.
#
# A Rust program built with the MSVC tools loads the C runtime from
# VCRUNTIME140.dll unless it is told to build the runtime in. That DLL is not part
# of Windows. It is on every developer's machine and on every CI runner, so a
# program that needs it runs everywhere anyone would think to try it, and fails
# with "VCRUNTIME140.dll was not found" on the freshly installed machine of the
# person it was sent to. native/.cargo/config.toml asks for the runtime to be
# built in; this reads the finished file to see that it was.
#
# It lists every DLL the program names, from the import table and the
# delay-load table, and fails on any that belongs to the C or C++ runtime. The
# list goes into the log: it is the answer to "what does this need?".
#
# With -DependentLoadFlags it also checks the value the linker was asked to
# record for where those DLLs may be loaded from: 0x800 is the Windows system
# folder only. The setup program Sift built for itself until 1.7.0 asked for
# that, because a setup program is run from the downloads folder. Without the
# option the value is not held to anything, and is said: it is part of the
# answer to "what does this need, and from where?".
#
# With -WindowsCrt the program is one that uses a C runtime Windows carries
# itself: msvcrt.dll, in every version, or the Universal C Runtime
# (api-ms-win-crt-*.dll, ucrtbase.dll), in Windows 10 and later. Programs built
# with the GNU tools do. Those names are then allowed, and said; the runtimes
# that come with Visual Studio and with nothing else are still a failure. A
# program checked this way does not start on a Windows older than 10 that has
# not been given the Universal C Runtime by an update.
#
# Dependency-free, like check-pe-resources.ps1: just the bytes of the file.

param(
    [Parameter(Mandatory = $true)][string[]]$Exe,
    # Expected IMAGE_LOAD_CONFIG_DIRECTORY.DependentLoadFlags, or -1 not to check.
    [int]$DependentLoadFlags = -1,
    # Allow the C runtimes that are part of Windows. See above.
    [switch]$WindowsCrt
)

$ErrorActionPreference = "Stop"
$failed = $false

# Anything matching these is the C or C++ runtime, which Windows does not
# promise to have.
$runtime = '^(vcruntime|msvcp|msvcr|vcomp|concrt|ucrtbase|api-ms-win-crt-)'

foreach ($path in $Exe) {
    if (-not (Test-Path $path)) {
        Write-Host ("FAIL: not found: {0}" -f $path)
        $failed = $true
        continue
    }
    $b = [System.IO.File]::ReadAllBytes((Resolve-Path $path))
    $u16 = { param($o) [BitConverter]::ToUInt16($b, $o) }
    $u32 = { param($o) [BitConverter]::ToUInt32($b, $o) }

    if ($b.Length -lt 0x40 -or (& $u16 0) -ne 0x5A4D) {
        Write-Host ("FAIL: {0} is not a PE file: no MZ header" -f $path)
        $failed = $true
        continue
    }
    $pe = [int](& $u32 0x3C)
    if ((& $u32 $pe) -ne 0x00004550) {
        Write-Host ("FAIL: {0} is not a PE file: no PE signature" -f $path)
        $failed = $true
        continue
    }
    $sectionCount = & $u16 ($pe + 6)
    $optSize = & $u16 ($pe + 20)
    $opt = $pe + 24
    if ((& $u16 $opt) -ne 0x20B) {
        Write-Host ("FAIL: {0} is not a 64-bit program (optional header magic 0x{1:X})" -f $path, (& $u16 $opt))
        $failed = $true
        continue
    }
    $dirs = $opt + 112

    $sections = @()
    for ($i = 0; $i -lt $sectionCount; $i++) {
        $o = $opt + $optSize + $i * 40
        $sections += [pscustomobject]@{
            Virtual = [uint32](& $u32 ($o + 12))
            Size    = [uint32]([Math]::Max((& $u32 ($o + 8)), (& $u32 ($o + 16))))
            Raw     = [uint32](& $u32 ($o + 20))
        }
    }
    # The offset in the file of an address in the loaded program, or -1.
    $at = {
        param([uint32]$rva)
        foreach ($s in $sections) {
            if ($rva -ge $s.Virtual -and $rva -lt ($s.Virtual + $s.Size)) { return [int]($rva - $s.Virtual + $s.Raw) }
        }
        return -1
    }
    $text = {
        param([uint32]$rva)
        $o = & $at $rva
        if ($o -lt 0) { return "" }
        $end = $o
        while ($end -lt $b.Length -and $b[$end] -ne 0) { $end++ }
        return [System.Text.Encoding]::ASCII.GetString($b, $o, $end - $o)
    }

    $names = New-Object System.Collections.Generic.List[string]

    # Data directory 1: the import table. Twenty-byte entries, the DLL's name at
    # +12, ended by an entry of zeros.
    $importRva = & $u32 ($dirs + 1 * 8)
    if ($importRva -ne 0) {
        $o = & $at $importRva
        while ($o -ge 0 -and ($o + 20) -le $b.Length) {
            $nameRva = & $u32 ($o + 12)
            if ($nameRva -eq 0 -and (& $u32 $o) -eq 0 -and (& $u32 ($o + 16)) -eq 0) { break }
            $names.Add((& $text $nameRva))
            $o += 20
        }
    }
    $direct = $names.Count

    # Data directory 13: DLLs loaded when first used. Thirty-two-byte entries,
    # the name at +4, ended by an entry with no name.
    $delayRva = & $u32 ($dirs + 13 * 8)
    if ($delayRva -ne 0) {
        $o = & $at $delayRva
        while ($o -ge 0 -and ($o + 32) -le $b.Length) {
            $nameRva = & $u32 ($o + 4)
            if ($nameRva -eq 0) { break }
            $names.Add((& $text $nameRva) + " (when first used)")
            $o += 32
        }
    }

    Write-Host ("{0}: {1} bytes, names {2} DLLs:" -f $path, $b.Length, $names.Count)
    foreach ($n in ($names | Sort-Object)) { Write-Host ("  {0}" -f $n) }

    if ($direct -eq 0) {
        # Every Windows program imports at least kernel32. None found means the
        # table was not read, and "no runtime DLL" would be said about nothing.
        Write-Host ("FAIL: {0}: no import table was found, so what it needs is unknown" -f $path)
        $failed = $true
        continue
    }
    $needs = @($names | Where-Object { $_ -match $runtime })
    $carried = @()
    if ($WindowsCrt) {
        $carried = @($needs | Where-Object { $_ -match '^(msvcrt\.dll|ucrtbase\.dll|api-ms-win-crt-)' })
        $needs = @($needs | Where-Object { $_ -notmatch '^(msvcrt\.dll|ucrtbase\.dll|api-ms-win-crt-)' })
    }
    if ($needs.Count -gt 0) {
        Write-Host ("FAIL: {0} needs the C runtime as a DLL: {1}. Windows does not come with it. native/.cargo/config.toml asks for it to be built in (+crt-static); that setting did not reach this build." -f $path, ($needs -join ", "))
        $failed = $true
    } elseif ($WindowsCrt) {
        $universal = @($carried | Where-Object { $_ -notmatch '^msvcrt\.dll' })
        if ($universal.Count -gt 0) {
            Write-Host ("OK: {0} names no C runtime DLL but the Universal C Runtime ({1} names), which is part of Windows 10 and later. It does not start on an older Windows without it." -f $path, $universal.Count)
        } else {
            Write-Host ("OK: {0} names no C runtime DLL but those every Windows has ({1})." -f $path, $(if ($carried.Count) { $carried -join ", " } else { "none" }))
        }
    } else {
        Write-Host ("OK: {0} names no C runtime DLL; the runtime is built in." -f $path)
    }

    # Data directory 10: the load configuration. In a 64-bit program the
    # DependentLoadFlags word is 78 bytes in.
    $configRva = & $u32 ($dirs + 10 * 8)
    $o = if ($configRva -ne 0) { & $at $configRva } else { -1 }
    if ($DependentLoadFlags -lt 0) {
        # Not held to a value. Said, because it decides where the DLLs listed
        # above are looked for when the program is started from a folder that
        # other things can be put in.
        if ($o -lt 0 -or (& $u32 $o) -lt 80) {
            Write-Host ("note: {0} records no DependentLoadFlags: the DLLs it names that Windows does not keep a fixed copy of are looked for beside the program first." -f $path)
        } else {
            Write-Host ("note: {0}: DependentLoadFlags is 0x{1:X}." -f $path, (& $u16 ($o + 78)))
        }
    } else {
        if ($o -lt 0 -or (& $u32 $o) -lt 80) {
            Write-Host ("FAIL: {0} has no load configuration that reaches DependentLoadFlags, so the /DEPENDENTLOADFLAG it was linked with has nowhere to be" -f $path)
            $failed = $true
        } else {
            $flags = & $u16 ($o + 78)
            if ($flags -ne $DependentLoadFlags) {
                Write-Host ("FAIL: {0}: DependentLoadFlags is 0x{1:X}, expected 0x{2:X}. The DLLs it names would be looked for beside the program first." -f $path, $flags, $DependentLoadFlags)
                $failed = $true
            } else {
                Write-Host ("OK: {0}: DependentLoadFlags is 0x{1:X}; the DLLs it names are loaded from the Windows system folder only." -f $path, $flags)
            }
        }
    }
}

if ($failed) { exit 1 }
