fn main() {
    println!("cargo:rerun-if-changed=csrc/opl3.c");
    println!("cargo:rerun-if-changed=csrc/opl3.h");
    println!("cargo:rerun-if-changed=csrc/shim.c");
    cc::Build::new().file("csrc/opl3.c").file("csrc/shim.c").include("csrc").opt_level(2).warnings(false).compile("nukedopl3");
}
