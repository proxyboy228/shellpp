//! Explicit, in-memory preview. Image bytes never go to an external application.
use super::*;
use crate::language::tr;
use crate::sftp::display_name;
use gpui::{RenderImage, WeakEntity, img};
use gpui_kit::component::WindowExt as _;
use image::{ImageDecoder as _, ImageFormat};
use shellpp_ssh::sftp::editor::{BINARY_PREVIEW_LIMIT, EditError};
use std::io::{Cursor, Read as _};

const MAX_EDGE: u32 = 8192;
const MAX_PIXELS: u64 = 12_000_000;
const DECODER_MEMORY: u64 = 64 * 1024 * 1024;
const MAX_TEXTURE: u32 = 2048;

#[derive(Debug, PartialEq, Eq)]
enum Failure {
    Read,
    Size,
    Dimensions,
    Format,
    Changed,
}

impl Failure {
    fn message(&self) -> &'static str {
        match self {
            Self::Read => tr(
                "Could not read the image.",
                "Не удалось прочитать изображение.",
            ),
            Self::Size => tr(
                "Preview supports files up to 8 MiB.",
                "Для просмотра доступны файлы до 8 МиБ.",
            ),
            Self::Dimensions => tr(
                "Image is too large to decode. Maximum 12 MP and 8192 pixels per side.",
                "Изображение слишком велико. Максимум 12 Мп и 8192 пикселя по каждой стороне.",
            ),
            Self::Format => tr(
                "Could not decode this PNG, JPEG or WebP image.",
                "Не удалось прочитать изображение PNG, JPEG или WebP.",
            ),
            Self::Changed => tr(
                "The file or folder changed. Refresh and try again.",
                "Файл или папка изменились. Обновите список и повторите попытку.",
            ),
        }
    }
}

impl From<image::ImageError> for Failure {
    fn from(error: image::ImageError) -> Self {
        match error {
            image::ImageError::Limits(_) => Self::Dimensions,
            _ => Self::Format,
        }
    }
}

struct Picture {
    image: Arc<RenderImage>,
    width: u32,
    height: u32,
    bytes: u64,
}

fn read_local(path: &Path) -> Result<Vec<u8>, Failure> {
    let mut open = std::fs::OpenOptions::new();
    open.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        open.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        open.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = open.open(path).map_err(|_| Failure::Read)?;
    let before = file.metadata().map_err(|_| Failure::Read)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        if before.file_attributes() & 0x400 != 0 {
            return Err(Failure::Read);
        }
    }
    if !before.is_file() {
        return Err(Failure::Read);
    }
    if before.len() > BINARY_PREVIEW_LIMIT as u64 {
        return Err(Failure::Size);
    }
    let mut data = Vec::with_capacity(before.len() as usize + 1);
    (&file)
        .take(before.len() + 1)
        .read_to_end(&mut data)
        .map_err(|_| Failure::Read)?;
    let after = file.metadata().map_err(|_| Failure::Read)?;
    if data.len() as u64 != before.len()
        || before.len() != after.len()
        || before.modified().ok() != after.modified().ok()
    {
        return Err(Failure::Changed);
    }
    Ok(data)
}

fn check_dimensions(width: u32, height: u32, bytes: u64) -> Result<(), Failure> {
    if width == 0
        || height == 0
        || width.max(height) > MAX_EDGE
        || u64::from(width) * u64::from(height) > MAX_PIXELS
        || bytes > DECODER_MEMORY
    {
        return Err(Failure::Dimensions);
    }
    Ok(())
}

fn decode(data: &[u8]) -> Result<Picture, Failure> {
    if data.len() > BINARY_PREVIEW_LIMIT {
        return Err(Failure::Size);
    }
    let format = image::guess_format(data)?;
    if !matches!(
        format,
        ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP
    ) {
        return Err(Failure::Format);
    }
    let mut reader = image::ImageReader::with_format(Cursor::new(data), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_EDGE);
    limits.max_image_height = Some(MAX_EDGE);
    limits.max_alloc = Some(DECODER_MEMORY);
    reader.limits(limits);
    let decoder = reader.into_decoder()?;
    let (width, height) = decoder.dimensions();
    check_dimensions(width, height, decoder.total_bytes())?;
    let decoded = image::DynamicImage::from_decoder(decoder)?;
    let mut pixels = if width.max(height) > MAX_TEXTURE {
        decoded.thumbnail(MAX_TEXTURE, MAX_TEXTURE).into_rgba8()
    } else {
        decoded.into_rgba8()
    };
    // GPUI takes BGRA data, including on macOS and Linux.
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Ok(Picture {
        image: Arc::new(RenderImage::new([image::Frame::new(pixels)])),
        width,
        height,
        bytes: data.len() as u64,
    })
}

struct Preview {
    panel: WeakEntity<FilePanel>,
    generation: u64,
    name: String,
    result: Option<Result<Picture, Failure>>,
    task: Option<Task<()>>,
    abort: Option<tokio::task::AbortHandle>,
    _release: Subscription,
}

impl FilePanel {
    pub(in crate::sftp) fn is_previewable(entry: &Entry) -> bool {
        entry.kind == Kind::File
            && valid_name(&entry.name)
            && !entry.name.contains(char::REPLACEMENT_CHARACTER)
            && entry.name.rsplit_once('.').is_some_and(|(_, ext)| {
                ["png", "jpg", "jpeg", "webp"]
                    .iter()
                    .any(|e| ext.eq_ignore_ascii_case(e))
            })
    }

    pub(in crate::sftp) fn preview(
        panel: &Entity<Self>,
        generation: u64,
        entry: &Entry,
        window: &mut Window,
        cx: &mut App,
    ) {
        let p = panel.read(cx);
        if p.generation != generation
            || !p.is_ready()
            || p.load != Load::Idle
            || !p.state.read(cx).is_unlocked()
            || !Self::is_previewable(entry)
            || !p.rows.contains(entry)
        {
            return;
        }
        if entry.size > BINARY_PREVIEW_LIMIT as u64 {
            return crate::shell::show_toast(Failure::Size.message(), window, cx);
        }
        let state = p.state.clone();
        let (work, abort) = if p.is_local() {
            let Some(path) = entry.local_path.clone() else {
                return;
            };
            (
                cx.background_spawn(async move { decode(&read_local(&path)?) }),
                None,
            )
        } else if let (Some(sftp), Some(handle)) = (p.sftp(), p.handle()) {
            let path = p.child_path(&entry.name);
            let job = handle.spawn(async move {
                tokio::time::timeout(Duration::from_secs(30), sftp.read_binary_preview(&path))
                    .await
                    .map_err(|_| Failure::Read)?
                    .map_err(|e| match e {
                        EditError::PreviewTooLarge => Failure::Size,
                        EditError::Conflict => Failure::Changed,
                        _ => Failure::Read,
                    })
            });
            let abort = job.abort_handle();
            (
                cx.background_spawn(async move {
                    let data = job.await.map_err(|_| Failure::Read)??;
                    decode(&data)
                }),
                Some(abort),
            )
        } else {
            return;
        };
        let view = cx.new(|cx: &mut Context<Preview>| {
            cx.observe(panel, |this, _, cx| {
                if !this.current(cx) {
                    this.clear(cx);
                }
            })
            .detach();
            cx.subscribe(
                &state,
                |this, state, _: &crate::state::AppStateEvent, cx| {
                    if !state.read(cx).is_unlocked() {
                        this.clear(cx);
                    }
                },
            )
            .detach();
            let task = cx.spawn(async move |this, cx| {
                let result = work.await;
                let _ = this.update(cx, |this, cx| {
                    if this.current(cx) {
                        this.result = Some(result);
                    } else {
                        this.clear(cx);
                    }
                    cx.notify();
                });
            });
            Preview {
                panel: panel.downgrade(),
                generation,
                name: display_name(&entry.name),
                result: None,
                task: Some(task),
                abort,
                _release: cx.on_release(|this, cx| this.dispose(cx)),
            }
        });
        window.open_dialog(cx, move |dialog, window, cx| {
            dialog
                .title(tr("Image preview", "Просмотр изображения"))
                .w(metrics::scaled(760., cx).min(window.viewport_size().width * 0.94))
                .child(view.clone())
        });
    }
}

impl Preview {
    fn current(&self, cx: &App) -> bool {
        self.panel.upgrade().is_some_and(|panel| {
            let p = panel.read(cx);
            p.generation == self.generation && p.is_ready() && p.state.read(cx).is_unlocked()
        })
    }

    fn dispose(&mut self, cx: &mut App) {
        self.task = None;
        if let Some(abort) = self.abort.take() {
            abort.abort();
        }
        if let Some(Ok(picture)) = self.result.take() {
            cx.defer(move |cx| cx.drop_image(picture.image, None));
        }
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        self.dispose(cx);
        self.name.clear();
        self.result = Some(Err(Failure::Changed));
        cx.notify();
    }
}

impl Render for Preview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.current(cx) {
            return div().child(Failure::Changed.message()).into_any_element();
        }
        v_flex()
            .id("sftp-preview")
            .test_support()
            .gap(metrics::SPACE_2)
            .child(div().truncate().child(self.name.clone()))
            .child(match &self.result {
                None => div()
                    .child(tr("Loading image…", "Загрузка изображения…"))
                    .into_any_element(),
                Some(Err(error)) => div()
                    .id("sftp-preview-error")
                    .test_support()
                    .child(error.message())
                    .into_any_element(),
                Some(Ok(picture)) => v_flex()
                    .gap(metrics::SPACE_2)
                    .child(
                        div()
                            .id("sftp-preview-picture")
                            .test_support()
                            .w_full()
                            .h(window.viewport_size().height * 0.50)
                            .child(img(picture.image.clone()).size_full()),
                    )
                    .child(
                        div()
                            .text_size(metrics::FONT_SIZE_DENSE)
                            .text_color(cx.theme().muted_foreground)
                            .child(format!(
                                "{} × {} · {}",
                                picture.width,
                                picture.height,
                                listing::human_size(picture.bytes)
                            )),
                    )
                    .into_any_element(),
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_preview_bounds_file_pixels_and_decoder_output_independently() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("large.jpg");
        std::fs::File::create(&path)
            .unwrap()
            .set_len(BINARY_PREVIEW_LIMIT as u64 + 1)
            .unwrap();
        assert_eq!(read_local(&path), Err(Failure::Size));
        assert_eq!(read_local(dir.path()), Err(Failure::Read));
        assert!(matches!(decode(b"<svg/>"), Err(Failure::Format)));
        assert!(matches!(decode(b"GIF89a"), Err(Failure::Format)));
        assert!(check_dimensions(4000, 3000, 48_000_000).is_ok());
        assert_eq!(
            check_dimensions(4000, 3001, 48_016_000),
            Err(Failure::Dimensions)
        );
        assert_eq!(
            check_dimensions(1, MAX_EDGE + 1, 10_000),
            Err(Failure::Dimensions)
        );
        assert_eq!(
            check_dimensions(4000, 3000, 96_000_000),
            Err(Failure::Dimensions)
        );
    }

    #[cfg(unix)]
    #[test]
    fn local_preview_never_follows_the_final_symlink() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("plain");
        std::fs::write(&path, b"example").unwrap();
        let link = dir.path().join("renamed.png");
        std::os::unix::fs::symlink(path, &link).unwrap();
        assert_eq!(read_local(&link), Err(Failure::Read));
    }
}
