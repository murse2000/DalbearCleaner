param(
    [Parameter(Mandatory = $true)][string]$Tag,
    [string]$OutFile = "release-notes.md",
    [string]$Repo = "murse2000/DalbearCleaner"
)

$ErrorActionPreference = "Stop"

$manual = Join-Path "docs/releases" "$Tag.md"
if (Test-Path $manual) {
    $manualText = [System.IO.File]::ReadAllText((Resolve-Path $manual).Path)
    [System.IO.File]::WriteAllText($OutFile, $manualText, (New-Object System.Text.UTF8Encoding($false)))
    Write-Host "Using manual release notes: $manual"
    exit 0
}

$prev = $null
$output = & git describe --tags --abbrev=0 "$Tag^" 2>$null
if ($LASTEXITCODE -eq 0 -and $output) {
    $prev = ($output | Select-Object -First 1).Trim()
}
if (-not $prev) {
    $tags = & git tag --sort=-v:refname | Where-Object { $_ -ne $Tag }
    if ($tags) { $prev = ($tags | Select-Object -First 1).Trim() }
}

if ($prev) {
    $range = "$prev..$Tag"
    $compare = "https://github.com/$Repo/compare/$prev...$Tag"
} else {
    $range = $Tag
    $compare = "https://github.com/$Repo/releases/tag/$Tag"
}

$features = New-Object System.Collections.Generic.List[string]
$fixes = New-Object System.Collections.Generic.List[string]
$improvements = New-Object System.Collections.Generic.List[string]
$others = New-Object System.Collections.Generic.List[string]

$log = & git log --no-merges --pretty=format:"%h%x09%s" $range
foreach ($line in $log) {
    if (-not $line) { continue }
    $parts = $line -split "`t", 2
    $hash = $parts[0]
    $subject = if ($parts.Length -gt 1) { $parts[1] } else { $parts[0] }
    if ($subject -match '^chore\(release\): bump version') { continue }

    $category = "others"
    $text = $subject
    if ($subject -match '^(feat|fix|perf|refactor|docs|test|ci|build|style|chore)(\(([^)]+)\))?!?:\s*(.+)$') {
        $type = $Matches[1]
        $scope = $Matches[3]
        $desc = $Matches[4]
        if ($type -eq 'feat') { $category = "features" }
        elseif ($type -eq 'fix') { $category = "fixes" }
        elseif ($type -eq 'perf' -or $type -eq 'refactor') { $category = "improvements" }
        if ($scope) { $text = "**${scope}**: $desc" } else { $text = $desc }
    }
    $entry = "- $text (``$hash``)"
    switch ($category) {
        "features" { $features.Add($entry) }
        "fixes" { $fixes.Add($entry) }
        "improvements" { $improvements.Add($entry) }
        default { $others.Add($entry) }
    }
}

$sections = [ordered]@{
    "새 기능" = $features
    "수정" = $fixes
    "개선" = $improvements
    "기타" = $others
}
$out = New-Object System.Collections.Generic.List[string]
foreach ($name in $sections.Keys) {
    $list = $sections[$name]
    if ($list.Count -eq 0) { continue }
    if ($out.Count -gt 0) { $out.Add("") }
    $out.Add("## $name")
    $out.Add("")
    foreach ($item in $list) { $out.Add($item) }
}
if ($out.Count -gt 0) { $out.Add("") }
$out.Add("**전체 변경**: $compare")
$content = ($out -join "`n") + "`n"
[System.IO.File]::WriteAllText($OutFile, $content, (New-Object System.Text.UTF8Encoding($false)))
Write-Host "Release notes written to $OutFile ($prev -> $Tag)"
