#Requires -Version 7.4
param([string]$RepoRoot = (Split-Path -Parent $PSScriptRoot))

$ErrorActionPreference = 'Stop'
foreach ($contract in @('native-confirmation-token', 'native-install-plan-cancel', 'native-change-plan', 'native-web-service', 'native-php-ini', 'native-php-extension', 'native-client-update')) {
    $schema = Join-Path $RepoRoot "crates/application/schema/$contract.schema.json"
    $fixturePath = Join-Path $RepoRoot "crates/application/schema/fixtures/$contract.cases.json"
    $cases = Get-Content -LiteralPath $fixturePath -Raw | ConvertFrom-Json -AsHashtable
    $validJson = $cases.valid | ConvertTo-Json -Depth 10 -Compress
    if (-not (Test-Json -Json $validJson -SchemaFile $schema)) {
        throw "$contract shape fixture does not match its schema."
    }

    $validVariants = @{}
    foreach ($variant in $cases.variants) {
        if ($variant.ContainsKey('value')) {
            $value = $variant.value
        } else {
            $value = $validJson | ConvertFrom-Json -AsHashtable
            foreach ($key in $variant.set.Keys) { $value[$key] = $variant.set[$key] }
            foreach ($key in $variant.remove) { $value.Remove($key) }
        }
        $variantJson = ConvertTo-Json -InputObject $value -Depth 10 -Compress
        if (-not (Test-Json -Json $variantJson -SchemaFile $schema)) {
            throw "$contract rejected valid fixture: $($variant.name)"
        }
        $validVariants.Add($variant.name, $variantJson)
    }
    foreach ($case in $cases.invalid) {
        $baseJson = $validJson
        if ($case.ContainsKey('variant')) {
            if (-not $validVariants.ContainsKey($case.variant)) {
                throw "$contract invalid fixture references an unknown variant: $($case.name)"
            }
            $baseJson = $validVariants[$case.variant]
        }
        if ($case.ContainsKey('value')) {
            $value = $case.value
        } else {
            $value = $baseJson | ConvertFrom-Json -AsHashtable
            $target = if ($case.ContainsKey('within')) { $value[$case.within] } else { $value }
            if ($case.ContainsKey('remove')) { $target.Remove($case.remove) }
            if ($case.ContainsKey('set')) {
                foreach ($key in $case.set.Keys) { $target[$key] = $case.set[$key] }
            }
        }
        $json = ConvertTo-Json -InputObject $value -Depth 10 -Compress
        if (Test-Json -Json $json -SchemaFile $schema -ErrorAction SilentlyContinue) {
            throw "$contract schema accepted invalid fixture: $($case.name)"
        }
    }

    # Nonce bounds matter before lookup; fixtures contain no usable credentials.
    $negativeCount = $cases.invalid.Count
    if ($contract -eq 'native-confirmation-token') {
        $longNonce = $validJson | ConvertFrom-Json -AsHashtable
        $longNonce.value = 'x' * 129
        if (Test-Json -Json ($longNonce | ConvertTo-Json) -SchemaFile $schema -ErrorAction SilentlyContinue) {
            throw 'Native confirmation schema accepted an oversized nonce.'
        }
        $negativeCount++
    }
    Write-Output "Validated $contract schema: $(1 + $cases.variants.Count) valid shapes / $negativeCount invalid shapes. Authorization is verified separately by application tests."
}
