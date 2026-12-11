use std::io;

use anyhow::{Result, ensure};
use windows_sys::Win32::System::ApplicationInstallationAndServicing::{
    ApplyDeltaProvidedB, DELTA_INPUT, DELTA_INPUT_0,
};

fn input(bytes: &[u8]) -> DELTA_INPUT {
    DELTA_INPUT {
        Anonymous: DELTA_INPUT_0 {
            lpcStart: bytes.as_ptr().cast(),
        },
        uSize: bytes.len(),
        Editable: 0,
    }
}

pub fn apply(source: &[u8], patch: &[u8], size: usize) -> Result<Vec<u8>> {
    ensure!(
        (1..=crate::MAX_FILE_SIZE).contains(&size),
        "Invalid target size"
    );
    let mut target = vec![0; size];
    // MSDelta reads the borrowed inputs and writes into the exact-size caller buffer.
    let ok = unsafe {
        ApplyDeltaProvidedB(
            0,
            input(source),
            input(patch),
            target.as_mut_ptr().cast(),
            size,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(target)
}

#[cfg(feature = "generator")]
pub fn create(source: &[u8], target: &[u8]) -> Result<Vec<u8>> {
    use std::slice;
    use windows_sys::Win32::{
        Foundation::FILETIME,
        System::ApplicationInstallationAndServicing::{CreateDeltaB, DELTA_OUTPUT, DeltaFree},
    };

    const RAW: i64 = 1;
    const IGNORE_FILE_SIZE_LIMIT: i64 = 0x0002_0000;
    let mut output = DELTA_OUTPUT::default();
    let time = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let ok = unsafe {
        CreateDeltaB(
            RAW,
            IGNORE_FILE_SIZE_LIMIT,
            0,
            input(source),
            input(target),
            DELTA_INPUT::default(),
            DELTA_INPUT::default(),
            DELTA_INPUT::default(),
            &time,
            0,
            &mut output,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error().into());
    }
    ensure!(!output.lpStart.is_null(), "MSDelta returned no output");
    // The output buffer is owned by MSDelta and must be freed by the same API.
    let bytes =
        unsafe { slice::from_raw_parts(output.lpStart.cast::<u8>(), output.uSize).to_vec() };
    unsafe { DeltaFree(output.lpStart) };
    Ok(bytes)
}
