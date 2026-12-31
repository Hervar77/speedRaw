# Builds dist\speedraw-windows-x64.msi. Needs the WiX Toolset 3.
#
# Signing is optional: SIGN_THUMBPRINT selects a code signing certificate from the certificate
# store. Without it Windows SmartScreen warns at the first start.
$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "..\..")
$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.*)"' | Select-Object -First 1).Matches.Groups[1].Value
# Without the version, so that links to the latest release always fit (see website/build.py).
$installer = "dist\speedraw-windows-x64.msi"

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
Add-Signature "target\dist\speedraw.exe"
Add-Signature "target\dist\speedraw-cli.exe"
Add-Signature "target\dist\speedraw-mcp.exe"

# The program for AI features. ONNX Runtime comes ready-made and expects the shared Visual C++
# runtime, so it is built separately without the setting above and gets the runtime as files.
Remove-Item Env:RUSTFLAGS
Invoke-Checked cargo @("build", "--profile", "dist", "--locked", "-p", "rd-ai-helper", "--target-dir", "target\ai")
$ai = "target\package\ai"
if (Test-Path $ai) { Remove-Item -Recurse -Force $ai }
New-Item -ItemType Directory -Force dist, $ai | Out-Null
Copy-Item "target\ai\dist\speedraw-ai.exe" $ai
Add-Signature "$ai\speedraw-ai.exe"
# The build of ONNX Runtime places its libraries next to the program.
$libraries = @(Get-ChildItem "target\ai\dist\*.dll")
if ($libraries.Name -notcontains "webgpu_dawn.dll") { throw "webgpu_dawn.dll is missing" }
$libraries | ForEach-Object { Copy-Item $_.FullName $ai }

$vswhere = Join-Path ${env:ProgramFiles(x86)} "Microsoft Visual Studio\Installer\vswhere.exe"
$studio = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (-not $studio) { throw "Visual Studio Build Tools with C++ not found" }
function Get-Latest($pattern) {
    $found = Get-ChildItem $pattern | Sort-Object { [version]([regex]::Match($_.FullName, "MSVC\\([\d.]+)").Groups[1].Value) }
    if (-not $found) { throw "$pattern not found" }
    @($found)[-1].FullName
}
$runtime = Get-Latest "$studio\VC\Redist\MSVC\[0-9]*\x64\Microsoft.VC*.CRT"
Copy-Item "$runtime\*.dll" $ai

# Build computers have many libraries installed, those of users do not.
$dumpbin = Get-Latest "$studio\VC\Tools\MSVC\[0-9]*\bin\Hostx64\x64\dumpbin.exe"
$shipped = @(Get-ChildItem $ai).Name
foreach ($file in Get-ChildItem $ai) {
    $needed = & $dumpbin /nologo /dependents $file.FullName |
        ForEach-Object { if ($_ -match "^\s+(\S+\.dll)\s*$") { $Matches[1] } }
    if ($LASTEXITCODE -ne 0) { throw "dumpbin failed" }
    foreach ($library in $needed) {
        if ($shipped -contains $library -or $library -match "^(api|ext)-ms-") { continue }
        $runtimeFile = $library -match "^(msvcp|vcruntime|concrt|vccorlib)"
        if ($runtimeFile -or -not (Test-Path "$env:SystemRoot\System32\$library")) {
            throw "$($file.Name) needs $library, which is not in the installer"
        }
    }
}
# Ends by itself without any requests.
"" | & "$ai\speedraw-ai.exe" --models "target\package" --cpu
if ($LASTEXITCODE -ne 0) { throw "speedraw-ai.exe does not start" }

# Which libraries there are depends on the version of ONNX Runtime, so the list is written here.
$components = @(Get-ChildItem $ai -File) | ForEach-Object { $i = 0 } {
    "      <Component Id=`"Ai$i`" Guid=`"*`" Win64=`"yes`"><File Id=`"AiFile$i`" Name=`"$($_.Name)`" Source=`"$ai\$($_.Name)`" KeyPath=`"yes`" /></Component>"
    $i++
}
@"
<?xml version="1.0" encoding="UTF-8"?>
<Wix xmlns="http://schemas.microsoft.com/wix/2006/wi">
  <Fragment>
    <ComponentGroup Id="Ai" Directory="INSTALLFOLDER">
$($components -join "`n")
    </ComponentGroup>
  </Fragment>
</Wix>
"@ | Set-Content -Encoding ascii "target\package\ai.wxs"

$wix = if ($env:WIX) { Join-Path $env:WIX "bin\" } else { "" }
Invoke-Checked "${wix}candle.exe" @("-arch", "x64", "-dVersion=$version", "-out", "target\package\main.wixobj",
    "packaging\windows\main.wxs")
Invoke-Checked "${wix}candle.exe" @("-arch", "x64", "-out", "target\package\ai.wixobj", "target\package\ai.wxs")
Invoke-Checked "${wix}light.exe" @("-spdb", "-out", $installer, "target\package\main.wixobj", "target\package\ai.wixobj")
Add-Signature $installer
Write-Output $installer
