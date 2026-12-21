fn main() {
    // `mac::udid` reads the UDID of this Mac from MobileGestalt.
    println!("cargo:rustc-link-lib=dylib=MobileGestalt");
    println!("cargo:rustc-link-lib=framework=CoreFoundation");
    println!("cargo:rerun-if-changed=build.rs");
}
