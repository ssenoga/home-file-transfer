use crate::{Share, Status, disk, valid};
use axum::{
    body::Bytes,
    extract::{Query, State},
    response::IntoResponse,
};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};
use serde::Deserialize;
use std::{
    collections::VecDeque,
    fs,
    io::{BufReader, Cursor},
    path::Path,
    sync::Mutex,
};
use tokio::sync::Semaphore;

const MAX_FILE: u64 = 32 << 20;
const MAX_PIXELS: u64 = 48_000_000;
static DECODERS: Semaphore = Semaphore::const_new(2);

#[derive(Clone)]
struct Picture {
    mime: &'static str,
    data: Bytes,
    dimensions: String,
}

#[derive(Default)]
pub struct Thumbnails(Mutex<VecDeque<(String, Picture)>>);

#[derive(Deserialize)]
pub struct ImageQuery {
    id: String,
    #[serde(default)]
    large: bool,
}

fn render(path: &Path, expected: ImageFormat, edge: u32) -> Result<Picture, Status> {
    let mut reader = ImageReader::new(BufReader::new(fs::File::open(path).map_err(disk)?))
        .with_guessed_format()
        .map_err(disk)?;
    if reader.format() != Some(expected) {
        return Err(Status::UNSUPPORTED_MEDIA_TYPE);
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(192 << 20);
    reader.limits(limits);
    let mut decoder = reader
        .into_decoder()
        .map_err(|_| Status::UNPROCESSABLE_ENTITY)?;
    let (w, h) = decoder.dimensions();
    if w == 0
        || h == 0
        || u64::from(w) * u64::from(h) > MAX_PIXELS
        || decoder.total_bytes() > 192 << 20
    {
        return Err(Status::PAYLOAD_TOO_LARGE);
    }
    let orientation = decoder.orientation().ok();
    let mut img = DynamicImage::from_decoder(decoder).map_err(|_| Status::UNPROCESSABLE_ENTITY)?;
    if w.max(h) > edge {
        img = img.thumbnail(edge, edge)
    }
    if let Some(orientation) = orientation {
        img.apply_orientation(orientation)
    }
    let format = if img.color().has_alpha() {
        ImageFormat::Png
    } else {
        ImageFormat::Jpeg
    };
    let mut output = Cursor::new(Vec::new());
    img.write_to(&mut output, format)
        .map_err(|_| Status::INTERNAL_SERVER_ERROR)?;
    Ok(Picture {
        mime: format.to_mime_type(),
        dimensions: format!("{w}x{h}"),
        data: output.into_inner().into(),
    })
}

fn permitted(id: &str) -> Result<ImageFormat, Status> {
    if !valid(id) || !matches!(id.get(36..39), Some("-f-" | "-p-")) {
        return Err(Status::BAD_REQUEST);
    }
    match ImageFormat::from_path(id) {
        Ok(
            format @ (ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP | ImageFormat::Gif),
        ) => Ok(format),
        _ => Err(Status::UNSUPPORTED_MEDIA_TYPE),
    }
}

pub async fn preview(
    axum::Extension(session): axum::Extension<crate::Session>,
    State(s): State<Share>,
    Query(q): Query<ImageQuery>,
) -> Result<impl IntoResponse, Status> {
    session.check_item(&s, &q.id)?;
    let format = permitted(&q.id)?;
    let path = s.dir.join(&q.id);
    let meta = tokio::fs::symlink_metadata(&path).await.map_err(disk)?;
    if !meta.is_file() {
        return Err(Status::NOT_FOUND);
    }
    if meta.len() > MAX_FILE {
        return Err(Status::PAYLOAD_TOO_LARGE);
    }
    let cached = if q.large {
        None
    } else {
        s.thumbnails
            .0
            .lock()
            .unwrap()
            .iter()
            .find(|(id, _)| id == &q.id)
            .map(|(_, img)| img.clone())
    };
    let picture = if let Some(pic) = cached {
        pic
    } else {
        let permit = DECODERS
            .acquire()
            .await
            .map_err(|_| Status::SERVICE_UNAVAILABLE)?;
        let pic = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            render(&path, format, if q.large { 1920 } else { 420 })
        })
        .await
        .map_err(|_| Status::INTERNAL_SERVER_ERROR)??;
        if !q.large {
            let mut cache = s.thumbnails.0.lock().unwrap();
            let mut size = pic.data.len() + cache.iter().map(|(_, i)| i.data.len()).sum::<usize>();
            while cache.len() >= 128 || size > 16 << 20 {
                let Some((_, old)) = cache.pop_front() else {
                    break;
                };
                size -= old.data.len();
            }
            cache.push_back((q.id, pic.clone()));
        }
        pic
    };
    Ok((
        [
            ("content-type", picture.mime.to_owned()),
            ("x-image-size", picture.dimensions),
        ],
        picture.data,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn previews_only_actual_raster_files() {
        let temp = tempfile::tempdir().unwrap();
        let id = uuid::Uuid::new_v4();
        for suffix in ["-t", "-f-x.svg", "-f-../x.jpg", "-f-x.html"] {
            assert!(permitted(&format!("{id}{suffix}")).is_err());
        }
        for ext in ["png", "jpg", "gif", "webp"] {
            let name = format!("{id}-f-sample.{ext}");
            let path = temp.path().join(&name);
            DynamicImage::new_rgb8(640, 320).save(&path).unwrap();
            let pic = render(&path, permitted(&name).unwrap(), 160).unwrap();
            assert_eq!(pic.dimensions, "640x320");
            let decoded = image::load_from_memory(&pic.data).unwrap();
            assert_eq!((decoded.width(), decoded.height()), (160, 80));
            fs::write(&path, b"<svg />").unwrap();
            assert!(matches!(
                render(&path, permitted(&name).unwrap(), 160),
                Err(Status::UNSUPPORTED_MEDIA_TYPE)
            ));
        }
    }
}
