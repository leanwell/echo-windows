use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let ico_path = manifest_dir.join("assets").join("echo.ico");
    println!("cargo:rerun-if-changed={}", ico_path.display());
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");

    if !ico_path.exists() {
        panic!("Missing Windows icon file at {}", ico_path.display());
    }

    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    let rc_path = out_dir.join("echo.rc");
    let res_path = out_dir.join("echo.res");

    let pkg_ver = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.1.0".to_string());
    let mut ver_parts = pkg_ver
        .split('.')
        .filter_map(|p| p.parse::<u16>().ok())
        .collect::<Vec<_>>();
    while ver_parts.len() < 4 {
        ver_parts.push(0);
    }
    let ver_comma = format!(
        "{},{},{},{}",
        ver_parts[0], ver_parts[1], ver_parts[2], ver_parts[3]
    );
    let ver_str = format!("{pkg_ver}.0");

    let escaped_ico = ico_path.to_string_lossy().replace('\\', "\\\\");
    // GPUI loads Resource ID 1 via LoadImageW(..., PCWSTR(1 as _), IMAGE_ICON, ...).
    // Include VERSIONINFO so Windows Explorer and SMTC resolve ProductName / FileDescription = "Echo".
    let rc_contents = format!(
        "1 ICON \"{escaped_ico}\"\n\
1 VERSIONINFO\n\
FILEVERSION {ver_comma}\n\
PRODUCTVERSION {ver_comma}\n\
FILEFLAGSMASK 0x3fL\n\
FILEFLAGS 0x0L\n\
FILEOS 0x40004L\n\
FILETYPE 0x1L\n\
FILESUBTYPE 0x0L\n\
BEGIN\n\
    BLOCK \"StringFileInfo\"\n\
    BEGIN\n\
        BLOCK \"040904B0\"\n\
        BEGIN\n\
            VALUE \"FileDescription\", \"Echo\"\n\
            VALUE \"FileVersion\", \"{ver_str}\"\n\
            VALUE \"InternalName\", \"echo\"\n\
            VALUE \"OriginalFilename\", \"echo.exe\"\n\
            VALUE \"ProductName\", \"Echo\"\n\
            VALUE \"ProductVersion\", \"{ver_str}\"\n\
        END\n\
    END\n\
    BLOCK \"VarFileInfo\"\n\
    BEGIN\n\
        VALUE \"Translation\", 0x0409, 1200\n\
    END\n\
END\n"
    );
    fs::write(&rc_path, rc_contents).expect("failed to write echo.rc");

    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_env == "gnu" {
        let obj_path = out_dir.join("echo_res.o");
        let status = Command::new("windres")
            .arg(&rc_path)
            .arg("-O")
            .arg("coff")
            .arg("-o")
            .arg(&obj_path)
            .status()
            .expect("failed to invoke windres for Windows icon resource");
        assert!(status.success(), "windres exited with {status}");
        println!("cargo:rustc-link-arg-bins={}", obj_path.display());
        return;
    }

    let rc_exe = find_windows_rc_exe().expect(
        "Unable to locate Windows SDK resource compiler (rc.exe). Install Windows 10/11 SDK or run from a Visual Studio Developer shell.",
    );

    let output = Command::new(&rc_exe)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_path)
        .arg(&rc_path)
        .output()
        .unwrap_or_else(|e| panic!("failed to run {}: {e}", rc_exe.display()));

    if !output.status.success() {
        panic!(
            "rc.exe failed with {}: {}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    println!("cargo:rustc-link-arg-bins={}", res_path.display());
}

fn find_windows_rc_exe() -> Option<PathBuf> {
    let arch_dir = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        Ok("x86") => "x86",
        _ => "x64",
    };

    if let (Some(sdk_dir), Some(sdk_ver)) = (
        env::var_os("WindowsSdkDir"),
        env::var_os("WindowsSDKVersion"),
    ) {
        let clean_ver = sdk_ver.to_string_lossy().trim_matches('\\').to_string();
        let candidate = PathBuf::from(sdk_dir)
            .join("bin")
            .join(clean_ver)
            .join(arch_dir)
            .join("rc.exe");
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    if let Some(found) = find_on_path("rc.exe") {
        return Some(found);
    }

    for env_key in ["ProgramFiles(x86)", "ProgramFiles"] {
        let Some(root) = env::var_os(env_key) else {
            continue;
        };
        let kits_bin = Path::new(&root).join("Windows Kits").join("10").join("bin");
        if let Some(found) = newest_rc_in_kits_bin(&kits_bin, arch_dir) {
            return Some(found);
        }
    }

    None
}

fn find_on_path(binary: &str) -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    env::split_paths(&path_var)
        .map(|dir| dir.join(binary))
        .find(|p| p.is_file())
}

fn newest_rc_in_kits_bin(kits_bin: &Path, arch_dir: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(kits_bin).ok()?;
    let mut version_dirs: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.is_dir())
        .collect();
    version_dirs.sort();
    version_dirs.reverse();

    for dir in version_dirs {
        for arch in [arch_dir, "x64"] {
            let candidate = dir.join(arch).join("rc.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}
