$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$backup = 'HKLM:\SOFTWARE\DSDPI\DnsSession'
$template = 'https://cloudflare-dns.com/dns-query'

# DNS_INTERFACE_SETTINGS3 and DNS_SERVER_PROPERTY from the Windows SDK (netioapi.h).
Add-Type -TypeDefinition @"
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
public static class AdapterDns {
    [StructLayout(LayoutKind.Sequential)]
    struct Settings {
        public uint Version;
        public ulong Flags;
        public IntPtr Domain, NameServer, SearchList;
        public uint Registration, RegisterName, Llmnr, QueryName;
        public IntPtr ProfileNameServer;
        public uint DisableUnconstrained;
        public IntPtr Supplemental;
        public uint Count;
        public IntPtr Properties;
        public uint ProfileCount;
        public IntPtr ProfileProperties;
    }
    [StructLayout(LayoutKind.Sequential)]
    struct Property {
        public uint Version, Index, Type;
        public IntPtr Value;
    }
    [StructLayout(LayoutKind.Sequential)]
    struct Doh {
        public IntPtr Template;
        public ulong Flags;
    }
    public class Rule {
        public uint Index;
        public ulong Flags;
        public string Template;
    }
    public class Config {
        public string Servers;
        public Rule[] Rules;
    }
    [DllImport("iphlpapi.dll")]
    static extern int GetInterfaceDnsSettings(Guid id, ref Settings settings);
    [DllImport("iphlpapi.dll")]
    static extern int SetInterfaceDnsSettings(Guid id, ref Settings settings);
    [DllImport("iphlpapi.dll")]
    static extern void FreeInterfaceDnsSettings(ref Settings settings);

    public static Config Read(Guid id) {
        Settings settings = new Settings { Version = 3 };
        int error = GetInterfaceDnsSettings(id, ref settings);
        if (error != 0) throw new Win32Exception(error);
        try {
            var config = new Config {
                Servers = Marshal.PtrToStringUni(settings.NameServer),
                Rules = new Rule[settings.Count]
            };
            for (int i = 0; i < settings.Count; i++) {
                if (settings.Properties == IntPtr.Zero) throw new NotSupportedException();
                var p = Marshal.PtrToStructure<Property>(IntPtr.Add(settings.Properties, i * Marshal.SizeOf<Property>()));
                if (p.Type != 1 || p.Value == IntPtr.Zero) throw new NotSupportedException();
                var doh = Marshal.PtrToStructure<Doh>(p.Value);
                config.Rules[i] = new Rule { Index = p.Index, Flags = doh.Flags, Template = Marshal.PtrToStringUni(doh.Template) };
            }
            return config;
        } finally { FreeInterfaceDnsSettings(ref settings); }
    }
    public static void Write(Guid id, string servers, Rule[] rules) {
        if (rules == null) rules = new Rule[0];
        // Set the IPv4 nameservers and their DoH properties together.
        var settings = new Settings { Version = 3, Flags = 0x1002, Count = (uint)rules.Length };
        var memory = new System.Collections.Generic.List<IntPtr>();
        try {
            memory.Add(settings.NameServer = Marshal.StringToHGlobalUni(servers ?? ""));
            if (rules.Length > 0)
                memory.Add(settings.Properties = Marshal.AllocHGlobal(rules.Length * Marshal.SizeOf<Property>()));
            for (int i = 0; i < rules.Length; i++) {
                var rule = rules[i];
                var doh = new Doh { Flags = rule.Flags };
                if (!String.IsNullOrEmpty(rule.Template))
                    memory.Add(doh.Template = Marshal.StringToHGlobalUni(rule.Template));
                var p = new Property { Version = 1, Type = 1, Index = rule.Index };
                memory.Add(p.Value = Marshal.AllocHGlobal(Marshal.SizeOf<Doh>()));
                Marshal.StructureToPtr(doh, p.Value, false);
                Marshal.StructureToPtr(p, IntPtr.Add(settings.Properties, i * Marshal.SizeOf<Property>()), false);
            }
            int error = SetInterfaceDnsSettings(id, ref settings);
            if (error != 0) throw new Win32Exception(error);
        } finally { foreach (var ptr in memory) Marshal.FreeHGlobal(ptr); }
    }
}
"@

function Get-AdapterIndex($guid) {
    $adapter = @(Get-NetAdapter -IncludeHidden | Where-Object { [guid]$_.InterfaceGuid -eq [guid]$guid })
    if ($adapter.Count -ne 1) { throw 'Adapter unavailable' }
    return $adapter[0].ifIndex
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

function Get-ActiveGuid {
    $defaults = @(Get-NetRoute -DestinationPrefix '0.0.0.0/0')
    $routes = @($defaults | Select-Object -ExpandProperty InterfaceIndex -Unique)
    if ($routes.Count -ne 1) { throw 'Ambiguous route' }
    $adapter = @(Get-NetAdapter -Physical | Where-Object { $_.ifIndex -eq $routes[0] -and $_.Status -eq 'Up' })
    if ($adapter.Count -ne 1) { throw 'No physical route' }
    $guid = ([guid]$adapter[0].InterfaceGuid).ToString('B')
    return $guid
}

function Read-Config($guid) {
    return [AdapterDns]::Read($guid)
}

function Write-Config($guid, $config) {
    $rules = [AdapterDns+Rule[]]@(foreach ($rule in $config.Rules) {
        if ($null -eq $rule) { continue }
        [AdapterDns+Rule]@{ Index=$rule.Index; Flags=$rule.Flags; Template=$rule.Template }
    })
    [AdapterDns]::Write($guid, [string]$config.Servers, $rules)
}

function Get-ServerList($servers) {
    $text = [string]$servers
    if ([string]::IsNullOrWhiteSpace($text)) { return ,@() }
    return ,@($text -split '[,\s]+' | Where-Object { $_ })
}

function Get-RuleKey($config) {
    $rules = @($config.Rules | Where-Object { $null -ne $_ } | Sort-Object { [uint32]$_.Index })
    return (@(foreach ($rule in $rules) {
        '{0}:{1}:{2}' -f ([uint32]$rule.Index), ([uint64]$rule.Flags), ([string]$rule.Template)
    }) -join '|')
}

function Test-SameConfig($actual, $expected) {
    if ($null -eq $actual -or $null -eq $expected) { return $false }
    $actualServers = (Get-ServerList $actual.Servers) -join ','
    $expectedServers = (Get-ServerList $expected.Servers) -join ','
    if ($actualServers -ne $expectedServers) { return $false }
    return (Get-RuleKey $actual) -eq (Get-RuleKey $expected)
}

function Test-SavedState($saved) {
    if ([string]::IsNullOrWhiteSpace([string]$saved.Guid) -or $null -eq $saved.Original) { return $false }
    $original = $saved.Original
    return $null -ne $original.PSObject.Properties['Servers'] -and
        ($null -eq $original.Servers -or $original.Servers -is [string]) -and $original.Rules -is [array]
}

function Test-Cloudflare($config) {
    if ($null -eq $config) { return $false }
    if (((Get-ServerList $config.Servers) -join ',') -ne '1.1.1.1,1.0.0.1') { return $false }
    $rules = @($config.Rules | Where-Object { $null -ne $_ })
    if ($rules.Count -ne 2) { return $false }
    $indices = @{}
    foreach ($rule in $rules) {
        $index = [uint32]$rule.Index
        if ($index -gt 1 -or $indices.ContainsKey($index)) { return $false }
        $indices[$index] = $true
        $flags = [uint64]$rule.Flags
        if ($flags -band 4) { return $false }
        $auto = [bool]($flags -band 1)
        $explicit = [bool]($flags -band 2)
        if ($auto -eq $explicit) { return $false }
        $ruleTemplate = [string]$rule.Template
        if ($explicit -and $ruleTemplate -ne $template) { return $false }
        if ($auto -and $ruleTemplate -and $ruleTemplate -ne $template) { return $false }
    }
    return $indices.Count -eq 2
}

function Get-CloudflareConfig {
    $rules = @(foreach ($index in 0,1) {
        [pscustomobject]@{ Index=$index; Flags=2; Template=$template }
    })
    return [pscustomobject]@{ Servers='1.1.1.1,1.0.0.1'; Rules=$rules }
}

function Test-Endpoint {
    $query = & "$env:SystemRoot\System32\curl.exe" --disable --silent --fail --noproxy '*' --max-time 5 --resolve 'cloudflare-dns.com:443:1.1.1.1' -H 'accept: application/dns-json' 'https://cloudflare-dns.com/dns-query?name=one.one.one.one&type=A'
    if ($LASTEXITCODE -ne 0) { throw 'Cloudflare unavailable' }
    $parsed = ($query -join "`n") | ConvertFrom-Json
    $ips = @($parsed.Answer | Where-Object { $_.type -eq 1 }).data
    if ($parsed.Status -ne 0 -or $ips -notcontains '1.1.1.1') { throw 'Cloudflare unavailable' }
}

function Set-PersistentDns($action, $guid, $saved) {
    if ($null -ne $saved -and !(Test-SavedState $saved)) { return 3 }
    $current = Read-Config $guid
    $enabled = Test-Cloudflare $current
    if ($saved -and $saved.Guid -ne $guid) { return 9 }
    if ($action -eq 'status') {
        if ($enabled -and $saved) { return 10 }
        if ($enabled) { return 11 }
        return 0
    }
    if ($action -eq 'disable') {
        if (!$enabled) {
            if ($saved) {
                try { Remove-ItemProperty -LiteralPath $backup -Name Persistent } catch { return 3 }
            }
            return 0
        }
        $previous = if ($saved) { $saved.Original } else { [pscustomobject]@{ Servers=''; Rules=@() } }
        try {
            Write-Config $guid $previous
            $restored = Read-Config $guid
            if (!(Test-SameConfig $restored $previous)) { return 3 }
            if ($saved) { Remove-ItemProperty -LiteralPath $backup -Name Persistent }
            return 0
        } catch { return 3 }
    }
    if ($action -ne 'enable') { return 2 }
    if ($enabled) {
        if ($saved) { return 10 }
        return 11
    }
    try { Test-Endpoint } catch { return 6 }
    try {
        if (!(Test-Path -LiteralPath $backup)) { New-Item -Path $backup -Force | Out-Null }
        $snapshot = @{ Guid=$guid; Original=$current } | ConvertTo-Json -Depth 6 -Compress
        Set-ItemProperty -LiteralPath $backup -Name Persistent -Value $snapshot
    } catch { return 7 }
    try {
        Write-Config $guid (Get-CloudflareConfig)
        if (!(Test-Cloudflare (Read-Config $guid))) { throw 'DoH mismatch' }
        $answer = Resolve-DnsName -Name 'one.one.one.one.' -Type A -DnsOnly -NoHostsFile -QuickTimeout
        if ($answer.IPAddress -notcontains '1.1.1.1') { throw 'DNS unavailable' }
        return 10
    } catch {
        try {
            if (!(Test-SameConfig (Read-Config $guid) $current)) {
                Write-Config $guid $current
                if (!(Test-SameConfig (Read-Config $guid) $current)) { return 3 }
            }
            Remove-ItemProperty -LiteralPath $backup -Name Persistent
        } catch { return 3 }
        return 8
    }
}

$code = 0
$lock = $null
$owned = $false
try {
    $action = $env:DSDPI_DNS_ACTION
    if ($action -notin 'status', 'enable', 'disable') { exit 2 }
    $admin = [Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
    if (!$admin -and $action -ne 'status') { exit 4 }
    $lock = [Threading.Mutex]::new($false, 'Global\DSDPI.DnsSession')
    try { $owned = $lock.WaitOne(15000) } catch [Threading.AbandonedMutexException] { $owned = $true }
    if (!$owned) { exit 2 }
    $saved = $null
    if (Test-Path -LiteralPath $backup) {
        $values = Get-ItemProperty -LiteralPath $backup
        # Only 0.3.10 used the temporary Snapshot value.
        if ($values.Snapshot -and $admin) {
            try { Restore-Session ($values.Snapshot | ConvertFrom-Json) } catch { exit 3 }
        }
        if ($null -ne $values.Persistent) {
            try { $saved = $values.Persistent | ConvertFrom-Json } catch { exit 3 }
            if (!(Test-SavedState $saved)) { exit 3 }
        }
    }
    $code = Set-PersistentDns $action (Get-ActiveGuid) $saved
} catch { $code = 5 }
finally {
    if ($owned) { $lock.ReleaseMutex() }
    if ($lock) { $lock.Dispose() }
}
exit $code
