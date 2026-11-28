//! Génère les liaisons FFmpeg avec bindgen et configure l'édition de liens.
//!
//! Recherche FFmpeg dans `FFMPEG_DIR` ou, par défaut, dans
//! `third_party/ffmpeg/<abi>/` (produit par `scripts/build-ffmpeg-android.sh`).

use std::env;
use std::path::{Path, PathBuf};

fn abi_for_target(target: &str) -> &'static str {
    if target.starts_with("aarch64-linux-android") {
        "arm64-v8a"
    } else if target.starts_with("armv7-linux-androideabi") {
        "armeabi-v7a"
    } else if target.starts_with("x86_64-linux-android") {
        "x86_64"
    } else if target.starts_with("i686-linux-android") {
        "x86"
    } else {
        "host"
    }
}

fn ndk_sysroot(target: &str) -> Option<PathBuf> {
    if let Ok(p) = env::var("CARGO_NDK_SYSROOT_PATH") {
        return Some(PathBuf::from(p));
    }
    if !target.contains("android") {
        return None;
    }
    let ndk = env::var("ANDROID_NDK_HOME")
        .or_else(|_| env::var("ANDROID_NDK_ROOT"))
        .or_else(|_| env::var("NDK_HOME"))
        .ok()?;
    let host = if cfg!(windows) {
        "windows-x86_64"
    } else if cfg!(target_os = "macos") {
        "darwin-x86_64"
    } else {
        "linux-x86_64"
    };
    let p = Path::new(&ndk)
        .join("toolchains")
        .join("llvm")
        .join("prebuilt")
        .join(host)
        .join("sysroot");
    p.exists().then_some(p)
}

fn main() {
    println!("cargo:rerun-if-env-changed=FFMPEG_DIR");
    println!("cargo:rerun-if-env-changed=ANDROID_NDK_HOME");
    println!("cargo:rerun-if-changed=build.rs");

    let target = env::var("TARGET").expect("TARGET absent");
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let ffmpeg_dir = env::var("FFMPEG_DIR").map(PathBuf::from).unwrap_or_else(|_| {
        manifest
            .parent()
            .unwrap()
            .join("third_party")
            .join("ffmpeg")
            .join(abi_for_target(&target))
    });

    let include = ffmpeg_dir.join("include");
    let lib = ffmpeg_dir.join("lib");
    if !include.join("libavformat").join("avformat.h").exists() {
        panic!(
            "En-têtes FFmpeg introuvables dans {}.\n\
             Compilez FFmpeg avec scripts/build-ffmpeg-android.sh ou définissez FFMPEG_DIR.",
            include.display()
        );
    }

    println!("cargo:rustc-link-search=native={}", lib.display());
    for l in ["avformat", "avcodec", "swresample", "avutil"] {
        println!("cargo:rustc-link-lib=dylib={l}");
    }
    println!("cargo:include={}", include.display());

    let mut builder = bindgen::Builder::default()
        .header_contents(
            "ffsys_wrapper.h",
            "#include <libavformat/avformat.h>\n\
             #include <libavformat/avio.h>\n\
             #include <libavcodec/avcodec.h>\n\
             #include <libavutil/avutil.h>\n\
             #include <libavutil/channel_layout.h>\n\
             #include <libavutil/opt.h>\n\
             #include <libavutil/dict.h>\n\
             #include <libavutil/replaygain.h>\n\
             #include <libavutil/samplefmt.h>\n\
             #include <libswresample/swresample.h>\n",
        )
        .clang_arg(format!("-I{}", include.display()))
        .allowlist_function("av_.*|avformat_.*|avcodec_.*|avio_.*|swr_.*")
        .allowlist_type("AV.*|Swr.*")
        .allowlist_var("AV_.*|AVSEEK_.*|AVIO_.*|AVFMT_.*|LIBAV.*|LIBSWRESAMPLE.*|FF_.*")
        .default_enum_style(bindgen::EnumVariation::NewType {
            is_bitfield: false,
            is_global: false,
        })
        .derive_default(true)
        .layout_tests(false)
        .generate_comments(false)
        .parse_callbacks(Box::new(bindgen::CargoCallbacks::new()));

    if let Some(sysroot) = ndk_sysroot(&target) {
        // En-têtes internes de clang (stddef.h…) fournis par le NDK : un
        // libclang isolé (paquet PyPI, LLVM d'une autre version) n'a pas
        // forcément les siens.
        if let Some(prebuilt) = sysroot.parent() {
            if let Ok(rd) = std::fs::read_dir(prebuilt.join("lib").join("clang")) {
                let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path().join("include")).filter(|p| p.join("stddef.h").exists()).collect();
                dirs.sort();
                if let Some(inc) = dirs.pop() {
                    builder = builder.clang_arg(format!("-isystem{}", inc.display()));
                }
            }
        }
        builder = builder.clang_arg(format!("--sysroot={}", sysroot.display()));
    }

    let bindings = builder
        .generate()
        .expect("Échec de la génération des liaisons FFmpeg (vérifiez LIBCLANG_PATH)");

    let out = PathBuf::from(env::var("OUT_DIR").unwrap()).join("bindings.rs");
    bindings
        .write_to_file(&out)
        .expect("Impossible d'écrire bindings.rs");
}
