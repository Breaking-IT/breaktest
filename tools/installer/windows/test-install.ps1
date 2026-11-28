# Installs the Windows setup on this machine, checks it, and removes it again (for the release
# workflow's windows-latest runner; it changes the machine: run it on a throwaway one, as an
# administrator):
#
#   tools\installer\windows\test-install.ps1 <setup.exe>
#
#   1. silent install with browser support: setup.exe /S /BROWSER=headless
#   2. the layout, the machine PATH (bt on it, nothing else changed), installer.log
#   3. bt browser status (starts a headless browser), and a headless browser validation of
#      tools\installer\linux\test-project against the local test site
#      (tools\playwright-client\site.js, run with the installed Node)
#   4. the orphan guarantee: bt killed (TerminateProcess) in the middle of a validation leaves
#      no Node and no browser process behind (its job object)
#   5. silent uninstall: nothing of the installation left, the PATH as before, the browsers
#      kept; then installed again with /BROWSER=none (no download) and removed with
#      /REMOVEBROWSERS, which removes them
#
# Exit status 0 when every check passed.
param([Parameter(Mandatory = $true)][string]$Setup)
$ErrorActionPreference = 'Stop'

$Repo = (Resolve-Path (Join-Path $PSScriptRoot '..\..\..')).Path
$Setup = (Resolve-Path $Setup).Path
$Failed = New-Object System.Collections.Generic.List[string]
function Section([string]$text) { Write-Host ''; Write-Host "=================== $text" }
function Pass([string]$text) { Write-Host "PASS: $text" }
function Failed([string]$text) { Write-Host "FAIL: $text"; $Failed.Add($text) }
function Check([string]$text, [bool]$ok) { if ($ok) { Pass $text } else { Failed $text } }

$InstallDir = Join-Path $env:ProgramFiles 'BreakTest Studio'
$Bt = Join-Path $InstallDir 'bt.exe'
$Node = Join-Path $InstallDir 'runtime\node\node.exe'
$Data = Join-Path $env:ProgramData 'BreakTest'
$BrowserDir = Join-Path $Data 'browser'
$EnvironmentKey = 'SYSTEM\CurrentControlSet\Control\Session Manager\Environment'
$UninstallKey = 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\BreakTest Studio'

function Machine-Path {
    $key = [Microsoft.Win32.Registry]::LocalMachine.OpenSubKey($EnvironmentKey)
    try {
        return [pscustomobject]@{
            Value = [string]$key.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
            Kind  = $key.GetValueKind('Path')
        }
    } finally { $key.Close() }
}
# The PATH's entries, without empty ones: what a program sees.
function Entries([string]$path) { return @($path -split ';' | Where-Object { $_.Trim() -ne '' }) }
function Same-Entries([string]$a, [string]$b) { return ((Entries $a) -join ';') -ieq ((Entries $b) -join ';') }
function Run-Setup([string]$exe, [string[]]$arguments) {
    Write-Host "> $exe $($arguments -join ' ')"
    $process = Start-Process -FilePath $exe -ArgumentList $arguments -Wait -PassThru
    return $process.ExitCode
}
# The uninstaller copies itself to a temporary folder and returns at once: wait until the
# installation folder is gone (or 3 minutes).
function Run-Uninstall([string[]]$arguments) {
    $code = Run-Setup (Join-Path $InstallDir 'uninstall.exe') $arguments
    $deadline = (Get-Date).AddMinutes(3)
    while ((Test-Path -LiteralPath (Join-Path $InstallDir 'uninstall.exe')) -and (Get-Date) -lt $deadline) {
        Start-Sleep -Seconds 1
    }
    Start-Sleep -Seconds 3
    return $code
}
function Show-Log {
    $log = Join-Path $Data 'installer.log'
    if (Test-Path -LiteralPath $log) {
        Write-Host "--- $log"
        Get-Content -LiteralPath $log | ForEach-Object { Write-Host "    $_" }
    }
}
# The processes whose executable is under $folder.
function Processes-Under([string]$folder) {
    return @(Get-Process | Where-Object {
            try { $_.Path -and $_.Path.StartsWith($folder, [StringComparison]::OrdinalIgnoreCase) } catch { $false }
        })
}
function Wait-Port([int]$port) {
    for ($i = 0; $i -lt 100; $i++) {
        try {
            $client = New-Object Net.Sockets.TcpClient
            $client.Connect('127.0.0.1', $port)
            $client.Close()
            return $true
        } catch { Start-Sleep -Milliseconds 200 }
    }
    return $false
}

$pathBefore = Machine-Path
Write-Host "Machine PATH before: $($pathBefore.Kind), $($pathBefore.Value.Length) characters"

Section "Install: $(Split-Path -Leaf $Setup) /S /BROWSER=headless"
$code = Run-Setup $Setup @('/S', '/BROWSER=headless')
Check "the setup exited with 0 (it exited with $code)" ($code -eq 0)
Show-Log
foreach ($file in @('bt.exe', 'uninstall.exe', 'runtime\node\node.exe', 'runtime\node\LICENSE',
        'runtime\playwright-core\package.json', 'runtime\playwright-core\cli.js',
        'licenses\node\LICENSE', 'licenses\playwright\LICENSE', 'licenses\breaktest\LICENSE')) {
    Check "installed: $file" (Test-Path -LiteralPath (Join-Path $InstallDir $file))
}
$studio = @(Get-ChildItem -LiteralPath $InstallDir -Filter '*.exe' | Where-Object { $_.Name -notin @('bt.exe', 'uninstall.exe') })
Check "Studio's executable beside bt.exe ($(($studio | ForEach-Object { $_.Name }) -join ', '))" ($studio.Count -eq 1)
Check 'nothing of npm or corepack in the runtime' (-not (Test-Path -LiteralPath (Join-Path $InstallDir 'runtime\node\node_modules')))
Check 'the uninstall entry is registered' (Test-Path -LiteralPath $UninstallKey)

$pathAfter = Machine-Path
$added = @($pathAfter.Value -split ';' | Where-Object { $_.TrimEnd('\') -ieq $InstallDir })
Check 'the install folder is on the machine PATH once' ($added.Count -eq 1)
Check "the PATH keeps its type ($($pathAfter.Kind))" ($pathAfter.Kind -eq $pathBefore.Kind)
Check 'the PATH is the old one plus the install folder' (Same-Entries $pathAfter.Value "$($pathBefore.Value);$InstallDir")
# A new terminal's PATH.
$env:Path = [Environment]::GetEnvironmentVariable('Path', 'Machine') + ';' + [Environment]::GetEnvironmentVariable('Path', 'User')
$found = (Get-Command bt.exe -ErrorAction SilentlyContinue)
Check "bt on the PATH is the installed one ($(if ($found) { $found.Source }))" ($found -and $found.Source -ieq $Bt)

Section 'bt and its browsers'
& $Bt --version
Check 'bt --version' ($LASTEXITCODE -eq 0)
& $Bt browser status
Check 'bt browser status (starts a headless browser)' ($LASTEXITCODE -eq 0)
$status = (& $Bt browser status --no-probe --format json | Out-String) | ConvertFrom-Json
Check "Node is the bundled one ($($status.node.path))" ($status.node.source -eq 'bundled')
Check "playwright-core is the bundled one ($($status.package.path))" ($status.package.source -eq 'bundled')
$headless = $status.browsers.'chromium-headless-shell'
$chromium = $status.browsers.chromium
Check "the headless shell is in the machine-wide folder ($($headless.path))" ($headless.installed -and $headless.folder -eq 'system')
Check 'full Chromium is not installed (/BROWSER=headless)' (-not $chromium.installed)
Check "the browsers are under $BrowserDir" (Test-Path -LiteralPath (Join-Path $BrowserDir 'ms-playwright'))

Section 'Headless validation'
$site = Start-Process -FilePath $Node -ArgumentList @((Join-Path $Repo 'tools\playwright-client\site.js'), '8080') -PassThru -WindowStyle Hidden
try {
    Check 'the local test site listens on 8080' (Wait-Port 8080)
    & $Bt validate (Join-Path $Repo 'tools\installer\linux\test-project') --param BASE_URL=http://127.0.0.1:8080
    Check 'bt validate (headless browser flow)' ($LASTEXITCODE -eq 0)

    Section 'No process left when bt is killed during a validation'
    # A flow that keeps its browser busy for two minutes.
    $slow = Join-Path $env:RUNNER_TEMP 'bt-orphan-project'
    if (-not $env:RUNNER_TEMP) { $slow = Join-Path $env:TEMP 'bt-orphan-project' }
    if (Test-Path -LiteralPath $slow) { Remove-Item -Recurse -Force -LiteralPath $slow }
    New-Item -ItemType Directory -Force -Path (Join-Path $slow 'flows') | Out-Null
    Set-Content -LiteralPath (Join-Path $slow 'breaktest.config.ts') -Encoding UTF8 -Value @'
import { defineProject } from "breaktest";
import slow from "./flows/slow";

export default defineProject({
    name: "Orphan check",
    profiles: { local: { http: { baseUrl: "http://127.0.0.1:8080" }, browser: { timeout: "180s" } } },
    tests: { smoke: { duration: "5m", profile: "local", flows: [{ flow: slow, loops: 1 }] } },
});
'@
    Set-Content -LiteralPath (Join-Path $slow 'flows\slow.ts') -Encoding UTF8 -Value @'
import { flow } from "breaktest";

export default flow({ name: "Slow" }, async (vu) => {
    const page = await vu.page();
    await vu.transaction("Home", async () => {
        await page.goto("/");
        await page.waitForTimeout(120000);
    });
});
'@
    $run = Start-Process -FilePath $Bt -ArgumentList @('validate', $slow) -PassThru -WindowStyle Hidden
    $browsers = @()
    for ($i = 0; $i -lt 90 -and $browsers.Count -eq 0; $i++) {
        Start-Sleep -Seconds 1
        $browsers = Processes-Under $BrowserDir
    }
    Check "the validation started a browser ($($browsers.Count) browser processes)" ($browsers.Count -gt 0)
    $launchers = @(Get-CimInstance Win32_Process -Filter "ParentProcessId = $($run.Id)" | Where-Object { $_.Name -eq 'node.exe' })
    Check "bt started its launcher (node.exe $(($launchers | ForEach-Object { $_.ProcessId }) -join ', '))" ($launchers.Count -gt 0)
    Start-Sleep -Seconds 3
    Stop-Process -Id $run.Id -Force
    Write-Host "killed bt ($($run.Id))"
    $left = @()
    for ($i = 0; $i -lt 30; $i++) {
        Start-Sleep -Seconds 1
        $left = @(Processes-Under $BrowserDir) + @($launchers | ForEach-Object { Get-Process -Id $_.ProcessId -ErrorAction SilentlyContinue })
        if ($left.Count -eq 0) { break }
    }
    $left | ForEach-Object { Write-Host "  left: $($_.Id) $($_.Path)" }
    Check 'no launcher and no browser process left after bt was killed' ($left.Count -eq 0)
    $nodes = @(Processes-Under (Join-Path $InstallDir 'runtime') | Where-Object { $_.Id -ne $site.Id })
    Check 'no node.exe of the installation runs but the test site' ($nodes.Count -eq 0)
} finally {
    Stop-Process -Id $site.Id -Force -ErrorAction SilentlyContinue
    Processes-Under $BrowserDir | Stop-Process -Force -ErrorAction SilentlyContinue
}
Start-Sleep -Seconds 2

Section 'Silent uninstall (browsers kept)'
$code = Run-Uninstall @('/S')
Check "the uninstaller exited with 0 (it exited with $code)" ($code -eq 0)
if (Test-Path -LiteralPath $InstallDir) {
    Get-ChildItem -Recurse -Force -LiteralPath $InstallDir | Select-Object -First 20 | ForEach-Object { Write-Host "  left: $($_.FullName)" }
}
Check 'the install folder is gone' (-not (Test-Path -LiteralPath $InstallDir))
Check 'the uninstall entry is gone' (-not (Test-Path -LiteralPath $UninstallKey))
$pathRemoved = Machine-Path
Check 'the machine PATH is as before the installation' ((Same-Entries $pathRemoved.Value $pathBefore.Value) -and $pathRemoved.Kind -eq $pathBefore.Kind)
Check 'the browsers are kept without /REMOVEBROWSERS' (Test-Path -LiteralPath (Join-Path $BrowserDir 'ms-playwright'))
Check 'installer.log is removed' (-not (Test-Path -LiteralPath (Join-Path $Data 'installer.log')))

Section 'Install with /BROWSER=none, uninstall with /REMOVEBROWSERS'
$code = Run-Setup $Setup @('/S', '/BROWSER=none')
Check "the setup exited with 0 (it exited with $code)" ($code -eq 0)
Show-Log
Check 'bt is installed' (Test-Path -LiteralPath $Bt)
$code = Run-Uninstall @('/S', '/REMOVEBROWSERS')
Check "the uninstaller exited with 0 (it exited with $code)" ($code -eq 0)
Check 'the install folder is gone' (-not (Test-Path -LiteralPath $InstallDir))
Check 'the browsers are removed with /REMOVEBROWSERS' (-not (Test-Path -LiteralPath $BrowserDir))
Check "nothing is left in $Data" (-not (Test-Path -LiteralPath $Data))
Check 'the machine PATH is as before the installation' (Same-Entries (Machine-Path).Value $pathBefore.Value)

Section 'Result'
if ($Failed.Count -eq 0) {
    Write-Host 'ALL CHECKS PASSED'
    exit 0
}
$Failed | ForEach-Object { Write-Host "FAILED: $_" }
exit 1
