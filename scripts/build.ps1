param([switch]$Release, [switch]$LocalBuild)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false)
$OutputEncoding = [Console]::OutputEncoding
# Rust canonical paths use verbatim prefixes, which Windows PowerShell 5.1
# cannot pass through its provider-based Join-Path / Split-Path operations.
function Convert-BuildPath([string]$Path) {
    if ($Path.StartsWith('\\?\UNC\')) { return '\\' + $Path.Substring(8) }
    if ($Path.StartsWith('\\?\')) { return $Path.Substring(4) }
    return $Path
}
$projectRoot = Split-Path (Convert-BuildPath $PSScriptRoot) -Parent
if (-not $LocalBuild) {
    throw 'Use the program updater or install the latest Windows base ZIP. Use -LocalBuild for development builds.'
}
Push-Location $projectRoot
$taskTranscriptStarted = $false
try {
    $taskLogDir = Join-Path $projectRoot 'runtime'
    New-Item -ItemType Directory -Path $taskLogDir -Force | Out-Null
    Start-Transcript -Path (Join-Path $taskLogDir 'build-latest.log') -Force | Out-Null
    $taskTranscriptStarted = $true
    $taskToolsDir = if ($env:GANGAN_BUILD_TOOLS) { Convert-BuildPath $env:GANGAN_BUILD_TOOLS } else { Join-Path $projectRoot '.build-tools' }
    $taskCargoBin = Join-Path $taskToolsDir 'cargo/bin'
    if (Test-Path -LiteralPath (Join-Path $taskCargoBin 'cargo.exe')) {
        $env:RUSTUP_HOME = Join-Path $taskToolsDir 'rustup'
        $env:CARGO_HOME = Join-Path $taskToolsDir 'cargo'
        $env:PATH = "$taskCargoBin;$env:PATH"
        $taskSysroot = & rustc --print sysroot
        if ($LASTEXITCODE -ne 0) { throw 'Cannot locate Rust toolchain.' }
        $taskLlvmBin = Join-Path $taskSysroot 'lib/rustlib/x86_64-pc-windows-gnu/bin'
        $env:PATH = "$taskLlvmBin;$env:PATH"
        # The GNU distribution includes its system libraries and LLVM linker.
        $env:RUSTFLAGS = '-C linker=rust-lld -C linker-flavor=ld.lld -C link-self-contained=yes'
    }
    if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) { throw 'Rust toolchain is missing. Install it on PATH or configure GANGAN_BUILD_TOOLS.' }
    if (-not (Get-Command gcc -ErrorAction SilentlyContinue)) {
        foreach ($taskNativeCompiler in @((Join-Path $taskToolsDir 'w64devkit/bin'), 'C:/msys64/mingw64/bin', 'C:/msys64/ucrt64/bin')) {
            if (Test-Path -LiteralPath (Join-Path $taskNativeCompiler 'gcc.exe')) {
                $env:PATH = "$taskNativeCompiler;$env:PATH"
                break
            }
        }
    }
    if (-not (Get-Command gcc -ErrorAction SilentlyContinue)) { throw 'Native OCR compilation requires MinGW GCC. Install it in .build-tools/w64devkit or add gcc to PATH. End users can use precompiled updates.' }
    $buildArgs = @('build', '--locked')
    if ($Release) { $buildArgs += '--release' }
    $taskCargoOut = Join-Path $taskLogDir 'build-cargo.stdout.log'
    $taskCargoErr = Join-Path $taskLogDir 'build-cargo.stderr.log'
    $taskCargo = Start-Process -FilePath (Get-Command cargo).Source -ArgumentList $buildArgs `
        -WorkingDirectory $projectRoot -WindowStyle Hidden -Wait -PassThru `
        -RedirectStandardOutput $taskCargoOut -RedirectStandardError $taskCargoErr
    foreach ($taskOutput in @($taskCargoOut, $taskCargoErr)) {
        Get-Content -LiteralPath $taskOutput -Encoding UTF8 | ForEach-Object { Write-Host $_ }
    }
    $global:LASTEXITCODE = $taskCargo.ExitCode
    if ($LASTEXITCODE -ne 0) { throw 'Rust compilation failed. See runtime/build-latest.log.' }
    $mode = if ($Release) { 'release' } else { 'debug' }
    $taskTarget = if ($env:CARGO_TARGET_DIR) { Convert-BuildPath $env:CARGO_TARGET_DIR } else { Join-Path $projectRoot 'target' }
    $taskBuildDir = Join-Path $taskTarget $mode
    $taskBuiltExe = Join-Path $taskBuildDir 'GanganMouse.exe'
    Copy-Item -LiteralPath (Join-Path $taskBuildDir 'GanganMouseUpdater.exe') -Destination $projectRoot -Force
    $taskBundledLoader = Join-Path $projectRoot 'WebView2Loader.dll'
    $taskBuiltLoader = Join-Path $taskBuildDir 'WebView2Loader.dll'
    if (-not (Test-Path -LiteralPath $taskBuiltLoader) -or
        (Get-FileHash -LiteralPath $taskBuiltLoader).Hash -ne (Get-FileHash -LiteralPath $taskBundledLoader).Hash) {
        Copy-Item -LiteralPath $taskBundledLoader -Destination $taskBuiltLoader -Force
    }
    $taskInstalledExe = Join-Path $projectRoot 'GanganMouse.exe'
    $taskPreviousDir = Join-Path $projectRoot '.build-tools/previous-executables'
    New-Item -ItemType Directory -Path $taskPreviousDir -Force | Out-Null
    $taskPendingExe = Join-Path $taskPreviousDir ([System.IO.Path]::GetRandomFileName() + '.exe')
    $taskPreviousExe = Join-Path $taskPreviousDir ([System.IO.Path]::GetRandomFileName() + '.exe')
    Copy-Item -LiteralPath $taskBuiltExe -Destination $taskPendingExe -ErrorAction Stop
    # Stage the complete file before replacing it. Renaming also works for a running EXE.
    $taskHadPrevious = Test-Path -LiteralPath $taskInstalledExe
    if ($taskHadPrevious) {
        Move-Item -LiteralPath $taskInstalledExe -Destination $taskPreviousExe -Force -ErrorAction Stop
    }
    try {
        Move-Item -LiteralPath $taskPendingExe -Destination $taskInstalledExe -ErrorAction Stop
    } catch {
        if ($taskHadPrevious) {
            Move-Item -LiteralPath $taskPreviousExe -Destination $taskInstalledExe -Force -ErrorAction Stop
        }
        throw
    }
    if ($taskHadPrevious) {
        try {
            Remove-Item -LiteralPath $taskPreviousExe -ErrorAction Stop
        } catch {
            Write-Warning "Could not remove the previous executable at $taskPreviousExe. $($_.Exception.Message)"
        }
    }
    Write-Host "Build completed: $projectRoot\GanganMouse.exe"
} catch {
    Write-Host ($_ | Out-String)
    throw
} finally {
    if ($taskTranscriptStarted) { Stop-Transcript | Out-Null }
    Pop-Location
}
