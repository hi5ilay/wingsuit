//! Downloads with a pinned size and hash, so a tampered file is never used.

use std::path::Path;

use anyhow::{Context, Result, ensure};
use futures_util::StreamExt;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

#[derive(Debug, Clone, Copy)]
pub struct Package {
    pub label: &'static str,
    pub url: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
    /// Folder (for archives) or file name inside the voice folder.
    pub installs: &'static str,
}

impl Package {
    pub fn is_installed(&self, dir: &Path) -> bool {
        dir.join(self.installs).exists()
    }
}

/// Fetch one package into `dir`. `progress` gets the bytes received so far.
pub async fn install(package: Package, dir: &Path, mut progress: impl FnMut(u64)) -> Result<()> {
    if package.is_installed(dir) {
        progress(package.bytes);
        return Ok(());
    }
    tokio::fs::create_dir_all(dir).await?;
    let partial = dir.join(format!("{}.partial", package.installs));
    let fetched = fetch(package, &partial, &mut progress).await;
    let result = match fetched {
        Ok(()) => {
            let (from, dir) = (partial.clone(), dir.to_owned());
            tokio::task::spawn_blocking(move || unpack(package, &from, &dir)).await?
        }
        Err(error) => Err(error),
    };
    // Already moved into place when the package is a single file.
    let _ = tokio::fs::remove_file(&partial).await;
    result
}

async fn fetch(package: Package, to: &Path, progress: &mut impl FnMut(u64)) -> Result<()> {
    let response = reqwest::get(package.url).await.and_then(|r| r.error_for_status())
        .with_context(|| format!("Could not download {}", package.label))?;
    let mut file = tokio::fs::File::create(to).await?;
    let mut hash = Sha256::new();
    let mut received = 0u64;
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.with_context(|| format!("The download of {} was interrupted", package.label))?;
        received += chunk.len() as u64;
        ensure!(received <= package.bytes, "{} is larger than expected", package.label);
        hash.update(&chunk);
        file.write_all(&chunk).await?;
        progress(received);
    }
    file.flush().await?;
    let actual: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    ensure!(actual == package.sha256, "{} did not match its checksum, so it was thrown away", package.label);
    Ok(())
}

fn unpack(package: Package, from: &Path, dir: &Path) -> Result<()> {
    if !package.url.ends_with(".tar.bz2") {
        return std::fs::rename(from, dir.join(package.installs)).context("Could not save the download");
    }
    // Unpack beside the target and move it in at the end, so a crash cannot leave half a model.
    let staging = dir.join(format!("{}.staging", package.installs));
    if staging.exists() {
        std::fs::remove_dir_all(&staging)?;
    }
    let archive = std::io::BufReader::new(std::fs::File::open(from)?);
    tar::Archive::new(bzip2::read::BzDecoder::new(archive)).unpack(&staging)
        .with_context(|| format!("Could not unpack {}", package.label))?;
    std::fs::rename(staging.join(package.installs), dir.join(package.installs)).context("The archive had an unexpected layout")?;
    std::fs::remove_dir_all(&staging)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncReadExt;

    async fn serve(body: Vec<u8>, name: &str) -> &'static str {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/{name}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let _ = socket.read(&mut [0; 2048]).await;
            let head = format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len());
            socket.write_all(head.as_bytes()).await.unwrap();
            let _ = socket.write_all(&body).await;
        });
        Box::leak(url.into_boxed_str())
    }

    fn hash(body: &[u8]) -> &'static str {
        let hex: String = Sha256::digest(body).iter().map(|b| format!("{b:02x}")).collect();
        Box::leak(hex.into_boxed_str())
    }

    #[tokio::test]
    async fn installs_an_archive_and_reports_progress() {
        let mut builder = tar::Builder::new(bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::fast()));
        let mut header = tar::Header::new_gnu();
        header.set_size(5);
        header.set_mode(0o644);
        header.set_cksum();
        builder.append_data(&mut header, "voice/model.onnx", &b"hello"[..]).unwrap();
        let body = builder.into_inner().unwrap().finish().unwrap();
        let package = Package { label: "Voice", bytes: body.len() as u64, sha256: hash(&body), installs: "voice", url: serve(body, "v.tar.bz2").await };
        let dir = tempfile::tempdir().unwrap();
        let mut last = 0;
        install(package, dir.path(), |n| last = n).await.unwrap();
        assert_eq!(last, package.bytes);
        assert_eq!(std::fs::read(dir.path().join("voice/model.onnx")).unwrap(), b"hello");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "leftovers were not cleaned up");
    }

    #[tokio::test]
    async fn a_tampered_file_is_thrown_away() {
        let body = b"evil!".to_vec();
        let package = Package { label: "Voice", bytes: 5, sha256: hash(b"hello"), installs: "v.onnx", url: serve(body, "v.onnx").await };
        let dir = tempfile::tempdir().unwrap();
        let error = install(package, dir.path(), |_| {}).await.unwrap_err();
        assert!(error.to_string().contains("checksum"));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
