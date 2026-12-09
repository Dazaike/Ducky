//! Embeds `assets/ducky.ico` (icon group id 1) and an application manifest as Win32 resources
//! without needing rc.exe:
//! the resources are written as a `.res` file that link.exe accepts directly.

use std::path::PathBuf;

const RT_ICON: u16 = 3;
const RT_MANIFEST: u16 = 24;
const RT_GROUP_ICON: u16 = 14;
const LANG_EN_US: u16 = 0x0409;

/// Common Controls v6 is mandatory for native-windows-gui; without it the exe fails to load.
const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
</assembly>
"#;

fn resource(out: &mut Vec<u8>, kind: u16, id: u16, flags: u16, data: &[u8]) {
    // RESOURCEHEADER: sizes, TYPE and NAME as ordinals, then version/flags/language.
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&32u32.to_le_bytes());
    out.extend_from_slice(&[0xFF, 0xFF]);
    out.extend_from_slice(&kind.to_le_bytes());
    out.extend_from_slice(&[0xFF, 0xFF]);
    out.extend_from_slice(&id.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // data version
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&LANG_EN_US.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // version
    out.extend_from_slice(&0u32.to_le_bytes()); // characteristics
    out.extend_from_slice(data);
    while out.len() % 4 != 0 {
        out.push(0);
    }
}

fn u16_at(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}

fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

fn main() {
    println!("cargo:rerun-if-changed=assets/ducky.ico");
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let ico = std::fs::read("assets/ducky.ico").expect("assets/ducky.ico");
    let count = u16_at(&ico, 4) as usize;

    let mut res = Vec::new();
    resource(&mut res, 0, 0, 0, &[]); // mandatory empty first resource

    let mut group = Vec::new();
    group.extend_from_slice(&0u16.to_le_bytes());
    group.extend_from_slice(&1u16.to_le_bytes());
    group.extend_from_slice(&(count as u16).to_le_bytes());

    for i in 0..count {
        let entry = 6 + i * 16;
        let size = u32_at(&ico, entry + 8) as usize;
        let offset = u32_at(&ico, entry + 12) as usize;
        let id = (i + 1) as u16;

        resource(&mut res, RT_ICON, id, 0x1010, &ico[offset..offset + size]);

        group.extend_from_slice(&ico[entry..entry + 12]); // width..bytes-in-res, as stored
        group.extend_from_slice(&id.to_le_bytes());
    }
    resource(&mut res, RT_GROUP_ICON, 1, 0x1030, &group);
    resource(&mut res, RT_MANIFEST, 1, 0x1030, MANIFEST.as_bytes());

    let path = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("ducky-icon.res");
    std::fs::write(&path, res).unwrap();
    println!("cargo:rustc-link-arg-bins={}", path.display());
}
