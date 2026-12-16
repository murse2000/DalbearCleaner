param(
    [Parameter(Mandatory = $true)][string]$Tag,
    [string]$CargoToml = "Cargo.toml"
)

$ErrorActionPreference = "Stop"

$line = Select-String -Path $CargoToml -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
if (-not $line) {
    Write-Error "Could not read package version from $CargoToml"
    exit 1
}
$version = $line.Matches[0].Groups[1].Value
if ("v$version" -ne $Tag) {
    Write-Error "Tag $Tag does not match Cargo.toml version v$version"
    exit 1
}
Write-Host "Tag $Tag matches Cargo.toml version v$version"
