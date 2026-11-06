//! `fella-fs [--change] <folder>`: the files MCP server for one folder,
//! over standard input and output (RFC 0001). Without `--change` the
//! folder may only be read. It is meant to run as a program of the
//! control plane, under its sandbox (the control plane's RFC 0018).

use std::process::ExitCode;

const USAGE: &str = "usage: fella-fs [--change] <folder>";

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (change, folder) = match args.as_slice() {
        [flag, folder] if flag == "--change" => (true, folder),
        [folder] if !folder.starts_with('-') => (false, folder),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::FAILURE;
        }
    };
    let local = match agent_fs::Local::new(std::path::Path::new(folder)) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("fella-fs: {e}");
            return ExitCode::FAILURE;
        }
    };
    let input = tokio::io::BufReader::new(tokio::io::stdin());
    match agent_fs::serve(&local, change, input, tokio::io::stdout()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("fella-fs: {e}");
            ExitCode::FAILURE
        }
    }
}
