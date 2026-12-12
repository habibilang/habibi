//! Turning `.o` / `.a` inputs into a flat list of object blobs.
use crate::{Input, LinkError};
use object::read::archive::ArchiveFile;

pub struct Blob {
    pub name: String,
    pub data: Vec<u8>,
    /// Plain `.o` inputs are always linked; archive members only when needed.
    pub direct: bool,
}

pub fn expand(inputs: &[Input]) -> Result<Vec<Blob>, LinkError> {
    let mut out = Vec::new();
    for i in inputs {
        if i.bytes.starts_with(b"!<arch>\n") {
            let ar = ArchiveFile::parse(&i.bytes[..])
                .map_err(|e| LinkError::Parse(format!("{}: {e}", i.name)))?;
            for m in ar.members() {
                let m = m.map_err(|e| LinkError::Parse(format!("{}: {e}", i.name)))?;
                let data = m
                    .data(&i.bytes[..])
                    .map_err(|e| LinkError::Parse(format!("{}: {e}", i.name)))?;
                // Skip members that are not ELF objects (e.g. LLVM bitcode).
                if data.starts_with(b"\x7fELF") {
                    let name = format!("{}({})", i.name, String::from_utf8_lossy(m.name()));
                    out.push(Blob {
                        name,
                        data: data.to_vec(),
                        direct: false,
                    });
                }
            }
        } else {
            out.push(Blob {
                name: i.name.clone(),
                data: i.bytes.clone(),
                direct: true,
            });
        }
    }
    Ok(out)
}
