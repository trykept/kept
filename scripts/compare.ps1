# Measures a recorder while a game runs, the same way for every recorder.
# Example: scripts/compare.ps1 -Name Kept -Recorder kept -Game RocketLeague -Seconds 180 -Out results
# Leave -Recorder out to measure the game alone, which the others are compared with.
param([Parameter(Mandatory)][string]$Name, [string[]]$Recorder = @(), [string]$Game = '', [int]$Seconds = 180, [string]$Out = '')
$ErrorActionPreference = 'Stop'
$cores = [Environment]::ProcessorCount

function Get-Ids([string[]]$names) { if ($names) { @(Get-Process -Name $names -ErrorAction SilentlyContinue | ForEach-Object Id) } else { @() } }
function Get-Cpu($ids) {
    $all = @{}
    foreach ($id in $ids) {
        # Programs that run as an administrator don't tell their time, so they can't be counted.
        try { $all[$id] = (Get-Process -Id $id -ErrorAction Stop).TotalProcessorTime.TotalSeconds } catch { }
    }
    $all
}
function Get-Share($old, $new, $seconds) {
    $used = 0
    foreach ($id in $new.Keys) { if ($old.ContainsKey($id)) { $used += $new[$id] - $old[$id] } }
    100 * $used / $seconds / $cores
}
function Get-Engine($rows, $ids, $pattern) {
    [double]($rows | Where-Object { $_.Name -match '^pid_(\d+)_' -and $ids -contains [int]$Matches[1] -and $_.Name -match $pattern } | Measure-Object UtilizationPercentage -Sum).Sum
}

if ($Recorder -and -not (Get-Ids $Recorder)) { throw "$Name isn't running: $($Recorder -join ', ')" }
if ($Game -and -not (Get-Ids $Game)) { throw "The game isn't running: $Game" }
$rows = @()
$then = [DateTime]::UtcNow
$recOld = Get-Cpu (Get-Ids $Recorder); $gameOld = Get-Cpu (Get-Ids $Game)
$end = $then.AddSeconds($Seconds)
while ([DateTime]::UtcNow -lt $end) {
    Start-Sleep -Milliseconds 1500
    $rec = Get-Ids $Recorder; $play = Get-Ids $Game
    $recNew = Get-Cpu $rec; $gameNew = Get-Cpu $play; $now = [DateTime]::UtcNow
    $span = ($now - $then).TotalSeconds
    # These names are the same in every Windows language, unlike Get-Counter's.
    $gpu = @(Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUEngine -ErrorAction SilentlyContinue)
    $video = @(Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUProcessMemory -ErrorAction SilentlyContinue)
    $memory = @(Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Property IDProcess, WorkingSetPrivate)
    $pc = Get-CimInstance Win32_PerfFormattedData_PerfOS_Processor -Filter "Name='_Total'"
    $rows += [pscustomobject][ordered]@{
        'Recorder CPU %'          = Get-Share $recOld $recNew $span
        'Recorder memory MB'      = ($memory | Where-Object { $rec -contains $_.IDProcess } | Measure-Object WorkingSetPrivate -Sum).Sum / 1MB
        'Recorder 3D %'           = Get-Engine $gpu $rec 'engtype_3D'
        'Recorder encoder %'      = Get-Engine $gpu $rec 'Encode|Codec'
        'Recorder video memory MB' = ($video | Where-Object { $_.Name -match '^pid_(\d+)_' -and $rec -contains [int]$Matches[1] } | Measure-Object DedicatedUsage -Sum).Sum / 1MB
        'Game CPU %'              = Get-Share $gameOld $gameNew $span
        'Game 3D %'               = Get-Engine $gpu $play 'engtype_3D'
        'Whole PC CPU %'          = [double]$pc.PercentProcessorTime
    }
    $then = $now; $recOld = $recNew; $gameOld = $gameNew
}
"$Name, $($rows.Count) samples in $Seconds s, $(@(Get-Ids $Recorder).Count) processes"
foreach ($column in $rows[0].PSObject.Properties.Name) {
    $m = $rows | Measure-Object $column -Average -Maximum
    '{0,-25} average {1,8:n2}   maximum {2,8:n2}' -f $column, $m.Average, $m.Maximum
}
if ($Out) {
    [void](New-Item -ItemType Directory -Force $Out)
    $rows | Export-Csv (Join-Path $Out "$Name.csv") -NoTypeInformation -Encoding utf8
}
