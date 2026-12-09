//! The host's resource manifest.
//!
//! Same scheme as the JavaScript probe (`../wasm-state/frame_yield.mjs`): the
//! host scans a fixture directory, assigns ids in sorted key order, and pins
//! every id to the content hash of the file it names. The guest only ever holds
//! the integer ids (`SUSANOO_RESOURCE_TABLE`); on restore the host re-resolves
//! them and refuses a snapshot whose resources changed on disk.
//!
//! Nothing here is Susanoo product code: the fixture bytes are placeholders, so
//! this proves the identity scheme, not that a bitmap or an audio source can be
//! re-created.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Resource {
    pub id: u32,
    /// Game-relative key without the extension, e.g. `Graphics/Tilesets/Field`.
    pub key: String,
    /// Game-relative path with the extension, e.g. `Graphics/Tilesets/Field.png`.
    pub file: String,
    pub kind: String,
    pub bytes: usize,
    pub sha256: String,
    pub generation: u32,
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

fn walk(dir: &Path, sub: &str, out: &mut Vec<(String, String)>) -> std::io::Result<()> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir.join(sub))?
        .map(|e| e.map(|e| e.path()))
        .collect::<Result<_, _>>()?;
    entries.sort();
    for path in entries {
        let name = match path.file_name().and_then(|n| n.to_str()) {
            Some(name) => name.to_owned(),
            None => continue,
        };
        let rel = if sub.is_empty() {
            name.clone()
        } else {
            format!("{sub}/{name}")
        };
        if path.is_dir() {
            walk(dir, &rel, out)?;
        } else {
            out.push((rel, name));
        }
    }
    Ok(())
}

/// Scan `dir` and assign ids `1..=n` in sorted key order, exactly as the
/// JavaScript probe does, so both hosts hand the guest the same table.
pub fn scan(dir: &Path) -> std::io::Result<Vec<Resource>> {
    let mut files = Vec::new();
    walk(dir, "", &mut files)?;
    let mut resources: Vec<Resource> = files
        .into_iter()
        .map(|(rel, name)| {
            let key = match rel.rfind('.') {
                Some(dot) if dot > rel.rfind('/').map(|s| s + 1).unwrap_or(0) => {
                    rel[..dot].to_owned()
                }
                _ => rel.clone(),
            };
            let kind = match name.rfind('.') {
                Some(dot) => name[dot + 1..].to_owned(),
                None => String::new(),
            };
            let bytes = std::fs::read(dir.join(&rel)).unwrap_or_default();
            Resource {
                id: 0,
                key,
                file: rel,
                kind,
                bytes: bytes.len(),
                sha256: sha256_hex(&bytes),
                generation: 1,
            }
        })
        .collect();
    resources.sort_by(|a, b| a.key.cmp(&b.key));
    for (i, res) in resources.iter_mut().enumerate() {
        res.id = i as u32 + 1;
    }
    Ok(resources)
}

/// Re-resolve every recorded id against the files on disk. A resource whose
/// bytes changed is a different resource: refuse, instead of drawing something
/// the snapshot never saw.
pub fn re_resolve(dir: &Path, resources: &[Resource]) -> Result<Vec<String>, String> {
    let mut problems = Vec::new();
    let mut log = Vec::new();
    for res in resources {
        let path = dir.join(&res.file);
        let Ok(bytes) = std::fs::read(&path) else {
            problems.push(format!("id {} ({}): file missing", res.id, res.key));
            continue;
        };
        let sha = sha256_hex(&bytes);
        if sha != res.sha256 {
            problems.push(format!("id {} ({}): sha256 changed", res.id, res.key));
            continue;
        }
        log.push(format!(
            "[host] resource id {} -> {} ({}, {} B, sha256={}..., generation {})",
            res.id,
            res.key,
            res.kind,
            res.bytes,
            &res.sha256[..12.min(res.sha256.len())],
            res.generation
        ));
    }
    if problems.is_empty() {
        Ok(log)
    } else {
        Err(format!("refusing to restore: {}", problems.join("; ")))
    }
}

/// The `key -> id` table the guest receives at boot.
pub fn table(resources: &[Resource]) -> std::collections::BTreeMap<String, u32> {
    resources
        .iter()
        .map(|res| (res.key.clone(), res.id))
        .collect()
}
