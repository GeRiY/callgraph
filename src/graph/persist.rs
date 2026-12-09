//! A tényekből számolt, drágán épülő szerkezetek oldalfájlja a `facts.bin` mellett (`.callgraph/calls.bin`: az
//! előre-irányú hívásgráf CSR-je), hogy egy egyszeri CLI-futás ne építse újra. A `facts.bin` formátumától független:
//! saját fejléc (`CGS1`, verzió, a futó build ujjlenyomata, a gráf generációja, a tartalom ellenőrző összege), utána a
//! tartalom (MessagePack, mezőnevek nélkül, LZ4-gyel).
//!
//! A generáció a tények ujjlenyomata (`Fingerprint`: a fájlok útja a bejárás sorrendjében + a tárolt bélyegük): ha
//! bármi eltér (más build, más fájlkészlet, szerkesztett fájl, csonka vagy sérült fájl), az olvasás `None`, a hívó
//! csendben újraépít és felülír. A túl nagy tartalom nem íródik ki (`MAX_BYTES`), a korábbi fájl ilyenkor törlődik.

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde::Serialize;
use serde::de::DeserializeOwned;

/// Az oldalfájl eleje.
const MAGIC: &[u8; 4] = b"CGS1";
/// Az oldalfájl saját formátum-verziója (a `facts.bin` `FORMAT_VERSION`-jétől független).
const VERSION: u32 = 1;
/// Ennél nagyobb (tömörített) tartalom nem kerül lemezre: a gráf ilyenkor folyamatonként épül, mint eddig.
const MAX_BYTES: usize = if cfg!(test) { 1 << 16 } else { 32 << 20 };

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// A gráf generációja: FNV-1a a bemenetek (fájl-út, bélyeg) sorozatán. Folyamatok és platformok között stabil.
pub(crate) struct Fingerprint(u64);

impl Fingerprint {
    pub(crate) fn new() -> Self {
        Self(FNV_OFFSET)
    }

    fn byte(&mut self, byte: u8) {
        self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(FNV_PRIME);
    }

    /// Egy szöveg (a végén elválasztóval, hogy két szomszédos szöveg határa is számítson).
    pub(crate) fn text(&mut self, text: &str) {
        for &byte in text.as_bytes() {
            self.byte(byte);
        }
        self.byte(0xff);
    }

    pub(crate) fn number(&mut self, value: u64) {
        for byte in value.to_le_bytes() {
            self.byte(byte);
        }
    }

    pub(crate) fn finish(&self) -> u64 {
        self.0
    }
}

/// A tartalom ellenőrző összege (8 bájtos lépésekben: a több MB-os tartalmon is ezredmásodperc alatt).
fn checksum(bytes: &[u8]) -> u64 {
    let mut hash = FNV_OFFSET ^ bytes.len() as u64;
    let mut chunks = bytes.chunks_exact(8);
    for chunk in &mut chunks {
        let mut word = [0u8; 8];
        word.copy_from_slice(chunk);
        hash = (hash ^ u64::from_le_bytes(word))
            .wrapping_mul(FNV_PRIME)
            .rotate_left(23);
    }
    for &byte in chunks.remainder() {
        hash = (hash ^ u64::from(byte)).wrapping_mul(FNV_PRIME);
    }
    hash
}

/// Atomikus írás: ideiglenes fájl (folyamat + számláló), majd átnevezés (mint a `codec` írásai; Windowson is a
/// meglévő fájlt cseréli).
fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".tmp{}-{n}", std::process::id()));
    let tmp = std::path::PathBuf::from(tmp);
    let written = fs::write(&tmp, bytes).and_then(|()| fs::rename(&tmp, path));
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written
}

/// Az érték kiírása a generációval. `false`, ha nem került lemezre (kódolási / írási hiba, vagy a tartalom a
/// korlátnál nagyobb): ilyenkor a régi fájl sem marad ott, a következő folyamat újraépít.
pub(crate) fn write<T: Serialize>(path: &Path, generation: u64, value: &T) -> bool {
    let stored = encode(generation, value)
        .filter(|bytes| bytes.len() <= MAX_BYTES)
        .is_some_and(|bytes| write_atomic(path, &bytes).is_ok());
    if !stored {
        let _ = fs::remove_file(path);
    }
    stored
}

/// A teljes fájl-tartalom: fejléc + tömörített érték.
fn encode<T: Serialize>(generation: u64, value: &T) -> Option<Vec<u8>> {
    let raw = rmp_serde::to_vec(value).ok()?;
    let payload = lz4_flex::block::compress_prepend_size(&raw);
    let tool = crate::io::tool_version();
    let tool_len = u32::try_from(tool.len()).ok()?;
    let mut out = Vec::with_capacity(payload.len() + tool.len() + 32);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&generation.to_le_bytes());
    out.extend_from_slice(&checksum(&payload).to_le_bytes());
    out.extend_from_slice(&tool_len.to_le_bytes());
    out.extend_from_slice(tool.as_bytes());
    out.extend_from_slice(&payload);
    Some(out)
}

/// Egy `u32` a szelet elejéről; a maradékkal.
fn take_u32(bytes: &[u8]) -> Option<(u32, &[u8])> {
    let (head, rest) = bytes.split_at_checked(4)?;
    Some((u32::from_le_bytes(head.try_into().ok()?), rest))
}

/// Egy `u64` a szelet elejéről; a maradékkal.
fn take_u64(bytes: &[u8]) -> Option<(u64, &[u8])> {
    let (head, rest) = bytes.split_at_checked(8)?;
    Some((u64::from_le_bytes(head.try_into().ok()?), rest))
}

/// A tárolt érték, ha a fájl ép, a futó build írta és a generációja a kért; különben `None` (nem pánikol, nem
/// foglal irreálisan sokat).
pub(crate) fn read<T: DeserializeOwned>(path: &Path, generation: u64) -> Option<T> {
    let bytes = fs::read(path).ok()?;
    decode(&bytes, generation)
}

/// A tárolt érték a saját generációjával, a várt generáció ismerete nélkül — az előre-olvasáshoz (a fájl a
/// háttérben olvasódik, amíg a tények betöltődnek); az egyezést a hívó ellenőrzi.
pub(crate) fn read_any<T: DeserializeOwned>(path: &Path) -> Option<(u64, T)> {
    let bytes = fs::read(path).ok()?;
    decode_any(&bytes, None)
}

fn decode<T: DeserializeOwned>(bytes: &[u8], generation: u64) -> Option<T> {
    decode_any(bytes, Some(generation)).map(|(_, value)| value)
}

/// A fejléc ellenőrzése és a tartalom kibontása; `expected`: csak ez a generáció jó (eltérésnél a tartalom ki sem
/// bomlik).
fn decode_any<T: DeserializeOwned>(bytes: &[u8], expected: Option<u64>) -> Option<(u64, T)> {
    let rest = bytes.strip_prefix(MAGIC.as_slice())?;
    let (version, rest) = take_u32(rest)?;
    let (stored, rest) = take_u64(rest)?;
    let (sum, rest) = take_u64(rest)?;
    let (tool_len, rest) = take_u32(rest)?;
    let (tool, payload) = rest.split_at_checked(tool_len as usize)?;
    if version != VERSION
        || expected.is_some_and(|generation| generation != stored)
        || tool != crate::io::tool_version().as_bytes()
        || sum != checksum(payload)
    {
        return None;
    }
    let (size, _) = take_u32(payload)?;
    // az LZ4 legfeljebb ~255-szörös tömörítést ad: ennél nagyobb állított méret sérült fejet jelent
    if size as usize > payload.len().saturating_mul(255).saturating_add(64) {
        return None;
    }
    let raw = lz4_flex::block::decompress_size_prepended(payload).ok()?;
    let value = rmp_serde::from_slice(&raw).ok()?;
    Some((stored, value))
}

#[cfg(test)]
mod tests {
    use super::*;

    type Sample = Vec<(u32, String)>;

    fn sample() -> Sample {
        vec![(1, "App\\Order::save".to_owned()), (7, "run".to_owned())]
    }

    fn temp(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("callgraph-persist-{}-{name}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir.join("calls.bin")
    }

    #[test]
    fn a_stored_value_comes_back_only_for_its_generation() {
        let path = temp("generation");
        assert!(write(&path, 42, &sample()));
        assert_eq!(read::<Sample>(&path, 42), Some(sample()));
        assert_eq!(read::<Sample>(&path, 43), None);
        // előre-olvasva: a tárolt generációval együtt, az egyezést a hívó nézi
        assert_eq!(read_any::<Sample>(&path), Some((42, sample())));
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn corrupt_truncated_or_foreign_bytes_read_as_none_without_panicking() {
        let bytes = encode(5, &sample()).unwrap();
        assert_eq!(decode::<Sample>(&bytes, 5), Some(sample()));
        // minden csonkolás és minden egybájtos sérülés: `None`
        for cut in 0..bytes.len() {
            assert_eq!(decode::<Sample>(&bytes[..cut], 5), None, "cut {cut}");
        }
        for at in 0..bytes.len() {
            let mut broken = bytes.clone();
            broken[at] ^= 0x5a;
            assert_eq!(decode::<Sample>(&broken, 5), None, "flip {at}");
        }
        assert_eq!(decode::<Sample>(b"garbage", 5), None);
        assert_eq!(decode::<Sample>(b"CGB1\x05\x00\x00\x00garbage", 5), None);
    }

    #[test]
    fn an_oversized_value_is_not_stored_and_the_old_file_is_removed() {
        let path = temp("oversize");
        assert!(write(&path, 1, &sample()));
        // nem tömöríthető tartalom a korlát fölött
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let big: Vec<u64> = (0..MAX_BYTES / 4)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                seed
            })
            .collect();
        assert!(!write(&path, 2, &big));
        assert!(!path.exists());
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn the_fingerprint_depends_on_order_boundaries_and_numbers() {
        let of = |parts: &[&str], number: u64| {
            let mut hash = Fingerprint::new();
            for part in parts {
                hash.text(part);
            }
            hash.number(number);
            hash.finish()
        };
        assert_eq!(of(&["a", "b"], 1), of(&["a", "b"], 1));
        assert_ne!(of(&["a", "b"], 1), of(&["b", "a"], 1));
        assert_ne!(of(&["ab"], 1), of(&["a", "b"], 1));
        assert_ne!(of(&["a", "b"], 1), of(&["a", "b"], 2));
    }
}
