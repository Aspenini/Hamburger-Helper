# Builds the portable zip and the installer into target/dist
[script("powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File")]
[extension(".ps1")]
build:
    $ErrorActionPreference = 'Stop'

    $iscc = @(
        (Get-Command iscc -ErrorAction SilentlyContinue).Source
        foreach ($root in "$env:LOCALAPPDATA\Programs", ${env:ProgramFiles(x86)}, $env:ProgramFiles) {
            foreach ($version in 7, 6) { "$root\Inno Setup $version\ISCC.exe" }
        }
    ) | Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
    if (-not $iscc) {
        Write-Host 'The installer needs Inno Setup. Install it with: winget install JRSoftware.InnoSetup'
        exit 1
    }

    cargo build --release --locked
    if ($LASTEXITCODE) { exit $LASTEXITCODE }
    $version = ((cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).packages | Where-Object name -eq 'hamburger-helper').version

    if (Test-Path target\dist) { Remove-Item target\dist -Recurse -Force }
    $null = New-Item target\dist -ItemType Directory
    Compress-Archive target\release\hamburger-helper.exe, LICENSE.txt, THIRD_PARTY_NOTICES.txt "target\dist\HamburgerHelper-$version-portable.zip"
    & $iscc /Qp "/DAppVersion=$version" installer.iss
    if ($LASTEXITCODE) { exit $LASTEXITCODE }

    Get-ChildItem target\dist | ForEach-Object { '{0}  ({1:N1} MB)' -f $_.FullName, ($_.Length / 1MB) }
