//! The harness's `goofi`: the doors the engines spawn — `vst3-scan` and `host` — as the real
//! binary answers them.
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.first().map(String::as_str) {
        Some("vst3-scan") => goofi_audio::vst3::scan_main(&args[1..]),
        Some("host") => goofi_runtime::hosted::host_main(&args[1..]),
        _ => 2,
    };
    std::process::exit(code);
}
