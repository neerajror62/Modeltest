//! Offline, integrity-checked weight loading for the frozen single-block architecture.
//! Loaded weights have no mutable accessor, and no file remains mapped or open.
use crate::artifact_verifier::{verify_artifact, ArtifactManifest, ManifestArtifactEntry};
use crate::path_guard::{normalize_key, PathGuard};
use crate::tensor_layout::{ModelTensorLayout, ShardDescriptor, TensorDType, TensorDescriptor};
use crate::transformer_block::FrozenBlockWeights;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::File,
    io::{Cursor, Read},
    path::{Path, PathBuf},
};

pub const RUNTIME_MANIFEST: &str = "local_paths/models/runtime.json";
pub const ARCHITECTURE: &str = "winengine_single_block_v1";
const MAX_HEADER: usize = 1024 * 1024;
const NAMES: [&str; 7] = [
    "attn_norm",
    "ffn_norm",
    "attn_out_proj",
    "mlp_gate_proj",
    "mlp_up_proj",
    "mlp_down_proj",
    "lm_head_proj",
];

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WeightFormat {
    Gguf,
    Safetensors,
    CustomQuant,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalArtifact {
    pub relative_path: String,
    pub byte_len: u64,
    pub sha256: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WeightManifest {
    pub version: u32,
    pub architecture: String,
    pub format: WeightFormat,
    pub weights: LocalArtifact,
    pub vocabulary: LocalArtifact,
    pub hidden_dim: usize,
    pub ffn_dim: usize,
    pub num_heads: usize,
    pub vocab_size: usize,
    pub context_tokens: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MountError {
    Missing,
    Restricted,
    Empty,
    Integrity,
    RamLimit,
    UnsupportedArchitecture,
    InvalidFormat,
    InvalidTensor,
    Io,
}

impl MountError {
    pub fn notice(self) -> &'static str {
        match self {
            Self::Missing => "Install a local model and vocabulary before turning the engine on.",
            Self::Restricted => "A model asset is in a restricted location.",
            Self::Empty | Self::InvalidFormat | Self::InvalidTensor => {
                "The model assets are incomplete or invalid."
            }
            Self::Integrity => "A local model asset failed its integrity check.",
            Self::RamLimit => "The local model exceeds the configured Max RAM limit.",
            Self::UnsupportedArchitecture => {
                "This model is not compatible with the embedded single-block engine."
            }
            Self::Io => "A local model asset could not be read.",
        }
    }
}

fn approved_model_file(
    guard: &PathGuard,
    root: &Path,
    relative: &str,
) -> Result<PathBuf, MountError> {
    if !relative.starts_with("local_paths/models/")
        || !crate::edit_plan::is_project_relative(
            relative.strip_prefix("local_paths/models/").unwrap_or(""),
        )
        || crate::tensor_layout::is_weights_meta_path(relative)
    {
        return Err(MountError::Restricted);
    }
    let canonical_root = root.canonicalize().map_err(|_| MountError::Missing)?;
    let expected = canonical_root.join(relative);
    let checked = guard.check_path(relative);
    if !checked.allowed
        || normalize_key(&checked.canonical_path) != normalize_key(&expected.to_string_lossy())
    {
        return Err(MountError::Restricted);
    }
    Ok(PathBuf::from(checked.canonical_path))
}

pub fn read_manifest(guard: &PathGuard, root: &Path) -> Result<WeightManifest, MountError> {
    let path = approved_model_file(guard, root, RUNTIME_MANIFEST)?;
    let file = File::open(path).map_err(|_| MountError::Missing)?;
    if !file
        .metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= 64 * 1024)
    {
        return Err(MountError::InvalidFormat);
    }
    let mut bytes = Vec::new();
    file.take(64 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| MountError::Io)?;
    if bytes.len() > 64 * 1024 {
        return Err(MountError::InvalidFormat);
    }
    let manifest: WeightManifest =
        serde_json::from_slice(&bytes).map_err(|_| MountError::InvalidFormat)?;
    if manifest.version != 1 || manifest.architecture != ARCHITECTURE {
        return Err(MountError::UnsupportedArchitecture);
    }
    manifest.dimensions()?;
    Ok(manifest)
}

impl WeightManifest {
    fn dimensions(&self) -> Result<[(usize, usize); 7], MountError> {
        let (h, f, v) = (self.hidden_dim, self.ffn_dim, self.vocab_size);
        if h == 0
            || h > 16_384
            || f == 0
            || f > 65_536
            || !(4..=262_144).contains(&v)
            || self.num_heads == 0
            || h % self.num_heads != 0
            || !(16..=8192).contains(&self.context_tokens)
        {
            return Err(MountError::InvalidTensor);
        }
        Ok([(1, h), (1, h), (h, h), (f, h), (f, h), (h, f), (v, h)])
    }

    pub fn decoded_bytes(&self) -> Result<u64, MountError> {
        self.dimensions()?
            .into_iter()
            .try_fold(0u64, |total, (rows, cols)| {
                (rows as u64)
                    .checked_mul(cols as u64)
                    .and_then(|n| n.checked_mul(4))
                    .and_then(|n| total.checked_add(n))
                    .ok_or(MountError::RamLimit)
            })
    }

    /// Peak loading and resident tokenizer/forward-buffer estimates. Raw weight
    /// bytes coexist with decoded buffers during mount, then are released.
    pub fn required_bytes(&self) -> Result<u64, MountError> {
        let work = 4 * 1024 * 1024
            + 128 * self.hidden_dim as u64
            + 8 * self.ffn_dim as u64
            + 32 * self.vocab_size as u64;
        self.decoded_bytes()?
            .checked_add(self.weights.byte_len)
            .and_then(|n| n.checked_add(self.vocabulary.byte_len.checked_mul(5)?))
            .and_then(|n| n.checked_add(work))
            .ok_or(MountError::RamLimit)
    }
}

pub(crate) fn verified_snapshot(
    guard: &PathGuard,
    root: &Path,
    asset: &LocalArtifact,
    cap: u64,
) -> Result<(PathBuf, Vec<u8>), MountError> {
    let path = approved_model_file(guard, root, &asset.relative_path)?;
    let file = File::open(&path).map_err(|_| MountError::Missing)?;
    let metadata = file.metadata().map_err(|_| MountError::Io)?;
    if !metadata.is_file() {
        return Err(MountError::InvalidFormat);
    }
    if metadata.len() == 0 || asset.byte_len == 0 {
        return Err(MountError::Empty);
    }
    if asset.byte_len != metadata.len() {
        return Err(MountError::Integrity);
    }
    if asset.byte_len > cap {
        return Err(MountError::RamLimit);
    }
    if asset.sha256.len() != 64 || !asset.sha256.bytes().all(|x| x.is_ascii_hexdigit()) {
        return Err(MountError::Integrity);
    }
    let entries = HashMap::from([(
        "asset".into(),
        ManifestArtifactEntry {
            id: "asset".into(),
            expected_sha256: asset.sha256.clone(),
            expected_size_bytes: Some(asset.byte_len),
            kind: "model".into(),
        },
    )]);
    if !verify_artifact(
        guard,
        &ArtifactManifest {
            schema_version: "1".into(),
            artifacts: entries,
        },
        "asset",
        &path,
    )
    .valid
    {
        return Err(MountError::Integrity);
    }
    // Validate the exact copied bytes too; a replacement between verification
    // and decode cannot enter the model. No writable mapping aliases these bytes.
    let len = usize::try_from(asset.byte_len).map_err(|_| MountError::RamLimit)?;
    let mut data = Vec::new();
    data.try_reserve_exact(len)
        .map_err(|_| MountError::RamLimit)?;
    data.resize(len, 0);
    let mut file = file;
    file.read_exact(&mut data)
        .map_err(|_| MountError::Integrity)?;
    let mut extra = [0];
    if file.read(&mut extra).map_err(|_| MountError::Io)? != 0
        || !hex::encode(Sha256::digest(&data)).eq_ignore_ascii_case(&asset.sha256)
    {
        return Err(MountError::Integrity);
    }
    Ok((path, data))
}

pub struct FrozenWeights {
    path: PathBuf,
    layout: ModelTensorLayout,
    tensors: [Box<[f32]>; 7],
}

impl FrozenWeights {
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn layout(&self) -> &ModelTensorLayout {
        &self.layout
    }
    pub fn projection(&self) -> &[f32] {
        &self.tensors[6]
    }
    pub fn block(&self) -> FrozenBlockWeights<'_> {
        FrozenBlockWeights {
            attn_norm: &self.tensors[0],
            ffn_norm: &self.tensors[1],
            attn_out_proj: &self.tensors[2],
            mlp_gate_proj: &self.tensors[3],
            mlp_up_proj: &self.tensors[4],
            mlp_down_proj: &self.tensors[5],
        }
    }
}

#[derive(Clone, Copy)]
enum Encoding {
    F32,
    F16,
    BF16,
    Q8,
    Q4,
}
impl Encoding {
    fn len(self, rows: usize, cols: usize) -> Option<usize> {
        match self {
            Self::F32 => rows.checked_mul(cols)?.checked_mul(4),
            Self::F16 | Self::BF16 => rows.checked_mul(cols)?.checked_mul(2),
            Self::Q8 | Self::Q4 if cols % 32 == 0 => rows
                .checked_mul(cols / 32)?
                .checked_mul(if matches!(self, Self::Q8) { 34 } else { 18 }),
            _ => None,
        }
    }

    fn decode(self, data: &[u8], elements: usize) -> Result<Box<[f32]>, MountError> {
        let mut values = Vec::new();
        values
            .try_reserve_exact(elements)
            .map_err(|_| MountError::RamLimit)?;
        match self {
            Self::F32 => {
                for bytes in data.chunks_exact(4) {
                    values.push(f32::from_le_bytes(bytes.try_into().unwrap()));
                }
            }
            Self::F16 => {
                for bytes in data.chunks_exact(2) {
                    values.push(half(u16::from_le_bytes([bytes[0], bytes[1]])));
                }
            }
            Self::BF16 => {
                for bytes in data.chunks_exact(2) {
                    values.push(f32::from_bits(
                        u32::from(u16::from_le_bytes([bytes[0], bytes[1]])) << 16,
                    ));
                }
            }
            Self::Q8 => {
                for block in data.chunks_exact(34) {
                    let scale = half(u16::from_le_bytes([block[0], block[1]]));
                    values.extend(block[2..].iter().map(|&n| f32::from(n as i8) * scale));
                }
            }
            Self::Q4 => {
                for block in data.chunks_exact(18) {
                    let scale = half(u16::from_le_bytes([block[0], block[1]]));
                    for shift in [0, 4] {
                        values.extend(
                            block[2..]
                                .iter()
                                .map(|&n| f32::from(((n >> shift) & 15) as i8 - 8) * scale),
                        );
                    }
                }
            }
        }
        if values.len() != elements || values.iter().any(|v| !v.is_finite()) {
            return Err(MountError::InvalidTensor);
        }
        Ok(values.into_boxed_slice())
    }
}

fn half(bits: u16) -> f32 {
    let sign = if bits & 0x8000 == 0 { 1.0 } else { -1.0 };
    let exponent = i32::from((bits >> 10) & 31);
    let mantissa = f32::from(bits & 1023);
    match exponent {
        0 => sign * mantissa * 2.0f32.powi(-24),
        31 if mantissa == 0.0 => sign * f32::INFINITY,
        31 => f32::NAN,
        _ => sign * (1.0 + mantissa / 1024.0) * 2.0f32.powi(exponent - 15),
    }
}

struct TensorEntry {
    name: String,
    dims: Vec<usize>,
    start: usize,
    length: Option<usize>,
    encoding: Encoding,
}

#[derive(Deserialize)]
struct SafeEntry {
    dtype: String,
    shape: Vec<usize>,
    data_offsets: [usize; 2],
}

fn json_entries(data: &[u8], custom: bool) -> Result<(usize, Vec<TensorEntry>), MountError> {
    let mut start = 0;
    if custom {
        if !data.starts_with(b"WENGQ1\0\0") {
            return Err(MountError::InvalidFormat);
        }
        start = 8;
    }
    let size = usize::try_from(u64::from_le_bytes(
        data.get(start..start + 8)
            .ok_or(MountError::InvalidFormat)?
            .try_into()
            .unwrap(),
    ))
    .map_err(|_| MountError::InvalidFormat)?;
    if size == 0 || size > MAX_HEADER {
        return Err(MountError::InvalidFormat);
    }
    let payload = start + 8 + size;
    let json: HashMap<String, serde_json::Value> = serde_json::from_slice(
        data.get(start + 8..payload)
            .ok_or(MountError::InvalidFormat)?,
    )
    .map_err(|_| MountError::InvalidFormat)?;
    if json.keys().filter(|k| *k != "__metadata__").count() != NAMES.len() {
        return Err(MountError::UnsupportedArchitecture);
    }
    let mut entries = Vec::new();
    for (name, value) in json {
        if name == "__metadata__" {
            continue;
        }
        let entry: SafeEntry =
            serde_json::from_value(value).map_err(|_| MountError::InvalidFormat)?;
        let encoding = match entry.dtype.as_str() {
            "F32" => Encoding::F32,
            "F16" => Encoding::F16,
            "BF16" => Encoding::BF16,
            "Q8_0" if custom => Encoding::Q8,
            "Q4_0" if custom => Encoding::Q4,
            _ => return Err(MountError::InvalidTensor),
        };
        let length = entry.data_offsets[1]
            .checked_sub(entry.data_offsets[0])
            .ok_or(MountError::InvalidTensor)?;
        entries.push(TensorEntry {
            name,
            dims: entry.shape,
            start: entry.data_offsets[0],
            length: Some(length),
            encoding,
        });
    }
    Ok((payload, entries))
}

fn take<'a>(cursor: &mut Cursor<&'a [u8]>, len: usize) -> Result<&'a [u8], MountError> {
    let pos = cursor.position() as usize;
    let end = pos.checked_add(len).ok_or(MountError::InvalidFormat)?;
    if end > MAX_HEADER {
        return Err(MountError::InvalidFormat);
    }
    let part = cursor
        .get_ref()
        .get(pos..end)
        .ok_or(MountError::InvalidFormat)?;
    cursor.set_position(end as u64);
    Ok(part)
}
fn u32le(cursor: &mut Cursor<&[u8]>) -> Result<u32, MountError> {
    Ok(u32::from_le_bytes(take(cursor, 4)?.try_into().unwrap()))
}
fn sizele(cursor: &mut Cursor<&[u8]>) -> Result<usize, MountError> {
    usize::try_from(u64::from_le_bytes(take(cursor, 8)?.try_into().unwrap()))
        .map_err(|_| MountError::InvalidFormat)
}
fn gguf_str<'a>(cursor: &mut Cursor<&'a [u8]>) -> Result<&'a str, MountError> {
    let len = sizele(cursor)?;
    std::str::from_utf8(take(cursor, len)?).map_err(|_| MountError::InvalidFormat)
}
fn skip_metadata(cursor: &mut Cursor<&[u8]>, kind: u32, array_ok: bool) -> Result<(), MountError> {
    let width = match kind {
        0 | 1 | 7 => 1,
        2 | 3 => 2,
        4..=6 => 4,
        10..=12 => 8,
        8 => {
            gguf_str(cursor)?;
            return Ok(());
        }
        9 if array_ok => {
            let item = u32le(cursor)?;
            let count = sizele(cursor)?;
            if count > 1_000_000 {
                return Err(MountError::InvalidFormat);
            }
            for _ in 0..count {
                skip_metadata(cursor, item, false)?;
            }
            return Ok(());
        }
        _ => return Err(MountError::InvalidFormat),
    };
    take(cursor, width)?;
    Ok(())
}
fn gguf_entries(data: &[u8]) -> Result<(usize, Vec<TensorEntry>), MountError> {
    let mut cursor = Cursor::new(data);
    if take(&mut cursor, 4)? != b"GGUF" || !matches!(u32le(&mut cursor)?, 2 | 3) {
        return Err(MountError::InvalidFormat);
    }
    let n = sizele(&mut cursor)?;
    let metadata = sizele(&mut cursor)?;
    if n != NAMES.len() || metadata > 4096 {
        return Err(MountError::UnsupportedArchitecture);
    }
    let mut alignment = 32usize;
    for _ in 0..metadata {
        let key = gguf_str(&mut cursor)?;
        let kind = u32le(&mut cursor)?;
        if key == "general.alignment" && kind == 4 {
            alignment = u32le(&mut cursor)? as usize;
        } else if key == "general.architecture" {
            if kind != 8 || gguf_str(&mut cursor)? != ARCHITECTURE {
                return Err(MountError::UnsupportedArchitecture);
            }
        } else {
            skip_metadata(&mut cursor, kind, true)?;
        }
    }
    if !alignment.is_power_of_two() || !(4..=4096).contains(&alignment) {
        return Err(MountError::InvalidFormat);
    }
    let mut entries = Vec::new();
    for _ in 0..n {
        let name = gguf_str(&mut cursor)?.to_owned();
        let rank = u32le(&mut cursor)?;
        if !(1..=2).contains(&rank) {
            return Err(MountError::InvalidTensor);
        }
        let mut dims = (0..rank)
            .map(|_| sizele(&mut cursor))
            .collect::<Result<Vec<_>, _>>()?;
        dims.reverse();
        let encoding = match u32le(&mut cursor)? {
            0 => Encoding::F32,
            1 => Encoding::F16,
            2 => Encoding::Q4,
            8 => Encoding::Q8,
            _ => return Err(MountError::InvalidTensor),
        };
        let start = sizele(&mut cursor)?;
        if start % alignment != 0 {
            return Err(MountError::InvalidTensor);
        }
        entries.push(TensorEntry {
            name,
            dims,
            start,
            length: None,
            encoding,
        });
    }
    let payload = (cursor.position() as usize).div_ceil(alignment) * alignment;
    Ok((payload, entries))
}

pub fn mount_weights(
    guard: &PathGuard,
    root: &Path,
    manifest: &WeightManifest,
    cap_bytes: u64,
) -> Result<FrozenWeights, MountError> {
    if manifest.version != 1 || manifest.architecture != ARCHITECTURE {
        return Err(MountError::UnsupportedArchitecture);
    }
    if manifest.required_bytes()? > cap_bytes {
        return Err(MountError::RamLimit);
    }
    let (path, data) = verified_snapshot(guard, root, &manifest.weights, cap_bytes)?;
    let (payload, entries) = match manifest.format {
        WeightFormat::Gguf => gguf_entries(&data)?,
        WeightFormat::Safetensors => json_entries(&data, false)?,
        WeightFormat::CustomQuant => json_entries(&data, true)?,
    };
    let dims = manifest.dimensions()?;
    let mut descriptors = Vec::with_capacity(NAMES.len());
    let mut tensors: [Option<Box<[f32]>>; 7] = Default::default();
    let mut seen_ranges = Vec::new();
    let mut arena = 0u64;
    for entry in entries {
        let index = NAMES
            .iter()
            .position(|&name| name == entry.name)
            .ok_or(MountError::UnsupportedArchitecture)?;
        if tensors[index].is_some() {
            return Err(MountError::InvalidTensor);
        }
        let (rows, cols) = dims[index];
        let expected = if index < 2 {
            vec![cols]
        } else {
            vec![rows, cols]
        };
        if entry.dims != expected {
            return Err(MountError::InvalidTensor);
        }
        let length = entry
            .encoding
            .len(rows, cols)
            .ok_or(MountError::InvalidTensor)?;
        if entry.length.is_some_and(|n| n != length) {
            return Err(MountError::InvalidTensor);
        }
        let start = payload
            .checked_add(entry.start)
            .ok_or(MountError::InvalidTensor)?;
        let end = start.checked_add(length).ok_or(MountError::InvalidTensor)?;
        if seen_ranges.iter().any(|&(a, b)| start < b && a < end) {
            return Err(MountError::InvalidTensor);
        }
        seen_ranges.push((start, end));
        let values = entry.encoding.decode(
            data.get(start..end).ok_or(MountError::InvalidTensor)?,
            rows.checked_mul(cols).ok_or(MountError::RamLimit)?,
        )?;
        let byte_len = (values.len() as u64) * 4;
        let offset = arena.div_ceil(64) * 64;
        arena = offset + byte_len;
        descriptors.push(TensorDescriptor {
            name: entry.name,
            layer_index: 0,
            dtype: TensorDType::F32,
            shape: expected,
            byte_offset: offset,
            byte_len,
            alignment_bytes: 64,
            read_only: true,
        });
        tensors[index] = Some(values);
    }
    if manifest.format != WeightFormat::Gguf {
        seen_ranges.sort_unstable();
        let mut cursor = payload;
        for (start, end) in seen_ranges {
            if start != cursor {
                return Err(MountError::InvalidTensor);
            }
            cursor = end;
        }
        if cursor != data.len() {
            return Err(MountError::InvalidTensor);
        }
    }
    if tensors.iter().any(Option::is_none) {
        return Err(MountError::InvalidTensor);
    }
    Ok(FrozenWeights {
        path,
        tensors: tensors.map(|t| t.expect("validated complete tensors")),
        layout: ModelTensorLayout {
            model_id: ARCHITECTURE.into(),
            hidden_dim: manifest.hidden_dim,
            ffn_dim: manifest.ffn_dim,
            num_layers: 1,
            num_heads: manifest.num_heads,
            shards: vec![ShardDescriptor {
                shard_id: "frozen".into(),
                relative_path: manifest.weights.relative_path.clone(),
                total_bytes: arena,
                tensors: descriptors,
            }],
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w32(out: &mut Vec<u8>, word: u32) {
        out.extend_from_slice(&word.to_le_bytes());
    }
    fn w64(out: &mut Vec<u8>, word: u64) {
        out.extend_from_slice(&word.to_le_bytes());
    }
    fn string(out: &mut Vec<u8>, value: &str) {
        w64(out, value.len() as u64);
        out.extend_from_slice(value.as_bytes());
    }

    #[test]
    fn gguf_reads_aligned_little_endian_tensor_payloads() {
        let mut data = b"GGUF".to_vec();
        w32(&mut data, 3);
        w64(&mut data, NAMES.len() as u64);
        w64(&mut data, 2);
        string(&mut data, "general.architecture");
        w32(&mut data, 8);
        string(&mut data, ARCHITECTURE);
        string(&mut data, "general.alignment");
        w32(&mut data, 4);
        w32(&mut data, 64);
        for (index, name) in NAMES.iter().enumerate() {
            string(&mut data, name);
            w32(&mut data, 1);
            w64(&mut data, 32);
            w32(&mut data, 8); // GGUF Q8_0
            w64(&mut data, index as u64 * 64);
        }
        let head = data.len().div_ceil(64) * 64;
        data.resize(head, 0);
        for _ in NAMES {
            data.extend_from_slice(&0x3c00u16.to_le_bytes()); // half precision 1
            data.extend_from_slice(&[3; 32]);
            data.extend_from_slice(&[0; 30]);
        }
        let (payload, tensors) = gguf_entries(&data).unwrap();
        assert_eq!(payload, head);
        let last = &tensors[6];
        let from = payload + last.start;
        let values = last.encoding.decode(&data[from..from + 34], 32).unwrap();
        assert_eq!(values.as_ref(), &[3.0; 32]);
    }

    #[test]
    fn custom_q4_decodes_low_then_high_nibbles() {
        let header: HashMap<_, _> = NAMES.iter().enumerate().map(|(i, &name)| (name,
            serde_json::json!({"dtype":"Q4_0", "shape":[32], "data_offsets":[i*18,(i+1)*18]}))).collect();
        let json = serde_json::to_vec(&header).unwrap();
        let mut data = b"WENGQ1\0\0".to_vec();
        w64(&mut data, json.len() as u64);
        data.extend_from_slice(&json);
        for _ in NAMES {
            data.extend_from_slice(&0x3c00u16.to_le_bytes());
            data.extend_from_slice(&[0xf0; 16]);
        }
        let (payload, tensors) = json_entries(&data, true).unwrap();
        let first = tensors.iter().find(|t| t.start == 0).unwrap();
        let values = first
            .encoding
            .decode(&data[payload..payload + 18], 32)
            .unwrap();
        assert_eq!(&values[..16], &[-8.0; 16]);
        assert_eq!(&values[16..], &[7.0; 16]);
        assert!(json_entries(&data, false).is_err());
    }
}
