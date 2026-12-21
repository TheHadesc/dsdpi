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
    path::PathBuf,
    process::Command,
    ptr::null_mut,
};
use windows_sys::Win32::{
    System::Com::CoTaskMemFree,
    UI::Shell::{FOLDERID_ProgramFilesX64, SHGetKnownFolderPath},
};

const REPARSE_POINT: u32 = 0x400;
const SETUP_FILENAME: &str = "dsdpi-update.exe";

fn install_dir() -> io::Result<PathBuf> {
    // Use the OS-resolved folder, not an environment variable inherited by the elevated process.
    let mut path = null_mut();
    let status =
        unsafe { SHGetKnownFolderPath(&FOLDERID_ProgramFilesX64, 0, null_mut(), &mut path) };
    if status < 0 || path.is_null() {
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
    let root = root.canonicalize()?;
    if current != root.join("dsdpi.exe") {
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
        let metadata = fs::symlink_metadata(&self.path)?;
        if metadata.file_attributes() & REPARSE_POINT != 0 || metadata.len() != self.size {
            return Err(io::Error::other("Kurulum dosyası değişmiş."));
        }
        // Deny writes and deletion until the installer process has opened the image.
        let file = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&self.path)?;
        let mut bytes = Vec::new();
        (&file).take(self.size + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 != self.size || Sha256::digest(&bytes).as_slice() != self.digest {
            return Err(io::Error::other(
                "Kurulum dosyasının SHA-256 doğrulaması başarısız.",
            ));
        }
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
