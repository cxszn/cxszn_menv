[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$PreviousInstallerPath,
    [Parameter(Mandatory = $true)][string]$CurrentInstallerPath
)

$ErrorActionPreference = 'Stop'
$previous = [System.IO.Path]::GetFullPath($PreviousInstallerPath)
$current = [System.IO.Path]::GetFullPath($CurrentInstallerPath)
foreach ($installer in @($previous, $current)) {
    if (-not (Test-Path -LiteralPath $installer -PathType Leaf)) {
        throw "Installer does not exist: $installer"
    }
}
$composerPin = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot '../../catalog/manifests/composer-official.json') | ConvertFrom-Json

$installRoot = Join-Path $env:TEMP ('cxszn-menv-upgrade-smoke-' + [guid]::NewGuid().ToString('N'))
$currentExecutable = Join-Path $installRoot 'bin\cxszn-menv.exe'
$uninstaller = Join-Path $installRoot 'uninstall.exe'
$installedFiles = @(
    'MEnv.exe', 'bin\cxszn-menv.exe', 'bin\composer.phar', 'uninstall.exe',
    'docs\README.zh-CN.md', 'docs\windows-preview.zh-CN.md', 'docs\THIRD-PARTY-NOTICES.md'
)
$legacyFiles = @('cxszn-menv.exe', 'composer.phar', 'README.zh-CN.md', 'windows-preview.zh-CN.md', 'THIRD-PARTY-NOTICES.md')
$userFiles = @('env\php\fixture\keep.txt', 'keep-user.txt', 'bin\keep-user.txt', 'docs\keep-user.txt')
$userContents = 'installer-upgrade-smoke fixture'
$previousLocalAppData = $env:LOCALAPPDATA
$results = [ordered]@{ previous = $null; current = $null; ok = $false }
New-Item -ItemType Directory -Path $installRoot | Out-Null

function Assert-UserFiles([string]$Stage) {
    foreach ($file in $userFiles) {
        $path = Join-Path $installRoot $file
        if (-not (Test-Path -LiteralPath $path -PathType Leaf) -or (Get-Content -LiteralPath $path -Raw) -cne $userContents) {
            throw "$Stage removed or changed $file."
        }
    }
}

try {
    foreach ($stage in @(
        @{ name = 'previous'; path = $previous },
        @{ name = 'current'; path = $current }
    )) {
        $installerProcess = Start-Process -FilePath $stage.path -ArgumentList @('/S', "/D=$installRoot") -Wait -PassThru
        if ($installerProcess.ExitCode -ne 0) {
            throw "$($stage.name) installer exited with code $($installerProcess.ExitCode)."
        }
        $executable = $currentExecutable
        if ($stage.name -eq 'previous' -and -not (Test-Path -LiteralPath $executable -PathType Leaf)) {
            $executable = Join-Path $installRoot 'cxszn-menv.exe'
        }
        if (-not (Test-Path -LiteralPath $executable -PathType Leaf)) {
            throw "Installed executable was not found after $($stage.name) install."
        }
        if ($stage.name -eq 'current') {
            foreach ($file in $installedFiles) {
                if (-not (Test-Path -LiteralPath (Join-Path $installRoot $file) -PathType Leaf)) {
                    throw "The current installer did not install $file."
                }
            }
            foreach ($file in $legacyFiles) {
                if (Test-Path -LiteralPath (Join-Path $installRoot $file)) {
                    throw "The current installer left $file in the install root."
                }
            }
            $composer = Get-Item -LiteralPath (Join-Path $installRoot 'bin\composer.phar')
            if ($composer.Length -ne $composerPin.size_bytes -or (Get-FileHash -LiteralPath $composer.FullName).Hash -ine $composerPin.sha256) {
                throw "The upgraded Composer PHAR does not match the pinned version $($composerPin.version)."
            }
            Assert-UserFiles 'The current installer'
        }
        try {
            $env:LOCALAPPDATA = Join-Path $installRoot 'smoke-localappdata'
            $doctorText = @(& $executable doctor --json 2>&1) -join "`n"
        }
        finally { $env:LOCALAPPDATA = $previousLocalAppData }
        $doctor = $doctorText | ConvertFrom-Json
        if ($doctor.ok -ne $true) {
            throw "$($stage.name) release doctor returned ok=false."
        }
        $results[$stage.name] = [ordered]@{
            installer_exit = $installerProcess.ExitCode
            doctor_ok = $doctor.ok
            executable = $executable
        }
        if ($stage.name -eq 'previous') {
            foreach ($file in $userFiles) {
                $path = Join-Path $installRoot $file
                New-Item -ItemType Directory -Path (Split-Path -Parent $path) -Force | Out-Null
                Set-Content -LiteralPath $path -Value $userContents -NoNewline
            }
        }
    }

    if (-not (Test-Path -LiteralPath $uninstaller -PathType Leaf)) {
        throw 'Uninstaller was not found after upgrade.'
    }
    $uninstallerProcess = Start-Process -FilePath $uninstaller -ArgumentList '/S' -Wait -PassThru
    $results.uninstaller_exit = $uninstallerProcess.ExitCode
    if ($uninstallerProcess.ExitCode -ne 0) {
        throw "Uninstaller exited with code $($uninstallerProcess.ExitCode)."
    }
    foreach ($file in $installedFiles) {
        if (Test-Path -LiteralPath (Join-Path $installRoot $file)) {
            throw "The uninstaller left $file."
        }
    }
    Assert-UserFiles 'The uninstaller'
    $results.ok = $true
    $results.install_root = $installRoot
    $results.preserved_files = $userFiles
    $results | ConvertTo-Json -Depth 5 -Compress
}
catch {
    $results.ok = $false
    $results.error = $_.Exception.Message
    $results.install_root = $installRoot
    $results | ConvertTo-Json -Depth 5 -Compress
    exit 1
}
