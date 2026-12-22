<#
.SYNOPSIS
  Install / upgrade / uninstall checks for Sky's Windows installers (NSIS and MSI).

.DESCRIPTION
  lifecycle-windows.ps1 -OldSetup OLD-setup.exe -NewSetup NEW-setup.exe [-OldMsi OLD.msi -NewMsi NEW.msi] [-Report report.md]

  Runs silently, needs a Windows desktop session (GitHub's windows runners have one) and, for
  the per-machine MSI, administrator rights. Every check prints PASS, FAIL or SKIP with the
  reason; a check that cannot run is never reported as a pass. Exit status is 1 if any check
  failed. Meant for throw-away CI machines: it uninstalls any Sky it finds before it starts.
#>
param(
  [Parameter(Mandatory = $true)][string]$OldSetup,
  [Parameter(Mandatory = $true)][string]$NewSetup,
  [string]$OldMsi = "",
  [string]$NewMsi = "",
  [string]$Report = ""
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$Results = New-Object System.Collections.Generic.List[object]
$script:Failed = 0
$Identifier = "dev.sky.desktop"
$DataRoots = @((Join-Path $env:APPDATA $Identifier), (Join-Path $env:LOCALAPPDATA $Identifier))
$RunKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"

function Record([string]$Status, [string]$Name, [string]$Detail = "") {
  $Results.Add([pscustomobject]@{ Status = $Status; Name = $Name; Detail = $Detail })
  $line = "{0,-5} {1}" -f $Status, $Name
  if ($Detail) { $line += "  ($Detail)" }
  Write-Host $line
  if ($Status -eq "FAIL") { $script:Failed++ }
}

function Check([string]$Name, [scriptblock]$Test) {
  try {
    $ok = & $Test
    if ($ok) { Record PASS $Name } else { Record FAIL $Name "condition was false" }
  } catch {
    Record FAIL $Name $_.Exception.Message
  }
}

# Uninstall entries named "Sky" (NSIS writes one under HKCU, the MSI one under HKLM).
# PowerShell unrolls what a function returns (none becomes $null, one becomes the bare object),
# so callers that count or index must wrap the call: @(Get-SkyEntries).
function Get-SkyEntries {
  $paths = @(
    "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*",
    "HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*",
    "HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*"
  )
  Get-ItemProperty -Path $paths -ErrorAction SilentlyContinue | Where-Object {
    $_.PSObject.Properties.Name -contains "DisplayName" -and $_.DisplayName -eq "Sky"
  }
}

function Get-SkyExe([object]$Entry) {
  $folders = @()
  if ($Entry.PSObject.Properties.Name -contains "InstallLocation" -and $Entry.InstallLocation) {
    $folders += $Entry.InstallLocation.Trim('"')
  }
  if ($Entry.PSObject.Properties.Name -contains "UninstallString" -and $Entry.UninstallString -notmatch "MsiExec") {
    $folders += Split-Path -Parent ($Entry.UninstallString.Trim('"'))
  }
  $folders += (Join-Path $env:LOCALAPPDATA "Sky"), (Join-Path $env:ProgramFiles "Sky")
  foreach ($folder in $folders) {
    if (-not (Test-Path $folder)) { continue }
    $exe = Get-ChildItem -Path $folder -Filter *.exe -File |
      Where-Object { $_.Name -notmatch "^(uninstall|unins)" } |
      Select-Object -First 1 -ExpandProperty FullName
    if ($exe) { return $exe }
  }
  return $null
}

# Starts Sky and reports whether it is still running after $Seconds.
function Test-Starts([string]$Exe, [int]$Seconds = 10) {
  $p = Start-Process -FilePath $Exe -PassThru
  Start-Sleep -Seconds $Seconds
  $alive = -not $p.HasExited
  if ($alive) { Stop-Process -Id $p.Id -Force; Start-Sleep -Seconds 2 }
  Get-Process -Name ([IO.Path]::GetFileNameWithoutExtension($Exe)) -ErrorAction SilentlyContinue | Stop-Process -Force
  return $alive
}

function Find-Database {
  foreach ($root in $DataRoots) {
    $db = Join-Path $root "sky.db"
    if (Test-Path $db) { return $db }
  }
  return $null
}

function Wait-Until([scriptblock]$Condition, [int]$Seconds = 90) {
  $deadline = (Get-Date).AddSeconds($Seconds)
  while ((Get-Date) -lt $deadline) {
    if (& $Condition) { return $true }
    Start-Sleep -Seconds 2
  }
  return [bool](& $Condition)
}

function Set-LoginItem([string]$Exe) {
  if (-not (Test-Path $RunKey)) { New-Item -Path $RunKey -Force | Out-Null }
  Set-ItemProperty -Path $RunKey -Name "Sky" -Value "`"$Exe`" --autostart"
}

function Test-LoginItem {
  (Test-Path $RunKey) -and ((Get-Item -Path $RunKey).GetValueNames() -contains "Sky")
}

function Remove-AnySky {
  foreach ($e in Get-SkyEntries) {
    if ($e.UninstallString -match "MsiExec") {
      Start-Process msiexec.exe -ArgumentList "/x", $e.PSChildName, "/qn" -Wait | Out-Null
    } else {
      Start-Process -FilePath ($e.UninstallString.Trim('"')) -ArgumentList "/S" -Wait | Out-Null
    }
  }
  Wait-Until { @(Get-SkyEntries).Count -eq 0 } 60 | Out-Null
  # WebView2 helper processes can hold files for a moment after the app has ended.
  $gone = Wait-Until {
    foreach ($root in $DataRoots) { Remove-Item -Recurse -Force $root -ErrorAction SilentlyContinue }
    -not ($DataRoots | Where-Object { Test-Path $_ })
  } 30
  if (-not $gone) { throw "could not remove the data folders of an earlier run" }
}

function Install-Nsis([string]$Setup) {
  $p = Start-Process -FilePath $Setup -ArgumentList "/S" -Wait -PassThru
  if ($p.ExitCode -ne 0) { throw "installer exit code $($p.ExitCode)" }
  return $true
}

function Install-Msi([string]$Msi, [string]$Log) {
  $p = Start-Process msiexec.exe -ArgumentList "/i", "`"$Msi`"", "/qn", "/norestart", "/l*v", "`"$Log`"" -Wait -PassThru
  if ($p.ExitCode -ne 0) { throw "msiexec exit code $($p.ExitCode), log $Log" }
  return $true
}

$OldSetup = (Resolve-Path $OldSetup).Path
$NewSetup = (Resolve-Path $NewSetup).Path
$OldVersion = (Get-Item $OldSetup).Name -replace '^Sky-(.+)-windows-.*$', '$1'
$NewVersion = (Get-Item $NewSetup).Name -replace '^Sky-(.+)-windows-.*$', '$1'
$Work = Join-Path $env:RUNNER_TEMP "sky-lifecycle"
if (-not $env:RUNNER_TEMP) { $Work = Join-Path $env:TEMP "sky-lifecycle" }
New-Item -ItemType Directory -Force -Path $Work | Out-Null

# An unexpected error outside a check counts as a failure, and the report is still written.
try {
  Remove-AnySky

  Write-Host "== NSIS: first installation (per user, no administrator rights needed) =="
  Check "old installer runs silently ($OldVersion)" { Install-Nsis $OldSetup }
  $entries = @(Get-SkyEntries)
  Check "one uninstall entry, under HKCU" { $entries.Count -eq 1 -and $entries[0].PSPath -like "*HKEY_CURRENT_USER*" }
  Check "uninstall entry shows $OldVersion" { $entries.Count -eq 1 -and $entries[0].DisplayVersion -eq $OldVersion }
  $exe = if ($entries.Count -ge 1) { Get-SkyExe $entries[0] } else { $null }
  Check "program installed below the user's profile" { $exe -and $exe.StartsWith($env:LOCALAPPDATA, [StringComparison]::OrdinalIgnoreCase) }
  if ($exe) {
    Check "app starts and stays up for 10 s" { Test-Starts $exe 10 }
    Check "first start created the database" { [bool](Find-Database) }
  } else {
    Record SKIP "app start" "no program found"
  }
  $db = Find-Database
  if ($db) { Set-Content -Path (Join-Path (Split-Path $db) "user-file.txt") -Value "keep-me" }

  Write-Host "== NSIS: upgrade =="
  Check "new installer upgrades in place ($OldVersion -> $NewVersion)" { Install-Nsis $NewSetup }
  $entries = @(Get-SkyEntries)
  Check "still exactly one uninstall entry" { $entries.Count -eq 1 }
  Check "uninstall entry shows $NewVersion" { $entries.Count -eq 1 -and $entries[0].DisplayVersion -eq $NewVersion }
  Check "upgrade keeps user data" {
    $db -and ((Get-Content (Join-Path (Split-Path $db) "user-file.txt") -ErrorAction SilentlyContinue) -eq "keep-me")
  }
  $exe = if ($entries.Count -ge 1) { Get-SkyExe $entries[0] } else { $null }
  if ($exe) { Check "app starts after the upgrade" { Test-Starts $exe 8 } } else { Record SKIP "app start after upgrade" "no program found" }

  Write-Host "== NSIS: maintenance commands and uninstall =="
  if ($exe) {
    Set-LoginItem $exe
    Check "--purge-user-data without --yes changes nothing" {
      $p = Start-Process -FilePath $exe -ArgumentList "--purge-user-data" -Wait -PassThru
      if ($p.ExitCode -eq 0) { throw "exit code 0" }
      [bool](Find-Database)
    }
    Check "--purge-user-data --yes removes data and config" {
      $p = Start-Process -FilePath $exe -ArgumentList "--purge-user-data", "--yes" -Wait -PassThru
      if ($p.ExitCode -ne 0) { throw "exit code $($p.ExitCode)" }
      -not (Find-Database)
    }
    # Put the login item back so the uninstaller hook is what removes it.
    Set-LoginItem $exe
    $uninstaller = @(Get-SkyEntries)[0].UninstallString.Trim('"')
    Check "silent uninstall" {
      Start-Process -FilePath $uninstaller -ArgumentList "/S" -Wait | Out-Null
      Wait-Until { -not (Test-Path $exe) -and @(Get-SkyEntries).Count -eq 0 } 90
    }
    Check "uninstall removed the login item (installer hook)" {
      -not (Test-LoginItem)
    }
  } else {
    Record SKIP "NSIS uninstall" "no program found"
  }
  Remove-AnySky

  Write-Host "== MSI: per-machine install, upgrade, uninstall =="
  if ($OldMsi -and $NewMsi) {
    $OldMsi = (Resolve-Path $OldMsi).Path
    $NewMsi = (Resolve-Path $NewMsi).Path
    Check "old MSI installs silently" { Install-Msi $OldMsi (Join-Path $Work "msi-old.log") }
    $entries = @(Get-SkyEntries)
    Check "MSI entry under HKLM shows $OldVersion" { $entries.Count -eq 1 -and $entries[0].PSPath -like "*HKEY_LOCAL_MACHINE*" -and $entries[0].DisplayVersion -eq $OldVersion }
    $exe = if ($entries.Count -ge 1) { Get-SkyExe $entries[0] } else { $null }
    # The per-user install above is gone, but what it left in the registry must not pull the
    # per-machine install into the user's profile.
    Check "program installed below Program Files" {
      if (-not $exe) { throw "no program found" }
      if (-not $exe.StartsWith($env:ProgramFiles, [StringComparison]::OrdinalIgnoreCase)) { throw "found $exe" }
      $true
    }
    if ($exe) { Check "app starts (MSI)" { Test-Starts $exe 10 } }
    Check "new MSI upgrades silently (major upgrade)" { Install-Msi $NewMsi (Join-Path $Work "msi-new.log") }
    $entries = @(Get-SkyEntries)
    Check "after the upgrade exactly one entry, $NewVersion" { $entries.Count -eq 1 -and $entries[0].DisplayVersion -eq $NewVersion }
    $exe = if ($entries.Count -ge 1) { Get-SkyExe $entries[0] } else { $null }
    if ($exe) { Check "app starts after the MSI upgrade" { Test-Starts $exe 8 } }
    Check "silent MSI uninstall removes the program" {
      $p = Start-Process msiexec.exe -ArgumentList "/x", "`"$NewMsi`"", "/qn", "/norestart" -Wait -PassThru
      if ($p.ExitCode -ne 0) { throw "msiexec exit code $($p.ExitCode)" }
      @(Get-SkyEntries).Count -eq 0 -and -not ($exe -and (Test-Path $exe))
    }
  } else {
    Record SKIP "MSI install, upgrade, uninstall" "no -OldMsi/-NewMsi given"
  }
  Remove-AnySky
} catch {
  Record FAIL "script ran to the end" "$($_.Exception.Message) (line $($_.InvocationInfo.ScriptLineNumber))"
}

$passed = @($Results | Where-Object Status -eq "PASS").Count
$skipped = @($Results | Where-Object Status -eq "SKIP").Count
Write-Host ""
Write-Host "passed: $passed  failed: $($script:Failed)  skipped: $skipped"
if ($Report) {
  $lines = @("| Result | Check | Detail |", "|---|---|---|")
  foreach ($r in $Results) { $lines += "| $($r.Status) | $($r.Name) | $($r.Detail -replace '\|', '\|') |" }
  $lines += ""
  $lines += "Passed $passed, failed $($script:Failed), skipped $skipped. Old: $OldVersion, new: $NewVersion."
  Set-Content -Path $Report -Value $lines -Encoding utf8
}
if ($script:Failed -gt 0) { exit 1 }
exit 0
