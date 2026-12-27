# Load only function definitions. No Windows network commands or registry writes.
$ErrorActionPreference = 'Stop'
$source = Get-Content "$PSScriptRoot/../src/dns.ps1" -Raw
$definitions = $source.Substring(0, $source.IndexOf('$code = 0'))
. ([scriptblock]::Create($definitions))

function Get-AdapterIndex { 7 }
function Get-DnsClientServerAddress { $script:entries }
function Set-DnsClientServerAddress($InputObject, $ServerAddresses, [switch]$ResetServerAddresses) {
    if ($script:failV6 -and $InputObject.AddressFamily -eq 23) { throw 'Simulated IPv6 failure' }
    if ($ResetServerAddresses) { $InputObject.ServerAddresses = @('dhcp') }
    else { $InputObject.ServerAddresses = @($ServerAddresses) }
}
function Get-DnsClientDohServerAddress { $script:rule }
function Set-DnsClientDohServerAddress($ServerAddress, $DohTemplate, $AutoUpgrade, $AllowFallbackToUdp) {
    $script:rule = [pscustomobject]@{ ServerAddress=$ServerAddress; DohTemplate=$DohTemplate; AutoUpgrade=$AutoUpgrade; AllowFallbackToUdp=$AllowFallbackToUdp }
}
function Resolve-DnsName { [pscustomobject]@{ IPAddress=@('1.1.1.1') } }
function Remove-ItemProperty { $script:removed = $true }

foreach ($case in 'normal','partial','external') {
    $removed = $false
    $failV6 = $case -eq 'partial'
    $entries = @(
        [pscustomobject]@{ AddressFamily=2; ServerAddresses=@('192.0.2.1','192.0.2.2') }
        [pscustomobject]@{ AddressFamily=23; ServerAddresses=@('dhcp') }
    )
    $rule = [pscustomobject]@{ ServerAddress='1.1.1.1'; AutoUpgrade=$false; AllowFallbackToUdp=$true; DohTemplate='old' }
    $state = [pscustomobject]@{ Guid='test'; Rules=@($rule); Families=@(
        [pscustomobject]@{ Family=2; Static=$true; Original=$entries[0].ServerAddresses; Servers=@('1.1.1.1','1.0.0.1') }
        [pscustomobject]@{ Family=23; Static=$false; Original=@('dhcp'); Servers=@('2606:4700:4700::1111') }
    ) }
    try {
        Set-DnsClientDohServerAddress '1.1.1.1' $template $true $false
        foreach ($family in $state.Families) {
            Set-DnsClientServerAddress -InputObject (Get-Family $state $family) -ServerAddresses $family.Servers
        }
        if ($failV6 -or !$rule.AutoUpgrade -or $rule.AllowFallbackToUdp) { throw 'Unexpected result' }
        if ($case -eq 'external') { $entries[0].ServerAddresses = @('192.0.2.3') }
    } catch {
        if (!$failV6 -or $_.Exception.Message -ne 'Simulated IPv6 failure') { throw }
    } finally {
        Restore-Session ($state | ConvertTo-Json -Depth 6 | ConvertFrom-Json)
    }
    $expected = if ($case -eq 'external') { '192.0.2.3' } else { '192.0.2.1,192.0.2.2' }
    if (!$removed -or $rule.AutoUpgrade -or !$rule.AllowFallbackToUdp -or $rule.DohTemplate -ne 'old' -or
        ($entries[0].ServerAddresses -join ',') -ne $expected -or $entries[1].ServerAddresses[0] -ne 'dhcp') { throw "Restore failed: $case" }
    Write-Output "PASS: $case"
}


function Read-Config { $script:config }
function Write-Config($guid, $value) {
    $script:config = $value
    $script:writes++
}
function Test-Endpoint {}
function Test-Path { $true }
function Set-ItemProperty($LiteralPath, $Name, $Value) { $script:persistent = $Value | ConvertFrom-Json }
function Resolve-DnsName {
    if ($script:failDns) { throw 'Simulated verification failure' }
    [pscustomobject]@{ IPAddress=@('1.1.1.1') }
}

foreach ($original in '', '192.0.2.1,192.0.2.2') {
    $config = [pscustomobject]@{ Servers=$original; Rules=@() }
    $writes = 0
    $removed = $false
    $failDns = $false
    if ((Set-PersistentDns enable test $null) -ne 10) { throw 'Enable failed' }
    if ((Set-PersistentDns status test $persistent) -ne 10 -or $writes -ne 1) { throw 'Restart changed DNS' }
    if ((Set-PersistentDns disable other $persistent) -ne 9 -or $writes -ne 1) { throw 'Wrong adapter' }
    if ((Set-PersistentDns disable test $persistent) -ne 0 -or $config.Servers -ne $original -or !$removed) { throw 'Disable failed' }
    $failDns = $true
    if ((Set-PersistentDns enable test $null) -ne 8 -or $config.Servers -ne $original) { throw 'Rollback failed' }
}
$config = Get-CloudflareConfig
if ((Set-PersistentDns status test $null) -ne 11) { throw 'External DoH detection failed' }
if ((Set-PersistentDns disable test $null) -ne 0 -or $config.Servers) { throw 'DHCP reset failed' }
Write-Output 'PASS: persistence, restore, external DoH, adapter mismatch and rollback'
