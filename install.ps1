# Installs (or replaces) OpenSchema on Windows from the latest GitHub release. In PowerShell:
#   irm https://raw.githubusercontent.com/mattia33011/open-schema/main/install.ps1 | iex
# It downloads the installer, checks it and runs it for the current user only, without administrator rights.
# Projects and settings are not touched. (ASCII only: Windows PowerShell 5.1 misreads anything else.)

function Install-OpenSchema {
  $ErrorActionPreference = 'Stop'
  $ProgressPreference = 'SilentlyContinue' # the progress bar makes downloads many times slower in 5.1
  [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

  $latest = 'https://github.com/mattia33011/open-schema/releases/latest/download'
  if (-not [Environment]::Is64BitOperatingSystem) { throw 'OpenSchema needs a 64-bit Windows.' }
  if (Get-Process -Name OpenSchema -ErrorAction SilentlyContinue) { throw 'OpenSchema is open: close it and try again.' }

  $tmp = Join-Path ([IO.Path]::GetTempPath()) ('openschema-' + [Guid]::NewGuid())
  New-Item -ItemType Directory -Path $tmp | Out-Null
  try {
    $sums = Join-Path $tmp 'SHA256SUMS'
    Invoke-WebRequest -UseBasicParsing "$latest/SHA256SUMS" -OutFile $sums
    $line = Get-Content $sums | Where-Object { $_ -like '*_x64-setup.exe' } | Select-Object -First 1
    if (-not $line) { throw 'The latest release has no Windows installer.' }
    $sum, $name = $line -split '\s+', 2

    Write-Host "Downloading $name"
    $setup = Join-Path $tmp $name
    Invoke-WebRequest -UseBasicParsing "$latest/$name" -OutFile $setup
    if ((Get-FileHash $setup -Algorithm SHA256).Hash -ne $sum) { throw 'The download is damaged: try again.' }

    Write-Host 'Installing'
    $run = Start-Process $setup -ArgumentList '/S' -Wait -PassThru
    if ($run.ExitCode -ne 0) { throw "The installer failed (code $($run.ExitCode))." }
    Write-Host 'Installed. Open OpenSchema from the Start menu.'
  } finally {
    Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
  }
}

Install-OpenSchema
