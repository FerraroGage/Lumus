use std::env;
use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-env-changed=LUMINAIRE_PAYLOAD");
    println!("cargo:rerun-if-env-changed=LUMINAIRE_VERSION");
    println!("cargo:rerun-if-changed=build.rs");

    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("payload.zip");
    match env::var_os("LUMINAIRE_PAYLOAD").filter(|v| !v.is_empty()) {
        Some(src) => {
            let src = PathBuf::from(src);
            println!("cargo:rerun-if-changed={}", src.display());
            check_payload(&src);
            fs::copy(&src, &out).expect("could not copy LUMINAIRE_PAYLOAD");
        }
        None => {
            println!(
                "cargo:warning=LUMINAIRE_PAYLOAD is not set; embedding a placeholder payload"
            );
            write_placeholder(&out);
        }
    }

    let version = env::var("LUMINAIRE_VERSION")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| env::var("CARGO_PKG_VERSION").unwrap());
    println!("cargo:rustc-env=PL_VERSION={version}");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resources(&version);
    }
}

fn check_payload(path: &PathBuf) {
    let file = File::open(path).expect("could not open LUMINAIRE_PAYLOAD");
    let zip = zip::ZipArchive::new(file).expect("LUMINAIRE_PAYLOAD is not a zip file");
    let has_app = zip
        .file_names()
        .flatten()
        .any(|n| n == "luminaire.exe" || n.ends_with("/luminaire.exe"));
    assert!(
        has_app,
        "LUMINAIRE_PAYLOAD does not contain luminaire.exe"
    );
}

fn write_placeholder(out: &PathBuf) {
    let mut zip = zip::ZipWriter::new(File::create(out).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file("luminaire.exe", options).unwrap();
    zip.write_all(b"placeholder payload\n").unwrap();
    zip.finish().unwrap();
}

fn embed_resources(version: &str) {
    const ICON: &str = "../app/icons/icon.ico";
    println!("cargo:rerun-if-changed={ICON}");

    let mut parts = version
        .split(['.', '-', '+'])
        .map(|p| p.parse::<u16>().unwrap_or(0) as u64);
    let packed = (0..4).fold(0u64, |acc, _| (acc << 16) | parts.next().unwrap_or(0));

    let mut res = winresource::WindowsResource::new();
    res.set_icon(ICON)
        .set("ProductName", "Luminaire")
        .set("FileDescription", "Luminaire Setup")
        .set("CompanyName", "FerraroGage")
        .set("LegalCopyright", "MIT License")
        .set("OriginalFilename", "luminaire-setup.exe")
        .set("FileVersion", version)
        .set("ProductVersion", version)
        .set_version_info(winresource::VersionInfo::FILEVERSION, packed)
        .set_version_info(winresource::VersionInfo::PRODUCTVERSION, packed)
        .set_manifest(MANIFEST);
    res.compile().expect("could not compile Windows resources");
}

const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2, PerMonitor</dpiAwareness>
      <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
    </windowsSettings>
  </application>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
</assembly>
"#;
