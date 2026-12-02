use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let win32_dir = out_dir.join("win32_import_libs");
    let _ = fs::create_dir_all(&win32_dir);

    // 1. Copy pure Win32 import libs from gnu self-contained (never shadowing gnullvm UCRT libs)
    if let Ok(output) = Command::new("rustc").arg("--print=sysroot").output() {
        if output.status.success() {
            let sysroot = String::from_utf8_lossy(&output.stdout).trim().to_string();
            let gnu_self = PathBuf::from(sysroot)
                .join("lib")
                .join("rustlib")
                .join("x86_64-pc-windows-gnu")
                .join("lib")
                .join("self-contained");
            for lib in [
                "libshell32.a",
                "libgdi32.a",
                "libadvapi32.a",
                "libopengl32.a",
                "libole32.a",
                "liboleaut32.a",
                "libuuid.a",
                "libwinmm.a",
                "libbcrypt.a",
                "libcrypt32.a",
                "libsecur32.a",
                "libpsapi.a",
                "libmsimg32.a",
                "libwinspool.a",
            ] {
                let src = gnu_self.join(lib);
                let dst = win32_dir.join(lib);
                if src.exists() {
                    let _ = fs::copy(&src, &dst);
                }
            }
        }
    }

    // 2. DirectX / DWM import names requested by wgpu/d3d12 crates:
    //    their real DLL import symbols are already supplied by windows_x86_64_gnullvm's libwindows.0.52.0.a.
    //    Provide valid empty AR archives so rust-lld accepts -l<name> and resolves symbols from libwindows.0.52.0.a.
    let empty_ar = b"!<arch>\n";
    for stub in [
        "libcfgmgr32.a",
        "libd2d1.a",
        "libd3d12.a",
        "libd3dcompiler.a",
        "libdcomp.a",
        "libdwrite.a",
        "libdxgi.a",
        "libwindowscodecs.a",
    ] {
        let _ = fs::write(win32_dir.join(stub), empty_ar);
    }

    println!("cargo:rustc-link-search=native={}", win32_dir.display());
    println!("cargo:rustc-link-lib=windows.0.52.0");

    // 3. Embed multi-resolution Windows EXE icon (.ico -> pure-Rust Win32 .res -> rust-lld .rsrc)
    println!("cargo:rerun-if-changed=assets/app_icon.ico");
    let ico_path = PathBuf::from("assets/app_icon.ico");
    if let Ok(ico_bytes) = fs::read(&ico_path) {
        if let Some(res_bytes) = build_win32_icon_res(&ico_bytes) {
            let res_path = out_dir.join("app_icon.res");
            if fs::write(&res_path, res_bytes).is_ok() {
                println!("cargo:rustc-link-arg={}", res_path.display());
            }
        }
    }
}

/// Pure-Rust Win32 binary `.res` builder from a standard `.ico` file (zero rc.exe/windres needed!).
/// Emits RT_ICON (3) entries 1..=N and RT_GROUP_ICON (14) entry 1 so Windows Explorer & Taskbar show the icon.
fn build_win32_icon_res(ico: &[u8]) -> Option<Vec<u8>> {
    if ico.len() < 6 {
        return None;
    }
    let id_type = u16::from_le_bytes([ico[2], ico[3]]);
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    if id_type != 1 || count == 0 || ico.len() < 6 + count * 16 {
        return None;
    }

    let mut res = Vec::with_capacity(ico.len() + 512);

    // 32-byte empty resource file header required by Win32 .res specification
    push_res_record(&mut res, 0, 0, 0, 0, &[]);

    // Build RT_GROUP_ICON payload (6-byte header + N * 14-byte GRPICONDIRENTRY)
    let mut group_data = Vec::with_capacity(6 + count * 14);
    group_data.extend_from_slice(&0u16.to_le_bytes());
    group_data.extend_from_slice(&1u16.to_le_bytes());
    group_data.extend_from_slice(&(count as u16).to_le_bytes());

    for i in 0..count {
        let off = 6 + i * 16;
        let entry = &ico[off..off + 16];
        let bytes_in_res = u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
        let img_offset = u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]) as usize;
        if img_offset + bytes_in_res > ico.len() {
            return None;
        }
        let icon_id = (i + 1) as u16;
        // RT_ICON = 3
        push_res_record(
            &mut res,
            3,
            icon_id,
            0x1010,
            0x0409,
            &ico[img_offset..img_offset + bytes_in_res],
        );

        // Copy first 12 bytes of ICONDIRENTRY + 2-byte resource ID
        group_data.extend_from_slice(&entry[0..12]);
        group_data.extend_from_slice(&icon_id.to_le_bytes());
    }

    // RT_GROUP_ICON = 14, ID = 1 (Explorer picks lowest ID as the executable's primary icon)
    push_res_record(&mut res, 14, 1, 0x1030, 0x0409, &group_data);
    Some(res)
}

fn push_res_record(
    out: &mut Vec<u8>,
    type_id: u16,
    name_id: u16,
    mem_flags: u16,
    lang_id: u16,
    data: &[u8],
) {
    out.extend_from_slice(&(data.len() as u32).to_le_bytes()); // DataSize
    out.extend_from_slice(&32u32.to_le_bytes()); // HeaderSize (32 bytes for numeric type+name)
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out.extend_from_slice(&type_id.to_le_bytes());
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out.extend_from_slice(&name_id.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // DataVersion
    out.extend_from_slice(&mem_flags.to_le_bytes()); // MemoryFlags
    out.extend_from_slice(&lang_id.to_le_bytes()); // LanguageId
    out.extend_from_slice(&0u32.to_le_bytes()); // Version
    out.extend_from_slice(&0u32.to_le_bytes()); // Characteristics
    out.extend_from_slice(data);
    while out.len() % 4 != 0 {
        out.push(0);
    }
}
