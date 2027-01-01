param([string]$Executable = 'target/debug/roundcheck-desktop.exe')
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class PreviewWindow {
    [DllImport("user32.dll", CharSet=CharSet.Unicode)]
    public static extern IntPtr FindWindow(string name, string title);
    [DllImport("user32.dll")]
    public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll")]
    public static extern bool SetWindowPos(IntPtr hwnd,IntPtr other,int x,int y,int w,int h,uint flags);
    [DllImport("user32.dll")]
    public static extern bool PostMessage(IntPtr hwnd,uint msg,int w,int l);
}
'@
function Find-Preview {
    [PreviewWindow]::FindWindow('Roundcheck.Preview','Roundcheck Preview')
}
function Find-Control([string]$name) {
    $field = [System.Windows.Automation.AutomationElement]::NameProperty
    $condition = [System.Windows.Automation.PropertyCondition]::new($field,$name)
    for ($i=0; $i -lt 60; $i++) {
        $element = $root.FindFirst([System.Windows.Automation.TreeScope]::Children,$condition)
        if ($element) {return $element}
        Start-Sleep -Milliseconds 75
    }
    $root.FindAll([System.Windows.Automation.TreeScope]::Children,[System.Windows.Automation.Condition]::TrueCondition) | ForEach-Object {Write-Host "$($_.Current.Name) $($_.Current.ControlType.ProgrammaticName)"}
    throw "Preview control missing: $name"
}
function Invoke-Control($element) {
    $element.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
}
if ((Find-Preview) -ne [IntPtr]::Zero) {throw 'Close the existing preview first.'}
$app = Start-Process -FilePath (Resolve-Path -LiteralPath $Executable).Path -ArgumentList '--preview' -PassThru -WindowStyle Hidden
$window = [IntPtr]::Zero
try {
    for ($i=0; $i -lt 120; $i++) {
        Start-Sleep -Milliseconds 50
        if ($app.HasExited) {throw "Early exit $($app.ExitCode)"}
        $candidate = Find-Preview
        if ($candidate -eq [IntPtr]::Zero) {continue}
        [uint32]$owner = 0
        [void][PreviewWindow]::GetWindowThreadProcessId($candidate,[ref]$owner)
        if ($owner -ne $app.Id) {throw 'Unexpected preview process'}
        $window = $candidate
        break
    }
    if ($window -eq [IntPtr]::Zero) {throw 'Preview failed to start'}
    Start-Sleep -Milliseconds 500
    if (![PreviewWindow]::SetWindowPos($window,[IntPtr]::Zero,-8000,-8000,1260,840,0x54)) {throw 'Position failed'}
    Start-Sleep -Milliseconds 300
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    "Root $($root.Current.Name) $($root.Current.FrameworkId)"
    $buttons = $root.FindAll([System.Windows.Automation.TreeScope]::Children,[System.Windows.Automation.Condition]::TrueCondition)
    "Controls $($buttons.Count)"
    $buttons | Select-Object -First 8 | ForEach-Object {"$($_.Current.Name) $($_.Current.ItemStatus) $($_.Current.ControlType.ProgrammaticName)"}
    $library = Find-Control 'Library'
    if ($library.Current.ItemStatus -ne 'Selected') {throw 'Missing selection'}
    $settings = Find-Control 'Settings'
    if ($settings.Current.BoundingRectangle.Width -lt 40) {throw 'Missing bounds'}
    Invoke-Control $settings
    $updates = Find-Control 'Updates'
    Invoke-Control $updates
    $steam = Find-Control 'Steam build'
    $check = Find-Control 'Check for updates'
    if (!$check.Current.IsEnabled -or !$check.Current.IsKeyboardFocusable) {throw 'Missing state'}
    if ($steam.Current.ControlType -ne [System.Windows.Automation.ControlType]::Text) {throw 'Expected static setup label'}
    Invoke-Control (Find-Control 'Library')
    $null = Find-Control 'Rematches'
    $stale = $false
    try { Invoke-Control $check } catch { $stale = $true }
    if (!$stale) {throw 'Previous page was still actionable'}
    [void][PreviewWindow]::PostMessage($window,0x100,112,1)
    $null = Find-Control 'Keyboard and evidence'
    $items = $root.FindAll([System.Windows.Automation.TreeScope]::Children,[System.Windows.Automation.Condition]::TrueCondition)
    if (@($items | ForEach-Object {$_.Current.Name}) -contains 'Rematches') {throw 'Modal exposed hidden controls'}
    Invoke-Control (Find-Control 'Close')
    $null = Find-Control 'Rematches'
    Invoke-Control (Find-Control 'Find')
    $null = Find-Control 'Close'
    Invoke-Control (Find-Control 'Practice')
    $null = Find-Control 'Open Review'
    Invoke-Control (Find-Control 'Open Review')
    $null = Find-Control 'Export & files'
    Invoke-Control (Find-Control 'Guard')
    $null = Find-Control 'Requires a paired frame log.'
    if ((Find-Control 'Guard').Current.ItemStatus -ne 'Selected') {throw 'Guard selection missing'}
    Invoke-Control (Find-Control 'Library')
    $seat = 'Your side, player 2, Bridget'
    Invoke-Control (Find-Control $seat)
    for ($i=0; $i -lt 60; $i++) {
        Start-Sleep -Milliseconds 75
        $rows = $root.FindAll([System.Windows.Automation.TreeScope]::Children,[System.Windows.Automation.Condition]::TrueCondition)
        if (@($rows | ForEach-Object {$_.Current.Name}) -like 'REP044*You play P2*') {break}
    }
    if ($i -eq 60 -or (Find-Control $seat).Current.ItemStatus -ne 'Selected') {throw 'P2 not announced'}
    Invoke-Control (Find-Control 'Feedback')
    $null = Find-Control 'Copy for coach'
    [void][PreviewWindow]::PostMessage($window,0x100,27,1)
    $null = Find-Control 'Rematches'
    "Update navigation, modal isolation, search, guard, side selection and return passed."
} finally {
    if ($window -ne [IntPtr]::Zero -and !$app.HasExited) {
        [void][PreviewWindow]::PostMessage($window,0x10,0,0)
        if (!$app.WaitForExit(6000)) {throw 'Preview failed to close'}
    }
}
