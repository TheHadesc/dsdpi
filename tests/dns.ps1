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
    $script:writes++
    if ($script:failWrite) { throw 'Simulated write failure' }
    if ($script:dropRulesOnWrite) {
        $script:config = [pscustomobject]@{ Servers=$value.Servers; Rules=@() }
        return
    }
    if ($script:normalizeSpacesOnWrite) {
        $script:config = [pscustomobject]@{ Servers=([string]$value.Servers -replace '\s+', ','); Rules=$value.Rules }
        return
    }
    if ($script:ignoreRollbackWrite -and $value.Servers -ne '1.1.1.1,1.0.0.1') { return }
    $script:config = $value
}
function Test-Endpoint {}
function Test-Path { $true }
function Set-ItemProperty($LiteralPath, $Name, $Value) { $script:persistent = $Value | ConvertFrom-Json }
function Resolve-DnsName {
    if ($script:failDns) { throw 'Simulated verification failure' }
    [pscustomobject]@{ IPAddress=@('1.1.1.1') }
}

$failWrite = $false
$dropRulesOnWrite = $false
$normalizeSpacesOnWrite = $false
$ignoreRollbackWrite = $false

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
$failDns = $false

$config = Get-CloudflareConfig
if ((Set-PersistentDns status test $null) -ne 11) { throw 'External DoH detection failed' }
if ((Set-PersistentDns disable test $null) -ne 0 -or $config.Servers) { throw 'DHCP reset failed' }

# Test-Cloudflare: space-separated servers, auto template, duplicate index, and UDP fallback.
$spaceAuto = [pscustomobject]@{
    Servers = '1.1.1.1 1.0.0.1'
    Rules = @(
        [pscustomobject]@{ Index=1; Flags=1; Template=$null }
        [pscustomobject]@{ Index=0; Flags=1; Template='' }
    )
}
if (!(Test-Cloudflare $spaceAuto)) { throw 'Space-separated auto DoH should be recognized' }

$dupIndex = [pscustomobject]@{
    Servers = '1.1.1.1,1.0.0.1'
    Rules = @(
        [pscustomobject]@{ Index=0; Flags=2; Template=$template }
        [pscustomobject]@{ Index=0; Flags=2; Template=$template }
    )
}
if (Test-Cloudflare $dupIndex) { throw 'Duplicate rule index must be rejected' }

$udpFallback = [pscustomobject]@{
    Servers = '1.1.1.1,1.0.0.1'
    Rules = @(
        [pscustomobject]@{ Index=0; Flags=6; Template=$template }
        [pscustomobject]@{ Index=1; Flags=2; Template=$template }
    )
}
if (Test-Cloudflare $udpFallback) { throw 'UDP fallback rule must be rejected' }

# Delimiter normalization and custom DoH rule restoration verification.
$customOriginal = [pscustomobject]@{
    Servers = '192.0.2.1 192.0.2.2'
    Rules = @([pscustomobject]@{ Index=0; Flags=2; Template='https://dns.example/dns-query' })
}
$config = $customOriginal
$writes = 0
$removed = $false
$normalizeSpacesOnWrite = $true
if ((Set-PersistentDns enable test $null) -ne 10) { throw 'Custom original enable failed' }
if ((Set-PersistentDns disable test $persistent) -ne 0 -or !$removed) { throw 'Normalized delimiter/rule restore failed' }
$normalizeSpacesOnWrite = $false

$config = $customOriginal
$removed = $false
if ((Set-PersistentDns enable test $null) -ne 10) { throw 'Enable before failed rule restore failed' }
$dropRulesOnWrite = $true
if ((Set-PersistentDns disable test $persistent) -ne 3 -or $removed) { throw 'Missing restored rules must fail and keep backup' }
$dropRulesOnWrite = $false

# Enable rollback must verify restore before deleting backup, and skip extra write if unmodified.
$config = [pscustomobject]@{ Servers='192.0.2.1'; Rules=@() }
$removed = $false
$failDns = $true
$ignoreRollbackWrite = $true
if ((Set-PersistentDns enable test $null) -ne 3 -or $removed) { throw 'Unverified rollback must return 3 and keep backup' }
$ignoreRollbackWrite = $false
$failDns = $false

$config = [pscustomobject]@{ Servers='192.0.2.1'; Rules=@() }
$writes = 0
$removed = $false
$failWrite = $true
if ((Set-PersistentDns enable test $null) -ne 8 -or $writes -ne 1 -or !$removed) { throw 'Failed pre-mutation write should clean backup without second write' }
$failWrite = $false

# External DNS change on same adapter: disable preserves external DNS and cleans stale backup.
$config = [pscustomobject]@{ Servers='192.0.2.1'; Rules=@() }
$writes = 0
$removed = $false
if ((Set-PersistentDns enable test $null) -ne 10) { throw 'Enable before external change failed' }
$config = [pscustomobject]@{ Servers='198.51.100.1'; Rules=@() }
if ((Set-PersistentDns disable test $persistent) -ne 0 -or $config.Servers -ne '198.51.100.1' -or $writes -ne 1 -or !$removed) { throw 'External DNS change should be preserved and stale backup cleared' }

# Corrupted saved state must return 3 without wiping adapter DNS.
$config = Get-CloudflareConfig
$writes = 0
$corrupted = [pscustomobject]@{ Guid='test'; Original=$null }
if ((Set-PersistentDns disable test $corrupted) -ne 3 -or $writes -ne 0) { throw 'Corrupted backup must fail safely without writing' }
$corrupted.Original = [pscustomobject]@{ Rules=@() }
if ((Set-PersistentDns disable test $corrupted) -ne 3 -or $writes -ne 0) { throw 'Missing Servers must not reset DNS to DHCP' }

Write-Output 'PASS: persistence, restore, external DoH, adapter mismatch, rollback and edge cases'
