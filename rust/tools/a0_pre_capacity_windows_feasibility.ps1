# read only the two fixed volumes recorded by the frozen environment
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
try {
    $rows = @(Get-CimInstance -ClassName Win32_LogicalDisk -Filter "DeviceID='C:' OR DeviceID='D:'" -Property DeviceID,DriveType,Size,FreeSpace -OperationTimeoutSec 5)
    # require exactly the frozen drive-letter subset
    if ($rows.Count -ne 2) {
        throw 'unexpected volume count'
    }
    $result = @()
    # project only public labels and numeric capacity fields
    foreach ($row in $rows) {
        # reject inaccessible or nonlocal volumes
        if (($row.DeviceID -cne 'C:' -and $row.DeviceID -cne 'D:') -or $row.DriveType -ne 3 -or $null -eq $row.Size -or $null -eq $row.FreeSpace) {
            throw 'unexpected volume shape'
        }
        $size = [UInt64]$row.Size
        $free = [UInt64]$row.FreeSpace
        # reject impossible measurements
        if ($size -eq 0 -or $free -gt $size) {
            throw 'invalid volume measurements'
        }
        $result += [ordered]@{
            drive = [string]$row.DeviceID
            size_bytes = $size.ToString([Globalization.CultureInfo]::InvariantCulture)
            free_bytes = $free.ToString([Globalization.CultureInfo]::InvariantCulture)
        }
    }
    # require both exact distinct drive labels
    if (($result.drive | Sort-Object -Unique).Count -ne 2) {
        throw 'duplicate volume label'
    }
    [ordered]@{
        schema = 'ferry-pre-a0-fixed-volume-feasibility-v1'
        status = 'partial-observation-only'
        volumes = @($result | Sort-Object drive)
        authority = $false
        whole_host_cap_verified = $false
    } | ConvertTo-Json -Depth 4 -Compress
} catch {
    # publish no raw exception or other host properties
    [ordered]@{
        schema = 'ferry-pre-a0-fixed-volume-feasibility-v1'
        status = 'held-query-failed'
        authority = $false
        whole_host_cap_verified = $false
    } | ConvertTo-Json -Depth 2 -Compress
    exit 1
}
