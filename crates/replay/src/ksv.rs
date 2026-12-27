use super::{error, input, Answer};
use openkart_archive::checksum;
use serde::Serialize;
use serde_json::{json, Value};
type Result<T> = std::result::Result<T, String>;

/// Bits 3–6 carry the request minus three. Zero also encodes no request.
pub fn motion_request(status: u32) -> Option<u32> {
    let code = (status >> 3) & 15;
    (code != 0).then_some(code + 3)
}

const SUPPORTED_VERSIONS: [i32; 4] = [8, 9, 11, 12];
const MAX_PLAYERS: usize = 8;
const MAX_RECORDS: usize = 8;

const V8_SLOTS: [&str; 13] = [
    "character",
    "paint",
    "kart",
    "plate",
    "goggle",
    "balloon",
    "equ2",
    "headband",
    "replay",
    "cane",
    "equ3",
    "apparel",
    "equ4",
];
const V10_SLOTS: [&str; 14] = [
    "character",
    "kartPaint",
    "characterColor",
    "kart",
    "plate",
    "goggle",
    "balloon",
    "equ2",
    "headband",
    "replay",
    "cane",
    "equ3",
    "apparel",
    "equ4",
];
const TAIL: [&str; 6] = ["equ5", "equ6", "equ7", "equ8", "equ9", "equ10"];
fn hash(version: i32, header: bool) -> u32 {
    checksum(
        format!(
            "KartRecord{}{}",
            version,
            if header { "Header" } else { "" }
        )
        .as_bytes(),
        0,
    )
}
fn version(hash_value: u32, header: bool) -> Result<i32> {
    for v in SUPPORTED_VERSIONS {
        if hash(v, header) == hash_value {
            return Ok(v);
        }
    }
    let suffix = (0..=20)
        .find(|v| hash(*v, header) == hash_value)
        .map(|v| format!(" = KartRecord{}{}", v, if header { "Header" } else { "" }))
        .unwrap_or_default();
    Err(format!(
        "unsupported KSV {} version ({:x}{})",
        if header { "header" } else { "record" },
        hash_value,
        suffix
    ))
}
fn encoding_version(value: &Value, kind: &str) -> Result<i32> {
    let number = coerce(value);
    SUPPORTED_VERSIONS
        .into_iter()
        .find(|&v| f64::from(v) == number)
        .ok_or_else(|| format!("unsupported KSV {kind} version ({number})"))
}

fn validate_versions(header: i32, record: i32) -> Result<()> {
    if header != record {
        return Err(format!(
            "KSV header v{header} does not match record v{record}."
        ));
    }
    Ok(())
}

fn validate_player_count(count: usize) -> Result<()> {
    if !(1..=MAX_PLAYERS).contains(&count) {
        return Err(format!("KSV supports 1 to {MAX_PLAYERS} players."));
    }
    Ok(())
}

fn validate_record_count(count: usize) -> Result<()> {
    if count > MAX_RECORDS {
        return Err(error("invalid KSV record count."));
    }
    Ok(())
}

fn string_value(words: Vec<u16>) -> Value {
    match String::from_utf16(&words) {
        Ok(s) => json!(s),
        Err(_) => json!({"$utf16":words}),
    }
}
fn words(v: &Value) -> Vec<u16> {
    if let Some(s) = v.as_str() {
        s.encode_utf16().collect()
    } else {
        v["$utf16"]
            .as_array()
            .map(|a| a.iter().map(|n| n.as_u64().unwrap_or(0) as u16).collect())
            .unwrap_or_default()
    }
}
struct Reader<'a> {
    data: &'a [u8],
    offset: usize,
}
impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, offset: 0 }
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self
            .offset
            .checked_add(n)
            .ok_or_else(|| error("KSV read out of bounds."))?;
        let out = self
            .data
            .get(self.offset..end)
            .ok_or_else(|| error("KSV read out of bounds."))?;
        self.offset = end;
        Ok(out)
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn i16(&mut self) -> Result<i16> {
        Ok(i16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn i32(&mut self) -> Result<i32> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn string(&mut self) -> Answer {
        let n = self.i32()?;
        if n < 0 {
            return Err(error("invalid KSV string length."));
        }
        let byte_count = (n as usize)
            .checked_mul(2)
            .ok_or_else(|| error("KSV read out of bounds."))?;
        let (pairs, _) = self.take(byte_count)?.as_chunks::<2>();
        Ok(string_value(
            pairs.iter().copied().map(u16::from_le_bytes).collect(),
        ))
    }
    fn blob(&mut self) -> Result<Vec<u8>> {
        let n = self.u32()? as usize;
        Ok(self.take(n)?.to_vec())
    }
}
fn coerce(v: &Value) -> f64 {
    if let Some(n) = v.as_f64() {
        n
    } else if let Some(s) = v.as_str() {
        s.trim().parse().unwrap_or(f64::NAN)
    } else if v == true {
        1.
    } else {
        0.
    }
}
fn word(v: &Value) -> u32 {
    let n = coerce(v);
    if !n.is_finite() {
        0
    } else {
        let n = n.trunc() % 4294967296.;
        if n < 0. {
            (n + 4294967296.) as u32
        } else {
            n as u32
        }
    }
}
struct Writer {
    data: Vec<u8>,
}
impl Writer {
    fn new() -> Self {
        Self { data: Vec::new() }
    }
    fn put(&mut self, v: &Value, n: usize) {
        self.data.extend_from_slice(&word(v).to_le_bytes()[..n]);
    }
    fn string(&mut self, v: &Value) {
        let s = words(v);
        self.put(&json!(s.len()), 4);
        for c in s {
            self.data.extend(c.to_le_bytes());
        }
    }
    fn bytes(&mut self, v: &Value) {
        if let Some(a) = v.as_array() {
            self.data.extend(a.iter().map(|v| word(v) as u8));
        }
    }
}
fn read_equipment(r: &mut Reader<'_>, v: i32) -> Answer {
    let mut e = json!({});
    for k in if v <= 9 {
        &V8_SLOTS[..]
    } else {
        &V10_SLOTS[..]
    } {
        e[k] = json!(r.i16()?);
    }
    e["plateText"] = r.string()?;
    e["startSlot"] = json!(r.u8()?);
    e["unknownPlayerFlag"] = json!(r.u8()?);
    for k in TAIL {
        e[k] = json!(r.i16()?);
    }
    if v > 9 {
        e["equ11"] = json!(r.i16()?);
        e["equ12"] = json!(r.i16()?);
    }
    Ok(e)
}
fn write_equipment(w: &mut Writer, e: &Value, v: i32) -> Result<()> {
    if v <= 9 && e.get("kartPaint").is_some() {
        return Err(error(
            "KSV v8/v9 equipment cannot contain the v10 kartPaint slot.",
        ));
    }
    if v > 9 && e.get("kartPaint").is_none() {
        return Err(error(
            "KSV v11/v12 equipment is missing the kartPaint slot introduced in v10.",
        ));
    }
    for k in if v <= 9 {
        &V8_SLOTS[..]
    } else {
        &V10_SLOTS[..]
    } {
        w.put(&e[k], 2);
    }
    w.string(&e["plateText"]);
    w.put(&e["startSlot"], 1);
    w.put(&e["unknownPlayerFlag"], 1);
    for k in TAIL {
        w.put(&e[k], 2);
    }
    if v > 9 {
        w.put(&e["equ11"], 2);
        w.put(&e["equ12"], 2);
    }
    Ok(())
}
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Stamp {
    pub time: i16,
    pub x: i16,
    pub y: i16,
    pub z: i32,
    pub w: i16,
    pub qx: i16,
    pub qy: i16,
    pub qz: i16,
    pub status: u16,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Record {
    pub stamps: Vec<Stamp>,
}

fn read_stamp(r: &mut Reader<'_>, ceiling: f64) -> Result<Stamp> {
    Ok(Stamp {
        time: r.i16()?,
        x: r.i16()?,
        y: r.i16()?,
        z: if ceiling > 1500. {
            r.i32()?
        } else {
            r.i16()?.into()
        },
        w: r.i16()?,
        qx: r.i16()?,
        qy: r.i16()?,
        qz: r.i16()?,
        status: r.u16()?,
    })
}
fn write_stamp(w: &mut Writer, s: &Value, ceiling: f64) {
    for k in ["time", "x", "y", "z", "w", "qx", "qy", "qz", "status"] {
        w.put(&s[k], if k == "z" && ceiling > 1500. { 4 } else { 2 });
    }
}
fn records(v: &Value) -> Result<&Vec<Value>> {
    v.as_array().ok_or_else(|| error("Invalid KSV records"))
}
fn read_record(r: &mut Reader<'_>, ceiling: f64, code: &str, remaining: usize) -> Result<Record> {
    let n = r.i32()?;
    if n < 0 || n as usize > remaining {
        return Err(error(code));
    }
    let mut stamps = Vec::new();
    for _ in 0..n {
        stamps.push(read_stamp(r, ceiling)?);
    }
    Ok(Record { stamps })
}

pub fn decode_record(bytes: &[u8], ceiling: f64) -> Result<Record> {
    let mut reader = Reader::new(bytes);
    let record = read_record(
        &mut reader,
        ceiling,
        "invalid KSV record frame count.",
        usize::MAX,
    )?;
    if reader.offset != bytes.len() {
        return Err(error("trailing bytes after KSV record."));
    }
    Ok(record)
}

pub fn decode(data: &[u8], ceiling: f64) -> Answer {
    decode_bounded(data, ceiling, usize::MAX)
}

/// Check the total before allocating any over-budget trajectory.
pub fn decode_bounded(data: &[u8], ceiling: f64, mut remaining: usize) -> Answer {
    let mut r = Reader::new(data);
    let version = version(r.u32()?, true)?;
    let mut out = json!({"headerVersion":version});
    out["recordTitle"] = r.string()?;
    out["regionCode"] = json!(r.i16()?);
    out["unknown1_1"] = json!(r.u8()?);
    out["contestType"] = json!(r.u8()?);
    out["playerNameHash"] = json!(r.u32()?);
    out["unknown1_2"] = json!(r.u32()?);
    out["recorderAccount"] = r.string()?;
    out["recorderName"] = r.string()?;
    out["recordingDateDays"] = json!(r.u16()?);
    out["recordingDateTime"] = json!(r.u16()?);
    out["recordChecksum"] = json!(r.u32()?);
    out["isOfficial"] = json!(r.u8()? == 1);
    out["description"] = r.string()?;
    out["trackName"] = r.string()?;
    out["unknown3"] = json!(r.i32()?);
    out["bestTimeMs"] = json!(r.i32()?);
    out["contestImg"] = r.string()?;
    out["opaqueBlob"] = json!(if version >= 12 {
        r.blob()?
    } else {
        r.take(8)?.to_vec()
    });
    out["unknown6"] = json!(r.u8()?);
    if version >= 9 {
        out["speed"] = json!(r.u8()?);
    }
    out["unknown7"] = json!(if version >= 12 { r.u8()? } else { 0 });
    let players = r.u32()? as usize;
    validate_player_count(players)?;
    let mut p = Vec::new();
    for _ in 0..players {
        p.push(json!({"playerName":r.string()?,"clubName":r.string()?,"equipment":read_equipment(&mut r,version)?}));
    }
    out["players"] = json!(p);
    let record_version = self::version(r.u32()?, false)?;
    validate_versions(version, record_version)?;
    out["recordVersion"] = json!(record_version);
    // Negative signed counts also exceed the limit when read as unsigned.
    let count = r.u32()? as usize;
    validate_record_count(count)?;
    let mut entries = Vec::new();
    for _ in 0..count {
        let record = read_record(&mut r, ceiling, "invalid KSV frame count.", remaining)?;
        remaining -= record.stamps.len();
        entries.push(record);
    }
    out["records"] = json!(entries);
    if r.offset != data.len() {
        return Err(error("trailing bytes after KSV header."));
    }
    Ok(out)
}
pub fn encode(info: &Value, ceiling: f64) -> Result<Vec<u8>> {
    let version = encoding_version(&info["headerVersion"], "header")?;
    let record_version = encoding_version(&info["recordVersion"], "record")?;
    validate_versions(version, record_version)?;
    let players = records(&info["players"])?;
    validate_player_count(players.len())?;
    let entries = records(&info["records"])?;
    validate_record_count(entries.len())?;

    let mut names = 0u32;
    for p in players {
        let bytes: Vec<u8> = words(&p["playerName"])
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect();
        names = names.wrapping_add(checksum(&bytes, 0));
    }
    let (mut odd, mut even) = (0u32, 0u32);
    for r in entries {
        for (i, s) in records(&r["stamps"])?.iter().enumerate() {
            if i & 1 == 1 {
                odd = odd.wrapping_add(word(&s["status"]));
            } else {
                even = even.wrapping_add(word(&s["status"]));
            }
        }
    }
    let mut w = Writer::new();
    w.put(&json!(hash(version, true)), 4);
    w.string(&info["recordTitle"]);
    w.put(&info["regionCode"], 2);
    w.put(&info["unknown1_1"], 1);
    w.put(&info["contestType"], 1);
    w.put(&json!(names), 4);
    w.put(&info["unknown1_2"], 4);
    w.string(&info["recorderAccount"]);
    w.string(&info["recorderName"]);
    w.put(&info["recordingDateDays"], 2);
    w.put(&info["recordingDateTime"], 2);
    w.put(&json!((odd << 16).wrapping_add(even)), 4);
    w.put(&json!(if info["isOfficial"] == true { 1 } else { 0 }), 1);
    w.string(&info["description"]);
    w.string(&info["trackName"]);
    w.put(&info["unknown3"], 4);
    w.put(&info["bestTimeMs"], 4);
    w.string(&info["contestImg"]);
    let blob = records(&info["opaqueBlob"])?;
    if version >= 12 {
        w.put(&json!(blob.len()), 4);
    } else if blob.len() != 8 {
        return Err(error(
            "KSV headers before v12 require an 8-byte opaqueBlob.",
        ));
    }
    w.bytes(&info["opaqueBlob"]);
    w.put(&info["unknown6"], 1);
    if version >= 9 {
        if info.get("speed").is_none() {
            return Err(format!("KSV v{} header must carry a speed byte.", version));
        }
        w.put(&info["speed"], 1);
    } else if info.get("speed").is_some() {
        return Err(error(
            "KSV v8 headers have no speed byte and cannot encode one.",
        ));
    }
    if version >= 12 {
        w.put(&info["unknown7"], 1);
    }
    w.put(&json!(players.len()), 4);
    for p in players {
        w.string(&p["playerName"]);
        w.string(&p["clubName"]);
        write_equipment(&mut w, &p["equipment"], version)?;
    }
    w.put(&json!(hash(record_version, false)), 4);
    w.put(&json!(entries.len()), 4);
    for r in entries {
        let stamps = records(&r["stamps"])?;
        w.put(&json!(stamps.len()), 4);
        for s in stamps {
            write_stamp(&mut w, s, ceiling);
        }
    }
    Ok(w.data)
}
pub fn command(op: u32, a: &[f64], text: &str) -> Answer {
    let ceiling = a.first().copied().unwrap_or(1500.);
    match op {
        0 => {
            let bytes: Vec<u8> = a
                .get(1..)
                .unwrap_or_default()
                .iter()
                .map(|v| *v as u8)
                .collect();
            decode(&bytes, ceiling)
        }
        1 => Ok(json!(encode(&input(text)?, ceiling)?)),
        2 => {
            let bytes: Vec<u8> = a
                .get(1..)
                .unwrap_or_default()
                .iter()
                .map(|v| *v as u8)
                .collect();
            Ok(json!(decode_record(&bytes, ceiling)?))
        }
        3 => {
            let value = input(text)?;
            let stamps = records(&value["stamps"])?;
            let mut w = Writer::new();
            w.put(&json!(stamps.len()), 4);
            for s in stamps {
                write_stamp(&mut w, s, ceiling);
            }
            Ok(json!(w.data))
        }
        _ => Err(error("Invalid KSV operation")),
    }
}
// Preserve UTF-16 code units, wrapping integer writes, versioned equipment slots
// and versioned hashes. Binary zero-copy alternatives must preserve all-version
// bytes/error/opaque/surrogate behavior and CPU performance.

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_signed_coordinates_and_unsigned_status_for_both_stamp_widths() {
        let narrow = [
            1, 0, 0, 0, 2, 0, 1, 128, 255, 127, 0, 128, 16, 39, 0, 0, 255, 255, 0, 0, 0, 128,
        ];
        let wide = [
            1, 0, 0, 0, 2, 0, 1, 128, 255, 127, 0, 128, 1, 0, 16, 39, 0, 0, 255, 255, 0, 0, 0, 128,
        ];
        let expected = Stamp {
            time: 2,
            x: -32767,
            y: 32767,
            z: -32768,
            w: 10000,
            qx: 0,
            qy: -1,
            qz: 0,
            status: 0x8000,
        };
        assert_eq!(decode_record(&narrow, 1500.).unwrap().stamps, [expected]);
        let wide_record = decode_record(&wide, 1501.).unwrap();
        assert_eq!(wide_record.stamps[0].z, 98304);
        assert_eq!(wide_record.stamps[0].status, 0x8000);
        assert!(decode_record(&wide, 1500.).is_err());
        assert!(decode_record(&narrow, 1501.).is_err());
        for len in 0..narrow.len() {
            assert!(decode_record(&narrow[..len], 1500.).is_err());
        }
    }

    fn replay(version: i32, players: usize, records: usize) -> Value {
        let mut equipment = json!({"plateText":{"$utf16":[0xd800,65]}});
        if version > 9 {
            equipment["kartPaint"] = json!(42);
        }
        let player = json!({"playerName":{"$utf16":[0xdc00]},"equipment":equipment});
        let record = json!({"stamps":[{"status":0x8000},{"status":1}]});
        let mut header = json!({
            "headerVersion":version, "recordVersion":version,
            "recordTitle":"replay_demo", "opaqueBlob":vec![5u8; if version >= 12 {11} else {8}],
            "players":vec![player; players], "records":vec![record; records]
        });
        if version >= 9 {
            header["speed"] = json!(2);
        }
        header
    }

    #[test]
    fn rejects_invalid_player_and_record_counts() {
        for players in [0, 9] {
            assert_eq!(
                encode(&replay(12, players, 1), 1500.).unwrap_err(),
                "KSV supports 1 to 8 players."
            );
        }
        assert_eq!(
            encode(&replay(12, 1, 9), 1500.).unwrap_err(),
            "invalid KSV record count."
        );
    }

    #[test]
    fn rejects_mismatched_and_unsupported_versions_before_encoding() {
        let mut header = replay(12, 1, 1);
        header["recordVersion"] = json!(11);
        assert_eq!(
            encode(&header, 1500.).unwrap_err(),
            "KSV header v12 does not match record v11."
        );
        for version in [10, 13] {
            assert_eq!(
                encode(&replay(version, 1, 1), 1500.).unwrap_err(),
                format!("unsupported KSV header version ({version})")
            );
        }
        header["recordVersion"] = json!(10);
        header["records"][0]["stamps"] = Value::Null;
        assert_eq!(
            encode(&header, 1500.).unwrap_err(),
            "unsupported KSV record version (10)"
        );
    }

    #[test]
    fn rejects_negative_record_count_on_decode() {
        let mut bytes = encode(&replay(12, 1, 0), 1500.).unwrap();
        bytes
            .last_chunk_mut::<4>()
            .unwrap()
            .copy_from_slice(&(-1_i32).to_le_bytes());
        assert_eq!(
            decode(&bytes, 1500.).unwrap_err(),
            "invalid KSV record count."
        );
    }

    #[test]
    fn round_trips_independent_player_and_record_counts() {
        for version in [8, 9, 11, 12] {
            for (players, records) in [(8, 0), (1, 8)] {
                let bytes = encode(&replay(version, players, records), 1500.).unwrap();
                let decoded = decode(&bytes, 1500.).unwrap();
                assert_eq!(decoded["headerVersion"], version);
                assert_eq!(decoded["recordVersion"], version);
                assert_eq!(decoded["players"].as_array().unwrap().len(), players);
                assert_eq!(decoded["records"].as_array().unwrap().len(), records);
                assert_eq!(encode(&decoded, 1500.).unwrap(), bytes);
            }
        }
    }

    const STAMP_CASES: [(f64, i32, usize); 2] = [(1500., -32768, 18), (1501., -70000, 20)];

    fn multi_record_replay(version: i32, ceiling: f64, z: i32) -> Vec<u8> {
        let mut header = replay(version, 1, 3);
        // Keep the first two frames and put an empty record between trajectories.
        header["records"][1]["stamps"] = json!([]);
        header["records"][2]["stamps"] = json!([
            {"time":1, "x":-12, "y":-34, "z":z, "status":0xffff},
            {"time":2, "z":17, "status":0x8001}
        ]);
        encode(&header, ceiling).unwrap()
    }

    #[test]
    fn shares_frame_budget_across_records_including_empty_ones() {
        for version in [8, 9, 11, 12] {
            for (ceiling, z, _) in STAMP_CASES {
                let bytes = multi_record_replay(version, ceiling, z);
                let decoded = decode_bounded(&bytes, ceiling, 4).unwrap();
                assert_eq!(decoded, decode(&bytes, ceiling).unwrap());
                assert_eq!(decoded["players"].as_array().unwrap().len(), 1);
                let records = decoded["records"].as_array().unwrap();
                assert_eq!(records.len(), 3);
                assert_eq!(records[0]["stamps"].as_array().unwrap().len(), 2);
                assert_eq!(records[1]["stamps"], json!([]));
                let last = records[2]["stamps"].as_array().unwrap();
                assert_eq!(last.len(), 2);
                assert_eq!(last[0]["x"], -12);
                assert_eq!(last[0]["y"], -34);
                assert_eq!(last[0]["z"], z);
                assert_eq!(last[0]["status"], 0xffff);
                assert_eq!(last[1]["status"], 0x8001);
                assert_eq!(encode(&decoded, ceiling).unwrap(), bytes);
                for budget in [0, 2, 3] {
                    assert_eq!(
                        decode_bounded(&bytes, ceiling, budget).unwrap_err(),
                        "invalid KSV frame count."
                    );
                }

                let mut empty = replay(version, 1, 3);
                empty["records"] = json!(vec![json!({"stamps":[]}); 3]);
                let bytes = encode(&empty, ceiling).unwrap();
                let decoded = decode_bounded(&bytes, ceiling, 0).unwrap();
                assert_eq!(decoded["records"], empty["records"]);
                assert_eq!(encode(&decoded, ceiling).unwrap(), bytes);
            }
        }
    }

    #[test]
    fn checks_last_frame_count_before_reading_truncated_stamps() {
        for version in [8, 9, 11, 12] {
            for (ceiling, z, stamp_size) in STAMP_CASES {
                let bytes = multi_record_replay(version, ceiling, z);
                let start = bytes.len() - (4 + 2 * stamp_size);
                let record = decode_record(&bytes[start..], ceiling).unwrap();
                assert_eq!(record.stamps.len(), 2);
                assert_eq!(record.stamps[0].z, z);

                for end in start..bytes.len() {
                    let truncated = &bytes[..end];
                    let bounds = "KSV read out of bounds.";
                    let expected = if end < start + 4 {
                        bounds
                    } else {
                        "invalid KSV frame count."
                    };
                    assert_eq!(decode_bounded(truncated, ceiling, 3).unwrap_err(), expected);
                    assert_eq!(decode_bounded(truncated, ceiling, 4).unwrap_err(), bounds);
                    assert_eq!(decode(truncated, ceiling).unwrap_err(), bounds);
                    assert_eq!(
                        decode_record(&truncated[start..], ceiling).unwrap_err(),
                        bounds
                    );
                }
            }
        }
    }

    #[test]
    fn distinguishes_standalone_and_full_replay_errors_on_last_record() {
        for version in [8, 9, 11, 12] {
            for (ceiling, z, stamp_size) in STAMP_CASES {
                let mut bytes = multi_record_replay(version, ceiling, z);
                let start = bytes.len() - (4 + 2 * stamp_size);
                bytes.push(1);
                assert_eq!(
                    decode_record(&bytes[start..], ceiling).unwrap_err(),
                    "trailing bytes after KSV record."
                );
                assert_eq!(
                    decode(&bytes, ceiling).unwrap_err(),
                    "trailing bytes after KSV header."
                );

                bytes.pop();
                bytes[start..start + 4].copy_from_slice(&(-1_i32).to_le_bytes());
                assert_eq!(
                    decode_record(&bytes[start..], ceiling).unwrap_err(),
                    "invalid KSV record frame count."
                );
                assert_eq!(
                    decode(&bytes, ceiling).unwrap_err(),
                    "invalid KSV frame count."
                );
            }
        }
    }

    #[test]
    fn standalone_record_command_needs_no_header() {
        let segment = json!({"stamps":vec![json!({"status":7}); 9]});
        let bytes = command(3, &[], &segment.to_string()).unwrap();
        let mut args = vec![1500.];
        args.extend(bytes.as_array().unwrap().iter().map(coerce));
        let decoded = command(2, &args, "").unwrap();
        assert_eq!(decoded["stamps"].as_array().unwrap().len(), 9);
        assert_eq!(decoded["stamps"][8]["status"], 7);
    }

    #[test]
    fn truncated_string_consumes_only_the_length() {
        let mut reader = Reader::new(&[2, 0, 0, 0, 65, 0, 66]);
        assert_eq!(reader.string().unwrap_err(), "KSV read out of bounds.");
        assert_eq!(reader.offset, 4);
    }

    #[test]
    fn preserves_unpaired_utf16_and_version_specific_header_fields() {
        for version in [8, 9, 11, 12] {
            let header = replay(version, 1, 1);
            let bytes = encode(&header, 1500.).unwrap();
            let decoded = decode(&bytes, 1500.).unwrap();
            assert_eq!(decoded["recordTitle"], header["recordTitle"]);
            assert_eq!(decoded["opaqueBlob"], header["opaqueBlob"]);
            assert_eq!(
                decoded["players"][0]["playerName"],
                json!({"$utf16":[0xdc00]})
            );
            assert_eq!(
                decoded["players"][0]["equipment"]["plateText"],
                json!({"$utf16":[0xd800,65]})
            );
            assert_eq!(decoded["recordChecksum"], json!(0x18000));
            assert_eq!(decoded.get("speed"), header.get("speed"));
            assert_eq!(encode(&decoded, 1500.).unwrap(), bytes);
        }
    }
}
