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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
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

// The upstream Zapret 2 default HTTP, TLS and QUIC strategies, with Windows capture filters.
const ZAPRET_PROFILE: &[&str] = &[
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
];

pub struct Engine {
    // The job handle is never inherited. Closing it also terminates every descendant.
    job: OwnedHandle,
    process: OwnedHandle,
    pub motor: Motor,
}

impl Engine {
    pub fn start(motor: Motor) -> io::Result<Self> {
        let root = env::current_exe()?;
        let (binary, args) = match motor {
            Motor::GoodbyeDpi => (
                root.with_file_name("engine").join("goodbyedpi.exe"),
                &["-9"][..],
            ),
            Motor::Zapret => (
                root.with_file_name("zapret").join("winws2.exe"),
                ZAPRET_PROFILE,
            ),
        };
        Self::start_command(&binary, args, motor)
    }

    fn start_command(binary: &Path, args: &[&str], motor: Motor) -> io::Result<Self> {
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
            motor,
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
    // All arguments are our fixed profile switches. Keep the executable path separate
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

fn system_command(binary: &str) -> Command {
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

pub fn startup_motor() -> Option<Motor> {
    let output = system_command("schtasks.exe")
        .args(["/Query", "/TN", TASK_NAME, "/XML"])
        .stdout(Stdio::piped())
        .output()
        .ok()?;
    if !output.status.success() || output.stdout.is_empty() {
        return None;
    }
    // schtasks returns UTF-16 XML on some Windows versions and UTF-8 on others.
    let xml: Vec<u8> = output
        .stdout
        .into_iter()
        .filter(|byte| *byte != 0)
        .collect();
    Some(
        if String::from_utf8_lossy(&xml).contains("--engine=zapret") {
            Motor::Zapret
        } else {
            Motor::GoodbyeDpi
        },
    )
}

pub fn set_startup(motor: Option<Motor>) -> io::Result<()> {
    let mut command;
    if let Some(motor) = motor {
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
            .env(
                "DSDPI_TASK_ARGS",
                match motor {
                    Motor::GoodbyeDpi => "--startup",
                    Motor::Zapret => "--startup --engine=zapret",
                },
            );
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
            Motor::GoodbyeDpi,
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
        assert!(Engine::start_command(&binary, &[], Motor::GoodbyeDpi).is_err());
    }
}
