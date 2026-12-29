# Builds dist\raw-developer-<version>-windows-x64.msi. Needs the WiX Toolset 3.
#
# Signing is optional: SIGN_THUMBPRINT selects a code signing certificate from the certificate
# store. Without it Windows SmartScreen warns at the first start.
$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "..\..")
$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.*)"' | Select-Object -First 1).Matches.Groups[1].Value
$name = "raw-developer-$version-windows-x64"

function Invoke-Checked($program, $arguments) {
    & $program @arguments
    if ($LASTEXITCODE -ne 0) { throw "$program failed" }
}

function Add-Signature($file) {
    if ($env:SIGN_THUMBPRINT) {
        Invoke-Checked signtool @("sign", "/sha1", $env:SIGN_THUMBPRINT, "/fd", "sha256",
            "/tr", "http://timestamp.digicert.com", "/td", "sha256", $file)
    }
}

# The program must run without the Visual C++ Redistributable.
$env:RUSTFLAGS = "-C target-feature=+crt-static"
Invoke-Checked cargo @("build", "--profile", "dist", "--locked", "-p", "rd-app", "-p", "rd-cli",
    "-p", "rd-mcp")
Add-Signature "target\dist\raw-developer.exe"
Add-Signature "target\dist\raw-developer-cli.exe"
Add-Signature "target\dist\raw-developer-mcp.exe"

$wix = if ($env:WIX) { Join-Path $env:WIX "bin\" } else { "" }
New-Item -ItemType Directory -Force dist, target\package | Out-Null
Invoke-Checked "${wix}candle.exe" @("-arch", "x64", "-dVersion=$version", "-out", "target\package\main.wixobj",
    "packaging\windows\main.wxs")
Invoke-Checked "${wix}light.exe" @("-out", "dist\$name.msi", "target\package\main.wixobj")
Add-Signature "dist\$name.msi"
Write-Output "dist\$name.msi"
