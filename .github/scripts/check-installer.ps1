# Install Sift on this machine with the setup program that was just built, look
# at what arrived, and remove it again.
#
# The setup program's decisions are tested where they are made, against a
# machine made of maps (native/nodeps/install). Those tests cannot say whether
# Windows agrees: whether the shell's shortcut object writes the file it was
# asked for, whether the registry values are of the kind Settings reads, whether
# a file can be renamed over a running program, whether the dialog really has
# the buttons the code believes it has. Only running it says that, and nobody
# has a Windows desktop to run it on but CI. So this is where it is run.
#
# What is done, in order, to the user account running this script:
#
#   1. The file itself: its version details, --version, --help, a bad option.
#   2. --dry-run on a machine without Sift, and --uninstall on the same.
#   3. --quiet install, then everything that should now exist is compared with
#      what was meant to be carried: files byte for byte, the registry values,
#      the shortcut as the shell reads it back, and the program is started.
#   4. The same again: nothing is rewritten.
#   5. An update to a newer version (built here for the purpose), back down to
#      this one, and both again while the program is held as a running copy
#      holds it.
#   6. Removal through the command Windows was given for it, and the machine is
#      compared with how it started.
#   7. The same things by hand, as a person would do them: the dialogs are
#      read, photographed and answered through Windows' accessibility interface.
#
# It refuses to run anywhere but in GitHub Actions unless told -OnThisMachine,
# because step 6 removes Sift from the account it runs under, whoever's that is.

param(
    [string]$Dir = "",
    [string]$Extra = "",
    [switch]$OnThisMachine
)

$ErrorActionPreference = "Stop"
$repo = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
if (-not $Dir) { $Dir = Join-Path $repo "native\target\installer" }
if (-not $Extra) { $Extra = Join-Path $repo "ci-extra" }
# Absolute: some of these are handed to cargo and to .NET, neither of which
# shares PowerShell's idea of the current folder.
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
function Invoke-Program([string]$file, [string[]]$arguments, [int]$seconds = 120) {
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
    foreach ($line in @(($result.Out -split "\r?\n") | Where-Object { $_ -ne "" })) { Write-Host ("      out: {0}" -f $line) }
    foreach ($line in @(($result.Err -split "\r?\n") | Where-Object { $_ -ne "" })) { Write-Host ("      err: {0}" -f $line) }
    return $result
}

# ---- what was built ------------------------------------------------------------
$setups = @(Get-ChildItem -LiteralPath $Dir -Filter "Sift-Setup-*-x64.exe" -ErrorAction SilentlyContinue)
if ($setups.Count -ne 1) {
    Write-Host ("FAIL: expected one Sift-Setup-*-x64.exe in {0}, found {1}. Run build-installer.ps1 first." -f $Dir, $setups.Count)
    exit 1
}
$setup = $setups[0].FullName
if ($setups[0].Name -notmatch '^Sift-Setup-(\d+\.\d+\.\d+)-x64\.exe$') {
    Write-Host ("FAIL: {0} is not named Sift-Setup-<version>-x64.exe" -f $setups[0].Name)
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

# ---- where things go, asked of Windows rather than of the setup program ---------
$installDir = Join-Path ([Environment]::GetFolderPath("LocalApplicationData")) "Programs\Sift"
$shortcut = Join-Path ([Environment]::GetFolderPath("Programs")) "Sift.lnk"
$key = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Sift"
$installed = Join-Path $installDir "sift.exe"
$uninstaller = Join-Path $installDir "uninstall.exe"

Write-Host ("=== installing and removing Sift {0} on this machine ===" -f $version)
Write-Host ("setup:    {0}" -f $setup)
Write-Host ("folder:   {0}" -f $installDir)
Write-Host ("shortcut: {0}" -f $shortcut)
Write-Host ("registry: {0}" -f $key)
Write-Host ("windows:  {0}" -f [Environment]::OSVersion.VersionString)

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

# Everything an install should have left, compared with what it was built from.
function Test-Installed([string]$expectVersion, [string]$fromPayload, [string]$fromSetup) {
    $expected = $carried + @("uninstall.exe")
    $present = @()
    if (Test-Path -LiteralPath $installDir) { $present = @(Get-ChildItem -LiteralPath $installDir -Force | ForEach-Object { $_.Name } | Sort-Object) }
    Check (($present -join "|") -eq (($expected | Sort-Object) -join "|")) ("the folder holds exactly {0} (found: {1})" -f (($expected | Sort-Object) -join ", "), ($present -join ", "))
    foreach ($name in $carried) {
        $there = Join-Path $installDir $name
        $same = (Test-Path -LiteralPath $there) -and ((Sha256 $there) -eq (Sha256 (Join-Path $fromPayload $name)))
        Check $same ("{0} is byte for byte the file that was carried" -f $name)
    }
    $same = (Test-Path -LiteralPath $uninstaller) -and ((Sha256 $uninstaller) -eq (Sha256 $fromSetup))
    Check $same "uninstall.exe is byte for byte the setup program that installed it"

    # The registry, as Settings reads it.
    if (-not (Test-Path -LiteralPath $key)) {
        Check $false "Sift is in the list of installed apps"
    } else {
        $item = Get-Item -LiteralPath $key
        $want = [ordered]@{
            DisplayName          = "Sift"
            DisplayVersion       = $expectVersion
            Publisher            = "Sean Shaffer"
            DisplayIcon          = $installed
            InstallLocation      = $installDir
            UninstallString      = ('"{0}" --uninstall' -f $uninstaller)
            QuietUninstallString = ('"{0}" --uninstall --quiet' -f $uninstaller)
            URLInfoAbout         = "https://github.com/SeanShaffer88/Sift-File-Manager"
        }
        foreach ($name in $want.Keys) {
            $value = $item.GetValue($name)
            $kind = if ($null -ne $value) { $item.GetValueKind($name).ToString() } else { "missing" }
            Check (($kind -eq "String") -and ($value -ceq $want[$name])) ("registry {0} is the text '{1}' (found {2}: '{3}')" -f $name, $want[$name], $kind, $value)
        }
        foreach ($name in @("NoModify", "NoRepair")) {
            $value = $item.GetValue($name)
            $kind = if ($null -ne $value) { $item.GetValueKind($name).ToString() } else { "missing" }
            Check (($kind -eq "DWord") -and ($value -eq 1)) ("registry {0} is the number 1 (found {1}: {2})" -f $name, $kind, $value)
        }
        $size = $item.GetValue("EstimatedSize")
        $kind = if ($null -ne $size) { $item.GetValueKind("EstimatedSize").ToString() } else { "missing" }
        $onDisk = 0
        foreach ($f in @(Get-ChildItem -LiteralPath $installDir -Force)) { $onDisk += $f.Length }
        $kilobytes = [int][Math]::Ceiling($onDisk / 1024)
        Check (($kind -eq "DWord") -and ([Math]::Abs($size - $kilobytes) -le 1)) ("registry EstimatedSize is the folder's size in kilobytes, {0} (found {1}: {2})" -f $kilobytes, $kind, $size)
        $names = @($item.GetValueNames() | Sort-Object)
        Check ($names.Count -eq 11) ("the registry entry has its 11 values and no others (found {0}: {1})" -f $names.Count, ($names -join ", "))
        Check ($item.SubKeyCount -eq 0) "the registry entry has no subkeys, so removing it by name removes all of it"
    }

    # The shortcut, read back by the shell that wrote it.
    if (-not (Test-Path -LiteralPath $shortcut)) {
        Check $false "the Start menu shortcut exists"
    } else {
        $shell = New-Object -ComObject WScript.Shell
        $link = $shell.CreateShortcut($shortcut)
        Check ($link.TargetPath -eq $installed) ("the shortcut starts {0} (found '{1}')" -f $installed, $link.TargetPath)
        Check ($link.WorkingDirectory -eq $installDir) ("the shortcut starts in {0} (found '{1}')" -f $installDir, $link.WorkingDirectory)
        Check ($link.Description -ceq "Sift, a file manager") ("the shortcut is described as 'Sift, a file manager' (found '{0}')" -f $link.Description)
        Check ($link.Arguments -eq "") ("the shortcut passes no arguments (found '{0}')" -f $link.Arguments)
    }
    $stray = @(Get-ChildItem -LiteralPath $installDir -Force -Filter "*.new" -ErrorAction SilentlyContinue)
    Check ($stray.Count -eq 0) "no half-written file is left beside the real ones"
}

function Test-Absent([string]$when) {
    Check (-not (Test-Path -LiteralPath $installDir)) ("{0}: the folder {1} is not there" -f $when, $installDir)
    Check (-not (Test-Path -LiteralPath $shortcut)) ("{0}: the Start menu shortcut is not there" -f $when)
    Check (-not (Test-Path -LiteralPath $key)) ("{0}: Sift is not in the list of installed apps" -f $when)
}

# A picture of the state, to compare before and after something that must not
# change it: every file with its contents and the time it was last written, the
# registry values, and the shortcut. With -ShortcutByName the shortcut only has
# to be there: an install writes it afresh each time, and the shell records
# details of the target in it that are not this setup's to keep the same.
function Get-State([switch]$ShortcutByName) {
    $lines = New-Object System.Collections.Generic.List[string]
    if (Test-Path -LiteralPath $installDir) {
        foreach ($f in @(Get-ChildItem -LiteralPath $installDir -Force | Sort-Object Name)) {
            $lines.Add(("file {0} {1} {2}" -f $f.Name, (Sha256 $f.FullName), $f.LastWriteTimeUtc.Ticks))
        }
    }
    if (Test-Path -LiteralPath $shortcut) {
        if ($ShortcutByName) {
            $lines.Add("shortcut present")
        } else {
            $lines.Add(("shortcut {0} {1}" -f (Sha256 $shortcut), (Get-Item -LiteralPath $shortcut).LastWriteTimeUtc.Ticks))
        }
    }
    if (Test-Path -LiteralPath $key) {
        $item = Get-Item -LiteralPath $key
        foreach ($name in @($item.GetValueNames() | Sort-Object)) { $lines.Add(("value {0}={1}" -f $name, $item.GetValue($name))) }
    }
    return ($lines -join "`n")
}

# The moved uninstaller: a running program cannot delete itself, so it moves to
# the temporary folder and stays there. Counted, and cleared away.
function Clear-MovedUninstallers {
    $found = @(Get-ChildItem -LiteralPath ([System.IO.Path]::GetTempPath()) -Filter "sift-uninstall-*.tmp" -ErrorAction SilentlyContinue)
    foreach ($f in $found) {
        try { Remove-Item -LiteralPath $f.FullName -Force } catch { Note ("could not clear {0}: {1}" -f $f.FullName, $_.Exception.Message) }
    }
    return $found.Count
}

# Split the command Windows was given into the program and its options.
function Split-Command([string]$command) {
    if ($command -match '^"([^"]+)"\s*(.*)$') {
        $rest = @($Matches[2] -split "\s+" | Where-Object { $_ -ne "" })
        return [pscustomobject]@{ File = $Matches[1]; Arguments = $rest }
    }
    return $null
}

# ============================================================================
Section "1. the file"
$info = [System.Diagnostics.FileVersionInfo]::GetVersionInfo($setup)
Check ($info.FileDescription -ceq "Sift Setup") ("its description is 'Sift Setup' (found '{0}')" -f $info.FileDescription)
Check ($info.ProductName -ceq "Sift File Manager") ("its product is 'Sift File Manager' (found '{0}')" -f $info.ProductName)
Check ($info.CompanyName -ceq "Sean Shaffer") ("its company is 'Sean Shaffer' (found '{0}')" -f $info.CompanyName)
Check (("{0}.{1}.{2}" -f $info.ProductMajorPart, $info.ProductMinorPart, $info.ProductBuildPart) -eq $version) ("its product version is {0} (found '{1}')" -f $version, $info.ProductVersion)
Check (("{0}.{1}.{2}" -f $info.FileMajorPart, $info.FileMinorPart, $info.FileBuildPart) -eq $version) ("its file version is {0} (found '{1}')" -f $version, $info.FileVersion)

$r = Invoke-Program $setup @("--version")
Check (($r.Code -eq 0) -and ($r.Out.Trim() -ceq ("Sift Setup {0}" -f $version))) ("--version prints 'Sift Setup {0}' and exits 0" -f $version)
$r = Invoke-Program $setup @("--help")
Check (($r.Code -eq 0) -and ($r.Out -match "(?m)^usage: Sift-Setup ")) "--help prints the usage and exits 0"
$r = Invoke-Program $setup @("--no-such-option")
Check (($r.Code -eq 2) -and ($r.Err -match "usage: Sift-Setup ")) "an option it does not know is refused with exit 2 and the usage"
$r = Invoke-Program $setup @("--quiet", "C:\somewhere")
Check ($r.Code -eq 2) "it takes no folder to install to: a path is refused with exit 2"

Section "2. a machine without Sift"
$failuresBefore = $script:failures.Count
Test-Absent "before anything"
if ($script:failures.Count -gt $failuresBefore) {
    Write-Host ""
    Write-Host "This machine already has Sift, or part of it. Nothing more is tried: the rest of this script would remove it."
    exit 1
}
$r = Invoke-Program $setup @("--dry-run")
Check ($r.Code -eq 0) "--dry-run exits 0"
Check ($r.Out -match ("(?m)^Sift {0} setup: what it would do\. Nothing has been done\.\r?$" -f [regex]::Escape($version))) "it says what it is and that nothing was done"
Check ($r.Out.Contains(("  folder:     {0}" -f $installDir))) "the folder it names is the one Windows gives for this user's programs"
Check ($r.Out.Contains(("  shortcut:   {0}" -f $shortcut))) "the shortcut it names is in the Start menu Windows gives for this user"
foreach ($name in $carried) {
    $bytes = (Get-Item -LiteralPath (Join-Path $payload $name)).Length
    Check ($r.Out.Contains(("  file:       {0} ({1} bytes)" -f $name, $bytes))) ("it carries {0}, all {1} bytes of it" -f $name, $bytes)
}
Check ($r.Out -match "(?m)^  installed:  no\r?$") "it finds no Sift installed"
Check ($r.Out -match "(?m)^  dialogs:    task dialog\r?$") "it would ask in a task dialog: its manifest reached Windows"
Test-Absent "after --dry-run"
$r = Invoke-Program $setup @("--uninstall", "--quiet")
Check (($r.Code -eq 0) -and ($r.Out -match "Sift is not installed\.")) "--uninstall with nothing installed says so and exits 0"
Test-Absent "after removing nothing"

Section "3. --quiet install"
$r = Invoke-Program $setup @("--quiet")
Check ($r.Code -eq 0) "it exits 0"
Check ($r.Out -match ("Sift {0} is installed\." -f [regex]::Escape($version))) "it says the version it installed"
Check ($r.Err.Trim() -eq "") "it reports no problem"
Test-Installed $version $payload $setup
$r = Invoke-Program $installed @("--version")
Check (($r.Code -eq 0) -and ($r.Out -match "^sift \d+\.\d+\.\d+")) "the installed program starts and says its version"
$r = Invoke-Program $setup @("--dry-run")
Check ($r.Out -match ("(?m)^  installed:  Sift {0}\r?$" -f [regex]::Escape($version))) "the setup program now finds this version installed"
# The installed copy goes by another name, and the name is what tells it which
# way to work.
$r = Invoke-Program $uninstaller @("--dry-run")
Check (($r.Code -eq 0) -and ($r.Out -match "(?m)^Sift setup: what it would remove\. Nothing has been done\.\r?$")) "run as uninstall.exe, the same file removes instead of installing"

Section "4. the same again"
$before = Get-State -ShortcutByName
$r = Invoke-Program $setup @("--quiet")
Check ($r.Code -eq 0) "installing the version that is already there exits 0"
Check ($r.Out -match "Every file was already in place\.") "it says nothing needed writing"
Check ((Get-State -ShortcutByName) -ceq $before) "no file was rewritten, and the registry says what it said"
Test-Installed $version $payload $setup

Section "5. a newer version, an older one, and a running program"
# A second setup program, for a version one higher, carrying a program that
# differs by a few bytes at its end. Built here: it is a fixture, not a product.
$parts = $version.Split(".")
$next = "{0}.{1}.{2}" -f $parts[0], $parts[1], ([int]$parts[2] + 1)
$nextDir = Join-Path $Dir "upgrade-test"
$nextPayload = Join-Path $nextDir "payload"
$nextSetup = Join-Path $nextDir "setup-next.exe"
$haveNext = $false
try {
    if (Test-Path -LiteralPath $nextDir) { Remove-Item -Recurse -Force -LiteralPath $nextDir }
    New-Item -ItemType Directory -Force -Path $nextPayload | Out-Null
    foreach ($name in $carried) { Copy-Item -LiteralPath (Join-Path $payload $name) -Destination (Join-Path $nextPayload $name) }
    $tail = [System.Text.Encoding]::ASCII.GetBytes("`nsift-upgrade-test`n")
    $stream = [System.IO.File]::Open((Join-Path $nextPayload "sift.exe"), [System.IO.FileMode]::Append)
    try { $stream.Write($tail, 0, $tail.Length) } finally { $stream.Dispose() }
    Add-Content -LiteralPath (Join-Path $nextPayload "LICENSE.txt") -Value "(upgrade test)"
    Push-Location (Join-Path $repo "native")
    try {
        $env:SIFT_SETUP_PAYLOAD = $nextPayload
        $env:SIFT_SETUP_VERSION = $next
        cargo build --release --locked -p sift-setup
        if ($LASTEXITCODE -ne 0) { throw ("cargo exited {0}" -f $LASTEXITCODE) }
    } finally {
        Remove-Item Env:SIFT_SETUP_PAYLOAD -ErrorAction SilentlyContinue
        Remove-Item Env:SIFT_SETUP_VERSION -ErrorAction SilentlyContinue
        Pop-Location
    }
    Copy-Item -LiteralPath (Join-Path $repo "native\target\release\sift-setup.exe") -Destination $nextSetup
    $haveNext = $true
    Note ("built a setup program for {0} to update to" -f $next)
} catch {
    Check $false ("a setup program for {0} could be built to test updating: {1}" -f $next, $_.Exception.Message)
}

if ($haveNext) {
    # While the program is held as a running copy holds it. Windows decides
    # whether a held program can be replaced; either answer is acceptable, and
    # what is checked is that the machine is left as one version or the other
    # and the setup program says which.
    $before = Get-State
    $held = Hold-Image $installed
    try {
        $r = Invoke-Program $nextSetup @("--quiet")
    } finally {
        Release-Image $held
    }
    if ($r.Code -eq 1) {
        Note "Windows refused to replace the held program"
        Check ($r.Err -match "Sift seems to be running\.") "it says Sift seems to be running"
        Check ($r.Err -match "Nothing has been changed\.") "it says nothing has been changed"
        Check ((Get-State) -ceq $before) "and nothing has: every file, the shortcut and the registry are as they were"
        Test-Installed $version $payload $setup
    } elseif ($r.Code -eq 0) {
        Note "Windows let the held program be replaced; the update went through while it was held"
        Test-Installed $next $nextPayload $nextSetup
    } else {
        Check $false ("updating while the program is held exits 0 or 1 (it exited {0})" -f $r.Code)
    }

    # With nothing holding it: the update.
    $r = Invoke-Program $nextSetup @("--quiet")
    Check ($r.Code -eq 0) ("updating to {0} exits 0" -f $next)
    Check ($r.Out -match ("Sift {0} is installed\." -f [regex]::Escape($next))) "it says the version it installed"
    Test-Installed $next $nextPayload $nextSetup
    $r = Invoke-Program $installed @("--version")
    Check ($r.Code -eq 0) "the updated program starts"

    # And back: an older setup program run over a newer install.
    $r = Invoke-Program $setup @("--quiet")
    Check ($r.Code -eq 0) ("going back to {0} exits 0" -f $version)
    Test-Installed $version $payload $setup
}

# Removal while the program is held.
$before = Get-State
$held = Hold-Image $installed
try {
    $r = Invoke-Program $uninstaller @("--uninstall", "--quiet")
} finally {
    Release-Image $held
}
if ($r.Code -eq 1) {
    Note "Windows refused to delete the held program"
    Check ($r.Err -match "Sift seems to be running\.") "removal says Sift seems to be running"
    Check ((Get-State) -ceq $before) "nothing was removed: the program is the first thing tried"
    Test-Installed $version $payload $setup
} elseif ($r.Code -eq 0) {
    Note "Windows let the held program be deleted; removal went through while it was held"
    Test-Absent "after removal while held"
    [void](Clear-MovedUninstallers)
    $r = Invoke-Program $setup @("--quiet")
    Check ($r.Code -eq 0) "installing again exits 0"
} else {
    Check $false ("removing while the program is held exits 0 or 1 (it exited {0})" -f $r.Code)
}

Section "6. removal, by the command Windows was given"
[void](Clear-MovedUninstallers)
$command = $null
if (Test-Path -LiteralPath $key) { $command = Split-Command ((Get-Item -LiteralPath $key).GetValue("QuietUninstallString")) }
if ($null -eq $command) {
    Check $false "the registry holds a command to remove Sift quietly"
} else {
    $r = Invoke-Program $command.File $command.Arguments
    Check ($r.Code -eq 0) "it exits 0"
    Check ($r.Out -match "Sift has been removed\.") "it says Sift has been removed"
    Test-Absent "after removal"
    # A running program cannot delete its own file, so the uninstaller moves
    # itself out of the folder and says where to. Whether Windows insisted on
    # that is Windows' business; what is checked is that what it said is so.
    $moved = Clear-MovedUninstallers
    if ($r.Out -match "sift-uninstall-\d+\.tmp") {
        Note "the uninstaller could not delete itself and moved to the temporary folder"
        Check ($moved -eq 1) ("the file it said it had moved is there, and can now be deleted (found {0})" -f $moved)
    } else {
        Note "the uninstaller deleted itself"
        Check ($moved -eq 0) ("it mentioned no file left behind, and there is none (found {0})" -f $moved)
    }
}
$r = Invoke-Program $setup @("--dry-run")
Check ($r.Out -match "(?m)^  installed:  no\r?$") "the setup program finds no Sift installed"

# ============================================================================
# By hand. The dialogs are found, read and answered through UI Automation,
# which is what a screen reader uses: what it reports is what is on the screen.

$script:automation = $false
try {
    Add-Type -AssemblyName UIAutomationClient
    Add-Type -AssemblyName UIAutomationTypes
    $script:automation = $true
} catch {
    Write-Host ("UI Automation could not be loaded: {0}" -f $_.Exception.Message)
}
$script:drawing = $false
foreach ($assembly in @("System.Drawing.Common", "System.Drawing")) {
    if ($script:drawing) { break }
    try {
        Add-Type -AssemblyName $assembly
        $script:drawing = $true
    } catch { }
}
New-Item -ItemType Directory -Force -Path $Extra | Out-Null

# Save a picture of part of the screen (or all of it) beside the log.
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

# Everything in a window, as a list of what kind of thing it is and what it says.
function Get-Parts($window) {
    $parts = @()
    $all = $window.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition)
    foreach ($element in $all) {
        try {
            $current = $element.Current
            $parts += [pscustomobject]@{
                Kind    = ($current.ControlType.ProgrammaticName -replace '^ControlType\.', '')
                Name    = [string]$current.Name
                Id      = [string]$current.AutomationId
                Element = $element
            }
        } catch { }
    }
    return $parts
}

# Wait for a window of this process that shows `heading`, and return it with
# its parts. $null if none appears.
function Wait-Dialog($process, [string]$heading, [int]$seconds = 60) {
    $byProcess = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ProcessIdProperty, $process.Id)
    $deadline = (Get-Date).AddSeconds($seconds)
    while ((Get-Date) -lt $deadline) {
        if ($process.HasExited) { return $null }
        try {
            $windows = [System.Windows.Automation.AutomationElement]::RootElement.FindAll([System.Windows.Automation.TreeScope]::Children, $byProcess)
            foreach ($window in $windows) {
                $parts = @(Get-Parts $window)
                if (@($parts | Where-Object { $_.Name -ceq $heading }).Count -gt 0) {
                    return [pscustomobject]@{ Window = $window; Parts = $parts }
                }
            }
        } catch { }
        Start-Sleep -Milliseconds 250
    }
    return $null
}

# When a dialog was expected and is not there: say what is on the screen.
function Show-Screen([string]$picture) {
    try {
        $windows = [System.Windows.Automation.AutomationElement]::RootElement.FindAll([System.Windows.Automation.TreeScope]::Children, [System.Windows.Automation.Condition]::TrueCondition)
        Write-Host ("      windows on the screen: {0}" -f $windows.Count)
        foreach ($window in $windows) {
            try { Write-Host ("        process {0}, class {1}: '{2}'" -f $window.Current.ProcessId, $window.Current.ClassName, $window.Current.Name) } catch { }
        }
    } catch {
        Write-Host ("      the screen could not be listed: {0}" -f $_.Exception.Message)
    }
    Save-Picture $picture $null
}

# The dialog's own button with this label. The title bar has a Close of its
# own; a button that the dialog made is preferred to it.
function Find-Button($parts, [string]$label) {
    $buttons = @($parts | Where-Object { $_.Kind -eq "Button" -and $_.Name -ceq $label })
    $own = @($buttons | Where-Object { $_.Id -match '^CommandButton_' })
    if ($own.Count -gt 0) { return $own[0] }
    $other = @($buttons | Where-Object { $_.Id -ne $label })
    if ($other.Count -gt 0) { return $other[0] }
    if ($buttons.Count -gt 0) { return $buttons[0] }
    return $null
}

function Press($button) {
    $pattern = $button.Element.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern)
    $pattern.Invoke()
}

# One dialog: wait for it, write down what it shows, photograph it, check what
# it says and which buttons it has, and press one of them.
function Answer-Dialog($process, [string]$heading, [string[]]$bodyHas, [string[]]$buttons, [string]$press, [string]$picture) {
    $dialog = Wait-Dialog $process $heading
    if ($null -eq $dialog) {
        Check $false ("a dialog headed '{0}' appears" -f $heading)
        Show-Screen ("missing-" + $picture)
        return $false
    }
    Check $true ("a dialog headed '{0}' appears" -f $heading)
    Check ($dialog.Window.Current.Name -ceq "Sift Setup") ("its window is titled 'Sift Setup' (found '{0}')" -f $dialog.Window.Current.Name)
    foreach ($part in $dialog.Parts) {
        if ($part.Name -ne "") { Write-Host ("      {0,-10} {1,-18} {2}" -f $part.Kind, $part.Id, ($part.Name -replace "\r?\n", " / ")) }
    }
    Save-Picture $picture $dialog.Window.Current.BoundingRectangle
    $said = (@($dialog.Parts | Where-Object { $_.Kind -eq "Text" } | ForEach-Object { $_.Name }) -join "`n")
    foreach ($phrase in $bodyHas) {
        Check ($said.Contains($phrase)) ("it says: {0}" -f $phrase)
    }
    foreach ($label in $buttons) {
        Check ($null -ne (Find-Button $dialog.Parts $label)) ("it has a button labelled '{0}'" -f $label)
    }
    $button = Find-Button $dialog.Parts $press
    if ($null -eq $button) { return $false }
    try {
        Press $button
        Note ("pressed '{0}' ({1})" -f $press, $button.Id)
        return $true
    } catch {
        Check $false ("the button '{0}' can be pressed: {1}" -f $press, $_.Exception.Message)
        return $false
    }
}

function Start-Windowed([string]$file, [string[]]$arguments) {
    $psi = [System.Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $file
    foreach ($a in $arguments) { $psi.ArgumentList.Add($a) }
    $psi.UseShellExecute = $false
    Write-Host ("  > {0} {1}  (as a person would start it)" -f (Split-Path -Leaf $file), ($arguments -join " "))
    return [System.Diagnostics.Process]::Start($psi)
}

function Finish($process, [int]$expect, [string]$what) {
    $finished = $process.WaitForExit(60000)
    if (-not $finished) {
        try { $process.Kill($true) } catch { }
        Check $false ("{0}: the program ends (it was still running after a minute, and was stopped)" -f $what)
        Show-Screen "still-running.png"
        return
    }
    Check ($process.ExitCode -eq $expect) ("{0}: it exits {1} (it exited {2})" -f $what, $expect, $process.ExitCode)
}

Section "7. by hand"
if (-not $script:automation) {
    Check $false "the dialogs can be read (UI Automation is not available on this machine, so nothing below was tried)"
} else {
    # Asked, and declined.
    $process = Start-Windowed $setup @()
    $asked = Answer-Dialog $process ("Install Sift {0}?" -f $version) @($installDir, "Administrator rights are not needed", "much of what a file manager does is still missing") @("Install", "Cancel") "Cancel" "setup-1-install-question.png"
    if ($asked) {
        Finish $process 3 "declined"
        Test-Absent "after declining"
    } else {
        try { $process.Kill($true) } catch { }
    }

    # Asked, and accepted.
    $process = Start-Windowed $setup @()
    $asked = Answer-Dialog $process ("Install Sift {0}?" -f $version) @() @("Install", "Cancel") "Install" "setup-1-install-question-again.png"
    if ($asked) {
        $told = Answer-Dialog $process ("Sift {0} is installed." -f $version) @("It is in the Start menu", "Installed apps") @("Open Sift", "Close") "Close" "setup-2-installed.png"
        if ($told) {
            Finish $process 0 "installed"
            Test-Installed $version $payload $setup
        } else {
            try { $process.Kill($true) } catch { }
        }
    } else {
        try { $process.Kill($true) } catch { }
    }

    # The program itself, started as the shortcut starts it. This machine has no
    # graphics card and nobody watching, so whether a window opens here says
    # little about a desktop; it is recorded, with a picture if there is one, and
    # decides nothing.
    if (Test-Path -LiteralPath $installed) {
        Write-Host "  (for the record only) starting the installed program with its window"
        $noWindow = $false
        try {
            $psi = [System.Diagnostics.ProcessStartInfo]::new()
            $psi.FileName = $installed
            $psi.WorkingDirectory = $installDir
            $psi.UseShellExecute = $false
            $psi.RedirectStandardError = $true
            $psi.RedirectStandardOutput = $true
            $app = [System.Diagnostics.Process]::Start($psi)
            $appOut = $app.StandardOutput.ReadToEndAsync()
            $appErr = $app.StandardError.ReadToEndAsync()
            $byApp = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ProcessIdProperty, $app.Id)
            $window = $null
            $deadline = (Get-Date).AddSeconds(30)
            while ((Get-Date) -lt $deadline -and -not $app.HasExited -and $null -eq $window) {
                Start-Sleep -Milliseconds 500
                try { $window = [System.Windows.Automation.AutomationElement]::RootElement.FindFirst([System.Windows.Automation.TreeScope]::Children, $byApp) } catch { }
            }
            if ($null -ne $window) {
                # Give it a moment to draw before the picture.
                Start-Sleep -Seconds 4
                $rect = $window.Current.BoundingRectangle
                Note ("the program opened a window titled '{0}', {1} x {2}" -f $window.Current.Name, [int]$rect.Width, [int]$rect.Height)
                Save-Picture "sift-window.png" $rect
            } elseif ($app.HasExited) {
                Note ("the program ended without opening a window (exit {0})" -f $app.ExitCode)
                $noWindow = $true
            } else {
                Note "the program was still running after 30 s and had opened no window"
            }
            if (-not $app.HasExited) {
                try { $app.Kill($true) } catch { }
                [void]$app.WaitForExit(15000)
            }
            foreach ($line in @((($appOut.Result + "`n" + $appErr.Result) -split "\r?\n") | Where-Object { $_ -ne "" } | Select-Object -First 15)) { Write-Host ("      said: {0}" -f $line) }
        } catch {
            Note ("the program could not be started with its window: {0}" -f $_.Exception.Message)
        }

        # When the window cannot open, whoever clicked the shortcut is owed the
        # reason, and what the program prints goes nowhere they can see. So it
        # is started once more the way the Start menu starts it: by the shell,
        # from the shortcut, with no terminal and nothing to print to. It
        # should then say why in a dialog. This too is for the record only.
        if ($noWindow -and (Test-Path -LiteralPath $shortcut)) {
            Write-Host "  (for the record only) starting it from its Start menu shortcut, as the shell does"
            try {
                $before = @(Get-Process -Name "sift" -ErrorAction SilentlyContinue | ForEach-Object { $_.Id })
                Start-Process -FilePath (Join-Path $env:WINDIR "explorer.exe") -ArgumentList ('"{0}"' -f $shortcut)
                $started = $null
                $deadline = (Get-Date).AddSeconds(30)
                while ((Get-Date) -lt $deadline -and $null -eq $started) {
                    Start-Sleep -Milliseconds 500
                    $started = @(Get-Process -Name "sift" -ErrorAction SilentlyContinue | Where-Object { $before -notcontains $_.Id }) | Select-Object -First 1
                }
                if ($null -eq $started) {
                    Note "the shell did not start the program from the shortcut within 30 s"
                } else {
                    $dialog = Wait-Dialog $started "Sift could not open its window." 30
                    if ($null -eq $dialog) {
                        Note "started that way, it showed no dialog about its window"
                        Show-Screen "sift-no-dialog.png"
                    } else {
                        Note ("started that way, it says so in a dialog titled '{0}'" -f $dialog.Window.Current.Name)
                        foreach ($part in $dialog.Parts) {
                            if ($part.Name -ne "") { Write-Host ("      {0,-10} {1,-18} {2}" -f $part.Kind, $part.Id, ($part.Name -replace "\r?\n", " / ")) }
                        }
                        Save-Picture "sift-no-window.png" $dialog.Window.Current.BoundingRectangle
                        $button = Find-Button $dialog.Parts "Close"
                        if ($null -ne $button) {
                            Press $button
                            Note "pressed 'Close'"
                        }
                    }
                    if ($started.WaitForExit(15000)) {
                        Note "and then it ended"
                    } else {
                        Note "it was still running 15 s later, and was stopped"
                        try { $started.Kill($true) } catch { }
                    }
                }
            } catch {
                Note ("it could not be started from the shortcut: {0}" -f $_.Exception.Message)
            }
            # Whatever happened above, nothing of it may outlive this step.
            foreach ($stray in @(Get-Process -Name "sift" -ErrorAction SilentlyContinue)) {
                try { $stray.Kill($true) } catch { }
            }
        }
        # Nothing may still be holding the program when it is removed below.
        Start-Sleep -Seconds 1
    }

    # Removed the way Settings does it: by the command in the registry.
    $command = $null
    if (Test-Path -LiteralPath $key) { $command = Split-Command ((Get-Item -LiteralPath $key).GetValue("UninstallString")) }
    if ($null -eq $command) {
        Check $false "the registry holds a command to remove Sift"
    } else {
        [void](Clear-MovedUninstallers)
        $process = Start-Windowed $command.File $command.Arguments
        $asked = Answer-Dialog $process ("Remove Sift {0}?" -f $version) @("Your own files are not touched") @("Remove", "Cancel") "Remove" "setup-3-remove-question.png"
        if ($asked) {
            $told = Answer-Dialog $process "Sift has been removed." @() @("Close") "Close" "setup-4-removed.png"
            if ($told) {
                Finish $process 0 "removed"
                Test-Absent "after removing by hand"
                [void](Clear-MovedUninstallers)
            } else {
                try { $process.Kill($true) } catch { }
            }
        } else {
            try { $process.Kill($true) } catch { }
        }
    }
}

Section "the machine afterwards"
if ((Test-Path -LiteralPath $installDir) -or (Test-Path -LiteralPath $key) -or (Test-Path -LiteralPath $shortcut)) {
    # Something above failed part-way. Leave the machine clean for whatever runs
    # next, and say that it had to be done.
    Note "something was left behind; removing it with the setup program"
    [void](Invoke-Program $setup @("--uninstall", "--quiet"))
}
Test-Absent "at the end"
[void](Clear-MovedUninstallers)

Write-Host ""
if ($script:failures.Count -gt 0) {
    Write-Host ("FAILED: {0} check(s)" -f $script:failures.Count)
    foreach ($f in $script:failures) { Write-Host ("  {0}" -f $f) }
    exit 1
}
Write-Host ("OK: Sift {0} installs, updates, and is removed, by command and by hand." -f $version)
