//! Builds JSBSim from the `vendor/jsbsim` submodule with CMake, then compiles
//! the C ABI shim against it.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let jsbsim_src = manifest.join("../../vendor/jsbsim");
    if !jsbsim_src.join("CMakeLists.txt").exists() {
        panic!(
            "JSBSim sources not found at {}. Run `git submodule update --init --depth 1`.",
            jsbsim_src.display()
        );
    }

    // JSBSim is always built optimised: the FDM runs at 120 Hz even in debug
    // builds, and Release matches the CRT Rust links on MSVC (/MD).
    let dst = cmake::Config::new(&jsbsim_src)
        .profile("Release")
        .define("BUILD_SHARED_LIBS", "OFF")
        .define("BUILD_DOCS", "OFF")
        .define("BUILD_PYTHON_MODULE", "OFF")
        .define("SYSTEM_EXPAT", "OFF")
        .define("CMAKE_DISABLE_FIND_PACKAGE_CxxTest", "ON")
        .define("CMAKE_DISABLE_FIND_PACKAGE_PkgConfig", "ON")
        .define("CMAKE_POLICY_VERSION_MINIMUM", "3.5")
        .build_target("libJSBSim")
        .build();

    let build_src = dst.join("build/src");
    // Single-config generators (Make/Ninja) put the archive in build/src;
    // multi-config ones (Visual Studio, Xcode) add a Release subfolder.
    println!("cargo:rustc-link-search=native={}", build_src.display());
    println!("cargo:rustc-link-search=native={}", build_src.join("Release").display());
    println!("cargo:rustc-link-lib=static=JSBSim");

    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap();
    let mut shim = cc::Build::new();
    shim.cpp(true)
        .std("c++17")
        .file(manifest.join("cpp/shim.cpp"))
        .include(jsbsim_src.join("src"))
        .include(&build_src)
        .warnings(false);
    if target_os == "windows" {
        shim.define("JSBSIM_STATIC_LINK", None).define("_USE_MATH_DEFINES", None);
        println!("cargo:rustc-link-lib=wsock32");
        println!("cargo:rustc-link-lib=ws2_32");
    }
    shim.compile("zvjsb_shim");

    println!("cargo:rerun-if-changed=cpp/shim.cpp");
    println!("cargo:rerun-if-changed=build.rs");
}
