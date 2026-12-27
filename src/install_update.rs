use sha2::{Digest, Sha256};
use std::{
    env,
    ffi::OsString,
    fs,
    io::{self, Read, Write},
    os::windows::{
        ffi::OsStringExt,
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    process::Command,
    ptr::null_mut,
};
use windows_sys::Win32::{
    System::Com::CoTaskMemFree,
    UI::Shell::{FOLDERID_ProgramFilesX64, SHGetKnownFolderPath},
};

const REPARSE_POINT: u32 = 0x400;
const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const SETUP_FILENAME: &str = "dsdpi-update.exe";

fn open_and_verify_staged(
    path: &Path,
    expected_size: u64,
    expected_digest: &[u8; 32],
) -> io::Result<fs::File> {
    // Open without following reparse points and deny writes/deletion while verifying and spawning.
    let file = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .custom_flags(OPEN_REPARSE_POINT)
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file()
        || metadata.file_attributes() & REPARSE_POINT != 0
        || metadata.len() != expected_size
    {
        return Err(io::Error::other("Kurulum dosyası değişmiş."));
    }
    let mut bytes = Vec::new();
    (&file)
        .take(expected_size.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 != expected_size
        || Sha256::digest(&bytes).as_slice() != expected_digest.as_slice()
    {
        return Err(io::Error::other(
            "Kurulum dosyasının SHA-256 doğrulaması başarısız.",
        ));
    }
    Ok(file)
}

fn install_dir() -> io::Result<PathBuf> {
    // Use the OS-resolved folder, not an environment variable inherited by the elevated process.
    let mut path = null_mut();
    let status =
        unsafe { SHGetKnownFolderPath(&FOLDERID_ProgramFilesX64, 0, null_mut(), &mut path) };
    if status < 0 || path.is_null() {
        if !path.is_null() {
            unsafe {
                CoTaskMemFree(path.cast());
            }
        }
        return Err(io::Error::other("Program Files klasörü bulunamadı."));
    }
    let program_files = unsafe {
        let mut len = 0;
        while *path.add(len) != 0 {
            len += 1;
        }
        let value = OsString::from_wide(std::slice::from_raw_parts(path, len));
        CoTaskMemFree(path.cast());
        PathBuf::from(value)
    };
    let root = program_files.join("dsdpi");
    let metadata = fs::symlink_metadata(&root)?;
    if !metadata.is_dir() || metadata.file_attributes() & REPARSE_POINT != 0 {
        return Err(io::Error::other("Kurulum klasörü güvenli değil."));
    }
    let current = env::current_exe()?.canonicalize()?;
    if current != root.canonicalize()?.join("dsdpi.exe") {
        return Err(io::Error::other(
            "Otomatik güncelleme yalnızca kurulu DSDPİ için kullanılabilir.",
        ));
    }
    Ok(root)
}

/// The setup file stays in the protected installation directory. An abandoned
/// download is removed; a launched setup is retained for the next update or uninstall.
pub struct PreparedUpdate {
    path: PathBuf,
    size: u64,
    digest: [u8; 32],
    launched: bool,
}

impl PreparedUpdate {
    pub fn prepare(bytes: &[u8]) -> io::Result<Self> {
        if bytes.is_empty() {
            return Err(io::Error::other("Kurulum dosyası boş."));
        }
        let path = install_dir()?.join(SETUP_FILENAME);
        match fs::remove_file(&path) {
            Ok(()) => (),
            Err(error) if error.kind() == io::ErrorKind::NotFound => (),
            Err(error) => return Err(error),
        }
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(&path)?;
        let prepared = Self {
            path,
            size: bytes.len() as u64,
            digest: Sha256::digest(bytes).into(),
            launched: false,
        };
        let result = file.write_all(bytes).and_then(|()| file.sync_all());
        drop(file);
        result?;
        Ok(prepared)
    }

    pub fn launch(mut self) -> io::Result<()> {
        // Deny writes and deletion until the installer process has opened the image.
        let _file = open_and_verify_staged(&self.path, self.size, &self.digest)?;
        Command::new(&self.path)
            .current_dir(self.path.parent().expect("installer path has a parent"))
            .arg(format!("/UPDATEPID={}", std::process::id()))
            .spawn()?;
        self.launched = true;
        Ok(())
    }
}

impl Drop for PreparedUpdate {
    fn drop(&mut self) {
        if !self.launched {
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_test_path(name: &str) -> PathBuf {
        env::temp_dir().join(format!(
            "dsdpi-install-update-{}-{name}",
            std::process::id()
        ))
    }

    #[test]
    fn prepare_rejects_empty_payload() {
        assert!(PreparedUpdate::prepare(&[]).is_err());
    }

    #[test]
    fn verifies_staged_file_and_locks_against_writes() {
        let path = temp_test_path("verify.bin");
        let payload = b"dsdpi-staged-installer-bytes";
        let digest: [u8; 32] = Sha256::digest(payload).into();
        fs::write(&path, payload).unwrap();

        let locked = open_and_verify_staged(&path, payload.len() as u64, &digest)
            .expect("matching staged file should verify");
        assert!(
            fs::OpenOptions::new().write(true).open(&path).is_err(),
            "writes must be denied while staged handle is held"
        );
        drop(locked);

        let mut wrong_digest = digest;
        wrong_digest[0] ^= 0xff;
        assert!(open_and_verify_staged(&path, payload.len() as u64, &wrong_digest).is_err());
        assert!(open_and_verify_staged(&path, payload.len() as u64 + 1, &digest).is_err());

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn drop_cleans_up_only_unlaunched_updates() {
        let unlaunched_path = temp_test_path("unlaunched.bin");
        fs::write(&unlaunched_path, b"payload").unwrap();
        {
            let _update = PreparedUpdate {
                path: unlaunched_path.clone(),
                size: 7,
                digest: [0; 32],
                launched: false,
            };
        }
        assert!(!unlaunched_path.exists());

        let launched_path = temp_test_path("launched.bin");
        fs::write(&launched_path, b"payload").unwrap();
        {
            let _update = PreparedUpdate {
                path: launched_path.clone(),
                size: 7,
                digest: [0; 32],
                launched: true,
            };
        }
        assert!(launched_path.exists());
        let _ = fs::remove_file(&launched_path);
    }
}
