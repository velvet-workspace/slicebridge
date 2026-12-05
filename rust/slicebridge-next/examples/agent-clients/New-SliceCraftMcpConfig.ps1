[CmdletBinding()]
param(
    [Parameter(Mandatory=$true)][string]$Executable,
    [Parameter(Mandatory=$true)][string]$ReadRoot,
    [Parameter(Mandatory=$true)][string]$WriteRoot
)
$ErrorActionPreference='Stop'
$binary=Get-Item -LiteralPath $Executable
$read=Get-Item -LiteralPath $ReadRoot
$write=Get-Item -LiteralPath $WriteRoot
if ($binary.PSIsContainer -or $binary.Name -ne 'slicebridge-next-cli.exe') { throw 'Expected SliceCraft CLI executable' }
if (-not $read.PSIsContainer -or -not $write.PSIsContainer) { throw 'Roots must be existing directories' }
if ($read.FullName -eq $write.FullName) { throw 'Choose distinct roots' }
[ordered]@{mcpServers=[ordered]@{slicecraft=[ordered]@{
    command=$binary.FullName
    args=@('mcp','--automation-read-root',$read.FullName,'--automation-write-root',$write.FullName)
}}} | ConvertTo-Json -Depth 6
