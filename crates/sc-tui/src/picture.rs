//! Pictures and PDF pages in the viewer: Sixel, kitty or iTerm2 images
//! where the terminal draws them, else half blocks, which any terminal can.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use image::imageops::FilterType;
use image::{DynamicImage, ImageFormat, ImageReader, RgbaImage};
use sc_core::viewer::convert::{self, Converter};
use sc_core::viewer::pdf;
use sc_core::t;
use sc_core::viewer::Mode;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::widgets::{Paragraph, StatefulWidget, Widget, Wrap};
use ratatui_image::picker::{Picker, ProtocolType};
use ratatui_image::protocol::StatefulProtocol;
use ratatui_image::{FontSize, Resize, StatefulImage};

use crate::skin::skin;
use crate::{App, Done};

/// Extensions of the pictures the terminal viewer decodes.
pub static PICTURES: LazyLock<Vec<&'static str>> = LazyLock::new(|| {
    ImageFormat::all()
        .filter(|format| format.reading_enabled())
        .flat_map(|format| format.extensions_str())
        .copied()
        .collect()
});

/// How the terminal draws pictures. Asked before any key is read, as its
/// answers come on the same line.
pub fn ask_terminal() -> Picker {
    // tmux answers only part of the query, which then waits two seconds.
    if std::env::var_os("TMUX").is_some() {
        return Picker::halfblocks();
    }
    let konsole = konsole_version();
    let mut picker = Picker::from_query_stdio().unwrap_or_else(|_| Picker::halfblocks());
    // The library takes Konsole's Sixel for broken (24.12); 26.08 and 26.11
    // draw it right, as the viewer clears the screen between pictures.
    // Konsole's kitty images leave their placeholders on the screen.
    match konsole {
        Some(version) if version >= 260800 => picker.set_protocol_type(ProtocolType::Sixel),
        Some(_) => picker.set_protocol_type(ProtocolType::Halfblocks),
        None => {}
    }
    picker
}

/// Konsole's version as its KONSOLE_VERSION gives it (260802); over SSH,
/// which does not pass that on, as Konsole answers.
fn konsole_version() -> Option<u32> {
    match std::env::var("KONSOLE_VERSION") {
        Ok(version) => version.parse().ok(),
        Err(_) if std::env::var_os("SSH_CONNECTION").is_some() => konsole_of(&ask_name()?),
        Err(_) => None,
    }
}

/// The terminal's name and version (XTVERSION), in raw mode already; the
/// status report every terminal answers ends the reply.
#[cfg(unix)]
fn ask_name() -> Option<String> {
    use std::io::{Read, Write};
    let (sender, reply) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut out = std::io::stdout();
        if out
            .write_all(b"\x1b[>0q\x1b[5n")
            .and_then(|()| out.flush())
            .is_err()
        {
            return;
        }
        let (mut read, mut byte) = (Vec::new(), [0]);
        while !read.ends_with(b"\x1b[0n") && std::io::stdin().read(&mut byte).is_ok_and(|n| n == 1)
        {
            read.push(byte[0]);
        }
        let _ = sender.send(String::from_utf8_lossy(&read).into_owned());
    });
    reply.recv_timeout(std::time::Duration::from_secs(2)).ok()
}

#[cfg(not(unix))]
fn ask_name() -> Option<String> {
    None
}

/// "Konsole 26.08.2" in an XTVERSION reply as 260802.
fn konsole_of(reply: &str) -> Option<u32> {
    let version = reply
        .split_once("\x1bP>|Konsole ")?
        .1
        .split('\x1b')
        .next()?;
    let mut parts = version.split('.').map(|part| part.parse::<u32>().ok());
    let (major, minor) = (parts.next()??, parts.next()??);
    Some(major * 10000 + minor * 100 + parts.next().flatten().unwrap_or(0))
}

/// What a picture shows: the file, the PDF's page, and the pixels it fits.
#[derive(Clone, Debug, PartialEq)]
pub struct Key {
    pub path: PathBuf,
    pub page: Option<usize>,
    pub room: (u32, u32),
    /// An office document's pages are its PDF's, made by this.
    pub office: Option<Converter>,
}

pub struct Picture {
    pub key: Key,
    /// The image, and its size in pixels; or why there is none.
    pub shown: Result<(StatefulProtocol, String), String>,
    /// The fitted image's size in pixels; (0, 0) without one.
    pub size: (u32, u32),
}

struct Loaded {
    image: DynamicImage,
    about: String,
    pages: usize,
}

/// A frame libmpv drew, in BGRA.
pub fn image_of(frame: sc_core::viewer::media::Frame) -> Option<DynamicImage> {
    let mut rgba = frame.bgra;
    rgba.as_chunks_mut::<4>().0.iter_mut().for_each(|pixel| pixel.swap(0, 2));
    RgbaImage::from_raw(frame.width, frame.height, rgba).map(DynamicImage::ImageRgba8)
}

/// Decodes the picture or renders the page, no larger than `key.room`.
fn load(key: &Key) -> Result<Loaded, String> {
    let (width, height) = (key.room.0.max(1), key.room.1.max(1));
    let Some(page) = key.page else {
        let image = match sc_core::viewer::media::is_still(&key.path) || sc_core::viewer::media::is_video(&key.path) {
            // HEIC and AVIF by libmpv, in BGRA; a video's frame a tenth in.
            true => image_of(sc_core::viewer::media::still(&key.path, 16384)?).ok_or_else(|| t!("scmd.picture.broken"))?,
            false => {
                let reader = ImageReader::open(&key.path).and_then(|reader| reader.with_guessed_format());
                let image = reader.map_err(|err| err.to_string())?;
                image.decode().map_err(|err| err.to_string())?
            }
        };
        let about = format!("{} × {}", image.width(), image.height());
        // Fitted here, off the drawing thread.
        let image = match image.width() > width || image.height() > height {
            true => image.resize(width, height, FilterType::Triangle),
            false => image,
        };
        return Ok(Loaded {
            image,
            about,
            pages: 0,
        });
    };
    // Converted once, then cached.
    let path = match &key.office {
        Some(converter) => convert::to_pdf(converter, &key.path).map_err(|err| err.to_string())?,
        None => key.path.clone(),
    };
    let sizes = pdf::pages(&path).map_err(|err| err.to_string())?;
    let size = sizes.get(page).ok_or_else(|| t!("scmd.picture.no_page"))?;
    let bitmap = pdf::render(&path, page, pdf::fit_width(*size, width, height))
        .map_err(|err| err.to_string())?;
    let (width, height) = (bitmap.width, bitmap.height);
    let image = RgbaImage::from_raw(width, height, bitmap.into_rgba()).ok_or_else(|| t!("scmd.picture.broken_page"))?;
    Ok(Loaded {
        image: DynamicImage::ImageRgba8(image),
        about: String::new(),
        pages: sizes.len(),
    })
}

impl App {
    /// Starts loading the picture the viewer wants, unless it has it.
    pub fn want_picture(&mut self) {
        let Some(viewer) = self.viewer.as_mut() else {
            return;
        };
        // Sound's cover comes from its player (crate::music).
        if !matches!(viewer.shown.mode, Mode::Picture | Mode::Pdf) || viewer.music.is_some() {
            return;
        }
        // Half blocks when the terminal was not asked, as in tests.
        let picker = self.picker.get_or_insert_with(Picker::halfblocks);
        let font = picker.font_size();
        let key = Key {
            path: viewer.shown.path().to_owned(),
            page: (viewer.shown.mode == Mode::Pdf).then_some(viewer.page),
            room: (
                viewer.width as u32 * u32::from(font.width),
                viewer.height as u32 * u32::from(font.height),
            ),
            office: viewer.shown.office.clone(),
        };
        let has = viewer
            .picture
            .as_ref()
            .is_some_and(|picture| picture.key == key);
        if has || viewer.loading.as_ref() == Some(&key) {
            return;
        }
        viewer.loading = Some(key.clone());
        self.load_picture(key, |app, picture, pages| {
            let Some(viewer) = app.viewer.as_mut() else {
                return;
            };
            // Another file, page or size is wanted by now.
            if viewer.loading.as_ref() != Some(&picture.key) {
                return;
            }
            if picture.shown.is_ok() {
                viewer.pages = pages;
            }
            (viewer.loading, viewer.picture) = (None, Some(picture));
        });
    }

    /// Loads `key`'s picture off the UI thread, then gives it to `done` with the document's page count.
    pub fn load_picture(&self, key: Key, done: impl FnOnce(&mut App, Picture, usize) + Send + 'static) {
        let font = self.picker.as_ref().expect("asked before loading").font_size();
        self.background(move || {
            let loaded = load(&key).map(|loaded| Loaded { image: whole_cells(loaded.image, font), ..loaded });
            Box::new(move |app: &mut App| {
                let picker = app.picker.as_ref().expect("asked before loading");
                let (mut size, mut pages) = ((0, 0), 0);
                let shown = loaded.map(|loaded| {
                    (size, pages) = ((loaded.image.width(), loaded.image.height()), loaded.pages);
                    (picker.new_resize_protocol(loaded.image), loaded.about)
                });
                done(app, Picture { key, shown, size }, pages);
            }) as Done
        });
    }
}

/// Shrunk by less than a cell to whole cells: Konsole draws a part cell's rest
/// with a stray colour, which stays behind when the picture goes.
fn whole_cells(image: DynamicImage, font: FontSize) -> DynamicImage {
    let (width, height) = (u32::from(font.width.max(1)), u32::from(font.height.max(1)));
    let (width, height) = (image.width() / width * width, image.height() / height * height);
    match width == 0 || height == 0 || (width, height) == (image.width(), image.height()) {
        true => image,
        false => image.resize_exact(width, height, FilterType::Triangle),
    }
}

/// A picture `load` decodes: the image crate's, or HEIC and AVIF by libmpv.
pub fn is_picture(path: &Path) -> bool {
    let extension = path.extension().map(|e| e.to_string_lossy().to_lowercase());
    extension.is_some_and(|extension| PICTURES.contains(&extension.as_str())) || sc_core::viewer::media::is_still(path)
}

/// The picture in the middle of `area`, or why there is none.
pub fn draw(buf: &mut Buffer, area: Rect, picture: Option<&mut Picture>) {
    let shown = picture.map(|picture| &mut picture.shown);
    let note = match shown {
        Some(Ok((protocol, _))) => {
            let resize = Resize::Fit(None);
            let size = protocol.size_for(resize.clone(), area.as_size());
            let at = Rect::new(
                area.x + area.width.saturating_sub(size.width) / 2,
                area.y + area.height.saturating_sub(size.height) / 2,
                size.width.min(area.width),
                size.height.min(area.height),
            );
            StatefulImage::default().resize(resize).render(at, buf, protocol);
            return;
        }
        Some(Err(err)) => err.clone(),
        None => t!("scmd.picture.loading"),
    };
    let text = Paragraph::new(note)
        .style(skin().viewer)
        .centered()
        .wrap(Wrap { trim: true });
    let middle = Rect::new(
        area.x,
        area.y + area.height / 2,
        area.width,
        2.min(area.height),
    );
    text.render(middle, buf);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fits_pictures_into_the_room() {
        let dir = std::env::temp_dir().join(format!("sc-tui-picture-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("big.png");
        RgbaImage::new(400, 100).save(&path).unwrap();
        let key = |room| Key {
            path: path.clone(),
            page: None,
            room,
            office: None,
        };
        let loaded = load(&key((100, 100))).unwrap();
        assert_eq!((loaded.image.width(), loaded.image.height()), (100, 25));
        assert_eq!(loaded.about, "400 × 100");
        let small = load(&key((1000, 1000))).unwrap();
        assert_eq!(small.image.width(), 400, "small ones keep their size");
        assert!(PICTURES.contains(&"png") && PICTURES.contains(&"jpg"));
        std::fs::write(&path, b"not a picture").unwrap();
        assert!(load(&key((100, 100))).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn konsole_by_its_reply() {
        let reply = "\x1bP>|Konsole 26.08.2\x1b\\\x1b[0n";
        assert_eq!(konsole_of(reply), Some(260802));
        assert_eq!(konsole_of("\x1bP>|Konsole 26.11\x1b\\"), Some(261100));
        assert_eq!(konsole_of("\x1bP>|kitty(0.39.1)\x1b\\\x1b[0n"), None);
        assert_eq!(konsole_of("\x1b[0n"), None);
    }
}
