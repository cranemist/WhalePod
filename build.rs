//! 用 Windows SDK 自带的 rc.exe 把图标、版本信息和清单编进两个程序。

use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=res");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let version = std::env::var("CARGO_PKG_VERSION").unwrap();
    let rc = find_rc().expect("找不到 rc.exe，请安装 Windows SDK（Visual Studio 生成工具里自带）");

    for (bin, title, manifest) in [
        ("harness-window", "WhalePod", "window.manifest"),
        ("dsh-guard", "WhalePod background service", "guard.manifest"),
        ("whalepod-setup", "WhalePod Setup", "setup.manifest"),
    ] {
        let resource = out.join(format!("{bin}.res"));
        let script = out.join(format!("{bin}.rc"));
        std::fs::write(&script, script_text(title, &version, manifest)).unwrap();
        let status = Command::new(&rc)
            .args(["/nologo", "/fo"])
            .arg(&resource)
            .arg(&script)
            .status()
            .expect("无法运行 rc.exe");
        assert!(status.success(), "资源编译失败：{bin}");
        println!("cargo:rustc-link-arg-bin={bin}={}", resource.display());
    }

    // 安装程序要嵌进去的两个程序。打包脚本用环境变量指定；平时编译用空文件占位。
    let empty = out.join("empty.exe");
    if !empty.is_file() {
        std::fs::write(&empty, []).unwrap();
    }
    for (name, variable) in [("WHALEPOD_WINDOW_EXE", "WHALEPOD_WINDOW_EXE"), ("WHALEPOD_GUARD_EXE", "WHALEPOD_GUARD_EXE")] {
        println!("cargo:rerun-if-env-changed={variable}");
        let path = std::env::var(variable).map(PathBuf::from).unwrap_or_else(|_| empty.clone());
        if !path.is_file() {
            panic!("{variable} 指向的文件不存在：{}", path.display());
        }
        println!("cargo:rustc-env={name}={}", path.display());
    }
}

fn script_text(title: &str, version: &str, manifest: &str) -> String {
    let res = Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("res");
    let file = |name: &str| res.join(name).display().to_string().replace('\\', "\\\\");
    let numbers = format!("{},0", version.replace('.', ","));
    format!(
        r#"#pragma code_page(65001)
1 ICON "{icon}"
1 24 "{manifest}"
1 VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
FILEFLAGSMASK 0x3fL
FILEFLAGS 0x0L
FILEOS 0x40004L
FILETYPE 0x1L
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "080404b0"
    BEGIN
      VALUE "FileDescription", "{title}"
      VALUE "ProductName", "WhalePod"
      VALUE "FileVersion", "{version}"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x804, 1200
  END
END
"#,
        icon = file("app.ico"),
        manifest = file(manifest),
    )
}

fn find_rc() -> Option<PathBuf> {
    let kits = PathBuf::from(std::env::var("ProgramFiles(x86)").ok()?).join("Windows Kits\\10\\bin");
    let mut versions: Vec<PathBuf> =
        std::fs::read_dir(kits).ok()?.flatten().map(|e| e.path().join("x64\\rc.exe")).filter(|p| p.is_file()).collect();
    versions.sort();
    versions.pop()
}
