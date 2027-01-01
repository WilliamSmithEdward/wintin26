use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=wintin26.rc");
    println!("cargo:rerun-if-changed=../../assets/wintin26.ico");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR not set"));
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();

    if target_env == "msvc" {
        let res_path = out_dir.join("wintin26.res");
        let status = Command::new("rc.exe")
            .args(["/fo", res_path.to_str().unwrap(), "wintin26.rc"])
            .status()
            .or_else(|_| {
                Command::new("llvm-rc.exe")
                    .args(["/fo", res_path.to_str().unwrap(), "wintin26.rc"])
                    .status()
            });
        if let Ok(st) = status {
            if st.success() {
                println!("cargo:rustc-link-arg-bin=wintin26={}", res_path.display());
            }
        }
    } else {
        // MinGW / LLVM-MinGW GNU toolchain: compile .rc into a COFF resource object via windres.
        let obj_path = out_dir.join("wintin26_icon.o");
        let mut compiled = false;
        for tool in ["x86_64-w64-mingw32-windres", "windres"] {
            if let Ok(st) = Command::new(tool)
                .args([
                    "-i",
                    "wintin26.rc",
                    "-o",
                    obj_path.to_str().unwrap(),
                    "-O",
                    "coff",
                ])
                .status()
            {
                if st.success() {
                    compiled = true;
                    break;
                }
            }
        }
        if compiled {
            println!("cargo:rustc-link-arg-bin=wintin26={}", obj_path.display());
        }
    }
}
