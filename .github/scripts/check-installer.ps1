# Install Sift on this machine with the setup program that was just built, look
# at what arrived, and remove it again.
#
# The setup program is CrimsonInstall with Sift packed into it
# (build-installer.ps1), and CrimsonInstall has its own tests of what installing
# means. Those cannot say what it does with Sift on a Windows machine: whether
# sift.exe comes out of it byte for byte, where it lands, what Settings is told,
# what the Start menu gets, what happens when Sift is running, and what happens
# on a machine that has the Sift an earlier setup program put there. Only
# running it says that, and nobody has a Windows desktop to run it on but CI.
# So this is where it is run.
#
# What is done, in order, to the user account running this script:
#
#   1. The file itself: --version, --help, a bad option.
#   2. --dry-run on a machine without Sift: the plan, and nothing done.
#   3. --install --silent, then everything that should now exist is compared
#      with what was packed: files byte for byte, the registry values, the
#      shortcuts as the shell reads them back, CrimsonInstall's own --verify,
#      and the program is started.
#   4. The same again.
#   5. An update to a newer version (packed here for the purpose), a refused
#      step back down, a repair of a damaged install, and an update and a
#      removal while the program is held as a running copy holds it.
#   6. Removal through the command Windows was given for it.
#   7. The same setup program on a machine where the last setup program of the
#      old kind installed Sift.
#   8. The window, opened as a person would open it, read and photographed.
#
# What happens is written down either way. Where the old setup program did
# something this one does not (it could update Sift while Sift was running),
# the step says what happened instead of failing, and docs/NATIVE.md says it in
# words: this script is where those words come from.
#
# It refuses to run anywhere but in GitHub Actions unless told -OnThisMachine,
# because it removes Sift from the account it runs under, whoever's that is.

param(
    [string]$Dir = "",
    [string]$Extra = "",
    [switch]$OnThisMachine
)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"
$repo = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
if (-not $Dir) { $Dir = Join-Path $repo "native\target\installer" }
if (-not $Extra) { $Extra = Join-Path $repo "ci-extra" }
# Absolute: some of these are handed to other programs and to .NET, neither of
# which shares PowerShell's idea of the current folder.
$Dir = [System.IO.Path]::GetFullPath($Dir, (Get-Location).Path)
$Extra = [System.IO.Path]::GetFullPath($Extra, (Get-Location).Path)

if ($env:GITHUB_ACTIONS -ne "true" -and -not $OnThisMachine) {
    Write-Host "This installs Sift for the account running it and then removes it, including a copy that was already there."
    Write-Host "It is meant for a CI machine. To run it here anyway, pass -OnThisMachine."
    exit 2
}

$script:failures = New-Object System.Collections.Generic.List[string]
$script:section = ""

function Section([string]$title) {
    $script:section = $title
    Write-Host ""
    Write-Host ("--- {0}" -f $title)
}

function Check([bool]$ok, [string]$what) {
    if ($ok) {
        Write-Host ("  ok    {0}" -f $what)
    } else {
        Write-Host ("  FAIL  {0}" -f $what)
        $script:failures.Add(("{0}: {1}" -f $script:section, $what))
    }
}

function Note([string]$what) {
    Write-Host ("  note  {0}" -f $what)
}

function Sha256([string]$path) {
    return (Get-FileHash -Algorithm SHA256 -LiteralPath $path).Hash.ToLowerInvariant()
}

# Run a program to the end, with its output captured. A windowed program has no
# output unless it is handed somewhere to put it, which this does.
function Invoke-Program([string]$file, [string[]]$arguments, [int]$seconds = 180) {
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
    $shown = 0
    foreach ($line in @(($result.Out -split "\r?\n") | Where-Object { $_ -ne "" })) {
        if ($shown -lt 40) { Write-Host ("      out: {0}" -f $(if ($line.Length -gt 600) { $line.Substring(0, 600) + " ..." } else { $line })) }
        $shown++
    }
    foreach ($line in @(($result.Err -split "\r?\n") | Where-Object { $_ -ne "" })) { Write-Host ("      err: {0}" -f $line) }
    return $result
}

# What a program printed, as JSON, or nothing if it is not JSON.
function Read-Json([string]$text) {
    try { return ($text | ConvertFrom-Json) } catch { return $null }
}

# Fetch a file named in native/crimsoninstall.json and hold it to the size and
# SHA-256 written there. $null, with the reason said, if that cannot be done.
function Get-Pinned($pin, [string]$to) {
    $file = Join-Path $to $pin.asset
    for ($attempt = 1; $attempt -le 4 -and -not (Test-Path -LiteralPath $file); $attempt++) {
        try {
            Invoke-WebRequest -Uri $pin.url -OutFile $file -UseBasicParsing -MaximumRedirection 5
        } catch {
            Note ("download attempt {0}: {1}" -f $attempt, $_.Exception.Message)
            Remove-Item -LiteralPath $file -Force -ErrorAction SilentlyContinue
            Start-Sleep -Seconds (5 * $attempt)
        }
    }
    if (-not (Test-Path -LiteralPath $file)) { return $null }
    if ((Get-Item -LiteralPath $file).Length -ne [long]$pin.size -or (Sha256 $file) -ne $pin.sha256) {
        Note ("{0} is not the file native/crimsoninstall.json names; it was not run" -f $pin.asset)
        Remove-Item -LiteralPath $file -Force -ErrorAction SilentlyContinue
        return $null
    }
    return $file
}

# ---- what was built ------------------------------------------------------------
$setups = @(Get-ChildItem -LiteralPath $Dir -Filter "Sift-v*-x64-Setup.exe" -ErrorAction SilentlyContinue)
if ($setups.Count -ne 1) {
    Write-Host ("FAIL: expected one Sift-v*-x64-Setup.exe in {0}, found {1}. Run build-installer.ps1 first." -f $Dir, $setups.Count)
    exit 1
}
$setup = $setups[0].FullName
if ($setups[0].Name -notmatch '^Sift-v(\d+\.\d+\.\d+)-x64-Setup\.exe$') {
    Write-Host ("FAIL: {0} is not named Sift-v<version>-x64-Setup.exe" -f $setups[0].Name)
    exit 1
}
$version = $Matches[1]
$payload = Join-Path $Dir "payload"
$carried = @("sift.exe", "LICENSE.txt", "THIRD-PARTY-NOTICES.txt")
foreach ($name in $carried) {
    if (-not (Test-Path -LiteralPath (Join-Path $payload $name))) {
        Write-Host ("FAIL: {0} is not in {1}" -f $name, $payload)
        exit 1
    }
}
$pins = Get-Content -Raw -LiteralPath (Join-Path $repo "native\crimsoninstall.json") | ConvertFrom-Json
$packer = Join-Path $Dir ("crimsoninstall\" + $pins.crimsoninstall.asset)
if (-not (Test-Path -LiteralPath $packer)) {
    Write-Host ("FAIL: {0} is not there. Run build-installer.ps1 first." -f $packer)
    exit 1
}
$manifest = Join-Path $repo "native\installer.toml"
$tagline = ""
foreach ($line in Get-Content -LiteralPath $manifest) {
    if ($line -match '^\s*tagline\s*=\s*"(.*)"\s*$') { $tagline = $Matches[1] }
}

# Faults of this CrimsonInstall that native/crimsoninstall.json names. One of
# them, when it happens, is written down and is not a failure of this run: the
# release job is what refuses to publish while it is listed. A fault that is
# not listed is a failure. So is one that is listed and did not happen: then
# the list is out of date, and is holding releases back for nothing.
$knownDefects = @($pins.crimsoninstall.known_defects | Where-Object { $null -ne $_ } | ForEach-Object { $_.id })
$script:seenDefects = New-Object System.Collections.Generic.List[string]

function Defect([string]$id, [string]$what) {
    if (-not $script:seenDefects.Contains($id)) { $script:seenDefects.Add($id) }
    if ($knownDefects -contains $id) {
        Write-Host ("  KNOWN {0}: {1}" -f $id, $what)
    } else {
        Check $false ("{0} (the fault '{1}', which native/crimsoninstall.json does not list)" -f $what, $id)
    }
}

# ---- where things go, asked of Windows rather than of the setup program ---------
$programs = [Environment]::GetFolderPath("Programs")
$installDir = Join-Path ([Environment]::GetFolderPath("LocalApplicationData")) "Programs\Sift"
$menuFolder = Join-Path $programs "Sift"
$shortcut = Join-Path $menuFolder "Sift.lnk"
$removeShortcut = Join-Path $menuFolder "Uninstall Sift.lnk"
$desktopShortcut = Join-Path ([Environment]::GetFolderPath("DesktopDirectory")) "Sift.lnk"
# Where the setup programs of 1.1.0 to 1.7.0 put their one shortcut.
$oldShortcut = Join-Path $programs "Sift.lnk"
$key = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Sift"
$installed = Join-Path $installDir "sift.exe"
$uninstaller = Join-Path $installDir "Uninstall.exe"
$record = Join-Path $installDir "install.json"

Write-Host ("=== installing and removing Sift {0} on this machine ===" -f $version)
Write-Host ("setup:    {0}" -f $setup)
Write-Host ("folder:   {0}" -f $installDir)
Write-Host ("menu:     {0}" -f $menuFolder)
Write-Host ("registry: {0}" -f $key)
Write-Host ("windows:  {0}" -f [Environment]::OSVersion.VersionString)
$identity = [System.Security.Principal.WindowsIdentity]::GetCurrent()
$elevated = ([System.Security.Principal.WindowsPrincipal]::new($identity)).IsInRole([System.Security.Principal.WindowsBuiltInRole]::Administrator)
Write-Host ("account:  {0}, {1}" -f $identity.Name, $(if ($elevated) { "an administrator, elevated" } else { "not elevated" }))

# Hold a file the way a running program holds its own: mapped as an image. It
# can then be read and renamed, and cannot be overwritten or deleted.
Add-Type -Namespace Sift -Name Native -MemberDefinition @'
[DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
public static extern IntPtr LoadLibraryExW(string lpLibFileName, IntPtr hFile, uint dwFlags);
[DllImport("kernel32.dll", SetLastError = true)]
public static extern bool FreeLibrary(IntPtr hModule);
[DllImport("user32.dll")]
public static extern int GetSystemMetrics(int nIndex);
'@

function Hold-Image([string]$path) {
    # 0x20: LOAD_LIBRARY_AS_IMAGE_RESOURCE.
    $handle = [Sift.Native]::LoadLibraryExW($path, [IntPtr]::Zero, 0x20)
    if ($handle -eq [IntPtr]::Zero) {
        throw ("could not map {0} as an image (error {1})" -f $path, [System.Runtime.InteropServices.Marshal]::GetLastWin32Error())
    }
    return $handle
}

function Release-Image($handle) {
    [void][Sift.Native]::FreeLibrary($handle)
}

# ---- the machine's state ---------------------------------------------------------

function Get-Names([string]$folder) {
    if (-not (Test-Path -LiteralPath $folder)) { return @() }
    return @(Get-ChildItem -LiteralPath $folder -Force | ForEach-Object { $_.Name } | Sort-Object)
}

# The uninstaller is the setup program without what was packed into it: the
# same bytes, from the start, for as long as it is.
function Test-IsStartOf([string]$short, [string]$long) {
    if (-not (Test-Path -LiteralPath $short) -or -not (Test-Path -LiteralPath $long)) { return $false }
    $a = [System.IO.File]::ReadAllBytes($short)
    $b = [System.IO.File]::ReadAllBytes($long)
    if ($a.Length -eq 0 -or $a.Length -ge $b.Length) { return $false }
    $sha = [System.Security.Cryptography.SHA256]::Create()
    try {
        $whole = [System.BitConverter]::ToString($sha.ComputeHash($a))
        $start = [System.BitConverter]::ToString($sha.ComputeHash($b, 0, $a.Length))
        return ($whole -eq $start)
    } finally {
        $sha.Dispose()
    }
}

function Read-Shortcut([string]$path) {
    $shell = New-Object -ComObject WScript.Shell
    return $shell.CreateShortcut($path)
}

# Everything an install should have left, compared with what it was packed from.
function Test-Installed([string]$expectVersion, [string]$fromPayload, [string]$fromSetup) {
    $expected = @($carried + @("install.json", "Uninstall.exe") | Sort-Object)
    $present = @(Get-Names $installDir)
    Check (($present -join "|") -eq ($expected -join "|")) ("the folder holds exactly {0} (found: {1})" -f ($expected -join ", "), ($present -join ", "))
    foreach ($name in $carried) {
        $there = Join-Path $installDir $name
        $same = (Test-Path -LiteralPath $there) -and ((Sha256 $there) -eq (Sha256 (Join-Path $fromPayload $name)))
        Check $same ("{0} is byte for byte the file that was packed" -f $name)
    }
    Check (Test-IsStartOf $uninstaller $fromSetup) "Uninstall.exe is the setup program that installed it, without what was packed into it"

    # What CrimsonInstall wrote down about the install, which its uninstaller reads.
    $written = $null
    if (Test-Path -LiteralPath $record) { $written = Read-Json (Get-Content -Raw -LiteralPath $record) }
    if ($null -eq $written) {
        Check $false "install.json is there and can be read"
    } else {
        Check ($written.program_name -ceq "Sift" -and $written.version -ceq $expectVersion) ("install.json says Sift {0} (found '{1}' {2})" -f $expectVersion, $written.program_name, $written.version)
        Check ($written.scope -ceq "user") ("install.json says it is for this user (found '{0}')" -f $written.scope)
        Check ($written.install_dir -eq $installDir) ("install.json names the folder (found '{0}')" -f $written.install_dir)
        Check ((@($written.files | Sort-Object) -join "|") -eq (@($carried | Sort-Object) -join "|")) ("install.json lists the files that were packed (found: {0})" -f (@($written.files) -join ", "))
        Check ($written.start_menu_shortcut -eq $true -and $written.desktop_shortcut -eq $false -and $written.autostart -eq $false) "install.json records a Start menu shortcut, no desktop shortcut, and nothing started at login"
    }

    # The registry, as Settings reads it.
    if (-not (Test-Path -LiteralPath $key)) {
        Check $false "Sift is in the list of installed apps"
    } else {
        $item = Get-Item -LiteralPath $key
        $want = [ordered]@{
            DisplayName     = "Sift"
            DisplayVersion  = $expectVersion
            Publisher       = "Sean Shaffer"
            DisplayIcon     = $installed
            InstallLocation = $installDir
            UninstallString = ('"{0}" --uninstall' -f $uninstaller)
        }
        foreach ($name in $want.Keys) {
            $value = $item.GetValue($name)
            $kind = if ($null -ne $value) { $item.GetValueKind($name).ToString() } else { "missing" }
            Check (($kind -eq "String") -and ($value -eq $want[$name])) ("registry {0} is the text '{1}' (found {2}: '{3}')" -f $name, $want[$name], $kind, $value)
        }
        foreach ($name in @("NoModify", "NoRepair")) {
            $value = $item.GetValue($name)
            $kind = if ($null -ne $value) { $item.GetValueKind($name).ToString() } else { "missing" }
            Check (($kind -eq "DWord") -and ($value -eq 1)) ("registry {0} is the number 1 (found {1}: {2})" -f $name, $kind, $value)
        }
        Note ("the registry entry's values: {0}" -f (@($item.GetValueNames() | Sort-Object) -join ", "))
    }

    # The shortcuts, read back by the shell that wrote them.
    $menu = @(Get-Names $menuFolder)
    Check (($menu -join "|") -eq "Sift.lnk|Uninstall Sift.lnk") ("the Start menu has a folder Sift holding Sift and Uninstall Sift (found: {0})" -f ($menu -join ", "))
    if (Test-Path -LiteralPath $shortcut) {
        $link = Read-Shortcut $shortcut
        Check ($link.TargetPath -eq $installed) ("the shortcut starts {0} (found '{1}')" -f $installed, $link.TargetPath)
        Check ($link.WorkingDirectory -eq $installDir) ("the shortcut starts in {0} (found '{1}')" -f $installDir, $link.WorkingDirectory)
        Check ($link.Description -ceq $tagline) ("the shortcut is described as '{0}' (found '{1}')" -f $tagline, $link.Description)
        Check ($link.Arguments -eq "") ("the shortcut passes no arguments (found '{0}')" -f $link.Arguments)
    }
    if (Test-Path -LiteralPath $removeShortcut) {
        $link = Read-Shortcut $removeShortcut
        Check ($link.TargetPath -eq $uninstaller) ("Uninstall Sift starts {0} (found '{1}')" -f $uninstaller, $link.TargetPath)
        Note ("Uninstall Sift passes '{0}'; with nothing passed, Uninstall.exe asks before it removes" -f $link.Arguments)
    }
    Check (-not (Test-Path -LiteralPath $desktopShortcut)) "no shortcut was put on the desktop: native/installer.toml leaves that box unticked"

    # CrimsonInstall's own check of an install against what it wrote down.
    $r = Invoke-Program $fromSetup @("--verify", "--json")
    $verdict = Read-Json $r.Out
    Check (($r.Code -eq 0) -and ($null -ne $verdict) -and ($verdict.ok -eq $true) -and ($verdict.failed -eq 0)) "--verify finds every file, the registry entry and the shortcuts as it left them"
}

function Test-Absent([string]$when) {
    Check (-not (Test-Path -LiteralPath $installDir)) ("{0}: the folder {1} is not there" -f $when, $installDir)
    Check (-not (Test-Path -LiteralPath $menuFolder)) ("{0}: the Start menu folder is not there" -f $when)
    Check (-not (Test-Path -LiteralPath $desktopShortcut)) ("{0}: there is no shortcut on the desktop" -f $when)
    Check (-not (Test-Path -LiteralPath $key)) ("{0}: Sift is not in the list of installed apps" -f $when)
}

# A picture of the state, to compare before and after something that must not
# change it: every file with its contents, the registry values, and which
# shortcuts there are.
function Get-State {
    $lines = New-Object System.Collections.Generic.List[string]
    if (Test-Path -LiteralPath $installDir) {
        foreach ($f in @(Get-ChildItem -LiteralPath $installDir -Force | Sort-Object Name)) {
            $lines.Add(("file {0} {1}" -f $f.Name, (Sha256 $f.FullName)))
        }
    }
    foreach ($name in (Get-Names $menuFolder)) { $lines.Add(("menu {0}" -f $name)) }
    if (Test-Path -LiteralPath $key) {
        $item = Get-Item -LiteralPath $key
        foreach ($name in @($item.GetValueNames() | Sort-Object)) { $lines.Add(("value {0}={1}" -f $name, $item.GetValue($name))) }
    }
    return ($lines -join "`n")
}

# After a removal the folder may still hold the uninstaller, which could not
# delete itself while it ran. Say whether Windows was asked to delete it at the
# next restart, and clear it away: this machine will not restart.
function Clear-Uninstaller([string]$when) {
    $left = @(Get-Names $installDir)
    if ($left.Count -eq 0) {
        if (Test-Path -LiteralPath $installDir) { Remove-Item -LiteralPath $installDir -Force -ErrorAction SilentlyContinue }
        Note ("{0}: the folder is empty or gone" -f $when)
        return
    }
    Check (($left -join "|") -eq "Uninstall.exe") ("{0}: the folder holds nothing but the uninstaller, which cannot delete itself while it runs (found: {1})" -f $when, ($left -join ", "))
    $pending = @()
    try {
        $value = (Get-Item -LiteralPath "HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager").GetValue("PendingFileRenameOperations")
        if ($null -ne $value) { $pending = @($value | Where-Object { $_ -like ("*" + $uninstaller) }) }
    } catch { }
    if ($pending.Count -gt 0) {
        Note "Windows has been asked to delete Uninstall.exe at the next restart"
    } else {
        Note "Windows has NOT been asked to delete Uninstall.exe at the next restart: it stays until somebody deletes it"
    }
    for ($attempt = 1; $attempt -le 20 -and (Test-Path -LiteralPath $installDir); $attempt++) {
        try { Remove-Item -Recurse -Force -LiteralPath $installDir } catch { Start-Sleep -Milliseconds 250 }
    }
}

# After Uninstall.exe has run: is Sift out of the list of installed apps and out
# of the Start menu? If not, that is the fault named
# uninstaller-forgets-its-name, and the setup program itself, which does know
# what it is, is asked to finish.
function Complete-Removal([string]$when) {
    $entry = Test-Path -LiteralPath $key
    $menu = Test-Path -LiteralPath $menuFolder
    if (-not $entry -and -not $menu) {
        Check $true ("{0}: Sift is out of the list of installed apps and out of the Start menu" -f $when)
        return
    }
    Defect "uninstaller-forgets-its-name" ("{0}: Uninstall.exe left Sift {1}, and its Start menu folder {2}" -f $when, $(if ($entry) { "in the list of installed apps" } else { "out of the list of installed apps" }), $(if ($menu) { "in place" } else { "gone" }))
    $r = Invoke-Program $setup @("--uninstall", "--silent", "--json")
    Check (($r.Code -eq 0) -and -not (Test-Path -LiteralPath $key) -and -not (Test-Path -LiteralPath $menuFolder)) ("{0}: the setup program, asked to remove Sift, removes what the uninstaller left" -f $when)
}

# Split the command Windows was given into the program and its options.
function Split-Command([string]$command) {
    if ($command -match '^"([^"]+)"\s*(.*)$') {
        $rest = @($Matches[2] -split "\s+" | Where-Object { $_ -ne "" })
        return [pscustomobject]@{ File = $Matches[1]; Arguments = $rest }
    }
    return $null
}

# Whatever an earlier run, or an earlier step that failed, left behind.
function Reset-Machine {
    if (Test-Path -LiteralPath $installDir) {
        for ($attempt = 1; $attempt -le 20 -and (Test-Path -LiteralPath $installDir); $attempt++) {
            try { Remove-Item -Recurse -Force -LiteralPath $installDir } catch { Start-Sleep -Milliseconds 250 }
        }
    }
    foreach ($path in @($menuFolder, $oldShortcut, $desktopShortcut)) {
        if (Test-Path -LiteralPath $path) { Remove-Item -Recurse -Force -LiteralPath $path -ErrorAction SilentlyContinue }
    }
    if (Test-Path -LiteralPath $key) { Remove-Item -Recurse -Force -LiteralPath $key -ErrorAction SilentlyContinue }
}

Reset-Machine

# ============================================================================
Section "1. the file"
$r = Invoke-Program $setup @("--version")
Check (($r.Code -eq 0) -and ($r.Out.Trim() -ceq ("Sift {0}" -f $version))) ("--version prints 'Sift {0}' and exits 0" -f $version)
$r = Invoke-Program $setup @("--help")
Check (($r.Code -eq 0) -and ($r.Out -match "--install") -and ($r.Out -match "--uninstall")) "--help prints the options and exits 0"
$r = Invoke-Program $setup @("--no-such-option")
Check ($r.Code -ne 0) ("an option it does not know is refused (exit {0})" -f $r.Code)
Test-Absent "after asking the file about itself"

Section "2. a machine without Sift"
$r = Invoke-Program $setup @("--install", "--dry-run", "--json")
$plan = (Read-Json $r.Out).plan
Check (($r.Code -eq 0) -and ($null -ne $plan)) "--dry-run prints a plan and exits 0"
if ($null -ne $plan) {
    Check ($plan.install_dir -eq $installDir) ("it would install to {0} (plan: '{1}')" -f $installDir, $plan.install_dir)
    $planned = @($plan.files | ForEach-Object { $_.path } | Sort-Object)
    Check (($planned -join "|") -eq (@($carried | Sort-Object) -join "|")) ("it would write the files that were packed (plan: {0})" -f ($planned -join ", "))
    $links = @($plan.shortcuts | ForEach-Object { "{0} -> {1} ({2})" -f $_.name, $_.target, $_.location } | Sort-Object)
    Check (($links -join "|") -eq "Sift -> sift.exe (start_menu)|Uninstall Sift -> Uninstall.exe (start_menu)") ("it would make two Start menu shortcuts and none on the desktop (plan: {0})" -f ($links -join "; "))
    $roots = @($plan.registry | ForEach-Object { "{0}\{1}" -f $_.root, $_.key } | Sort-Object -Unique)
    Check (($roots -join "|") -eq "HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Sift") ("everything it would write to the registry is this user's entry for Sift (plan: {0})" -f ($roots -join "; "))
}
Test-Absent "after --dry-run"
$r = Invoke-Program $setup @("--verify", "--json")
Check ($r.Code -ne 0) ("--verify with nothing installed does not pass (exit {0})" -f $r.Code)
Test-Absent "after --verify"

Section "3. --install --silent"
$r = Invoke-Program $setup @("--install", "--silent", "--json")
$done = Read-Json $r.Out
Check (($r.Code -eq 0) -and ($null -ne $done) -and ($done.ok -eq $true)) "it exits 0 and says ok"
if ($null -ne $done) {
    Check ($done.install_dir -eq $installDir) ("it says where it installed (said '{0}')" -f $done.install_dir)
    Check ($done.files -eq $carried.Count) ("it says it wrote {0} files (said {1})" -f $carried.Count, $done.files)
}
Test-Installed $version $payload $setup
if (Test-Path -LiteralPath $installed) {
    $r = Invoke-Program $installed @("--version")
    Check (($r.Code -eq 0) -and ($r.Out -match "^sift \d+\.\d+\.\d+")) "the installed program starts and says its version"
}

Section "4. the same again"
$before = Get-State
$r = Invoke-Program $setup @("--install", "--silent", "--json")
Check ($r.Code -eq 0) "installing the version that is already there exits 0"
Check ((Get-State) -ceq $before) "and leaves every file, the registry entry and the shortcuts as they were"

Section "5. a newer version, an older one, a repair, and a running program"
# A second setup program, for a version far above this one, carrying a program
# that differs by a few bytes at its end and a licence that differs by a line.
# Packed here from the same CrimsonInstall: it is a fixture, not a product.
$next = "99.0.0"
$nextDir = Join-Path $Dir "upgrade-test"
$nextPayload = Join-Path $nextDir "payload"
$nextSetup = Join-Path $nextDir ("Sift-v{0}-x64-Setup.exe" -f $next)
$haveNext = $false
try {
    if (Test-Path -LiteralPath $nextDir) { Remove-Item -Recurse -Force -LiteralPath $nextDir }
    New-Item -ItemType Directory -Force -Path $nextPayload | Out-Null
    foreach ($name in $carried) { Copy-Item -LiteralPath (Join-Path $payload $name) -Destination (Join-Path $nextPayload $name) }
    $tail = [System.Text.Encoding]::ASCII.GetBytes("`nsift-upgrade-test`n")
    $stream = [System.IO.File]::Open((Join-Path $nextPayload "sift.exe"), [System.IO.FileMode]::Append)
    try { $stream.Write($tail, 0, $tail.Length) } finally { $stream.Dispose() }
    Add-Content -LiteralPath (Join-Path $nextPayload "LICENSE.txt") -Value "(upgrade test)"
    $r = Invoke-Program $packer @("pack", "--manifest", $manifest, "--payload", $nextPayload, "--stub", $packer, "--out", $nextSetup, "--version", $next, "--license", (Join-Path $repo "LICENSE"), "--json")
    if ($r.Code -ne 0 -or -not (Test-Path -LiteralPath $nextSetup)) { throw ("pack exited {0}: {1}" -f $r.Code, $r.Err.Trim()) }
    $haveNext = $true
    Note ("packed a setup program for {0} to update to" -f $next)
} catch {
    Check $false ("a setup program for {0} could be packed to test updating: {1}" -f $next, $_.Exception.Message)
}

if ($haveNext) {
    # While the program is held as a running copy holds it. The setup program
    # Sift had until 1.7.0 renamed the running program aside and carried on.
    # This one writes over the file, which Windows refuses. What is checked is
    # that it says so and that the program on the machine is still whole; what
    # else it left is written down.
    $before = Get-State
    $held = Hold-Image $installed
    try {
        $r = Invoke-Program $nextSetup @("--install", "--silent", "--json")
    } finally {
        Release-Image $held
    }
    if ($r.Code -eq 0) {
        Note "Windows let the held program be replaced; the update went through while it was held"
        Test-Installed $next $nextPayload $nextSetup
        $r = Invoke-Program $setup @("--install", "--silent", "--force", "--json")
        Check ($r.Code -eq 0) ("going back to {0} with --force exits 0" -f $version)
    } else {
        Note ("an update while Sift is running fails (exit {0})" -f $r.Code)
        Check (($r.Out + $r.Err).Trim() -ne "") "it says why"
        Check ((Sha256 $installed) -eq (Sha256 (Join-Path $payload "sift.exe"))) ("the program is still the whole program of {0}" -f $version)
        Check ((Get-Item -LiteralPath $key).GetValue("DisplayVersion") -ceq $version) ("Settings still says {0}" -f $version)
        $after = Get-State
        if ($after -ceq $before) {
            Note "and nothing else was changed either"
        } else {
            $was = @($before -split "`n")
            foreach ($line in @($after -split "`n")) {
                if ($was -cnotcontains $line) { Note ("changed by the failed update: {0}" -f $line) }
            }
            # Put the files of this version back, so that what follows starts
            # from an install that is all one version.
            $r = Invoke-Program $setup @("--install", "--repair", "--silent", "--json")
            Check ($r.Code -eq 0) "--repair puts the files of this version back"
        }
    }
    Test-Installed $version $payload $setup

    # With nothing holding it: the update.
    $r = Invoke-Program $nextSetup @("--install", "--silent", "--json")
    Check ($r.Code -eq 0) ("updating to {0} exits 0" -f $next)
    Test-Installed $next $nextPayload $nextSetup
    $r = Invoke-Program $installed @("--version")
    Check ($r.Code -eq 0) "the updated program starts"

    # And back: an older setup program run over a newer install is refused,
    # unless it is told to.
    $before = Get-State
    $r = Invoke-Program $setup @("--install", "--silent", "--json")
    Check ($r.Code -ne 0) ("going back to {0} is refused (exit {1})" -f $version, $r.Code)
    Check (($r.Out + $r.Err) -match "downgrade refused") "it says a downgrade is refused"
    Check ((Get-State) -ceq $before) "and nothing was changed"
    $r = Invoke-Program $setup @("--install", "--silent", "--force", "--json")
    Check ($r.Code -eq 0) "with --force it goes back"
    Test-Installed $version $payload $setup
}

# A damaged install, found and repaired.
if ((Test-Path -LiteralPath $installed) -and (Test-Path -LiteralPath $record)) {
    Set-Content -LiteralPath (Join-Path $installDir "LICENSE.txt") -Value "not the licence"
    Remove-Item -LiteralPath (Join-Path $installDir "THIRD-PARTY-NOTICES.txt") -Force
    $r = Invoke-Program $setup @("--verify", "--json")
    $verdict = Read-Json $r.Out
    Check (($r.Code -ne 0) -and ($null -ne $verdict) -and ($verdict.failed -eq 2)) "--verify finds the file that was changed and the file that was deleted"
    $r = Invoke-Program $setup @("--install", "--repair", "--silent", "--json")
    Check ($r.Code -eq 0) "--repair exits 0"
    Test-Installed $version $payload $setup
}

# Removal while the program is held. The old setup program tried the program
# first and stopped there. This one removes what it can and does not say that
# anything was left.
if (Test-Path -LiteralPath $installed) {
    $held = Hold-Image $installed
    try {
        $r = Invoke-Program $uninstaller @("--uninstall", "--silent", "--json")
    } finally {
        Release-Image $held
    }
    $left = @(Get-Names $installDir)
    Note ("removal while Sift is running exits {0} and leaves in the folder: {1}" -f $r.Code, $(if ($left.Count) { $left -join ", " } else { "nothing" }))
    Note ("after it, Sift {0} in the list of installed apps, and the Start menu folder {1}" -f $(if (Test-Path -LiteralPath $key) { "is still" } else { "is no longer" }), $(if (Test-Path -LiteralPath $menuFolder) { "is still there" } else { "is gone" }))
    if ($left -contains "sift.exe") {
        Check ((Sha256 $installed) -eq (Sha256 (Join-Path $payload "sift.exe"))) "the program that was running is still whole"
    }
    Reset-Machine
    $r = Invoke-Program $setup @("--install", "--silent", "--json")
    Check ($r.Code -eq 0) "installing again afterwards exits 0"
    Test-Installed $version $payload $setup
}

Section "6. removal, by the command Windows was given"
$command = $null
if (Test-Path -LiteralPath $key) { $command = Split-Command ((Get-Item -LiteralPath $key).GetValue("UninstallString")) }
if ($null -eq $command) {
    Check $false "the registry holds a command to remove Sift"
} else {
    Check ($command.File -eq $uninstaller) ("the command starts {0} (found '{1}')" -f $uninstaller, $command.File)
    # What it says it will do, before it does it.
    $r = Invoke-Program $command.File @($command.Arguments + @("--dry-run", "--json"))
    $promise = (Read-Json $r.Out).uninstall
    if ($null -ne $promise) {
        Note ("asked first, Uninstall.exe says it would remove '{0}', the entry {1}, and the shortcuts {2}" -f $promise.program_name, $promise.registry_key, (@($promise.shortcuts) -join ", "))
    }
    $r = Invoke-Program $command.File @($command.Arguments + @("--json"))
    $gone = Read-Json $r.Out
    Check (($r.Code -eq 0) -and ($null -ne $gone) -and ($gone.ok -eq $true)) "it exits 0 and says ok"
    Check (-not (Test-Path -LiteralPath $installed)) "the program is gone"
    Complete-Removal "after removal"
    Clear-Uninstaller "after removal"
    Test-Absent "after removal, and after clearing the uninstaller away"
}
$r = Invoke-Program $setup @("--uninstall", "--silent", "--json")
Note ("--uninstall with nothing installed exits {0}" -f $r.Code)
Test-Absent "after removing nothing"

# ============================================================================
Section "7. over a Sift that the old setup program installed"
# 1.1.0 to 1.7.0 were installed by a setup program built in this repository.
# It used the same folder and the same registry entry, and knew nothing of
# install.json. This is what a person who has one of those gets.
New-Item -ItemType Directory -Force -Path $Extra | Out-Null
$old = $null
try { $old = Get-Pinned $pins.previous_setup $Dir } catch { Note ("the old setup program could not be fetched: {0}" -f $_.Exception.Message) }
if ($null -eq $old) {
    Check $false ("the setup program of {0} could be downloaded to install over" -f $pins.previous_setup.version)
} else {
    $r = Invoke-Program $old @("--quiet")
    Check (($r.Code -eq 0) -and (Test-Path -LiteralPath $installed) -and (Test-Path -LiteralPath $oldShortcut)) ("the setup program of {0} installs Sift its way: one shortcut, at the top of the Start menu" -f $pins.previous_setup.version)
    Note ("the old install's folder: {0}" -f ((Get-Names $installDir) -join ", "))
    $oldProgram = if (Test-Path -LiteralPath $installed) { Sha256 $installed } else { "" }

    # Without being told to, it does not touch a folder it did not fill. In
    # the window this is a question; here it is a refusal.
    $before = Get-State
    $r = Invoke-Program $setup @("--install", "--silent", "--json")
    Check ($r.Code -ne 0) ("without --force it refuses the folder (exit {0})" -f $r.Code)
    Check ((Get-State) -ceq $before) "and changes nothing"

    $r = Invoke-Program $setup @("--install", "--silent", "--force", "--json")
    Check ($r.Code -eq 0) "with --force it installs over the old one"
    Test-Installed $version $payload $setup
    Check ((Test-Path -LiteralPath $installed) -and ((Sha256 $installed) -ne $oldProgram)) "the program is the new one"
    if (Test-Path -LiteralPath $oldShortcut) {
        $link = Read-Shortcut $oldShortcut
        Note ("the old shortcut is still at the top of the Start menu, and starts '{0}'" -f $link.TargetPath)
    } else {
        Note "the old shortcut at the top of the Start menu is gone"
    }
    if (Test-Path -LiteralPath $key) {
        $item = Get-Item -LiteralPath $key
        foreach ($name in @("QuietUninstallString", "URLInfoAbout", "EstimatedSize")) {
            $value = $item.GetValue($name)
            if ($null -ne $value) { Note ("left in the registry by the old setup program: {0} = {1}" -f $name, $value) }
        }
        $quiet = $item.GetValue("QuietUninstallString")
        if ($null -ne $quiet) {
            $command = Split-Command $quiet
            if ($null -ne $command) {
                $r = Invoke-Program $command.File $command.Arguments
                Note ("that quiet removal command, which names an option of the old setup program, now exits {0}; Sift is {1}" -f $r.Code, $(if (Test-Path -LiteralPath $installed) { "still installed" } else { "removed" }))
            }
        }
    }
    if (Test-Path -LiteralPath $uninstaller) {
        $r = Invoke-Program $uninstaller @("--uninstall", "--silent", "--json")
        Check ($r.Code -eq 0) "removing it afterwards exits 0"
        Check (-not (Test-Path -LiteralPath $installed)) "the program is gone"
        Complete-Removal "after removing it"
    }
    if (Test-Path -LiteralPath $oldShortcut) {
        Note "the old shortcut outlives the removal, and now starts nothing"
        Remove-Item -LiteralPath $oldShortcut -Force
    }
    Clear-Uninstaller "after removing it"
    Test-Absent "after all of that"
}

# ============================================================================
Section "8. the window"
# Opened as a person would open it, and closed again without installing. What
# it shows is CrimsonInstall's to get right; what is looked for is that it is
# Sift's setup program that opens, by name, and a picture of it comes back.
$script:automation = $false
try {
    Add-Type -AssemblyName UIAutomationClient
    Add-Type -AssemblyName UIAutomationTypes
    $script:automation = $true
} catch {
    Note ("UI Automation could not be loaded: {0}" -f $_.Exception.Message)
}
$script:drawing = $false
foreach ($assembly in @("System.Drawing.Common", "System.Drawing")) {
    if ($script:drawing) { break }
    try {
        Add-Type -AssemblyName $assembly
        $script:drawing = $true
    } catch { }
}

function Save-Picture([string]$name, $rect) {
    if (-not $script:drawing) { return }
    try {
        if ($null -eq $rect) {
            $x = 0; $y = 0
            $w = [Sift.Native]::GetSystemMetrics(0); $h = [Sift.Native]::GetSystemMetrics(1)
        } else {
            $x = [int]$rect.X - 12; $y = [int]$rect.Y - 12
            $w = [int]$rect.Width + 24; $h = [int]$rect.Height + 24
        }
        if ($w -le 0 -or $h -le 0) { return }
        $bitmap = New-Object System.Drawing.Bitmap($w, $h)
        $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
        try {
            $graphics.CopyFromScreen($x, $y, 0, 0, $bitmap.Size)
            $path = Join-Path $Extra $name
            $bitmap.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
            Note ("picture saved: {0} ({1} x {2})" -f $name, $w, $h)
        } finally {
            $graphics.Dispose()
            $bitmap.Dispose()
        }
    } catch {
        Note ("no picture of {0}: {1}" -f $name, $_.Exception.Message)
    }
}

if ($script:automation) {
    $psi = [System.Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $setup
    $psi.UseShellExecute = $false
    Write-Host ("  > {0}  (as a person would start it)" -f (Split-Path -Leaf $setup))
    $process = [System.Diagnostics.Process]::Start($psi)
    try {
        $byProcess = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ProcessIdProperty, $process.Id)
        $window = $null
        $deadline = (Get-Date).AddSeconds(45)
        while ($null -eq $window -and (Get-Date) -lt $deadline -and -not $process.HasExited) {
            try {
                $found = [System.Windows.Automation.AutomationElement]::RootElement.FindAll([System.Windows.Automation.TreeScope]::Children, $byProcess)
                foreach ($candidate in $found) { if ($candidate.Current.Name -ne "") { $window = $candidate } }
            } catch { }
            if ($null -eq $window) { Start-Sleep -Milliseconds 250 }
        }
        if ($null -eq $window) {
            Check $false "the setup program opens a window"
            Save-Picture "setup-window-missing.png" $null
        } else {
            Check ($window.Current.Name -ceq "Sift Setup") ("its window is titled 'Sift Setup' (found '{0}')" -f $window.Current.Name)
            # A moment for it to finish drawing before it is photographed.
            Start-Sleep -Milliseconds 1500
            $said = New-Object System.Collections.Generic.List[string]
            try {
                $all = $window.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition)
                foreach ($element in $all) {
                    try {
                        $current = $element.Current
                        if ([string]$current.Name -ne "") {
                            $kind = ($current.ControlType.ProgrammaticName -replace '^ControlType\.', '')
                            Write-Host ("      {0,-10} {1}" -f $kind, (([string]$current.Name) -replace "\r?\n", " / "))
                            $said.Add([string]$current.Name)
                        }
                    } catch { }
                }
            } catch {
                Note ("the window's parts could not be listed: {0}" -f $_.Exception.Message)
            }
            $text = ($said -join "`n")
            Note ("what a screen reader is told names Sift: {0}; and the version {1}: {2}" -f $text.Contains("Sift"), $version, $text.Contains($version))
            Save-Picture "setup-window.png" $window.Current.BoundingRectangle
        }
    } finally {
        if (-not $process.HasExited) {
            try { $process.Kill($true) } catch { }
            [void]$process.WaitForExit(10000)
        }
    }
    Test-Absent "after opening the window and closing it"
}

# ============================================================================
Section "the machine afterwards"
Reset-Machine
Test-Absent "at the end"
Check (-not (Test-Path -LiteralPath $oldShortcut)) "at the end: no shortcut is left at the top of the Start menu"

$script:section = "the faults that were expected"
foreach ($id in $knownDefects) {
    if (-not $script:seenDefects.Contains($id)) {
        Check $false ("native/crimsoninstall.json lists the fault '{0}' and it did not happen here: this CrimsonInstall does not have it. Take it off the list, so that a release can be made." -f $id)
    }
}

Write-Host ""
if ($script:failures.Count -gt 0) {
    Write-Host ("FAILED: {0} of the checks above" -f $script:failures.Count)
    foreach ($f in $script:failures) { Write-Host ("  {0}" -f $f) }
    exit 1
}
if ($script:seenDefects.Count -gt 0) {
    Write-Host ("OK, except for what was expected: Sift {0} was installed, updated, repaired and removed, and the machine is as it was. The setup program has {1} known fault(s): {2}. No release is published while native/crimsoninstall.json lists one that blocks it." -f $version, $script:seenDefects.Count, ($script:seenDefects -join ", "))
} else {
    Write-Host ("OK: Sift {0} was installed, updated, repaired and removed by its setup program, and the machine is as it was." -f $version)
}
