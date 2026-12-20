$ErrorActionPreference = 'Stop'

$repository = 'DmitriyGolub/wick'
$installDir = if ($env:WICK_INSTALL_DIR) { $env:WICK_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA 'wick\bin' }
$tag = if ($env:WICK_VERSION) { $env:WICK_VERSION } else { (Invoke-RestMethod "https://api.github.com/repos/$repository/releases")[0].tag_name }
$name = 'wick-x86_64-pc-windows-msvc'
$base = "https://github.com/$repository/releases/download/$tag"

$workdir = Join-Path ([IO.Path]::GetTempPath()) ([Guid]::NewGuid())
New-Item -ItemType Directory $workdir | Out-Null
try {
    $archive = Join-Path $workdir "$name.zip"
    Invoke-WebRequest "$base/$name.zip" -OutFile $archive
    $expected = ((Invoke-WebRequest "$base/$name.zip.sha256").Content -split '\s+')[0]
    $actual = (Get-FileHash $archive -Algorithm SHA256).Hash
    if ($expected -ne $actual.ToLower()) { throw "wick: checksum mismatch for $name.zip" }
    Expand-Archive $archive -DestinationPath $workdir
    New-Item -ItemType Directory -Force $installDir | Out-Null
    Copy-Item (Join-Path $workdir "$name\wick.exe") $installDir -Force
} finally {
    Remove-Item -Recurse -Force $workdir
}

$userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
if (($userPath -split ';') -notcontains $installDir) {
    [Environment]::SetEnvironmentVariable('Path', "$userPath;$installDir", 'User')
    Write-Host "added $installDir to PATH, open a new terminal"
}
Write-Host "wick installed to $installDir\wick.exe"
