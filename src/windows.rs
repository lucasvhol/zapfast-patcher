use std::{
    env,
    ffi::{OsStr, OsString},
    fs::{self, File, OpenOptions},
    io,
    mem::size_of,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::{MetadataExt, OpenOptionsExt},
        io::{FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    ptr,
};

use anyhow::{Context, Result, bail, ensure};
use windows_sys::Win32::{
    Foundation::INVALID_HANDLE_VALUE,
    Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_DELETE_ON_CLOSE, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_SHARE_READ, GetFileVersionInfoSizeW, GetFileVersionInfoW, MOVEFILE_REPLACE_EXISTING,
        MOVEFILE_WRITE_THROUGH, MoveFileExW, VS_FIXEDFILEINFO, VerQueryValueW,
    },
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        },
        Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW},
        Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
    },
};

const EXE_NAME: &str = "zapfast.exe";

fn wide(value: &OsStr) -> Vec<u16> {
    value.encode_wide().chain([0]).collect()
}

fn name_is_exe(name: &OsStr) -> bool {
    name.eq_ignore_ascii_case(EXE_NAME)
}

pub fn open_read(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected a regular file",
        ));
    }
    Ok(file)
}

fn install_folder(key: &str, name: &str) -> Option<PathBuf> {
    let key = wide(OsStr::new(key));
    let name = wide(OsStr::new(name));
    let mut value = vec![0u16; 32768];
    let mut bytes = (value.len() * size_of::<u16>()) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            ptr::null_mut(),
            value.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if status != 0 || bytes <= 2 {
        return None;
    }
    let units = bytes as usize / size_of::<u16>();
    Some(PathBuf::from(OsString::from_wide(&value[..units - 1])))
}

pub fn locate(explicit: Option<&Path>) -> Result<PathBuf> {
    if let Some(path) = explicit {
        ensure!(
            path.file_name().is_some_and(name_is_exe),
            "--exe must name zapfast.exe"
        );
        open_read(path).context("Cannot open the requested ZapFast executable")?;
        return Ok(path.canonicalize()?);
    }

    let mut candidates = Vec::new();
    let mut add = |dir: PathBuf| {
        let path = dir.join(EXE_NAME);
        if open_read(&path).is_ok()
            && let Ok(path) = path.canonicalize()
            && !candidates.contains(&path)
        {
            candidates.push(path);
        }
    };
    for (key, value) in [
        (r"Software\ZapFast", "InstallFolder"),
        (
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{F2512314-384A-4002-9933-AB840FD01639}_is1",
            "InstallLocation",
        ),
    ] {
        if let Some(dir) = install_folder(key, value) {
            add(dir);
        }
    }
    if let Some(dir) = env::var_os("LOCALAPPDATA") {
        add(PathBuf::from(dir).join("Programs").join("ZapFast"));
    }
    if let Some(dir) = env::var_os("ProgramFiles") {
        add(PathBuf::from(dir).join("ZapFast"));
    }
    if let Ok(dir) = env::current_dir() {
        add(dir);
    }
    match candidates.as_slice() {
        [path] => Ok(path.clone()),
        [] => bail!("No ZapFast installation found. Pass --exe for a portable or custom location."),
        paths => {
            for path in paths {
                eprintln!("Found {}", path.display());
            }
            bail!("Several ZapFast installations were found. Select one with --exe.")
        }
    }
}

pub fn version(path: &Path) -> Result<[u16; 3]> {
    let filename = wide(path.as_os_str());
    let size = unsafe { GetFileVersionInfoSizeW(filename.as_ptr(), ptr::null_mut()) };
    ensure!(
        size > 0 && size <= 1024 * 1024,
        "Missing or invalid Windows version resource"
    );
    let mut data = vec![0u32; (size as usize).div_ceil(size_of::<u32>())];
    let ok = unsafe { GetFileVersionInfoW(filename.as_ptr(), 0, size, data.as_mut_ptr().cast()) };
    if ok == 0 {
        return Err(io::Error::last_os_error().into());
    }
    let root = [b'\\' as u16, 0];
    let mut info = ptr::null_mut();
    let mut len = 0;
    let ok = unsafe { VerQueryValueW(data.as_ptr().cast(), root.as_ptr(), &mut info, &mut len) };
    ensure!(
        ok != 0 && !info.is_null() && len as usize >= size_of::<VS_FIXEDFILEINFO>(),
        "Invalid Windows version resource"
    );
    // The pointer refers to the live buffer containing a complete fixed version record.
    let info = unsafe { ptr::read_unaligned(info.cast::<VS_FIXEDFILEINFO>()) };
    ensure!(
        info.dwSignature == 0xfeef_04bd && info.dwFileVersionLS & 0xffff == 0,
        "Unexpected file version"
    );
    Ok([
        (info.dwFileVersionMS >> 16) as u16,
        info.dwFileVersionMS as u16,
        (info.dwFileVersionLS >> 16) as u16,
    ])
}

pub fn verify_executable(path: &Path, bytes: &[u8], expected: [u16; 3]) -> Result<()> {
    ensure!(bytes.starts_with(b"MZ"), "Not a Windows executable");
    let offset = bytes
        .get(0x3c..0x40)
        .context("Truncated Windows executable")?;
    let offset = u32::from_le_bytes(offset.try_into()?) as usize;
    ensure!(
        bytes.get(offset..offset + 6) == Some(b"PE\0\0\x64\x86"),
        "Expected a Windows x64 executable"
    );
    let actual =
        version(path).with_context(|| format!("Read file version from {}", path.display()))?;
    ensure!(
        actual == expected,
        "Expected file version {}, found {}",
        crate::version_label(expected),
        crate::version_label(actual)
    );
    Ok(())
}

pub fn lock(path: &Path) -> Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
        .open(path.with_file_name(".zapfast-patcher.lock"))
        .context("Unable to lock the installation directory. Check permissions and close other patcher instances.")
}

pub fn ensure_closed(path: &Path) -> Result<()> {
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error()).context("List running applications");
    }
    let _snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot) };
    let mut process = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut found = unsafe { Process32FirstW(snapshot, &mut process) };
    while found != 0 {
        let len = process
            .szExeFile
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(process.szExeFile.len());
        let name = OsString::from_wide(&process.szExeFile[..len]);
        if name_is_exe(&name) {
            let running = process_path(process.th32ProcessID);
            ensure!(
                running.as_deref().is_some_and(|running| running != path),
                "Exit ZapFast completely, including from the system tray, and try again."
            );
        }
        found = unsafe { Process32NextW(snapshot, &mut process) };
    }
    Ok(())
}

fn process_path(pid: u32) -> Option<PathBuf> {
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return None;
    }
    let _process = unsafe { OwnedHandle::from_raw_handle(process) };
    let mut name = vec![0u16; 32768];
    let mut len = name.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(process, 0, name.as_mut_ptr(), &mut len) };
    if ok == 0 {
        return None;
    }
    fs::canonicalize(PathBuf::from(OsString::from_wide(&name[..len as usize]))).ok()
}

pub fn replace_file(staged: &Path, destination: &Path) -> Result<()> {
    let staged = wide(staged.as_os_str());
    let destination = wide(destination.as_os_str());
    // The staged file lives beside the destination. Omitting COPY_ALLOWED keeps
    // the operation a single same-volume rename.
    let ok = unsafe {
        MoveFileExW(
            staged.as_ptr(),
            destination.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error()).context("Replace ZapFast executable");
    }
    Ok(())
}
