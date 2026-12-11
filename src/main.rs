use std::{
    env, fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;

mod delta;
mod windows;

const MAX_FILE_SIZE: usize = 256 * 1024 * 1024;
const DELTA_FILE: &str = "zapfast.delta";

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: [u16; 3],
    original_sha256: String,
    enhanced_sha256: String,
    enhanced_size: usize,
    delta_sha256: String,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum State {
    Original,
    Enhanced,
}

impl Manifest {
    fn embedded() -> Result<Self> {
        let contents = option_env!("ZAPFAST_PATCH_MANIFEST")
            .context("this development build has no release manifest")?;
        Ok(serde_json::from_str(contents)?)
    }

    fn identify(&self, path: &Path, executable: &[u8]) -> Result<State> {
        let hash = sha256(executable);
        let state = if hash == self.original_sha256 {
            State::Original
        } else if hash == self.enhanced_sha256 {
            State::Enhanced
        } else {
            bail!(
                "Unsupported or modified executable ({}, SHA-256 {hash}). This patch supports ZapFast {}.",
                windows::version(path)
                    .map(version_label)
                    .unwrap_or_else(|_| "unknown version".to_owned()),
                self.version_label()
            );
        };
        windows::verify_executable(path, executable, self.version)?;
        Ok(state)
    }

    fn version_label(&self) -> String {
        version_label(self.version)
    }

    fn backup(&self, path: &Path) -> PathBuf {
        path.with_file_name(format!(
            "zapfast.exe.original-{}-{}.bak",
            self.version_label(),
            &self.original_sha256[..16]
        ))
    }
}

fn version_label([major, minor, patch]: [u16; 3]) -> String {
    format!("{major}.{minor}.{patch}")
}

fn sha256(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        encoded.push(char::from(HEX[(byte >> 4) as usize]));
        encoded.push(char::from(HEX[(byte & 15) as usize]));
    }
    encoded
}

fn read_bounded(path: &Path) -> Result<Vec<u8>> {
    let file = windows::open_read(path).with_context(|| format!("Open {}", path.display()))?;
    let size = file.metadata()?.len();
    ensure!(
        size <= MAX_FILE_SIZE as u64,
        "File is too large: {}",
        path.display()
    );
    let mut bytes = Vec::with_capacity(size as usize);
    file.take(MAX_FILE_SIZE as u64 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 == size,
        "File changed while reading: {}",
        path.display()
    );
    Ok(bytes)
}

fn stage(directory: &Path, bytes: &[u8]) -> Result<NamedTempFile> {
    let mut file = tempfile::Builder::new()
        .prefix(".zapfast-stage-")
        .tempfile_in(directory)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    Ok(file)
}

fn ensure_backup(path: &Path, backup: &Path, original: &[u8], manifest: &Manifest) -> Result<()> {
    match fs::symlink_metadata(backup) {
        Ok(_) => {
            ensure!(
                sha256(&read_bounded(backup)?) == manifest.original_sha256,
                "Backup hash mismatch: {}",
                backup.display()
            );
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            stage(path.parent().context("executable has no parent")?, original)?
                .persist_noclobber(backup)
                .with_context(|| format!("Save original to {}", backup.display()))?;
        }
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

fn replace(path: &Path, bytes: &[u8], expected_current: &str, version: [u16; 3]) -> Result<()> {
    let staged = stage(path.parent().context("executable has no parent")?, bytes)?;
    let staged_path = staged.into_temp_path();
    let staged_bytes = read_bounded(&staged_path)?;
    ensure!(
        staged_bytes == bytes,
        "Staged executable differs from the verified bytes"
    );
    windows::verify_executable(&staged_path, &staged_bytes, version)?;
    drop(staged_bytes);
    windows::ensure_closed(path)?;
    ensure!(
        sha256(&read_bounded(path)?) == expected_current,
        "ZapFast changed during patching. Retry with the correct release bundle."
    );
    windows::replace_file(&staged_path, path)?;
    Ok(())
}

fn run() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let Some(command) = args.next() else {
        usage();
        return Ok(());
    };
    if command == "--help" || command == "-h" {
        usage();
        return Ok(());
    }
    #[cfg(feature = "generator")]
    if command == "create" {
        return create(args.map(PathBuf::from).collect());
    }
    ensure!(
        command == "status" || command == "apply" || command == "restore",
        "Expected status, apply, or restore. Use --help for usage."
    );
    let explicit = match args.next() {
        None => None,
        Some(flag) if flag == "--exe" => {
            Some(PathBuf::from(args.next().context("Missing --exe path")?))
        }
        _ => bail!("Expected --exe <path>"),
    };
    ensure!(args.next().is_none(), "Unexpected argument");

    let manifest = Manifest::embedded()?;
    let path = windows::locate(explicit.as_deref())?;
    let _lock = if command == "status" {
        None
    } else {
        Some(windows::lock(&path)?)
    };
    let installed = read_bounded(&path)?;
    let state = manifest.identify(&path, &installed)?;
    let backup = manifest.backup(&path);
    println!("ZapFast {} at {}", manifest.version_label(), path.display());

    match state {
        State::Original if command == "apply" => {
            windows::ensure_closed(&path)?;
            let bundle = env::current_exe()?;
            let patch = read_bounded(&bundle.with_file_name(DELTA_FILE))?;
            ensure!(
                sha256(&patch) == manifest.delta_sha256,
                "Binary delta SHA-256 mismatch"
            );
            let enhanced = delta::apply(&installed, &patch, manifest.enhanced_size)?;
            ensure!(
                sha256(&enhanced) == manifest.enhanced_sha256,
                "Reconstructed executable SHA-256 mismatch"
            );
            ensure_backup(&path, &backup, &installed, &manifest)?;
            replace(
                &path,
                &enhanced,
                &manifest.original_sha256,
                manifest.version,
            )?;
            println!(
                "Enhancements applied. Original saved to {}",
                backup.display()
            );
        }
        State::Enhanced if command == "restore" => {
            windows::ensure_closed(&path)?;
            let original =
                read_bounded(&backup).context("A verified original backup is required")?;
            ensure!(
                sha256(&original) == manifest.original_sha256,
                "Backup SHA-256 mismatch"
            );
            replace(
                &path,
                &original,
                &manifest.enhanced_sha256,
                manifest.version,
            )?;
            println!("Original executable restored.");
        }
        State::Original => println!("Original executable."),
        State::Enhanced => println!("Enhancements already applied."),
    }
    Ok(())
}

fn usage() {
    println!("Usage: zapfast-patcher <status|apply|restore> [--exe <path-to-zapfast.exe>]");
}

#[cfg(feature = "generator")]
fn create(args: Vec<PathBuf>) -> Result<()> {
    let [original, enhanced, output, version, expected_hash] = args.as_slice() else {
        bail!(
            "Usage: zapfast-patcher create <official.exe> <enhanced.exe> <output-dir> <version> <official-sha256>"
        );
    };
    let version = version.to_str().context("Invalid version")?;
    let version: [u16; 3] = version
        .split('.')
        .map(str::parse)
        .collect::<Result<Vec<_>, _>>()?
        .try_into()
        .map_err(|_| anyhow::anyhow!("Expected a three-part version"))?;
    let original_bytes = read_bounded(original)?;
    let enhanced_bytes = read_bounded(enhanced)?;
    let original_sha256 = sha256(&original_bytes);
    let enhanced_sha256 = sha256(&enhanced_bytes);
    ensure!(
        expected_hash
            .to_str()
            .is_some_and(|expected| expected.eq_ignore_ascii_case(&original_sha256)),
        "The official executable SHA-256 differs from the pinned release"
    );
    ensure!(
        original_sha256 != enhanced_sha256,
        "Executables must differ"
    );
    windows::verify_executable(original, &original_bytes, version)?;
    windows::verify_executable(enhanced, &enhanced_bytes, version)?;

    let patch = delta::create(&original_bytes, &enhanced_bytes)?;
    ensure!(
        patch.len() < enhanced_bytes.len(),
        "Delta is larger than the enhanced executable"
    );
    ensure!(
        delta::apply(&original_bytes, &patch, enhanced_bytes.len())? == enhanced_bytes,
        "Delta round trip differs from the enhanced executable"
    );
    let manifest = Manifest {
        version,
        original_sha256,
        enhanced_sha256,
        enhanced_size: enhanced_bytes.len(),
        delta_sha256: sha256(&patch),
    };
    fs::create_dir_all(output)?;
    fs::write(output.join(DELTA_FILE), patch)?;
    fs::write(
        output.join("manifest.json"),
        serde_json::to_string(&manifest)?,
    )?;
    println!(
        "Generated and verified delta for ZapFast {}.",
        manifest.version_label()
    );
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Error: {error:#}");
            ExitCode::FAILURE
        }
    }
}
