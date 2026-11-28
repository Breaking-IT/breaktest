# The setup's helper (hooks.nsh runs it with Windows PowerShell 5.1, elevated, from the
# installer's temporary folder):
#
#   setup.ps1 path-add <folder>          puts <folder> on the machine PATH
#   setup.ps1 path-remove <folder>       takes it off again
#   setup.ps1 browser-install <bt.exe> <log> headless|full
#                                        bt.exe browser install --system [--headless-only],
#                                        its output both on standard output (the installer's
#                                        details pane) and appended to <log>
#
# The exit status is the result: 0 when done.
#
# The PATH is the registry value HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\
# Environment\Path, read and written as it is: unexpanded (%SystemRoot% stays %SystemRoot%), as
# REG_EXPAND_SZ, at any length. ([Environment]::SetEnvironmentVariable would write the
# expanded value back, and NSIS's own registry calls cut values at its string length.) An
# entry is the folder when the two are equal ignoring case and a trailing backslash; adding
# one that is there, or removing one that is not, changes nothing.
param(
    [Parameter(Mandatory = $true, Position = 0)][string]$Action,
    [Parameter(Position = 1)][string]$First,
    [Parameter(Position = 2)][string]$Second,
    [Parameter(Position = 3)][string]$Third
)
$ErrorActionPreference = 'Stop'

$EnvironmentKey = 'SYSTEM\CurrentControlSet\Control\Session Manager\Environment'

function Same-Folder([string]$a, [string]$b) {
    return $a.Trim().TrimEnd('\') -ieq $b.Trim().TrimEnd('\')
}

function Edit-MachinePath([string]$folder, [bool]$add) {
    if (-not $folder) { throw 'no folder given' }
    $key = [Microsoft.Win32.Registry]::LocalMachine.OpenSubKey($EnvironmentKey, $true)
    if ($null -eq $key) { throw "cannot open HKLM\$EnvironmentKey for writing" }
    try {
        $current = [string]$key.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
        $kind = [Microsoft.Win32.RegistryValueKind]::ExpandString
        if ($key.GetValueNames() -contains 'Path') {
            $found = $key.GetValueKind('Path')
            # A plain REG_SZ stays one; anything else is written as Windows' default type.
            if ($found -eq [Microsoft.Win32.RegistryValueKind]::String) { $kind = $found }
        }
        # Changed as little as possible: an entry appended, or the matching entries taken
        # out, everything else (order, empty entries) as it was.
        $entries = @($current -split ';')
        $present = @($entries | Where-Object { $_.Trim() -ne '' -and (Same-Folder $_ $folder) })
        if ($add) {
            if ($present.Count -gt 0) {
                Write-Output "$folder is on the PATH already"
                return
            }
            $updated = if ($current.Trim() -eq '') { $folder } else { $current.TrimEnd(';') + ';' + $folder }
        } else {
            if ($present.Count -eq 0) {
                Write-Output "$folder is not on the PATH"
                return
            }
            $updated = (@($entries | Where-Object { $_.Trim() -eq '' -or -not (Same-Folder $_ $folder) })) -join ';'
        }
        $key.SetValue('Path', $updated, $kind)
        if ($add) { Write-Output "Added $folder to the PATH" } else { Write-Output "Removed $folder from the PATH" }
    } finally {
        $key.Close()
    }
}

function Install-Browser([string]$bt, [string]$log, [string]$which) {
    if (-not (Test-Path -LiteralPath $bt -PathType Leaf)) { throw "$bt is missing" }
    $arguments = @('browser', 'install', '--system')
    if ($which -ne 'full') { $arguments += '--headless-only' }
    $stamp = Get-Date -Format 'yyyy-MM-dd HH:mm:ss'
    Add-Content -LiteralPath $log -Encoding UTF8 -Value "----- bt $($arguments -join ' ') ($stamp)"
    # Native standard error becomes error records with "2>&1"; with Stop they would end the
    # script at bt's first progress line.
    $ErrorActionPreference = 'Continue'
    & $bt @arguments 2>&1 | ForEach-Object {
        $line = "$_"
        Add-Content -LiteralPath $log -Encoding UTF8 -Value $line
        # Straight to standard output: the function's own output is its result.
        [Console]::Out.WriteLine($line)
    }
    $status = $LASTEXITCODE
    Add-Content -LiteralPath $log -Encoding UTF8 -Value "----- exit status $status"
    return $status
}

try {
    switch ($Action) {
        'path-add' { Edit-MachinePath $First $true; exit 0 }
        'path-remove' { Edit-MachinePath $First $false; exit 0 }
        'browser-install' {
            exit ([int](Install-Browser $First $Second $Third))
        }
        default { throw "unknown action $Action" }
    }
} catch {
    Write-Output "error: $($_.Exception.Message)"
    exit 1
}
