#[path = "src\\icon_data.rs"]
mod icon_data;

use std::{env, fs, path::PathBuf, process::Command};

fn resource_path(path: &std::path::Path) -> String {
    path.to_string_lossy().replace('\\', "\\\\")
}

fn main() {
    println!("cargo:rerun-if-changed=src/icon_data.rs");
    println!("cargo:rerun-if-changed=build.rs");
    if !env::var("TARGET")
        .unwrap_or_default()
        .ends_with("windows-msvc")
    {
        return;
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let icon = out.join("stop-watch.ico");
    let manifest = out.join("stop-watch.manifest");
    let rc = out.join("stop-watch.rc");
    let res = out.join("stop-watch.res");
    let (pixels, mask) = icon_data::pixels_and_mask();
    let image_size = (40 + pixels.len() + mask.len()) as u32;
    let mut bytes = vec![0, 0, 1, 0, 1, 0, 32, 32, 0, 0, 1, 0, 32, 0];
    bytes.extend(image_size.to_le_bytes());
    bytes.extend(22u32.to_le_bytes());
    for value in [40u32, 32, 64] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend(1u16.to_le_bytes());
    bytes.extend(32u16.to_le_bytes());
    for value in [0u32, pixels.len() as u32, 0, 0, 0, 0] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend(pixels);
    bytes.extend(mask);
    fs::write(&icon, bytes).unwrap();
    fs::write(
        &manifest,
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity version="1.0.0.0" processorArchitecture="*" name="StopWatch" type="win32"/>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges>
    <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
  </requestedPrivileges></security></trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1"><application>
    <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
  </application></compatibility>
</assembly>
"#,
    )
    .unwrap();
    let version = [
        env::var("CARGO_PKG_VERSION_MAJOR").unwrap(),
        env::var("CARGO_PKG_VERSION_MINOR").unwrap(),
        env::var("CARGO_PKG_VERSION_PATCH").unwrap(),
        "0".into(),
    ]
    .join(",");
    fs::write(
        &rc,
        format!(
            r#"1 ICON "{}"
1 24 "{}"
1 VERSIONINFO
 FILEVERSION {}
 PRODUCTVERSION {}
 FILEFLAGSMASK 0x3fL
 FILEFLAGS 0L
 FILEOS 0x40004L
 FILETYPE 1L
 FILESUBTYPE 0L
BEGIN
 BLOCK "StringFileInfo"
 BEGIN
  BLOCK "040904b0"
  BEGIN
   VALUE "CompanyName", "Stop Watch\0"
   VALUE "FileDescription", "Stop Watch\0"
   VALUE "FileVersion", "{}\0"
   VALUE "InternalName", "StopWatch\0"
   VALUE "OriginalFilename", "Stop Watch.exe\0"
   VALUE "ProductName", "Stop Watch\0"
   VALUE "ProductVersion", "{}\0"
  END
 END
 BLOCK "VarFileInfo"
 BEGIN
  VALUE "Translation", 0x409, 1200
 END
END
"#,
            resource_path(&icon),
            resource_path(&manifest),
            version,
            version,
            env::var("CARGO_PKG_VERSION").unwrap(),
            env::var("CARGO_PKG_VERSION").unwrap()
        ),
    )
    .unwrap();
    let status = Command::new("rc.exe")
        .args(["/nologo", "/c65001", "/fo"])
        .arg(&res)
        .arg(&rc)
        .status()
        .expect(
            "Windows SDK rc.exe is required; build from a Visual Studio developer environment.",
        );
    assert!(status.success(), "Windows resource compilation failed.");
    println!("cargo:rustc-link-arg={}", res.display());
}
