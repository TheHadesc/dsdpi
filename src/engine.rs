use std::{
    env, io,
    os::windows::io::AsRawHandle,
    os::windows::process::CommandExt,
    process::{Child, Command, Stdio},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE},
    System::JobObjects::*,
    System::Threading::CREATE_NO_WINDOW,
};

const TASK_NAME: &str = "dsdpi";
const TURKEY_PROFILE: &str = "-5";

pub struct Engine {
    child: Child,
    job: HANDLE,
}

impl Engine {
    pub fn start() -> io::Result<Self> {
        let binary = env::current_exe()?
            .with_file_name("engine")
            .join("goodbyedpi.exe");
        let directory = binary.parent().expect("engine directory");
        let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if job.is_null() {
            return Err(io::Error::last_os_error());
        }
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let configured = unsafe {
            SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of_val(&limits) as u32,
            )
        };
        if configured == 0 {
            let error = io::Error::last_os_error();
            unsafe { CloseHandle(job) };
            return Err(error);
        }
        let child = Command::new(&binary)
            .arg(TURKEY_PROFILE)
            .current_dir(directory)
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        let child = match child {
            Ok(child) => child,
            Err(error) => {
                unsafe { CloseHandle(job) };
                return Err(error);
            }
        };
        let engine = Self { child, job };
        if unsafe { AssignProcessToJobObject(job, engine.child.as_raw_handle().cast()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(engine)
    }

    pub fn running(&mut self) -> io::Result<bool> {
        Ok(self.child.try_wait()?.is_none())
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        unsafe { CloseHandle(self.job) };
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

pub fn startup_enabled() -> bool {
    system_command("schtasks.exe")
        .args(["/Query", "/TN", TASK_NAME, "/XML"])
        .stdout(Stdio::piped())
        .output()
        .is_ok_and(|output| output.status.success() && !output.stdout.is_empty())
}

pub fn set_startup(enabled: bool) -> io::Result<()> {
    let mut command;
    if enabled {
        let script = r#"
$ErrorActionPreference = 'Stop'
$path = Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'dsdpi\dsdpi.exe'
if ($env:DSDPI_TASK_PATH -ne $path) { throw 'Install dsdpi before enabling startup.' }
$user = [Security.Principal.WindowsIdentity]::GetCurrent().Name
$action = New-ScheduledTaskAction -Execute $path -Argument '--startup' -WorkingDirectory (Split-Path $path)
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
            .env("DSDPI_TASK_PATH", env::current_exe()?);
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
