use std::{
    env,
    fs::OpenOptions,
    io,
    mem::size_of,
    os::windows::process::CommandExt,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    process::{Command, Stdio},
    ptr::{null, null_mut},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation, WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    System::JobObjects::*,
    System::Threading::*,
};

const TASK_NAME: &str = "dsdpi";
const STOP_TIMEOUT: Duration = Duration::from_secs(3);
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Motor {
    #[default]
    GoodbyeDpi,
    Zapret,
}

impl Motor {
    pub fn name(self) -> &'static str {
        match self {
            Self::GoodbyeDpi => "GoodbyeDPI",
            Self::Zapret => "Zapret 2",
        }
    }

    pub fn version(self) -> &'static str {
        match self {
            Self::GoodbyeDpi => "0.2.3rc3",
            Self::Zapret => "1.0.9",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Level {
    #[default]
    Full,
    Balanced,
    Light,
}

impl Level {
    pub const ALL: [Level; 3] = [Self::Full, Self::Balanced, Self::Light];

    pub fn name(self) -> &'static str {
        match self {
            Self::Full => "Kapsamlı",
            Self::Balanced => "Dengeli",
            Self::Light => "Hafif",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Profile {
    pub motor: Motor,
    pub level: Level,
}

impl Profile {
    pub fn new(motor: Motor, level: Level) -> Self {
        Self { motor, level }
    }

    pub fn detail(self) -> &'static str {
        match (self.motor, self.level) {
            (Motor::GoodbyeDpi, Level::Full) => "-9",
            (Motor::GoodbyeDpi, Level::Balanced) => "-8",
            (Motor::GoodbyeDpi, Level::Light) => "-6",
            (Motor::Zapret, Level::Full) => "HTTP / HTTPS / QUIC",
            (Motor::Zapret, Level::Balanced) => "HTTP / HTTPS",
            (Motor::Zapret, Level::Light) => "HTTPS",
        }
    }

    pub fn from_args(args: impl IntoIterator<Item = impl AsRef<str>>) -> Self {
        let mut profile = Self::default();
        for arg in args {
            match arg.as_ref() {
                "--engine=goodbyedpi" => profile.motor = Motor::GoodbyeDpi,
                "--engine=zapret" => profile.motor = Motor::Zapret,
                "--profile=full" => profile.level = Level::Full,
                "--profile=balanced" => profile.level = Level::Balanced,
                "--profile=light" => profile.level = Level::Light,
                _ => {}
            }
        }
        profile
    }

    pub fn startup_args(self) -> &'static str {
        match (self.motor, self.level) {
            (Motor::GoodbyeDpi, Level::Full) => "--startup",
            (Motor::GoodbyeDpi, Level::Balanced) => "--startup --profile=balanced",
            (Motor::GoodbyeDpi, Level::Light) => "--startup --profile=light",
            (Motor::Zapret, Level::Full) => "--startup --engine=zapret",
            (Motor::Zapret, Level::Balanced) => "--startup --engine=zapret --profile=balanced",
            (Motor::Zapret, Level::Light) => "--startup --engine=zapret --profile=light",
        }
    }

    fn filtered_args(self, filters: &[String]) -> Vec<&str> {
        let mut args = self.args();
        // Each --new section has its own domain filters.
        for index in (0..args.len()).rev() {
            if args[index].starts_with("--filter-l7=") {
                args.splice(index + 1..index + 1, filters.iter().map(String::as_str));
            }
        }
        args
    }

    fn args(self) -> Vec<&'static str> {
        if self.motor == Motor::GoodbyeDpi {
            return vec![match self.level {
                Level::Full => "-9",
                Level::Balanced => "-8",
                Level::Light => "-6",
            }];
        }
        let mut args = vec![match self.level {
            Level::Full | Level::Balanced => "--wf-tcp-out=80,443",
            Level::Light => "--wf-tcp-out=443",
        }];
        if self.level == Level::Full {
            args.push("--wf-udp-out=443");
        }
        args.extend_from_slice(ZAPRET_COMMON);
        if self.level != Level::Light {
            args.extend_from_slice(ZAPRET_HTTP);
            args.push("--new");
        }
        args.extend_from_slice(ZAPRET_TLS);
        if self.level == Level::Full {
            args.push("--new");
            args.extend_from_slice(ZAPRET_QUIC);
        }
        args
    }
}

// Shared upstream strategies; only the captured protocols vary by level.
const ZAPRET_COMMON: &[&str] = &[
    "--wf-filter-lan=1",
    "--wf-filter-loopback=1",
    "--lua-init=@zapret-lib.lua",
    "--lua-init=@zapret-antidpi.lua",
];
const ZAPRET_HTTP: &[&str] = &[
    "--filter-tcp=80",
    "--filter-l7=http",
    "--payload=http_req",
    "--lua-desync=fake:blob=fake_default_http:tcp_md5",
    "--lua-desync=multisplit:pos=method+2",
];
const ZAPRET_TLS: &[&str] = &[
    "--filter-tcp=443",
    "--filter-l7=tls",
    "--payload=tls_client_hello",
    "--lua-desync=fake:blob=fake_default_tls:tcp_md5:tcp_seq=-10000",
    "--lua-desync=multidisorder:pos=1,midsld",
];
const ZAPRET_QUIC: &[&str] = &[
    "--filter-udp=443",
    "--filter-l7=quic",
    "--payload=quic_initial",
    "--lua-desync=fake:blob=fake_default_quic:repeats=6",
];

pub struct Engine {
    // The job handle is never inherited. Closing it also terminates every descendant.
    job: OwnedHandle,
    process: OwnedHandle,
    pub profile: Profile,
}

impl Engine {
    pub fn start(profile: Profile) -> io::Result<Self> {
        let root = env::current_exe()?;
        let binary = match profile.motor {
            Motor::GoodbyeDpi => root.with_file_name("engine").join("goodbyedpi.exe"),
            Motor::Zapret => root.with_file_name("zapret").join("winws2.exe"),
        };
        let filters = if profile.motor == Motor::Zapret {
            crate::preferences::Lists::load()
                .map_err(io::Error::other)?
                .arguments()
        } else {
            Vec::new()
        };
        let args = profile.filtered_args(&filters);
        Self::start_command(&binary, &args, profile)
    }

    #[cfg(test)]
    pub(crate) fn mock_profile(profile: Profile) -> Self {
        Self::start_command(
            &env::current_exe().unwrap(),
            &["--exact", "engine::tests::mock_worker", "--ignored"],
            profile,
        )
        .unwrap()
    }

    fn start_command(binary: &Path, args: &[&str], profile: Profile) -> io::Result<Self> {
        let job = unsafe { CreateJobObjectW(null(), null()) };
        if job.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = unsafe { OwnedHandle::from_raw_handle(job) };
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let configured = unsafe {
            SetInformationJobObject(
                job.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of_val(&limits) as u32,
            )
        };
        if configured == 0 {
            return Err(io::Error::last_os_error());
        }
        let process = spawn_in_job(binary, args, job.as_raw_handle())?;
        Ok(Self {
            job,
            process,
            profile,
        })
    }

    pub fn running(&self) -> io::Result<bool> {
        match unsafe { WaitForSingleObject(self.process.as_raw_handle(), 0) } {
            WAIT_OBJECT_0 => Ok(false),
            WAIT_TIMEOUT => Ok(true),
            _ => Err(io::Error::last_os_error()),
        }
    }

    fn active_processes(&self) -> io::Result<u32> {
        let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        let queried = unsafe {
            QueryInformationJobObject(
                self.job.as_raw_handle(),
                JobObjectBasicAccountingInformation,
                (&mut info as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
                size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                null_mut(),
            )
        };
        if queried == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(info.ActiveProcesses)
    }

    pub fn stop(&self) -> io::Result<()> {
        if self.active_processes()? != 0
            && unsafe { TerminateJobObject(self.job.as_raw_handle(), 1) } == 0
        {
            return Err(io::Error::last_os_error());
        }
        let deadline = Instant::now() + STOP_TIMEOUT;
        loop {
            if !self.running()? && self.active_processes()? == 0 {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Motor işlemleri sonlanmadı.",
                ));
            }
            thread::sleep(Duration::from_millis(15));
        }
    }
}

struct ProcessAttributes(Vec<usize>);

impl ProcessAttributes {
    fn new() -> io::Result<Self> {
        let mut bytes = 0;
        unsafe {
            InitializeProcThreadAttributeList(null_mut(), 2, 0, &mut bytes);
        }
        if bytes == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut storage = vec![0usize; bytes.div_ceil(size_of::<usize>())];
        if unsafe {
            InitializeProcThreadAttributeList(storage.as_mut_ptr().cast(), 2, 0, &mut bytes)
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(storage))
    }

    fn list(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.0.as_mut_ptr().cast()
    }
}

impl Drop for ProcessAttributes {
    fn drop(&mut self) {
        unsafe { DeleteProcThreadAttributeList(self.list()) };
    }
}

fn spawn_in_job(binary: &Path, args: &[&str], job: HANDLE) -> io::Result<OwnedHandle> {
    // Arguments are fixed switches or validated domain lists. Keep the executable path separate
    // and never invoke a command shell or accept an arbitrary command line.
    if args
        .iter()
        .any(|arg| arg.is_empty() || arg.contains([' ', '\t', '"', '\0']))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Geçersiz motor parametresi.",
        ));
    }
    let application: Vec<u16> = binary.as_os_str().encode_wide().chain([0]).collect();
    let directory: Vec<u16> = binary
        .parent()
        .ok_or_else(|| io::Error::other("Motor klasörü bulunamadı."))?
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect();
    let mut command_line = vec![b'"' as u16];
    command_line.extend(binary.as_os_str().encode_wide());
    command_line.push(b'"' as u16);
    for arg in args {
        command_line.push(b' ' as u16);
        command_line.extend(arg.encode_utf16());
    }
    command_line.push(0);

    let nul = OpenOptions::new().read(true).write(true).open("NUL")?;
    let inherited = [nul.as_raw_handle()];
    if unsafe { SetHandleInformation(inherited[0], HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let jobs = [job];
    let mut attributes = ProcessAttributes::new()?;
    // Job membership is established by CreateProcessW, before the child can run.
    for (attribute, value) in [
        (PROC_THREAD_ATTRIBUTE_JOB_LIST, &jobs),
        (PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &inherited),
    ] {
        if unsafe {
            UpdateProcThreadAttribute(
                attributes.list(),
                0,
                attribute as usize,
                value.as_ptr().cast(),
                size_of::<[HANDLE; 1]>(),
                null_mut(),
                null(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    let mut startup = STARTUPINFOEXW::default();
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.StartupInfo.hStdInput = inherited[0];
    startup.StartupInfo.hStdOutput = inherited[0];
    startup.StartupInfo.hStdError = inherited[0];
    startup.lpAttributeList = attributes.list();
    let mut process = PROCESS_INFORMATION::default();
    if unsafe {
        CreateProcessW(
            application.as_ptr(),
            command_line.as_mut_ptr(),
            null(),
            null(),
            1,
            CREATE_NO_WINDOW | EXTENDED_STARTUPINFO_PRESENT,
            null(),
            directory.as_ptr(),
            &startup.StartupInfo,
            &mut process,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    unsafe {
        CloseHandle(process.hThread);
        Ok(OwnedHandle::from_raw_handle(process.hProcess))
    }
}

pub(crate) fn system_command(binary: &str) -> Command {
    let mut directory = [0u16; 260];
    let length = unsafe {
        windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW(
            directory.as_mut_ptr(),
            directory.len() as u32,
        )
    } as usize;
    assert!(length > 0 && length < directory.len());
    use std::os::windows::ffi::OsStringExt;
    let mut command = Command::new(
        std::path::PathBuf::from(std::ffi::OsString::from_wide(&directory[..length])).join(binary),
    );
    command
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

fn parse_startup_xml(bytes: &[u8]) -> Profile {
    // schtasks returns UTF-16 XML on some Windows versions and UTF-8 on others.
    let xml: Vec<u8> = bytes.iter().copied().filter(|byte| *byte != 0).collect();
    let text = String::from_utf8_lossy(&xml);
    let args = text
        .split_once("<Arguments>")
        .and_then(|(_, rest)| rest.split_once("</Arguments>"))
        .map(|(args, _)| args)
        .unwrap_or(&text);
    Profile::from_args(args.split_whitespace())
}

pub fn startup_profile() -> Option<Profile> {
    let output = system_command("schtasks.exe")
        .args(["/Query", "/TN", TASK_NAME, "/XML"])
        .stdout(Stdio::piped())
        .output()
        .ok()?;
    if !output.status.success() || output.stdout.is_empty() {
        return None;
    }
    Some(parse_startup_xml(&output.stdout))
}

pub fn set_startup(profile: Option<Profile>) -> io::Result<()> {
    let mut command;
    if let Some(profile) = profile {
        let script = r#"
$ErrorActionPreference = 'Stop'
$path = Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'dsdpi\dsdpi.exe'
if ($env:DSDPI_TASK_PATH -ne $path) { throw 'Install dsdpi before enabling startup.' }
$user = [Security.Principal.WindowsIdentity]::GetCurrent().Name
$action = New-ScheduledTaskAction -Execute $path -Argument $env:DSDPI_TASK_ARGS -WorkingDirectory (Split-Path $path)
$trigger = New-ScheduledTaskTrigger -AtLogOn -User $user
$settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero)
Register-ScheduledTask -TaskName 'dsdpi' -User $user -RunLevel Highest -Action $action -Trigger $trigger -Settings $settings -Force | Out-Null
"#;
        command = system_command(r"WindowsPowerShell\v1.0\powershell.exe");
        command
            .args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                script,
            ])
            .env("DSDPI_TASK_PATH", env::current_exe()?)
            .env("DSDPI_TASK_ARGS", profile.startup_args());
    } else {
        command = system_command("schtasks.exe");
        command.args(["/Delete", "/F", "/TN", TASK_NAME]);
    }
    if command.status()?.success() {
        Ok(())
    } else {
        Err(io::Error::other(
            "Görev Zamanlayıcı değişikliği kaydedemedi.",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // These ignored tests are launched only as harmless child-process fixtures.
    #[test]
    #[ignore = "mock child process"]
    fn mock_worker() {
        thread::sleep(Duration::from_secs(60));
    }

    #[test]
    #[ignore = "mock process tree"]
    fn mock_tree() {
        let mut child = Command::new(env::current_exe().unwrap())
            .args(["--exact", "engine::tests::mock_worker", "--ignored"])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .unwrap();
        child.wait().unwrap();
    }

    #[test]
    #[ignore = "mock immediate exit"]
    fn mock_exit() {}

    fn mock(name: &str) -> Engine {
        let executable = env::current_exe().unwrap();
        Engine::start_command(
            &executable,
            &["--exact", name, "--ignored"],
            Profile::default(),
        )
        .unwrap()
    }

    #[test]
    fn stop_waits_for_entire_job() {
        let engine = mock("engine::tests::mock_tree");
        let deadline = Instant::now() + Duration::from_secs(5);
        while engine.active_processes().unwrap() < 2 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(15));
        }
        assert_eq!(engine.active_processes().unwrap(), 2);
        engine.stop().unwrap();
        assert!(!engine.running().unwrap());
        assert_eq!(engine.active_processes().unwrap(), 0);
    }

    #[test]
    fn dropping_job_terminates_child() {
        let engine = mock("engine::tests::mock_worker");
        assert!(engine.running().unwrap());
        let process = engine.process.try_clone().unwrap();
        drop(engine);
        assert_eq!(
            unsafe { WaitForSingleObject(process.as_raw_handle(), 3000) },
            WAIT_OBJECT_0
        );
    }

    #[test]
    fn detects_a_child_that_exits_by_itself() {
        let engine = mock("engine::tests::mock_exit");
        assert_eq!(
            unsafe { WaitForSingleObject(engine.process.as_raw_handle(), 3000) },
            WAIT_OBJECT_0
        );
        assert!(!engine.running().unwrap());
        engine.stop().unwrap();
    }

    #[test]
    fn refuses_to_launch_a_missing_binary() {
        let binary = env::current_exe()
            .unwrap()
            .with_file_name("dsdpi-engine-does-not-exist.exe");
        assert!(Engine::start_command(&binary, &[], Profile::default()).is_err());
    }

    #[test]
    fn level_metadata_and_defaults() {
        assert_eq!(Level::default(), Level::Full);
        assert_eq!(Level::ALL, [Level::Full, Level::Balanced, Level::Light]);
        assert_eq!(Level::Full.name(), "Kapsamlı");
        assert_eq!(Level::Balanced.name(), "Dengeli");
        assert_eq!(Level::Light.name(), "Hafif");
        assert_eq!(
            Profile::default(),
            Profile::new(Motor::GoodbyeDpi, Level::Full)
        );
    }

    #[test]
    fn lists_apply_to_every_zapret_section_only() {
        let flags = crate::preferences::Lists::new(true, "example.org", "ads.example.org")
            .unwrap()
            .arguments();
        for level in Level::ALL {
            let zapret = Profile::new(Motor::Zapret, level);
            let goodbye = Profile::new(Motor::GoodbyeDpi, level);
            assert_eq!(goodbye.filtered_args(&flags), goodbye.args());
            assert_eq!(zapret.filtered_args(&[]), zapret.args());
            let args = zapret.filtered_args(&flags);
            for section in args.split(|arg| *arg == "--new") {
                for flag in &flags {
                    assert_eq!(
                        section.iter().filter(|arg| **arg == flag.as_str()).count(),
                        1
                    );
                }
            }
        }
    }

    #[test]
    fn profile_args_and_details_match_all_six_profiles() {
        assert_eq!(
            Profile::new(Motor::GoodbyeDpi, Level::Full)
                .args()
                .as_slice(),
            &["-9"]
        );
        assert_eq!(Profile::new(Motor::GoodbyeDpi, Level::Full).detail(), "-9");

        assert_eq!(
            Profile::new(Motor::GoodbyeDpi, Level::Balanced)
                .args()
                .as_slice(),
            &["-8"]
        );
        assert_eq!(
            Profile::new(Motor::GoodbyeDpi, Level::Balanced).detail(),
            "-8"
        );

        assert_eq!(
            Profile::new(Motor::GoodbyeDpi, Level::Light)
                .args()
                .as_slice(),
            &["-6"]
        );
        assert_eq!(Profile::new(Motor::GoodbyeDpi, Level::Light).detail(), "-6");

        assert_eq!(
            Profile::new(Motor::Zapret, Level::Full).args().as_slice(),
            &[
                "--wf-tcp-out=80,443",
                "--wf-udp-out=443",
                "--wf-filter-lan=1",
                "--wf-filter-loopback=1",
                "--lua-init=@zapret-lib.lua",
                "--lua-init=@zapret-antidpi.lua",
                "--filter-tcp=80",
                "--filter-l7=http",
                "--payload=http_req",
                "--lua-desync=fake:blob=fake_default_http:tcp_md5",
                "--lua-desync=multisplit:pos=method+2",
                "--new",
                "--filter-tcp=443",
                "--filter-l7=tls",
                "--payload=tls_client_hello",
                "--lua-desync=fake:blob=fake_default_tls:tcp_md5:tcp_seq=-10000",
                "--lua-desync=multidisorder:pos=1,midsld",
                "--new",
                "--filter-udp=443",
                "--filter-l7=quic",
                "--payload=quic_initial",
                "--lua-desync=fake:blob=fake_default_quic:repeats=6",
            ]
        );
        assert_eq!(
            Profile::new(Motor::Zapret, Level::Full).detail(),
            "HTTP / HTTPS / QUIC"
        );

        assert_eq!(
            Profile::new(Motor::Zapret, Level::Balanced)
                .args()
                .as_slice(),
            &[
                "--wf-tcp-out=80,443",
                "--wf-filter-lan=1",
                "--wf-filter-loopback=1",
                "--lua-init=@zapret-lib.lua",
                "--lua-init=@zapret-antidpi.lua",
                "--filter-tcp=80",
                "--filter-l7=http",
                "--payload=http_req",
                "--lua-desync=fake:blob=fake_default_http:tcp_md5",
                "--lua-desync=multisplit:pos=method+2",
                "--new",
                "--filter-tcp=443",
                "--filter-l7=tls",
                "--payload=tls_client_hello",
                "--lua-desync=fake:blob=fake_default_tls:tcp_md5:tcp_seq=-10000",
                "--lua-desync=multidisorder:pos=1,midsld",
            ]
        );
        assert_eq!(
            Profile::new(Motor::Zapret, Level::Balanced).detail(),
            "HTTP / HTTPS"
        );

        assert_eq!(
            Profile::new(Motor::Zapret, Level::Light).args().as_slice(),
            &[
                "--wf-tcp-out=443",
                "--wf-filter-lan=1",
                "--wf-filter-loopback=1",
                "--lua-init=@zapret-lib.lua",
                "--lua-init=@zapret-antidpi.lua",
                "--filter-tcp=443",
                "--filter-l7=tls",
                "--payload=tls_client_hello",
                "--lua-desync=fake:blob=fake_default_tls:tcp_md5:tcp_seq=-10000",
                "--lua-desync=multidisorder:pos=1,midsld",
            ]
        );
        assert_eq!(Profile::new(Motor::Zapret, Level::Light).detail(), "HTTPS");
    }

    #[test]
    fn startup_args_and_cli_parsing() {
        let cases = [
            (Profile::new(Motor::GoodbyeDpi, Level::Full), "--startup"),
            (
                Profile::new(Motor::GoodbyeDpi, Level::Balanced),
                "--startup --profile=balanced",
            ),
            (
                Profile::new(Motor::GoodbyeDpi, Level::Light),
                "--startup --profile=light",
            ),
            (
                Profile::new(Motor::Zapret, Level::Full),
                "--startup --engine=zapret",
            ),
            (
                Profile::new(Motor::Zapret, Level::Balanced),
                "--startup --engine=zapret --profile=balanced",
            ),
            (
                Profile::new(Motor::Zapret, Level::Light),
                "--startup --engine=zapret --profile=light",
            ),
        ];

        for (profile, expected_args) in cases {
            assert_eq!(profile.startup_args(), expected_args);
            assert_eq!(
                Profile::from_args(expected_args.split_whitespace()),
                profile
            );
        }

        assert_eq!(
            Profile::from_args(std::iter::empty::<&str>()),
            Profile::new(Motor::GoodbyeDpi, Level::Full)
        );
        assert_eq!(
            Profile::from_args(["dsdpi.exe", "--startup", "--unknown=1"]),
            Profile::new(Motor::GoodbyeDpi, Level::Full)
        );
        assert_eq!(
            Profile::from_args(["--engine=zapret", "--profile=unknown"]),
            Profile::new(Motor::Zapret, Level::Full)
        );
    }

    #[test]
    fn parses_legacy_and_current_task_xml() {
        let legacy_goodbye =
            b"<Task><Actions><Exec><Arguments>--startup</Arguments></Exec></Actions></Task>";
        assert_eq!(
            parse_startup_xml(legacy_goodbye),
            Profile::new(Motor::GoodbyeDpi, Level::Full)
        );

        let legacy_zapret =
            b"<Task><Actions><Exec><Arguments>--startup --engine=zapret</Arguments></Exec></Actions></Task>";
        assert_eq!(
            parse_startup_xml(legacy_zapret),
            Profile::new(Motor::Zapret, Level::Full)
        );

        let current_utf16_str = "<Task><Actions><Exec><Arguments>--startup --engine=zapret --profile=balanced</Arguments></Exec></Actions></Task>";
        let mut current_utf16 = vec![0xFFu8, 0xFE];
        for unit in current_utf16_str.encode_utf16() {
            current_utf16.extend_from_slice(&unit.to_le_bytes());
        }
        assert_eq!(
            parse_startup_xml(&current_utf16),
            Profile::new(Motor::Zapret, Level::Balanced)
        );

        let light_goodbye =
            b"<Task><Actions><Exec><Arguments>--startup --profile=light</Arguments></Exec></Actions></Task>";
        assert_eq!(
            parse_startup_xml(light_goodbye),
            Profile::new(Motor::GoodbyeDpi, Level::Light)
        );
    }
}
