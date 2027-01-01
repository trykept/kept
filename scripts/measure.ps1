# Measures what a program uses. Example: scripts/measure.ps1 -ProcessName kept -Seconds 60
param([Parameter(Mandatory)][string]$ProcessName, [int]$Seconds = 60)
$ErrorActionPreference = 'Stop'
$cores = [Environment]::ProcessorCount
function Read-Usage {
    $all = @(Get-Process -Name $ProcessName)
    [pscustomobject]@{
        Time    = [DateTime]::UtcNow
        Cpu     = ($all | ForEach-Object { $_.TotalProcessorTime.TotalSeconds } | Measure-Object -Sum).Sum
        Private = ($all | Measure-Object PrivateMemorySize64 -Sum).Sum / 1MB
        Ids     = $all.Id
    }
}
$rows = @()
$before = Read-Usage
$end = (Get-Date).AddSeconds($Seconds)
while ((Get-Date) -lt $end) {
    Start-Sleep -Seconds 1
    # These names are the same in every Windows language, unlike Get-Counter's.
    $gpu = Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUEngine -ErrorAction SilentlyContinue |
        Where-Object { $_.Name -match '^pid_(\d+)_' -and $before.Ids -contains [int]$Matches[1] }
    $encode = ($gpu | Where-Object Name -match 'Encode|Codec' | Measure-Object UtilizationPercentage -Sum).Sum
    $now = Read-Usage
    $rows += [pscustomobject]@{
        'CPU %'             = 100 * ($now.Cpu - $before.Cpu) / ($now.Time - $before.Time).TotalSeconds / $cores
        'Private memory MB' = $now.Private
        'Video encoder %'   = [double]$encode
    }
    $before = $now
}
foreach ($name in $rows[0].PSObject.Properties.Name) {
    $m = $rows | Measure-Object $name -Average -Maximum
    '{0,-18} average {1,7:n2}   maximum {2,7:n2}' -f $name, $m.Average, $m.Maximum
}
