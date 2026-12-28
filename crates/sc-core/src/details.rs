//! Full view's further columns for local files, read per shown row, not with the folder.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::time::{Duration, SystemTime};

/// Full view's columns, Name first, in this order; the header's right-click menu picks them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize)]
pub enum Column {
    Name,
    Ext,
    Size,
    Date,
    Attr,
    Created,
    Owner,
    Type,
    Dimensions,
    Length,
    /// What `git status` says, in a repository's work tree.
    Git,
}

impl Column {
    pub const ALL: [Column; 11] = [Column::Name, Column::Ext, Column::Size, Column::Date, Column::Attr, Column::Created, Column::Owner, Column::Type, Column::Dimensions, Column::Length, Column::Git];
    /// Shown at first.
    pub const USUAL: [Column; 5] = [Column::Name, Column::Ext, Column::Size, Column::Date, Column::Attr];

    /// Read with `details`, not with the folder.
    pub fn is_detail(self) -> bool {
        self >= Column::Created && self != Column::Git
    }

    /// Offered on this system: Windows has no owner here, as Properties shows none.
    pub fn offered(self) -> bool {
        self != Column::Owner || cfg!(unix)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Details {
    pub created: Option<SystemTime>,
    pub owner: Option<String>,
    pub kind: String,
    pub dimensions: Option<(u32, u32)>,
    pub length: Option<Duration>,
    /// Windows: a program's or library's file version.
    pub version: Option<String>,
}

impl Details {
    /// The column's text; empty for those the folder gives.
    pub fn text(&self, column: Column) -> String {
        match column {
            Column::Created => self.created.map(crate::dates::date_time).unwrap_or_default(),
            Column::Owner => self.owner.clone().unwrap_or_default(),
            Column::Type => self.kind.clone(),
            Column::Dimensions => self.dimensions.map(|(width, height)| format!("{width} × {height}")).unwrap_or_default(),
            Column::Length => self.length.map(|length| crate::viewer::media::clock(length.as_secs_f64().round())).unwrap_or_default(),
            _ => String::new(),
        }
    }
}

/// Blocks: reads a picture's or a recording's header.
pub fn read(path: &Path, is_dir: bool) -> Details {
    let meta = std::fs::metadata(path).ok();
    #[cfg(unix)]
    let owner = meta.as_ref().map(|meta| crate::system::properties::name_of("/etc/passwd", std::os::unix::fs::MetadataExt::uid(meta)));
    #[cfg(not(unix))]
    let owner = None;
    let extension = path.extension().map(|ext| ext.to_string_lossy().to_lowercase()).unwrap_or_default();
    Details {
        created: meta.and_then(|meta| meta.created().ok()),
        owner,
        kind: type_name(path, is_dir, &extension),
        dimensions: (!is_dir).then(|| imagesize::size(path).ok()).flatten().map(|size| (size.width as u32, size.height as u32)),
        length: (!is_dir).then(|| length(path, &extension)).flatten(),
        version: (!is_dir && matches!(extension.as_str(), "exe" | "dll" | "sys" | "ocx" | "cpl" | "scr")).then(|| version(path)).flatten(),
    }
}

/// The version Explorer's Details page shows.
#[cfg(windows)]
fn version(path: &Path) -> Option<String> {
    use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW};
    let name = windows::core::HSTRING::from(path.as_os_str());
    // SAFETY: the buffer has the size asked; the fixed part is checked for its length before it is read.
    unsafe {
        let size = GetFileVersionInfoSizeW(&name, None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(&name, None, size, data.as_mut_ptr().cast()).ok()?;
        let (mut fixed, mut len) = (std::ptr::null_mut(), 0u32);
        let found = VerQueryValueW(data.as_ptr().cast(), windows::core::w!("\\"), &mut fixed, &mut len).as_bool();
        if !found || fixed.is_null() || (len as usize) < std::mem::size_of::<VS_FIXEDFILEINFO>() {
            return None;
        }
        let fixed = &*(fixed as *const VS_FIXEDFILEINFO);
        let (high, low) = (fixed.dwFileVersionMS, fixed.dwFileVersionLS);
        Some(format!("{}.{}.{}.{}", high >> 16, high & 0xffff, low >> 16, low & 0xffff))
    }
}

#[cfg(not(windows))]
fn version(_: &Path) -> Option<String> {
    None
}

/// The system's name for the type ("PNG image"), in the app's language where it has one.
fn type_name(path: &Path, is_dir: bool, extension: &str) -> String {
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    if let Some(name) = crate::system::desktop::type_name(path, is_dir) {
        return name;
    }
    #[cfg(windows)]
    if let Some(name) = windows_type_name(path, is_dir) {
        return name;
    }
    let _ = path;
    match (is_dir, extension) {
        (true, _) => crate::t!("properties.kind.folder"),
        (false, "") => crate::t!("properties.kind.file"),
        (false, extension) => crate::t!("panel.type.ext", ext = extension.to_uppercase()),
    }
}

/// Explorer's Type, by the name alone.
#[cfg(windows)]
fn windows_type_name(path: &Path, is_dir: bool) -> Option<String> {
    use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL};
    use windows::Win32::UI::Shell::{SHFILEINFOW, SHGFI_TYPENAME, SHGFI_USEFILEATTRIBUTES, SHGetFileInfoW};
    let mut info = SHFILEINFOW::default();
    let attributes = if is_dir { FILE_ATTRIBUTE_DIRECTORY } else { FILE_ATTRIBUTE_NORMAL };
    let name = windows::core::HSTRING::from(path.as_os_str());
    let size = std::mem::size_of::<SHFILEINFOW>() as u32;
    let found = unsafe { SHGetFileInfoW(&name, attributes, Some(&mut info), size, SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES) };
    let text = String::from_utf16_lossy(&info.szTypeName[..info.szTypeName.iter().position(|&c| c == 0).unwrap_or(0)]);
    (found != 0 && !text.is_empty()).then_some(text)
}

/// A recording's length, read from its header (MP4, Matroska, AVI, MP3, FLAC, WAV, Ogg).
pub fn length(path: &Path, extension: &str) -> Option<Duration> {
    let read: fn(&mut File) -> Option<Duration> = match extension {
        "mp4" | "m4v" | "m4a" | "m4b" | "mov" | "3gp" => mp4,
        "mkv" | "mka" | "webm" => matroska,
        "avi" => avi,
        "mp3" => mp3,
        "flac" => flac,
        "wav" => wav,
        "ogg" | "oga" | "opus" => ogg,
        _ => return None,
    };
    read(&mut File::open(path).ok()?)
}

fn bytes<const N: usize>(file: &mut File, at: u64) -> Option<[u8; N]> {
    let mut read = [0u8; N];
    file.seek(SeekFrom::Start(at)).ok()?;
    file.read_exact(&mut read).ok()?;
    Some(read)
}

fn seconds(count: f64, per_second: f64) -> Option<Duration> {
    // A broken header's count (huge, negative, NaN) is no length, not a panic.
    (per_second > 0.).then(|| Duration::try_from_secs_f64(count / per_second).ok()).flatten()
}

/// The box `kind` between `at` and `end`: where its content starts and ends.
fn mp4_box(file: &mut File, mut at: u64, end: u64, kind: &[u8; 4]) -> Option<(u64, u64)> {
    while at + 8 <= end {
        let head: [u8; 8] = bytes(file, at)?;
        let (size, header) = match u32::from_be_bytes(head[..4].try_into().ok()?) {
            1 => (u64::from_be_bytes(bytes(file, at + 8)?), 16),
            0 => (end - at, 8),
            size => (u64::from(size), 8),
        };
        if size < header {
            return None;
        }
        if &head[4..] == kind {
            return Some((at + header, at + size));
        }
        at += size;
    }
    None
}

/// moov's mvhd: its time scale and duration.
fn mp4(file: &mut File) -> Option<Duration> {
    let end = file.metadata().ok()?.len();
    let (moov, moov_end) = mp4_box(file, 0, end, b"moov")?;
    let (mvhd, _) = mp4_box(file, moov, moov_end, b"mvhd")?;
    let [version, ..] = bytes::<4>(file, mvhd)?;
    let (scale, length) = match version {
        1 => (u32::from_be_bytes(bytes(file, mvhd + 20)?), u64::from_be_bytes(bytes(file, mvhd + 24)?)),
        _ => (u32::from_be_bytes(bytes(file, mvhd + 12)?), u64::from(u32::from_be_bytes(bytes(file, mvhd + 16)?))),
    };
    seconds(length as f64, f64::from(scale))
}

/// An EBML variable-length number at `at`: value (marker kept for an ID) and length.
fn ebml_number(file: &mut File, at: u64, id: bool) -> Option<(u64, u64)> {
    let [first] = bytes::<1>(file, at)?;
    let length = u64::from(first.leading_zeros()) + 1;
    if length > 8 {
        return None;
    }
    let mut value = u64::from(if id { first } else { first & (0xFFu32 >> length) as u8 });
    let mut rest = [0u8; 7];
    file.read_exact(&mut rest[..length as usize - 1]).ok()?;
    for &byte in &rest[..length as usize - 1] {
        value = value << 8 | u64::from(byte);
    }
    Some((value, length))
}

/// Segment › Info's Duration in its TimecodeScale (nanoseconds a tick, a million unless given).
fn matroska(file: &mut File) -> Option<Duration> {
    const EBML: u64 = 0x1A45_DFA3;
    const SEGMENT: u64 = 0x1853_8067;
    const INFO: u64 = 0x1549_A966;
    const CLUSTER: u64 = 0x1F43_B675;
    const SCALE: u64 = 0x2A_D7B1;
    const DURATION: u64 = 0x4489;
    let end = file.metadata().ok()?.len();
    // Each element: its ID, where its content starts, its size.
    fn element(file: &mut File, at: u64) -> Option<(u64, u64, u64)> {
        let (id, id_length) = ebml_number(file, at, true)?;
        let (size, size_length) = ebml_number(file, at + id_length, false)?;
        Some((id, at + id_length + size_length, size))
    }
    let (id, content, size) = element(file, 0)?;
    if id != EBML {
        return None;
    }
    let (id, mut at, _) = element(file, content + size)?;
    if id != SEGMENT {
        return None;
    }
    // Info comes before the clusters.
    let (info, info_size) = loop {
        let (id, content, size) = element(file, at)?;
        match id {
            INFO => break (content, size),
            CLUSTER => return None,
            _ => at = content.checked_add(size).filter(|&next| next < end)?,
        }
    };
    let (mut at, mut scale, mut duration) = (info, 1_000_000u64, None);
    while at < info + info_size {
        let (id, content, size) = element(file, at)?;
        let mut value = vec![0u8; size.min(8) as usize];
        file.read_exact(&mut value).ok()?;
        match (id, size) {
            (SCALE, _) => scale = value.iter().fold(0, |sum, &byte| sum << 8 | u64::from(byte)),
            (DURATION, 4) => duration = Some(f64::from(f32::from_be_bytes(value.try_into().ok()?))),
            (DURATION, 8) => duration = Some(f64::from_be_bytes(value.try_into().ok()?)),
            _ => {}
        }
        at = content + size;
    }
    seconds(duration? * scale as f64, 1e9)
}

/// hdrl's avih: microseconds a frame, and the frames.
fn avi(file: &mut File) -> Option<Duration> {
    let head: [u8; 32] = bytes(file, 0)?;
    if &head[..4] != b"RIFF" || &head[8..12] != b"AVI " || &head[24..28] != b"avih" {
        return None;
    }
    let avih: [u8; 20] = bytes(file, 32)?;
    let per_frame = u32::from_le_bytes(avih[..4].try_into().ok()?);
    let frames = u32::from_le_bytes(avih[16..20].try_into().ok()?);
    seconds(f64::from(frames) * f64::from(per_frame), 1e6)
}

/// Past an ID3v2 tag at the start, where the audio begins.
fn after_id3(file: &mut File) -> Option<u64> {
    let head: [u8; 10] = bytes(file, 0)?;
    if &head[..3] != b"ID3" {
        return Some(0);
    }
    let size = head[6..10].iter().fold(0u64, |sum, &byte| sum << 7 | u64::from(byte & 0x7F));
    Some(10 + size + if head[5] & 0x10 != 0 { 10 } else { 0 })
}

/// First frame header; a Xing, Info or VBRI one counts frames, else the bit rate is constant.
fn mp3(file: &mut File) -> Option<Duration> {
    let start = after_id3(file)?;
    let mut window = vec![0u8; 64 * 1024];
    file.seek(SeekFrom::Start(start)).ok()?;
    let read = file.read(&mut window).ok()?;
    window.truncate(read);
    const V1: [u32; 15] = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320];
    const V2: [u32; 15] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
    let (at, version, bitrate, rate, mono) = window.windows(4).enumerate().find_map(|(at, h)| {
        let (version, layer, bitrate, rate) = (h[1] >> 3 & 3, h[1] >> 1 & 3, h[2] >> 4, h[2] >> 2 & 3);
        // Layer III, a known version, bit rate and sample rate.
        if h[0] != 0xFF || h[1] & 0xE0 != 0xE0 || layer != 1 || version == 1 || bitrate == 0 || bitrate == 15 || rate == 3 {
            return None;
        }
        let bitrate = if version == 3 { V1 } else { V2 }[bitrate as usize];
        let rate = [44100, 48000, 32000][rate as usize] >> match version {
            3 => 0,
            2 => 1,
            _ => 2,
        };
        Some((at, version, bitrate, rate, h[3] >> 6 == 3))
    })?;
    let frame = &window[at..];
    let samples = if version == 3 { 1152. } else { 576. };
    let side = match (version == 3, mono) {
        (true, false) => 32,
        (true, true) | (false, false) => 17,
        (false, true) => 9,
    };
    let counted = |offset: usize| frame.get(offset..offset + 4).and_then(|b| b.try_into().ok()).map(u32::from_be_bytes);
    let tag = frame.get(4 + side..8 + side);
    if (tag == Some(b"Xing") || tag == Some(b"Info")) && counted(8 + side).is_some_and(|flags| flags & 1 != 0) {
        return seconds(f64::from(counted(12 + side)?) * samples, f64::from(rate));
    }
    if frame.get(36..40) == Some(b"VBRI") {
        return seconds(f64::from(counted(50)?) * samples, f64::from(rate));
    }
    let audio = file.metadata().ok()?.len().saturating_sub(start + at as u64);
    seconds(audio as f64 * 8., f64::from(bitrate) * 1000.)
}

/// STREAMINFO's sample rate and total samples.
fn flac(file: &mut File) -> Option<Duration> {
    let start = after_id3(file)?;
    let head: [u8; 26] = bytes(file, start)?;
    if &head[..4] != b"fLaC" || head[4] & 0x7F != 0 {
        return None;
    }
    let info = &head[8..];
    let rate = u32::from(info[10]) << 12 | u32::from(info[11]) << 4 | u32::from(info[12]) >> 4;
    let total = u64::from(info[13] & 0x0F) << 32 | u64::from(u32::from_be_bytes(info[14..18].try_into().ok()?));
    seconds(total as f64, f64::from(rate))
}

/// The data chunk's size over fmt's bytes a second.
fn wav(file: &mut File) -> Option<Duration> {
    let head: [u8; 12] = bytes(file, 0)?;
    if &head[..4] != b"RIFF" || &head[8..] != b"WAVE" {
        return None;
    }
    let (mut at, mut per_second) = (12u64, None);
    loop {
        let chunk: [u8; 8] = bytes(file, at)?;
        let size = u64::from(u32::from_le_bytes(chunk[4..].try_into().ok()?));
        match &chunk[..4] {
            b"fmt " => per_second = Some(u32::from_le_bytes(bytes(file, at + 16)?)),
            b"data" => return seconds(size as f64, f64::from(per_second?)),
            _ => {}
        }
        at += 8 + size + size % 2;
    }
}

/// Last page's granule over the first page's sample rate (Opus: 48 kHz, less its pre-skip).
fn ogg(file: &mut File) -> Option<Duration> {
    let first: [u8; 64] = bytes(file, 0)?;
    if &first[..4] != b"OggS" {
        return None;
    }
    let packet = &first[27 + usize::from(first[26])..];
    let (rate, skip) = match packet {
        [1, b'v', b'o', b'r', b'b', b'i', b's', ..] => (u32::from_le_bytes(packet[12..16].try_into().ok()?), 0),
        [b'O', b'p', b'u', b's', b'H', b'e', b'a', b'd', ..] => (48000, u16::from_le_bytes(packet[10..12].try_into().ok()?)),
        _ => return None,
    };
    let end = file.metadata().ok()?.len();
    let from = end.saturating_sub(64 * 1024);
    let mut tail = Vec::new();
    file.seek(SeekFrom::Start(from)).ok()?;
    file.read_to_end(&mut tail).ok()?;
    let last = tail.windows(4).rposition(|w| w == b"OggS")?;
    let granule = i64::from_le_bytes(tail.get(last + 6..last + 14)?.try_into().ok()?);
    seconds((granule - i64::from(skip)) as f64, f64::from(rate))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file_of(name: &str, data: &[u8]) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("sc-details-{}-{name}", std::process::id()));
        std::fs::write(&path, data).unwrap();
        path
    }

    #[test]
    fn lengths_from_headers() {
        let mut wav = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data".to_vec();
        wav.extend(32000u32.to_le_bytes());
        let wav = file_of("a.wav", &wav);
        assert_eq!(length(&wav, "wav"), Some(Duration::from_secs(2)));
        // 44.1 kHz, 441 000 samples.
        let mut flac = b"fLaC\x80\0\0\x22".to_vec();
        flac.extend([0, 16, 0, 16, 0, 0, 0, 0, 0, 0, 0x0A, 0xC4, 0x40, 0xF0, 0x00, 0x06, 0xBA, 0xA8]);
        flac.extend([0; 16]);
        let flac = file_of("a.flac", &flac);
        assert_eq!(length(&flac, "flac"), Some(Duration::from_secs(10)));
        let mut mp4 = b"\0\0\0\x10ftypisom\0\0\0\0\0\0\0\x24moov\0\0\0\x1cmvhd".to_vec();
        mp4.extend([0; 12]);
        mp4.extend(1000u32.to_be_bytes());
        mp4.extend(90_500u32.to_be_bytes());
        let mp4 = file_of("a.mp4", &mp4);
        assert_eq!(length(&mp4, "mp4"), Some(Duration::from_millis(90_500)));
        assert_eq!([seconds(1e300, 1e-9), seconds(-1., 1.), seconds(f64::NAN, 1.), seconds(1., 0.)], [None; 4]);
        for path in [wav, flac, mp4] {
            let _ = std::fs::remove_file(path);
        }
        let long = Details { length: Some(Duration::from_millis(3722_600)), ..Details::default() };
        assert_eq!(long.text(Column::Length), "1:02:03");
    }
}
