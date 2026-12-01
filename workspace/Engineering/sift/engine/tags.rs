//! Tag portability: durable metadata lives with the file.
use std::io::Write;

pub const ADS_NAME: &str = "sift.tags";

/// Write tag ids to an NTFS alternate data stream so they survive rename/move.
pub fn write_stream(path: &Path, tags: &[TagId]) -> std::io::Result<()> {
    let mut stream = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .open(ads_path(path))?;
    let payload = serde_json::to_vec(&TagsPayload::new(tags))?;
    stream.write_all(&payload)?;
    Ok(())
}

fn ads_path(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(format!(":{ADS_NAME}"));
    PathBuf::from(s)
}
