//! Debian packages: an `ar` archive whose `data.tar` holds the files to
//! install, compressed or not.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use super::Error;

/// Extracts the files of `package` in a new directory of `work`, and
/// returns it.
pub fn extract(package: &Path, work: &Path) -> Result<PathBuf, Error> {
    let invalid = |e| Error::InvalidPackage(package.to_owned(), e);
    let mut archive = ar::Archive::new(File::open(package)?);
    while let Some(entry) = archive.next_entry() {
        let entry = entry.map_err(invalid)?;
        let name = String::from_utf8_lossy(entry.header().identifier())
            .trim_end_matches('/')
            .to_owned();
        let Some(compression) = name.strip_prefix("data.tar") else {
            continue;
        };
        let reader: Box<dyn Read> = match compression {
            "" => Box::new(entry),
            ".gz" => Box::new(flate2::read::GzDecoder::new(entry)),
            ".xz" => Box::new(liblzma::read::XzDecoder::new(entry)),
            ".lzma" => {
                let stream =
                    liblzma::stream::Stream::new_lzma_decoder(u64::MAX)
                        .map_err(|e| invalid(e.into()))?;
                Box::new(liblzma::read::XzDecoder::new_stream(entry, stream))
            }
            ".bz2" => Box::new(bzip2::read::BzDecoder::new(entry)),
            ".zst" => Box::new(zstd::Decoder::new(entry).map_err(invalid)?),
            _ => continue,
        };
        let destination = tempfile::tempdir_in(work)?.keep();
        tar::Archive::new(reader)
            .unpack(&destination)
            .map_err(invalid)?;
        return Ok(destination);
    }
    Err(invalid(std::io::Error::other("there is no data.tar")))
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    fn tar() -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_gnu();
        header.set_size(4);
        header.set_mode(0o644);
        header.set_cksum();
        builder
            .append_data(&mut header, "usr/lib/T.dylib", &b"data"[..])
            .unwrap();
        builder.into_inner().unwrap()
    }

    fn compress(kind: &str, data: &[u8]) -> Vec<u8> {
        match kind {
            "" | ".unknown" => data.to_vec(),
            ".gz" => {
                let mut e = flate2::write::GzEncoder::new(
                    Vec::new(),
                    flate2::Compression::fast(),
                );
                e.write_all(data).unwrap();
                e.finish().unwrap()
            }
            ".xz" => {
                let mut e = liblzma::write::XzEncoder::new(Vec::new(), 1);
                e.write_all(data).unwrap();
                e.finish().unwrap()
            }
            ".lzma" => {
                let options =
                    liblzma::stream::LzmaOptions::new_preset(1).unwrap();
                let stream =
                    liblzma::stream::Stream::new_lzma_encoder(&options)
                        .unwrap();
                let mut e =
                    liblzma::write::XzEncoder::new_stream(Vec::new(), stream);
                e.write_all(data).unwrap();
                e.finish().unwrap()
            }
            ".bz2" => {
                let mut e = bzip2::write::BzEncoder::new(
                    Vec::new(),
                    bzip2::Compression::fast(),
                );
                e.write_all(data).unwrap();
                e.finish().unwrap()
            }
            _ => zstd::encode_all(data, 1).unwrap(),
        }
    }

    fn deb(path: &Path, members: &[(&str, Vec<u8>)]) {
        let mut builder = ar::Builder::new(File::create(path).unwrap());
        for (name, data) in members {
            let header =
                ar::Header::new(name.as_bytes().to_vec(), data.len() as u64);
            builder.append(&header, data.as_slice()).unwrap();
        }
    }

    #[test]
    fn extracts_every_compression() {
        let dir = tempfile::tempdir().unwrap();
        for kind in ["", ".gz", ".xz", ".lzma", ".bz2", ".zst"] {
            let path = dir.path().join("t.deb");
            let data = format!("data.tar{kind}");
            deb(
                &path,
                &[
                    ("debian-binary", b"2.0\n".to_vec()),
                    ("data.tar.unknown", Vec::new()),
                    (&data, compress(kind, &tar())),
                ],
            );
            let root = extract(&path, dir.path()).unwrap();
            let file = root.join("usr/lib/T.dylib");
            assert_eq!(std::fs::read(file).unwrap(), b"data", "{kind}");
        }
    }

    #[test]
    fn reports_invalid_packages() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.deb");
        deb(&path, &[("control.tar.gz", Vec::new())]);
        assert!(matches!(
            extract(&path, dir.path()),
            Err(Error::InvalidPackage(..))
        ));
        deb(&path, &[("data.tar.gz", b"not gzip".to_vec())]);
        assert!(extract(&path, dir.path()).is_err());
        std::fs::write(&path, "not an archive").unwrap();
        assert!(extract(&path, dir.path()).is_err());
    }
}
