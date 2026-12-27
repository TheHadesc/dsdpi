$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$backup = 'HKLM:\SOFTWARE\DSDPI\DnsSession'
$template = 'https://cloudflare-dns.com/dns-query'

function Get-AdapterIndex($guid) {
    $adapter = @(Get-NetAdapter -IncludeHidden | Where-Object { [guid]$_.InterfaceGuid -eq [guid]$guid })
    if ($adapter.Count -ne 1) { throw 'Adapter unavailable' }
    return $adapter[0].ifIndex
}

function Get-SessionSettings {
    $defaults = @(Get-NetRoute | Where-Object { $_.DestinationPrefix -in '0.0.0.0/0','::/0' })
    $routes = @($defaults | Select-Object -ExpandProperty InterfaceIndex -Unique)
    if ($defaults.DestinationPrefix -notcontains '0.0.0.0/0') { throw 'No IPv4 route' }
    if ($routes.Count -ne 1) { throw 'Ambiguous route' }
    $adapter = @(Get-NetAdapter -Physical | Where-Object { $_.ifIndex -eq $routes[0] -and $_.Status -eq 'Up' })
    if ($adapter.Count -ne 1) { throw 'No physical route' }
    $guid = ([guid]$adapter[0].InterfaceGuid).ToString('B')
    $families = @(foreach ($entry in Get-DnsClientServerAddress -InterfaceIndex $routes[0]) {
        if ($entry.AddressFamily -eq 2) {
            $service = 'Tcpip'
            $servers = @('1.1.1.1','1.0.0.1')
        } elseif ($entry.AddressFamily -eq 23) {
            $service = 'Tcpip6'
            $servers = @('2606:4700:4700::1111','2606:4700:4700::1001')
        } else { continue }
        $path = "HKLM:\SYSTEM\CurrentControlSet\Services\$service\Parameters\Interfaces\$guid"
        $manual = (Get-ItemProperty -LiteralPath $path).NameServer
        if ($manual -and !$entry.ServerAddresses.Count) { throw 'Missing static DNS' }
        if (!$entry.ServerAddresses.Count -and $entry.AddressFamily -eq 23) { continue }
        [pscustomobject]@{ Family=$entry.AddressFamily; Static=[bool]$manual; Original=@($entry.ServerAddresses); Servers=$servers }
    })
    if ($families.Family -notcontains 2) { throw 'No DNS interface' }
    $rules = @(foreach ($ip in $families.Servers) {
        $rule = Get-DnsClientDohServerAddress -ServerAddress $ip
        if (!$rule -or !$rule.DohTemplate) { throw 'No built-in DoH rule' }
        $rule | Select-Object ServerAddress,DohTemplate,AutoUpgrade,AllowFallbackToUdp
    })
    return [pscustomobject]@{ Guid=$guid; Families=$families; Rules=$rules }
}

function Get-Family($state, $family) {
    $entry = Get-DnsClientServerAddress -InterfaceIndex (Get-AdapterIndex $state.Guid) |
        Where-Object AddressFamily -eq $family.Family
    if (!$entry) { throw 'Missing DNS family' }
    return $entry
}

function Restore-Session($state) {
    $failed = $false
    foreach ($family in $state.Families) {
        try {
            $entry = Get-Family $state $family
            if (($entry.ServerAddresses -join ',') -ne ($family.Servers -join ',')) { continue }
            if ($family.Static) {
                Set-DnsClientServerAddress -InputObject $entry -ServerAddresses $family.Original
            } else {
                Set-DnsClientServerAddress -InputObject $entry -ResetServerAddresses
            }
            if ($family.Static -and ((Get-Family $state $family).ServerAddresses -join ',') -ne ($family.Original -join ',')) { throw 'Static restore failed' }
        } catch { $failed = $true }
    }
    foreach ($rule in $state.Rules) {
        try {
            $current = Get-DnsClientDohServerAddress -ServerAddress $rule.ServerAddress
            if ($current.DohTemplate -eq $template -and $current.AutoUpgrade -and !$current.AllowFallbackToUdp) {
                Set-DnsClientDohServerAddress -ServerAddress $rule.ServerAddress -DohTemplate $rule.DohTemplate -AutoUpgrade $rule.AutoUpgrade -AllowFallbackToUdp $rule.AllowFallbackToUdp
            }
        } catch { $failed = $true }
    }
    if ($failed) { throw 'Restore failed' }
    Remove-ItemProperty -LiteralPath $backup -Name Snapshot
}

function Start-Session($state) {
    foreach ($rule in $state.Rules) {
        Set-DnsClientDohServerAddress -ServerAddress $rule.ServerAddress -DohTemplate $template -AutoUpgrade $true -AllowFallbackToUdp $false
        $current = Get-DnsClientDohServerAddress -ServerAddress $rule.ServerAddress
        if (!$current.AutoUpgrade -or $current.AllowFallbackToUdp -or $current.DohTemplate -ne $template) { throw 'DoH unavailable' }
    }
    foreach ($family in $state.Families) {
        Set-DnsClientServerAddress -InputObject (Get-Family $state $family) -ServerAddresses $family.Servers
        if (((Get-Family $state $family).ServerAddresses -join ',') -ne ($family.Servers -join ',')) { throw 'DNS mismatch' }
    }
    $answer = Resolve-DnsName -Name 'one.one.one.one.' -Type A -DnsOnly -QuickTimeout
    if ($answer.IPAddress -notcontains '1.1.1.1') { throw 'DNS unavailable' }
}

$stage = 2
$code = 0
$state = $null
try {
    if (![Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) { exit 4 }
    $lock = [Threading.Mutex]::new($false, 'Global\DSDPI.DnsSession')
    try { $owned = $lock.WaitOne(15000) } catch [Threading.AbandonedMutexException] { $owned = $true }
    if (!$owned) { exit 3 }
    if (Test-Path $backup) {
        $saved = (Get-ItemProperty -LiteralPath $backup).Snapshot
        if ($saved) {
            try { Restore-Session ($saved | ConvertFrom-Json) } catch { exit 3 }
        }
    }
    if ($env:DSDPI_RESTORE_ONLY -eq '1') { exit 0 }
    $stage = 5
    $settings = Get-SessionSettings
    $stage = 6
    $query = & "$env:SystemRoot\System32\curl.exe" --disable --silent --fail --noproxy '*' --max-time 5 --resolve 'cloudflare-dns.com:443:1.1.1.1' -H 'accept: application/dns-json' 'https://cloudflare-dns.com/dns-query?name=one.one.one.one&type=A'
    if ($LASTEXITCODE -ne 0 -or ($query | ConvertFrom-Json).Answer.data -notcontains '1.1.1.1') { throw 'Cloudflare unavailable' }
    $stage = 7
    if (!(Test-Path $backup)) { New-Item -Path $backup -Force | Out-Null }
    Set-ItemProperty -LiteralPath $backup -Name Snapshot -Value ($settings | ConvertTo-Json -Depth 6 -Compress)
    $state = $settings
    $stage = 8
    Start-Session $state
    [Console]::WriteLine('READY')
    [Console]::In.ReadLine() | Out-Null
} catch { $code = $stage }
finally {
    if ($state) {
        try { Restore-Session $state } catch { $code = 3 }
    }
    if ($owned) { $lock.ReleaseMutex() }
}
exit $code
