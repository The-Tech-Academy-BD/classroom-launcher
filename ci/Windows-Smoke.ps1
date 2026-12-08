[CmdletBinding()]
param([Parameter(Mandatory=$true)][string]$Launcher)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes
$path = (Resolve-Path -LiteralPath $Launcher).Path
if ([IO.Path]::GetExtension($path) -ine '.exe') { throw 'Select the native Classroom executable.' }
Write-Output (Get-FileHash -LiteralPath $path -Algorithm SHA256)
$app = Start-Process -FilePath $path -ArgumentList '--shared' -PassThru
try {
    $until = [DateTime]::UtcNow.AddSeconds(20)
    do {
        Start-Sleep -Milliseconds 150
        $app.Refresh()
        if ($app.HasExited) { throw "Classroom exited with code $($app.ExitCode)." }
    } until ($app.MainWindowHandle -ne [IntPtr]::Zero -or [DateTime]::UtcNow -ge $until)
    if ($app.MainWindowHandle -eq [IntPtr]::Zero) { throw 'The native Classroom window did not open.' }
    $window = [Windows.Automation.AutomationElement]::FromHandle($app.MainWindowHandle)
    $names = $window.FindAll([Windows.Automation.TreeScope]::Descendants,
                             [Windows.Automation.Condition]::TrueCondition) |
        Where-Object { -not $_.Current.IsOffscreen } | ForEach-Object { $_.Current.Name }
    foreach ($text in @('Continue with Google','Choose local folder…','What’s new','Refresh library','OpenCode',
                       'Visual Studio Code','Blender','Arduino IDE','Processing','Godot')) {
        if ($names -notcontains $text) { throw "Expected native window control was missing: $text" }
    }
    if ($names -contains 'Remember on this private PC' -or $names -contains 'Sign out / switch') {
        throw 'The unsigned-in shared-PC window exposed private or active-account controls.'
    }
    Write-Output 'Native startup, catalogue placeholders and shared-PC controls passed.'
} finally {
    $until = [DateTime]::UtcNow.AddSeconds(15)
    while (-not $app.HasExited -and [DateTime]::UtcNow -lt $until) {
        [void]$app.CloseMainWindow()
        if ($app.WaitForExit(700)) { break }
    }
    if (-not $app.HasExited) { $app.Kill() }
}
