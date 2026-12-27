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
        Start-Session $state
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
