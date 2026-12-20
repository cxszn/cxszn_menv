[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$InstallerPath
)

$ErrorActionPreference = 'Stop'
$resolvedInstaller = [System.IO.Path]::GetFullPath($InstallerPath)
if (-not (Test-Path -LiteralPath $resolvedInstaller -PathType Leaf)) {
    throw "Installer does not exist: $resolvedInstaller"
}
$composerPin = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot '../../catalog/manifests/composer-official.json') | ConvertFrom-Json

$installRoot = Join-Path $env:TEMP ('cxszn-menv-installer-smoke-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $installRoot | Out-Null
$installerExit = $null
$uninstallerExit = $null
$doctorOk = $false
$uninstallerPath = Join-Path $installRoot 'uninstall.exe'
$installedExecutable = Join-Path $installRoot 'bin\cxszn-menv.exe'
$desktopExecutable = Join-Path $installRoot 'MEnv.exe'
$installedFiles = @(
    'MEnv.exe', 'bin\cxszn-menv.exe', 'bin\composer.phar', 'uninstall.exe',
    'docs\README.zh-CN.md', 'docs\windows-preview.zh-CN.md', 'docs\THIRD-PARTY-NOTICES.md'
)
$legacyFiles = @('cxszn-menv.exe', 'composer.phar', 'README.zh-CN.md', 'windows-preview.zh-CN.md', 'THIRD-PARTY-NOTICES.md')
$userFiles = @('env\php\fixture\keep.txt', 'keep-user.txt', 'bin\keep-user.txt', 'docs\keep-user.txt')
$userContents = 'installer-smoke fixture'
$previousLocalAppData = $env:LOCALAPPDATA

function Assert-ExecutableSubsystem([string]$Path, [int]$ExpectedSubsystem) {
    $reader = [IO.BinaryReader]::new([IO.File]::OpenRead($Path))
    try {
        $reader.BaseStream.Position = 0x3c
        $peOffset = $reader.ReadUInt32()
        # The Windows PE Subsystem field is 68 bytes into the optional header.
        $reader.BaseStream.Position = $peOffset + 24 + 68
        $subsystem = $reader.ReadUInt16()
        if ($subsystem -ne $ExpectedSubsystem) {
            throw "Expected subsystem $ExpectedSubsystem, found $subsystem in $Path."
        }
    }
    finally { $reader.Dispose() }
}

try {
    $installer = Start-Process -FilePath $resolvedInstaller -ArgumentList @('/S', "/D=$installRoot") -Wait -PassThru
    $installerExit = $installer.ExitCode
    if ($installerExit -ne 0) {
        throw "Installer exited with code $installerExit."
    }
    foreach ($file in $installedFiles) {
        if (-not (Test-Path -LiteralPath (Join-Path $installRoot $file) -PathType Leaf)) {
            throw "The installer did not install $file."
        }
    }
    foreach ($file in $legacyFiles) {
        if (Test-Path -LiteralPath (Join-Path $installRoot $file)) {
            throw "The installer put $file in the install root."
        }
    }
    Assert-ExecutableSubsystem $desktopExecutable 2
    Assert-ExecutableSubsystem $installedExecutable 3
    $composer = Get-Item -LiteralPath (Join-Path $installRoot 'bin\composer.phar')
    if ($composer.Length -ne $composerPin.size_bytes -or (Get-FileHash -LiteralPath $composer.FullName).Hash -ine $composerPin.sha256) {
        throw "The installed Composer PHAR does not match the pinned version $($composerPin.version)."
    }
    try {
        $env:LOCALAPPDATA = Join-Path $installRoot 'smoke-localappdata'
        $doctor = & $installedExecutable doctor --json 2>$null
    }
    finally { $env:LOCALAPPDATA = $previousLocalAppData }
    $doctorObject = $doctor | ConvertFrom-Json
    $doctorOk = [bool]$doctorObject.ok
    if (-not $doctorOk) {
        throw 'Installed release doctor returned ok=false.'
    }
    foreach ($file in $userFiles) {
        $path = Join-Path $installRoot $file
        New-Item -ItemType Directory -Path (Split-Path -Parent $path) -Force | Out-Null
        Set-Content -LiteralPath $path -Value $userContents -NoNewline
    }
    $uninstaller = Start-Process -FilePath $uninstallerPath -ArgumentList '/S' -Wait -PassThru
    $uninstallerExit = $uninstaller.ExitCode
    if ($uninstallerExit -ne 0) {
        throw "Uninstaller exited with code $uninstallerExit."
    }
    foreach ($file in $installedFiles) {
        if (Test-Path -LiteralPath (Join-Path $installRoot $file)) {
            throw "The uninstaller left $file."
        }
    }
    foreach ($file in $userFiles) {
        $path = Join-Path $installRoot $file
        if (-not (Test-Path -LiteralPath $path -PathType Leaf) -or (Get-Content -LiteralPath $path -Raw) -cne $userContents) {
            throw "The uninstaller removed or changed $file."
        }
    }
    [pscustomobject]@{
        ok = $true
        installer_exit = $installerExit
        doctor_ok = $doctorOk
        uninstaller_exit = $uninstallerExit
        install_root = $installRoot
        root_exists_after_uninstall = (Test-Path -LiteralPath $installRoot)
        preserved_files = $userFiles
    } | ConvertTo-Json -Compress
}
catch {
    [pscustomobject]@{
        ok = $false
        installer_exit = $installerExit
        doctor_ok = $doctorOk
        uninstaller_exit = $uninstallerExit
        install_root = $installRoot
        root_exists_after_uninstall = (Test-Path -LiteralPath $installRoot)
        error = $_.Exception.Message
    } | ConvertTo-Json -Compress
    exit 1
}
