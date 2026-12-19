[CmdletBinding()]
param(
    [string]$NsisDirectory = (Join-Path $PSScriptRoot '..\..\target\x86_64-pc-windows-msvc\release\nsis\x64')
)

$ErrorActionPreference = 'Stop'
$script = Get-Content -LiteralPath (Join-Path $NsisDirectory 'installer.nsi') -Raw -Encoding utf8
$languages = [regex]::Matches($script, '(?m)^!insertmacro MUI_LANGUAGE "([^"]+)"') |
    ForEach-Object { $_.Groups[1].Value }
if ($languages[0] -ne 'SimpChinese' -or 'English' -notin $languages) {
    throw "Expected Simplified Chinese first and English available. Found $($languages -join ', ')."
}
if (!$script.Contains('!define DISPLAYLANGUAGESELECTOR "false"')) {
    throw 'The installer should choose the Windows UI language without a separate prompt.'
}
foreach ($language in 'SimpChinese', 'English') {
    if (!$script.Contains("\$language.nsh" + '"')) {
        throw "The generated installer does not include the $language messages."
    }
}
$english = Get-Content -LiteralPath (Join-Path $NsisDirectory 'English.nsh') -Encoding utf8
$chinese = Get-Content -LiteralPath (Join-Path $NsisDirectory 'SimpChinese.nsh') -Encoding utf8
foreach ($line in $english) {
    if ($line -match '^LangString\s+(\w+)\s') {
        $key = $Matches[1]
        if (!($chinese -match "^LangString\s+$key\s+.*[\u4e00-\u9fff]")) {
            throw "Missing Chinese translation for $key."
        }
    }
}
Write-Output "NSIS languages: $($languages -join ', '). Chinese messages match the English keys."
