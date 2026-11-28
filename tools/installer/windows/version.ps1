# The installers' version for build-windows.ps1 (dot-sourced): the Windows part of
# tools/installer/version.sh, which has the rules, the whole table and its ordering guarantees.
# Keep the two in step; tools/installer/test-version.sh checks this file too where pwsh exists.
#
#   input            Get-BtFileVersion (file name, Tauri's version)   Get-BtWindowsVersion
#   0.1.0            0.1.0                                             0.1.0.0
#   0.1.0-rc.1       0.1.0-rc.1                                        0.1.0.0
#   0.1.0-rc.1+abc   0.1.0-rc.1                                        0.1.0.0

$BtSemVerPattern = '^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-[A-Za-z]+(\.(0|[1-9][0-9]*))*)?(\+[0-9A-Za-z-]+(\.[0-9A-Za-z-]+)*)?\z'

# Throws, saying why, unless $Version is accepted.
function Assert-BtVersion([string]$Version) {
    if (-not $Version) { throw 'error: the version is empty' }
    if ($Version -match '^[vV][0-9]') { throw "error: version '$Version': drop the leading v (1.2.3, not v1.2.3)" }
    # -cnotmatch: case-sensitive, as the shell's =~ is; \z, not $, which .NET also matches
    # before a final newline.
    if ($Version -cnotmatch $BtSemVerPattern) {
        throw "error: version '$Version' is not MAJOR.MINOR.PATCH[-PRERELEASE][+BUILD] with a prerelease of one word and numbers (1.2.3, 1.2.3-rc.1, 1.2.3-beta.2+abc; not rc1, rc-1 or alpha.beta)"
    }
}

# SemVer without build metadata: the setup's file name and Tauri's `version` in the overlay.
function Get-BtFileVersion([string]$Version) {
    Assert-BtVersion $Version
    return ($Version -split '\+', 2)[0]
}

# The four numeric parts of VIProductVersion as Tauri derives them (MAJOR.MINOR.PATCH.0);
# throws when a part is above 65535.
function Get-BtWindowsVersion([string]$Version) {
    $core = ((Get-BtFileVersion $Version) -split '-', 2)[0]
    foreach ($part in $core.Split('.')) {
        if ($part.Length -gt 5 -or [int]$part -gt 65535) {
            throw "error: version '$Version': Windows takes at most 65535 in each part"
        }
    }
    return "$core.0"
}
