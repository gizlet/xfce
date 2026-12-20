//! The launcher is a regular, non-privileged Gizlet. The host owns the scope,
//! the FN menu, the user namespace allocation, and the final stop deadline.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[cfg(target_os = "linux")]
mod admin;
mod contract;
#[cfg(target_os = "linux")]
mod host;
#[cfg(target_os = "linux")]
mod mounts;
#[cfg(any(target_os = "linux", test))]
mod pad;
#[cfg(target_os = "linux")]
mod session;

#[cfg(target_os = "linux")]
fn main() {
    use std::{env, path::Path, process};
    let mut args = env::args_os();
    let exe = args.next().unwrap_or_default();
    if Path::new(&exe)
        .file_name()
        .is_some_and(|p| p == "gizlet-admin")
    {
        match admin::client(args.collect()) {
            Ok(code) => process::exit(code),
            Err(e) => {
                eprintln!("gizlet-admin: {e}");
                process::exit(1)
            }
        }
    }
    let result = match args.next().as_deref().and_then(|v| v.to_str()) {
        None => host::start(),
        Some("--pad") => host::verify().and_then(|_| pad::run().map_err(std::io::Error::other)),
        _ => Err(contract::invalid(
            "Launch Gizlet Desktop from the Gizlet OS launcher",
        )),
    };
    if let Err(error) = result {
        eprintln!("Gizlet Desktop: {error}");
        process::exit(1);
    }
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("This package runs on Gizlet OS ARM64. Use scripts/dev.sh test for host checks.");
    std::process::exit(2);
}
