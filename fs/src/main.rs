//! `fella-fs [--change] <folder | s3://bucket/prefix>`: the files MCP
//! server for one folder or one bucket, over standard input and output
//! (RFC 0001). Without `--change` the place may only be read. It is meant
//! to run as a program of the control plane, under its sandbox (the
//! control plane's RFC 0018).
//!
//! A bucket's key is read from the environment, as a program's keys are
//! given to it: `AWS_ACCESS_KEY_ID` and `AWS_SECRET_ACCESS_KEY`, with
//! `AWS_REGION` (`us-east-1` when unset) and `FELLA_FS_S3_ENDPOINT` for
//! a store other than AWS, such as R2 or MinIO.

use std::process::ExitCode;

const USAGE: &str = "usage: fella-fs [--change] <folder | s3://bucket/prefix>";

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (change, place) = match args.as_slice() {
        [flag, place] if flag == "--change" => (true, place),
        [place] if !place.starts_with('-') => (false, place),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::FAILURE;
        }
    };
    let input = tokio::io::BufReader::new(tokio::io::stdin());
    let served = match place.strip_prefix("s3://") {
        Some(rest) => match bucket(rest).and_then(agent_fs::S3::new) {
            Ok(s3) => agent_fs::serve(&s3, change, input, tokio::io::stdout())
                .await
                .map_err(|e| e.to_string()),
            Err(e) => Err(e),
        },
        None => match agent_fs::Local::new(std::path::Path::new(place)) {
            Ok(local) => agent_fs::serve(&local, change, input, tokio::io::stdout())
                .await
                .map_err(|e| e.to_string()),
            Err(e) => Err(e),
        },
    };
    match served {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("fella-fs: {e}");
            ExitCode::FAILURE
        }
    }
}

/// The bucket named by `bucket/prefix`, with its key from the environment.
fn bucket(rest: &str) -> Result<agent_fs::Bucket, String> {
    let env = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    let (name, prefix) = rest.split_once('/').unwrap_or((rest, ""));
    let region = env("AWS_REGION").unwrap_or_else(|| "us-east-1".into());
    Ok(agent_fs::Bucket {
        endpoint: env("FELLA_FS_S3_ENDPOINT")
            .unwrap_or_else(|| format!("https://s3.{region}.amazonaws.com")),
        bucket: name.to_string(),
        prefix: prefix.to_string(),
        region,
        access_key_id: env("AWS_ACCESS_KEY_ID").ok_or("AWS_ACCESS_KEY_ID is not set")?,
        secret_access_key: env("AWS_SECRET_ACCESS_KEY")
            .ok_or("AWS_SECRET_ACCESS_KEY is not set")?,
    })
}
