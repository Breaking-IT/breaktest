# Builds the Windows setup: BreakTest Studio and bt in one NSIS installer, with browser support
# as a choice on its Welcome page.
#
#   tools\installer\build-windows.ps1 [-Version <v>] [-Out <dir>] [-NoBuild]
#
#   -Version   default: the workspace version in Cargo.toml. SemVer; windows\version.ps1 drops
#              build metadata for Tauri's version (the setup's DisplayVersion and upgrade
#              check) and checks the numeric VIProductVersion Tauri derives (MAJOR.MINOR.PATCH.0)
#   -Out       default: target\installer\windows
#   -NoBuild   reuse the release bt.exe already built (Studio is always built: Tauri makes the
#              setup in the same step)
#
# Output: <out>\BreakTest-<version>-windows-x64-setup.exe (<version> without build metadata),
# and <out>\stage\ (bt.exe, runtime\, licenses\: what the setup carries besides Studio) and <out>\tauri-installer.json (the
# config overlay). Unsigned: see "SIGNING GOES HERE" below.
#
# Written for a windows-latest GitHub runner (see .github/workflows/release.yml). Needs: the
# Rust toolchain of rust-version, Node with pnpm (apps\studio's packages installed), and Git
# for Windows (its bash runs fetch-runtime.sh). Tauri downloads NSIS itself on its first run.
#
# The installation it makes, in the layout bt looks for (`Runtime` in
# crates/bt-cli/src/commands/browser/install.rs):
#
#   C:\Program Files\BreakTest Studio\BreakTest Studio.exe   (Tauri's executable; its name is
#                                                              Tauri's to choose)
#   C:\Program Files\BreakTest Studio\bt.exe
#   C:\Program Files\BreakTest Studio\runtime\node\node.exe
#   C:\Program Files\BreakTest Studio\runtime\playwright-core\
#   C:\Program Files\BreakTest Studio\licenses\
#   C:\Program Files\BreakTest Studio\uninstall.exe
#
# Tauri's NSIS script installs a resource at $INSTDIR\<its target path>, beside the main
# executable (the resource folder of a Tauri app on Windows is the executable's folder), so a
# resource map of { stage\bt.exe: bt.exe, stage\runtime: runtime, stage\licenses: licenses }
# gives exactly this layout. The overlay is passed with `tauri build --config`, so the shared
# tauri.conf.json stays as it is: tauri-build checks resource paths on every Cargo build of
# Studio, and a checkout without a staged runtime would no longer build, test or lint.
[CmdletBinding()]
param(
    [string]$Version = '',
    [string]$Out = '',
    [switch]$NoBuild
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 3

function Step([string]$text) { Write-Host "==> $text" }
function Fail([string]$text) { throw "error: $text" }
# Runs a native command and stops on a non-zero exit status.
function Run([string]$exe, [string[]]$arguments) {
    & $exe @arguments
    if ($LASTEXITCODE -ne 0) { Fail "$exe $($arguments -join ' ') exited with $LASTEXITCODE" }
}

$Repo = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
if (-not $Out) { $Out = Join-Path $Repo 'target\installer\windows' }
New-Item -ItemType Directory -Force -Path $Out | Out-Null
$Out = (Resolve-Path $Out).Path

if (-not $Version) {
    $cargo = Get-Content (Join-Path $Repo 'Cargo.toml') -Raw
    $section = [regex]::Match($cargo, '(?ms)^\[workspace\.package\](.*?)(^\[|\z)').Groups[1].Value
    $Version = [regex]::Match($section, '(?m)^version = "([^"]+)"').Groups[1].Value
    if (-not $Version) { Fail 'cannot read the workspace version from Cargo.toml' }
}
. (Join-Path $PSScriptRoot 'windows\version.ps1')
$FileVersion = Get-BtFileVersion $Version
$NumericVersion = Get-BtWindowsVersion $Version
Step "Version ${Version}: setup $FileVersion, VIProductVersion $NumericVersion"
# bt and Studio state and compare this version (bt --version, Studio's updater): bt_plan::VERSION
# takes it instead of the workspace's. For the cargo and tauri builds below.
$env:BT_RELEASE_VERSION = $Version
if ($env:PROCESSOR_ARCHITECTURE -ne 'AMD64') {
    Fail "the setup is built for x64 (this machine is $env:PROCESSOR_ARCHITECTURE)"
}

# Git for Windows' bash: not WSL's bash.exe in System32, which PATH may also offer.
function Find-GitBash {
    $candidates = @()
    if ($env:ProgramFiles) { $candidates += Join-Path $env:ProgramFiles 'Git\bin\bash.exe' }
    $git = Get-Command git.exe -ErrorAction SilentlyContinue
    if ($git) { $candidates += Join-Path (Split-Path (Split-Path $git.Source)) 'bin\bash.exe' }
    foreach ($candidate in $candidates) {
        if (Test-Path -LiteralPath $candidate) { return $candidate }
    }
    Fail 'Git for Windows (its bin\bash.exe) is needed to run fetch-runtime.sh'
}
# A path as Git Bash takes it: forward slashes (D:/a/b).
function Posix([string]$path) { return $path -replace '\\', '/' }

$BtBuilt = Join-Path $Repo 'target\release\bt.exe'
if (-not $NoBuild) {
    Step 'Building bt.exe (release, C runtime linked statically)'
    # Statically linked, as Studio is (tauri-build's default), so a machine without the
    # Visual C++ Redistributable runs it; node.exe is built that way too. Only for this
    # build: the variable changes Cargo's fingerprints.
    $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = '-C target-feature=+crt-static'
    try {
        Push-Location $Repo
        Run 'cargo' @('build', '--release', '--locked', '-p', 'bt-cli', '--bin', 'bt')
    } finally {
        Pop-Location
        Remove-Item Env:\CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS -ErrorAction SilentlyContinue
    }
}
if (-not (Test-Path -LiteralPath $BtBuilt)) { Fail "$BtBuilt is missing (build it, or drop -NoBuild)" }

# What a binary needs of the Visual C++ runtime: the DLL names in its import table, which are
# plain ASCII in the file.
function Assert-NoVcRuntime([string]$file) {
    $text = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($file))
    $found = @('VCRUNTIME140.dll', 'VCRUNTIME140_1.dll', 'MSVCP140.dll') | Where-Object {
        $text.IndexOf($_, [StringComparison]::OrdinalIgnoreCase) -ge 0
    }
    if ($found) { Fail "$file links the Visual C++ runtime dynamically ($($found -join ', ')): it would not start on a machine without the Redistributable" }
}

$Stage = Join-Path $Out 'stage'
Step "Staging bt.exe and the runtime in $Stage"
if (Test-Path -LiteralPath $Stage) { Remove-Item -Recurse -Force -LiteralPath $Stage }
New-Item -ItemType Directory -Force -Path $Stage | Out-Null
Copy-Item -LiteralPath $BtBuilt -Destination (Join-Path $Stage 'bt.exe')
Assert-NoVcRuntime (Join-Path $Stage 'bt.exe')
$bash = Find-GitBash
if (-not $env:BT_INSTALLER_CACHE) { $env:BT_INSTALLER_CACHE = Posix (Join-Path $Repo 'target\installer-cache') }
Run $bash @((Posix (Join-Path $Repo 'tools\installer\fetch-runtime.sh')), 'win-x64', (Posix $Stage))
foreach ($expected in @('runtime\node\node.exe', 'runtime\playwright-core\package.json', 'runtime\playwright-core\cli.js', 'licenses\node\LICENSE', 'licenses\playwright\LICENSE', 'licenses\breaktest\LICENSE')) {
    if (-not (Test-Path -LiteralPath (Join-Path $Stage $expected))) { Fail "the staged runtime has no $expected" }
}
# The staged bt finds the runtime beside it, as the installed one will.
$status = & (Join-Path $Stage 'bt.exe') browser status --no-probe --format json | Out-String
$parsed = $status | ConvertFrom-Json
if ($parsed.node.source -ne 'bundled' -or $parsed.package.source -ne 'bundled') {
    Fail "the staged bt does not use the bundled runtime: $status"
}
$said = (& (Join-Path $Stage 'bt.exe') --version) -join ' '
if ($said -ne "bt $Version") { Fail "the staged bt.exe says '$said', not 'bt $Version' (built without BT_RELEASE_VERSION? rebuild, or drop -NoBuild)" }
Write-Host "  $said, Node $($parsed.node.version) and playwright-core $($parsed.package.version) bundled"

# SIGNING GOES HERE: with a code-signing certificate, sign bt.exe (signtool sign /fd sha256
# /tr <timestamp url> /td sha256 ...) before the setup is built; node.exe keeps the OpenJS
# Foundation's signature. Studio's executable, the uninstaller and the setup itself are signed
# by Tauri when bundle.windows.certificateThumbprint (or signCommand) is set in the overlay
# below, together with digestAlgorithm and timestampUrl.

$Overlay = Join-Path $Out 'tauri-installer.json'
$config = [ordered]@{
    version = $FileVersion
    bundle  = [ordered]@{
        publisher = 'Breaking IT'
        resources = [ordered]@{
            (Join-Path $Stage 'bt.exe')   = 'bt.exe'
            (Join-Path $Stage 'runtime')  = 'runtime'
            (Join-Path $Stage 'licenses') = 'licenses'
        }
        windows   = [ordered]@{
            nsis = [ordered]@{
                # Per machine: the browsers go to %ProgramData% and bt onto the machine PATH,
                # both of which need administrator rights.
                installMode    = 'perMachine'
                installerHooks = (Join-Path $Repo 'tools\installer\windows\hooks.nsh')
            }
        }
    }
}
[IO.File]::WriteAllText($Overlay, ($config | ConvertTo-Json -Depth 8), (New-Object Text.UTF8Encoding $false))
Write-Host "  overlay: $Overlay"

Step 'Building BreakTest Studio and the setup (tauri build --bundles nsis)'
$tauri = Join-Path $Repo 'apps\studio\node_modules\.bin\tauri.cmd'
if (-not (Test-Path -LiteralPath $tauri)) { Fail "$tauri is missing: run pnpm install in apps\studio" }
$bundleDir = Join-Path $Repo 'target\release\bundle\nsis'
if (Test-Path -LiteralPath $bundleDir) { Remove-Item -Recurse -Force -LiteralPath $bundleDir }
try {
    Push-Location (Join-Path $Repo 'apps\studio')
    Run $tauri @('build', '--bundles', 'nsis', '--config', $Overlay)
} finally {
    Pop-Location
}
$built = @(Get-ChildItem -LiteralPath $bundleDir -Filter '*-setup.exe')
if ($built.Count -ne 1) { Fail "expected one setup in $bundleDir, found $($built.Count)" }
$studioExe = @(Get-ChildItem -LiteralPath (Join-Path $Repo 'target\release') -Filter '*.exe' |
        Where-Object { $_.Name -in @('bt-studio.exe', 'BreakTest Studio.exe') })
foreach ($exe in $studioExe) { Assert-NoVcRuntime $exe.FullName }

$Setup = Join-Path $Out "BreakTest-$FileVersion-windows-x64-setup.exe"
Copy-Item -LiteralPath $built[0].FullName -Destination $Setup -Force
# SIGNING GOES HERE as well when the setup is signed outside Tauri (signtool on $Setup).

$size = '{0:N1} MB' -f ((Get-Item -LiteralPath $Setup).Length / 1MB)
$sha = (Get-FileHash -Algorithm SHA256 -LiteralPath $Setup).Hash.ToLowerInvariant()
Write-Host ''
Write-Host "Built $Setup ($size, unsigned, x64)"
Write-Host "  SHA-256 $sha"
Write-Output $Setup
