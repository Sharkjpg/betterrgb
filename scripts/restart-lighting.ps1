# Restart a standard Windows daemon and let it cycle the OpenRGB server it owns.
$ErrorActionPreference = 'Stop'
$daemon = @(Get-Process -Name betterrgb-daemon -ErrorAction SilentlyContinue)
if ($daemon.Count -ne 1) { throw 'Expected one running BetterRGB daemon.' }
$daemon = $daemon[0]
$exe = $daemon.Path
$dir = Split-Path -Parent $exe
$cli = Join-Path $dir 'betterrgb-cli.exe'
$command = (Get-CimInstance Win32_Process -Filter "ProcessId=$($daemon.Id)").CommandLine
if (!$command -or $command.Trim().Trim('"') -ne $exe) {
    throw 'Restart manually to preserve custom launch options.'
}

$status = & $cli status --json | ConvertFrom-Json
$server = $status.config.openrgb
if ($LASTEXITCODE -ne 0 -or $status.backend.id -ne 'openrgb' -or
    !$server.autostart -or !$server.stop_on_exit -or
    $server.host -notin @('127.0.0.1', 'localhost', '::1')) {
    throw 'Requires local OpenRGB with autostart and stop-on-exit enabled.'
}

& $cli shutdown
if ($LASTEXITCODE -ne 0 -or !$daemon.WaitForExit(15000)) {
    throw 'Could not confirm daemon shutdown.'
}
if (!(Get-Process -Name betterrgb-daemon -ErrorAction SilentlyContinue)) {
    Start-Process -FilePath $exe -WorkingDirectory $dir -WindowStyle Hidden
}
for ($attempt = 0; $attempt -lt 30; $attempt++) {
    Start-Sleep -Seconds 1
    $status = & $cli status --json 2>$null | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -and $status.backend.id -eq 'openrgb' -and
        $status.backend.status.state -eq 'connected') {
        # Allow the first FPS sampling interval to finish.
        Start-Sleep -Seconds 2
        & $cli devices
        return
    }
}
throw 'OpenRGB did not reconnect within 30 checks. Check BetterRGB status.'
