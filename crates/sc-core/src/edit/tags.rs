//! F4's Tag Editor for songs: the common tags and the cover, through lofty; what it does not show is kept.

use std::fs::{self, File};
use std::io::{self, Seek};
use std::path::Path;

use lofty::config::{ParseOptions, WriteOptions};
use lofty::file::{AudioFile, FileType};
use lofty::id3::v2::Id3v2Version;
use lofty::ogg::OggPictureStorage;
use lofty::picture::{Picture, PictureType};
use lofty::tag::{ItemKey, MergeTag, SplitTag, Tag};

use crate::t;

/// The ones offered; mp4 is left to video.
const AUDIO: &[&str] = &[
    "aac", "aif", "aifc", "aiff", "ape", "dsf", "flac", "m4a", "m4b", "mp3", "mpc", "oga", "ogg", "opus", "spx", "wav", "wv",
];

pub fn is_audio(path: &Path) -> bool {
    let ext = path.extension().map(|ext| ext.to_string_lossy().to_lowercase());
    ext.is_some_and(|ext| AUDIO.contains(&ext.as_str()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Title,
    Artist,
    Album,
    AlbumArtist,
    Year,
    Track,
    TrackTotal,
    Disc,
    DiscTotal,
    Genre,
    Composer,
    Comment,
}

impl Field {
    pub const ALL: [Field; 12] = [
        Field::Title,
        Field::Artist,
        Field::Album,
        Field::AlbumArtist,
        Field::Year,
        Field::Track,
        Field::TrackTotal,
        Field::Disc,
        Field::DiscTotal,
        Field::Genre,
        Field::Composer,
        Field::Comment,
    ];

    fn key(self) -> ItemKey {
        match self {
            Field::Title => ItemKey::TrackTitle,
            Field::Artist => ItemKey::TrackArtist,
            Field::Album => ItemKey::AlbumTitle,
            Field::AlbumArtist => ItemKey::AlbumArtist,
            Field::Year => ItemKey::RecordingDate,
            Field::Track => ItemKey::TrackNumber,
            Field::TrackTotal => ItemKey::TrackTotal,
            Field::Disc => ItemKey::DiscNumber,
            Field::DiscTotal => ItemKey::DiscTotal,
            Field::Genre => ItemKey::Genre,
            Field::Composer => ItemKey::Composer,
            Field::Comment => ItemKey::Comment,
        }
    }

    /// Its label; a total's is "of", after its number's.
    pub fn label(self) -> String {
        match self {
            Field::Title => t!("tag_editor.title"),
            Field::Artist => t!("tag_editor.artist"),
            Field::Album => t!("tag_editor.album"),
            Field::AlbumArtist => t!("tag_editor.album_artist"),
            Field::Year => t!("tag_editor.year"),
            Field::Track => t!("tag_editor.track"),
            Field::Disc => t!("tag_editor.disc"),
            Field::TrackTotal | Field::DiscTotal => t!("tag_editor.of"),
            Field::Genre => t!("tag_editor.genre"),
            Field::Composer => t!("tag_editor.composer"),
            Field::Comment => t!("tag_editor.comment"),
        }
    }

    fn numeric(self) -> bool {
        matches!(self, Field::Track | Field::TrackTotal | Field::Disc | Field::DiscTotal)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tags {
    /// By `Field::ALL`'s order.
    pub values: [String; 12],
    pub cover: Option<Cover>,
}

impl Tags {
    pub fn get(&self, field: Field) -> &str {
        &self.values[field as usize]
    }

    pub fn set(&mut self, field: Field, value: String) {
        self.values[field as usize] = value;
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Cover {
    pub mime: String,
    pub data: Vec<u8>,
}

impl Cover {
    /// A picture file as a cover; lofty tells JPEG, PNG, GIF, BMP and TIFF.
    pub fn from_file(path: &Path) -> io::Result<Cover> {
        let picture = Picture::from_reader(&mut File::open(path)?).map_err(|_| io::Error::other(t!("tag_editor.not_a_picture")))?;
        Ok(Cover::of(&picture))
    }

    fn of(picture: &Picture) -> Cover {
        let mime = picture.mime_type().map(|mime| mime.as_str().to_owned()).unwrap_or_default();
        Cover { mime, data: picture.data().to_vec() }
    }
}

pub fn read(path: &Path) -> io::Result<Tags> {
    let mut tags = Tags::default();
    let Some(tag) = visit(&mut File::open(path)?, None)? else {
        return Ok(tags);
    };
    for field in Field::ALL {
        let value = tag.get_string(field.key()).or_else(|| (field == Field::Year).then(|| tag.get_string(ItemKey::Year)).flatten());
        tags.set(field, value.unwrap_or_default().trim().to_owned());
    }
    let cover = tag.get_picture_type(PictureType::CoverFront).or_else(|| tag.pictures().first());
    tags.cover = cover.map(Cover::of);
    Ok(tags)
}

/// What changed from `old` to `new` into every tag the file has, the rest of them kept.
pub fn write(path: &Path, old: &Tags, new: &Tags) -> io::Result<()> {
    for field in Field::ALL.into_iter().filter(|field| field.numeric()) {
        let value = new.get(field);
        if !value.chars().all(|c| c.is_ascii_digit()) {
            return Err(io::Error::other(t!("tag_editor.not_a_number", field = field.label(), value = value)));
        }
    }
    // A tag the file did not have takes every value, not only what changed.
    let change = |tag: &mut Tag, fresh: bool| {
        for field in Field::ALL.into_iter().filter(|field| fresh || old.get(*field) != new.get(*field)) {
            tag.remove_key(field.key());
            if field == Field::Year {
                tag.remove_key(ItemKey::Year);
            }
            if !new.get(field).is_empty() {
                tag.insert_text(field.key(), new.get(field).to_owned());
            }
        }
        if old.cover == new.cover && !fresh {
            return;
        }
        let was = old.cover.as_ref().and_then(|cover| tag.pictures().iter().position(|picture| picture.data() == cover.data));
        if let Some(ix) = was {
            tag.remove_picture(ix);
        }
        if let Some(mut picture) = new.cover.as_ref().and_then(|cover| Picture::from_reader(&mut cover.data.as_slice()).ok()) {
            picture.set_pic_type(PictureType::CoverFront);
            tag.push_picture(picture);
        }
    };
    crate::edit::save_by(path, |temp| {
        fs::copy(path, temp)?;
        visit(&mut File::options().read(true).write(true).open(temp)?, Some(&change)).map(drop)
    })
}

/// The first tag the file has in lofty's common form, or with `edit` every tag changed and saved.
fn visit(file: &mut File, edit: Option<&dyn Fn(&mut Tag, bool)>) -> io::Result<Option<Tag>> {
    use lofty::{aac::AacFile, ape::ApeFile, dsf::DsfFile, flac::FlacFile, iff::aiff::AiffFile, iff::wav::WavFile};
    use lofty::{mp4::Mp4File, mpeg::MpegFile, musepack::MpcFile, ogg::OpusFile, ogg::SpeexFile, ogg::VorbisFile, wavpack::WavPackFile};
    let failed = |err: lofty::error::FileParseError| io::Error::new(io::ErrorKind::InvalidData, err.to_string());
    let kind = lofty::probe::Probe::new(io::BufReader::new(&mut *file)).guess_file_type()?.file_type();
    file.rewind()?;
    let parse = ParseOptions::new().read_properties(false);
    let mut found = None;
    let mut options = WriteOptions::new();
    // Tags by preference: the first one is made where the file has none.
    macro_rules! tags {
        ($file:ident: $($get:ident, $set:ident, $take:ident);+) => {{
            let mut create = true $(&& $file.$get().is_none())+;
            $(
                if let Some(tag) = slot($file.$take(), edit, &mut found, create) {
                    $file.$set(tag);
                }
                create = false;
            )+
            let _ = create;
        }};
    }
    macro_rules! ogg {
        ($kind:ident) => {{
            let mut ogg = $kind::read_from(file, parse).map_err(failed)?;
            if let Some(tag) = slot(Some(ogg.remove_vorbis_comments()), edit, &mut found, true) {
                ogg.set_vorbis_comments(tag);
            }
            ogg
        }};
    }
    macro_rules! saved {
        ($audio:expr) => {{
            let audio = $audio;
            if edit.is_some() {
                file.rewind()?;
                audio.save_to(file, options).map_err(|err| io::Error::other(err.to_string()))?;
            }
        }};
    }
    match kind {
        Some(FileType::Mpeg) => saved!({
            let mut f = MpegFile::read_from(file, parse).map_err(failed)?;
            options.use_id3v23(f.id3v2().is_some_and(|tag| tag.original_version() == Id3v2Version::V3));
            tags!(f: id3v2, set_id3v2, remove_id3v2; ape, set_ape, remove_ape; id3v1, set_id3v1, remove_id3v1);
            f
        }),
        Some(FileType::Flac) => saved!({
            let mut f = FlacFile::read_from(file, parse).map_err(failed)?;
            // Its pictures go with its comments, where lofty's common form has them.
            let pictures = f.remove_pictures();
            if !pictures.is_empty() {
                let mut comments = f.remove_vorbis_comments().unwrap_or_default();
                for (picture, info) in pictures {
                    comments.insert_picture(picture, Some(info)).map_err(|err| io::Error::other(err.to_string()))?;
                }
                f.set_vorbis_comments(comments);
            }
            tags!(f: vorbis_comments, set_vorbis_comments, remove_vorbis_comments; id3v2, set_id3v2, remove_id3v2);
            f
        }),
        Some(FileType::Vorbis) => saved!(ogg!(VorbisFile)),
        Some(FileType::Opus) => saved!(ogg!(OpusFile)),
        Some(FileType::Speex) => saved!(ogg!(SpeexFile)),
        Some(FileType::Mp4) => saved!({
            let mut f = Mp4File::read_from(file, parse).map_err(failed)?;
            tags!(f: ilst, set_ilst, remove_ilst);
            f
        }),
        Some(FileType::Wav) => saved!({
            let mut f = WavFile::read_from(file, parse).map_err(failed)?;
            // Its own tag holds no cover or year: an ID3v2 one goes beside it, as other tag editors write.
            if let Some(tag) = slot(None, edit, &mut None, f.id3v2().is_none()) {
                f.set_id3v2(tag);
            }
            tags!(f: id3v2, set_id3v2, remove_id3v2; riff_info, set_riff_info, remove_riff_info);
            f
        }),
        Some(FileType::Aiff) => saved!({
            let mut f = AiffFile::read_from(file, parse).map_err(failed)?;
            // Its own tag holds no cover or year: an ID3v2 one goes beside it, as other tag editors write.
            if let Some(tag) = slot(None, edit, &mut None, f.id3v2().is_none()) {
                f.set_id3v2(tag);
            }
            tags!(f: id3v2, set_id3v2, remove_id3v2; text_chunks, set_text_chunks, remove_text_chunks);
            f
        }),
        Some(FileType::Ape) => saved!({
            let mut f = ApeFile::read_from(file, parse).map_err(failed)?;
            tags!(f: ape, set_ape, remove_ape; id3v2, set_id3v2, remove_id3v2; id3v1, set_id3v1, remove_id3v1);
            f
        }),
        Some(FileType::WavPack) => saved!({
            let mut f = WavPackFile::read_from(file, parse).map_err(failed)?;
            tags!(f: ape, set_ape, remove_ape; id3v1, set_id3v1, remove_id3v1);
            f
        }),
        Some(FileType::Mpc) => saved!({
            let mut f = MpcFile::read_from(file, parse).map_err(failed)?;
            tags!(f: ape, set_ape, remove_ape; id3v2, set_id3v2, remove_id3v2; id3v1, set_id3v1, remove_id3v1);
            f
        }),
        Some(FileType::Aac) => saved!({
            let mut f = AacFile::read_from(file, parse).map_err(failed)?;
            tags!(f: id3v2, set_id3v2, remove_id3v2; id3v1, set_id3v1, remove_id3v1);
            f
        }),
        Some(FileType::Dsf) => saved!({
            let mut f = DsfFile::read_from(file, parse).map_err(failed)?;
            tags!(f: id3v2, set_id3v2, remove_id3v2);
            f
        }),
        _ => return Err(io::Error::new(io::ErrorKind::Unsupported, t!("tag_editor.unsupported"))),
    }
    Ok(found)
}

/// One tag through lofty's common form and back (split and merged, so what that form lacks stays).
fn slot<T>(tag: Option<T>, edit: Option<&dyn Fn(&mut Tag, bool)>, found: &mut Option<Tag>, create: bool) -> Option<T>
where
    T: SplitTag + Clone + Default,
    T::Remainder: MergeTag<Merged = T>,
{
    let Some(edit) = edit else {
        if found.is_none() {
            *found = tag.clone().map(|tag| tag.split_tag().1);
        }
        return tag;
    };
    if tag.is_none() && !create {
        return None;
    }
    let fresh = tag.is_none();
    let (rest, mut common) = tag.unwrap_or_default().split_tag();
    edit(&mut common, fresh);
    Some(rest.merge_tag(common))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An ID3v2.3 tag (a title and a frame lofty's common form lacks) over two silent MPEG frames.
    fn mp3() -> Vec<u8> {
        let frame = |id: &[u8], data: &[u8]| [id, &(data.len() as u32).to_be_bytes(), &[0, 0], data].concat();
        let frames = [frame(b"TIT2", b"\0Old"), frame(b"PRIV", b"sc-test\0keep me")].concat();
        let size = frames.len() as u32;
        let syncsafe = [(size >> 21) as u8 & 0x7f, (size >> 14) as u8 & 0x7f, (size >> 7) as u8 & 0x7f, size as u8 & 0x7f];
        let mut mpeg = vec![0u8; 417];
        mpeg[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0x64]);
        [b"ID3\x03\0\0".as_slice(), &syncsafe, &frames, &mpeg, &mpeg].concat()
    }

    fn png() -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        bytes.extend([0u8; 24]);
        bytes
    }

    #[test]
    fn a_song_takes_what_changed_and_keeps_the_rest() {
        let dir = std::env::temp_dir().join(format!("sparkcommander-tags-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let song = dir.join("song.mp3");
        fs::write(&song, mp3()).unwrap();
        assert!(is_audio(&song) && !is_audio(Path::new("clip.mp4")));
        let old = read(&song).unwrap();
        assert_eq!(old.get(Field::Title), "Old");
        let mut new = old.clone();
        new.set(Field::Title, "New".into());
        new.set(Field::Artist, "Somebody".into());
        new.set(Field::Track, "3".into());
        new.set(Field::TrackTotal, "12".into());
        new.cover = Some(Cover { mime: "image/png".into(), data: png() });
        write(&song, &old, &new).unwrap();

        let back = read(&song).unwrap();
        assert_eq!(back, new);
        let bytes = fs::read(&song).unwrap();
        assert_eq!(bytes[3], 3, "still ID3v2.3");
        assert!(bytes.windows(15).any(|w| w == b"sc-test\0keep me"), "a frame not shown is kept");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "no save left beside it");

        let mut bare = back.clone();
        bare.set(Field::Artist, String::new());
        bare.cover = None;
        write(&song, &back, &bare).unwrap();
        assert_eq!(read(&song).unwrap(), bare);
        assert!(fs::metadata(&song).unwrap().len() < bytes.len() as u64 - png().len() as u64, "the file shrank with its cover");

        let mut wrong = bare.clone();
        wrong.set(Field::Disc, "two".into());
        assert!(write(&song, &bare, &wrong).is_err());
        assert_eq!(read(&song).unwrap(), bare);
        let _ = fs::remove_dir_all(&dir);
    }
}
