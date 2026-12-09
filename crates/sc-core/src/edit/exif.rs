//! F4's Tag Editor for pictures: their EXIF tags, through little_exif.

use std::fs;
use std::io;
use std::path::Path;
use std::sync::OnceLock;

use little_exif::endian::Endian;
use little_exif::exif_tag::{ExifTag, TagType};
use little_exif::exif_tag_format::ExifTagFormat as Format;
use little_exif::filetype::FileExtension;
pub use little_exif::ifd::ExifTagGroup as Group;
use little_exif::metadata::Metadata;
use little_exif::rational::{iR64, uR64};

use crate::t;

const PICTURES: &[&str] = &["avif", "heic", "heif", "hif", "jpeg", "jpg", "jxl", "png", "tif", "tiff", "webp"];

pub fn is_picture(path: &Path) -> bool {
    let ext = path.extension().map(|ext| ext.to_string_lossy().to_lowercase());
    ext.is_some_and(|ext| PICTURES.contains(&ext.as_str()))
}

/// The ones the dialog always shows: date taken, description, artist, copyright, camera make and model, orientation.
pub const COMMON: [(u16, Group); 7] = [
    (0x9003, Group::EXIF),
    (0x010e, Group::GENERIC),
    (0x013b, Group::GENERIC),
    (0x8298, Group::GENERIC),
    (0x010f, Group::GENERIC),
    (0x0110, Group::GENERIC),
    (0x0112, Group::GENERIC),
];

pub fn common_label(ix: usize) -> String {
    match ix {
        0 => t!("tag_editor.date_taken"),
        1 => t!("tag_editor.description"),
        2 => t!("tag_editor.artist"),
        3 => t!("tag_editor.copyright"),
        4 => t!("tag_editor.make"),
        5 => t!("tag_editor.model"),
        _ => t!("tag_editor.orientation"),
    }
}

/// Orientation's values, as its field's list offers them.
pub const ORIENTATIONS: [&str; 8] = ["1 (0°)", "3 (180°)", "6 (90° ↻)", "8 (90° ↺)", "2 (⇆)", "4 (⇅)", "5 (⇆ 90° ↺)", "7 (⇆ 90° ↻)"];

const DATES: [(u16, Group); 3] = [(0x0132, Group::GENERIC), (0x9003, Group::EXIF), (0x9004, Group::EXIF)];

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub hex: u16,
    pub group: Group,
    /// little_exif's name, or the hex of one it does not know.
    pub name: String,
    pub value: String,
    /// False for raw bytes: shown, and only removed.
    pub editable: bool,
    format: Format,
}

impl Item {
    pub fn is(&self, (hex, group): (u16, Group)) -> bool {
        self.hex == hex && self.group == group
    }

    pub fn with_value(self, value: String) -> Item {
        Item { value, ..self }
    }

    fn tag(&self) -> io::Result<ExifTag> {
        let wrong = || io::Error::other(t!("tag_editor.bad_value", tag = self.name, value = self.value));
        let mut value = self.value.trim().to_owned();
        if self.is(COMMON[6]) {
            // Orientation's list adds what it means after the number.
            value = value.split(' ').next().unwrap_or_default().to_owned();
        }
        if DATES.iter().any(|date| self.is(*date)) {
            value = value.replacen('-', ":", 2);
            let digits = value.bytes().enumerate().all(|(ix, b)| match ix {
                4 | 7 | 13 | 16 => b == b':',
                10 => b == b' ',
                _ => b.is_ascii_digit(),
            });
            if !digits || value.len() != 19 {
                return Err(wrong());
            }
        }
        let bytes = if self.format == Format::STRING { Some([value.as_bytes(), &[0]].concat()) } else { parsed(self.format, &value) };
        let bytes = bytes.filter(|_| self.editable).ok_or_else(wrong)?;
        ExifTag::from_u16_with_data(self.hex, &self.format, &bytes, &Endian::Big, &self.group).map_err(|_| wrong())
    }
}

/// A tag by its name, any case, or by its hex (`0x9286`): a text one where little_exif does not know it.
pub fn named(text: &str) -> Option<Item> {
    let text = text.trim();
    if let Some(item) = known().iter().find(|item| item.name.eq_ignore_ascii_case(text)) {
        return Some(item.clone());
    }
    let hex = u16::from_str_radix(text.strip_prefix("0x").or_else(|| text.strip_prefix("0X"))?, 16).ok()?;
    let found = known().iter().find(|item| item.hex == hex).cloned();
    Some(found.unwrap_or(Item { hex, group: Group::GENERIC, name: format!("0x{hex:04x}"), value: String::new(), editable: true, format: Format::STRING }))
}

/// A tag by its place, with no value yet.
pub fn of(place: (u16, Group)) -> Item {
    let found = known().iter().find(|item| item.is(place)).cloned();
    found.unwrap_or_else(|| Item { hex: place.0, group: place.1, name: format!("0x{:04x}", place.0), value: String::new(), editable: false, format: Format::UNDEF })
}

/// The names the Add field offers: every tag little_exif knows and can write as text or numbers.
pub fn names() -> impl Iterator<Item = &'static str> {
    known().iter().filter(|item| item.editable).map(|item| item.name.as_str())
}

fn known() -> &'static [Item] {
    static KNOWN: OnceLock<Vec<Item>> = OnceLock::new();
    KNOWN.get_or_init(|| {
        let mut all: Vec<Item> = [Group::GENERIC, Group::EXIF, Group::GPS, Group::INTEROP]
            .into_iter()
            .flat_map(|group| (0..=u16::MAX).filter_map(move |hex| ExifTag::from_u16(hex, &group).ok().filter(|tag| tag.get_group() == group)))
            .filter_map(|tag| item(&tag))
            .collect();
        all.sort_by(|a, b| a.name.cmp(&b.name));
        all
    })
}

fn item(tag: &ExifTag) -> Option<Item> {
    if !matches!(tag.get_tag_type(), TagType::VALUE) || !tag.is_writable() {
        return None;
    }
    let format = tag.format();
    let name = match tag.is_unknown() {
        true => format!("0x{:04x}", tag.as_u16()),
        false => format!("{tag:?}").split('(').next().unwrap_or_default().to_owned(),
    };
    let value = shown(format, &tag.value_as_u8_vec(&Endian::Big));
    Some(Item { hex: tag.as_u16(), group: tag.get_group(), name, value, editable: format != Format::UNDEF, format })
}

/// The tags of its first image, an empty list where it has none.
pub fn read(path: &Path) -> io::Result<Vec<Item>> {
    let metadata = metadata(&fs::read(path)?, kind(path)?)?;
    let first = metadata.get_ifds().iter().filter(|ifd| ifd.get_generic_ifd_nr() == 0);
    Ok(first.flat_map(|ifd| ifd.get_tags()).filter_map(item).collect())
}

fn kind(path: &Path) -> io::Result<FileExtension> {
    path.extension().unwrap_or_default().to_string_lossy().parse()
}

/// shortcut: little_exif tells a picture with no EXIF yet only by its message; match a kind if it gets one.
fn metadata(bytes: &Vec<u8>, kind: FileExtension) -> io::Result<Metadata> {
    match Metadata::new_from_vec(bytes, kind) {
        Err(err) if err.to_string().contains("No EXIF") => Ok(Metadata::new()),
        read => read,
    }
}

/// What changed from `old` to `new` written; none left: all of it taken out.
pub fn write(path: &Path, old: &[Item], new: &[Item]) -> io::Result<()> {
    let set = new.iter().filter(|item| !old.contains(item)).map(Item::tag).collect::<io::Result<Vec<_>>>()?;
    let gone: Vec<&Item> = old.iter().filter(|item| !new.iter().any(|kept| kept.is((item.hex, item.group)))).collect();
    let kind = kind(path)?;
    // In memory: little_exif's own file writing leaves the old end where the new one is shorter.
    let mut bytes = fs::read(path)?;
    if new.is_empty() && kind != FileExtension::TIFF {
        Metadata::clear_metadata(&mut bytes, kind)?;
    } else {
        let mut metadata = metadata(&bytes, kind)?;
        if new.is_empty() {
            // A TIFF's image is in its tags: only those it needs are kept.
            metadata.reduce_to_a_minimum();
        }
        for item in gone {
            metadata.get_ifd_mut(item.group, 0).remove_tag(item.hex);
        }
        for tag in set {
            metadata.set_tag(tag);
        }
        metadata.write_to_vec(&mut bytes, kind)?;
    }
    crate::edit::save_by(path, |temp| fs::write(temp, &bytes))
}

/// Where it was taken, as `47.49790° N, 19.04020° E`.
pub fn location(items: &[Item]) -> Option<String> {
    let value = |hex: u16| items.iter().find(|item| item.is((hex, Group::GPS))).map(|item| item.value.as_str());
    let degrees = |hex: u16| -> Option<f64> {
        let parts = value(hex)?.split(", ").map(|part| {
            let (n, d) = part.split_once('/')?;
            Some(n.parse::<f64>().ok()? / d.parse::<f64>().ok()?)
        });
        parts.zip([1.0, 60.0, 3600.0]).map(|(part, per)| part.map(|part| part / per)).sum()
    };
    let (lat, lon) = (degrees(0x0002)?, degrees(0x0004)?);
    let (ns, ew) = (value(0x0001).unwrap_or("N"), value(0x0003).unwrap_or("E"));
    Some(format!("{lat:.5}° {ns}, {lon:.5}° {ew}"))
}

/// Big-endian bytes as text: numbers comma-separated, fractions as `1/250`, raw bytes in hex.
fn shown(format: Format, bytes: &[u8]) -> String {
    fn each<const N: usize>(bytes: &[u8], f: impl Fn([u8; N]) -> String) -> String {
        let parts = bytes.chunks_exact(N).map(|chunk| f(chunk.try_into().unwrap_or([0; N])));
        parts.collect::<Vec<_>>().join(", ")
    }
    let pair = |c: [u8; 8]| [u32::from_be_bytes([c[0], c[1], c[2], c[3]]), u32::from_be_bytes([c[4], c[5], c[6], c[7]])];
    match format {
        Format::STRING => String::from_utf8_lossy(bytes).trim_end_matches('\0').to_owned(),
        Format::INT8U => each(bytes, |[b]: [u8; 1]| b.to_string()),
        Format::INT8S => each(bytes, |[b]: [u8; 1]| (b as i8).to_string()),
        Format::INT16U => each(bytes, |c| u16::from_be_bytes(c).to_string()),
        Format::INT16S => each(bytes, |c| i16::from_be_bytes(c).to_string()),
        Format::INT32U => each(bytes, |c| u32::from_be_bytes(c).to_string()),
        Format::INT32S => each(bytes, |c| i32::from_be_bytes(c).to_string()),
        Format::RATIONAL64U => each(bytes, |c| format!("{}/{}", pair(c)[0], pair(c)[1])),
        Format::RATIONAL64S => each(bytes, |c| format!("{}/{}", pair(c)[0] as i32, pair(c)[1] as i32)),
        Format::FLOAT => each(bytes, |c| f32::from_be_bytes(c).to_string()),
        Format::DOUBLE => each(bytes, |c| f64::from_be_bytes(c).to_string()),
        Format::UNDEF if !bytes.is_empty() && bytes.iter().all(|b| b.is_ascii_graphic() || *b == b' ') => String::from_utf8_lossy(bytes).into_owned(),
        Format::UNDEF => {
            let hex: Vec<String> = bytes.iter().take(16).map(|b| format!("{b:02x}")).collect();
            format!("{}{}", hex.join(" "), if bytes.len() > 16 { " …" } else { "" })
        }
    }
}

/// `shown`'s text back to big-endian bytes, none where a part does not fit its format.
fn parsed(format: Format, text: &str) -> Option<Vec<u8>> {
    fn each(text: &str, f: impl Fn(&str) -> Option<Vec<u8>>) -> Option<Vec<u8>> {
        let parts: Vec<&str> = text.split([',', ' ']).filter(|part| !part.is_empty()).collect();
        let bytes = parts.iter().map(|part| f(part)).collect::<Option<Vec<_>>>()?;
        (!bytes.is_empty()).then(|| bytes.concat())
    }
    match format {
        Format::INT8U => each(text, |p| Some(p.parse::<u8>().ok()?.to_be_bytes().to_vec())),
        Format::INT8S => each(text, |p| Some(p.parse::<i8>().ok()?.to_be_bytes().to_vec())),
        Format::INT16U => each(text, |p| Some(p.parse::<u16>().ok()?.to_be_bytes().to_vec())),
        Format::INT16S => each(text, |p| Some(p.parse::<i16>().ok()?.to_be_bytes().to_vec())),
        Format::INT32U => each(text, |p| Some(p.parse::<u32>().ok()?.to_be_bytes().to_vec())),
        Format::INT32S => each(text, |p| Some(p.parse::<i32>().ok()?.to_be_bytes().to_vec())),
        Format::RATIONAL64U => each(text, |p| {
            let (n, d) = match p.split_once('/') {
                Some((n, d)) => (n.parse::<u32>().ok()?, d.parse::<u32>().ok()?),
                None => {
                    let r = uR64::from(p.parse::<f64>().ok()?);
                    (r.nominator, r.denominator)
                }
            };
            Some([n.to_be_bytes(), d.to_be_bytes()].concat())
        }),
        Format::RATIONAL64S => each(text, |p| {
            let (n, d) = match p.split_once('/') {
                Some((n, d)) => (n.parse::<i32>().ok()?, d.parse::<i32>().ok()?),
                None => {
                    let r = iR64::from(p.parse::<f64>().ok()?);
                    (r.nominator, r.denominator)
                }
            };
            Some([n.to_be_bytes(), d.to_be_bytes()].concat())
        }),
        Format::FLOAT => each(text, |p| Some(p.parse::<f32>().ok()?.to_be_bytes().to_vec())),
        Format::DOUBLE => each(text, |p| Some(p.parse::<f64>().ok()?.to_be_bytes().to_vec())),
        Format::STRING | Format::UNDEF => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_takes_tags_and_gives_them_up() {
        let dir = std::env::temp_dir().join(format!("sparkcommander-exif-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let photo = dir.join("photo.jpg");
        fs::write(&photo, [0xff, 0xd8, 0xff, 0xd9]).unwrap();
        assert!(is_picture(&photo) && read(&photo).unwrap().is_empty());
        assert!(names().any(|name| name == "GPSLatitude") && !names().any(|name| name == "ExifOffset"));

        let with = |item: Option<Item>, value: &str| Item { value: value.into(), ..item.unwrap() };
        let new = vec![
            with(Some(of(COMMON[1])), "Lake at dawn"),
            with(Some(of(COMMON[6])), ORIENTATIONS[2]),
            with(named("gpslatituderef"), "N"),
            with(named("GPSLatitude"), "47/1, 29/1, 5277/100"),
            with(named("GPSLongitudeRef"), "E"),
            with(named("GPSLongitude"), "19, 2, 24.72"),
            with(named("0xc7aa"), "mine"),
        ];
        write(&photo, &[], &new).unwrap();
        let back = read(&photo).unwrap();
        let value = |items: &[Item], name: &str| items.iter().find(|item| item.name == name).map(|item| item.value.clone());
        assert_eq!(value(&back, "ImageDescription").as_deref(), Some("Lake at dawn"));
        assert_eq!(value(&back, "Orientation").as_deref(), Some("6"));
        assert_eq!(value(&back, "0xc7aa").as_deref(), Some("mine"));
        assert_eq!(location(&back).as_deref(), Some("47.49799° N, 19.04020° E"));

        let mut wrong = back.clone();
        wrong.push(with(Some(of(COMMON[0])), "yesterday"));
        assert!(write(&photo, &back, &wrong).is_err());
        assert_eq!(read(&photo).unwrap(), back);

        let unplaced: Vec<Item> = back.iter().filter(|item| item.group != Group::GPS).cloned().collect();
        write(&photo, &back, &unplaced).unwrap();
        let back = read(&photo).unwrap();
        assert_eq!(location(&back), None);
        assert_eq!(value(&back, "ImageDescription").as_deref(), Some("Lake at dawn"));

        write(&photo, &back, &[]).unwrap();
        assert!(read(&photo).unwrap().is_empty());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "no save left beside it");
        let _ = fs::remove_dir_all(&dir);
    }
}
