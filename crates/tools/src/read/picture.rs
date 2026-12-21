//! `read` on a PNG, JPEG, GIF or WebP file hands the picture itself to the model.

use std::path::Path;

use wick_wire::images::{media_type, png_size};
use wick_wire::{BlobRef, ContentBlock};

use crate::{ToolContext, ToolOutput};

/// Providers refuse larger images; 5 MB is the strictest common limit.
const LARGEST_IMAGE: u64 = 5 * 1024 * 1024;

/// None when `path` is not an image, so it is read as text.
pub fn read(path: &Path, context: &ToolContext) -> Option<ToolOutput> {
    let mut head = [0; 16];
    let length = std::io::Read::read(&mut std::fs::File::open(path).ok()?, &mut head).ok()?;
    let media_type = media_type(&head[..length])?;
    let shown = context.show(path);
    let size = std::fs::metadata(path).map_or(0, |metadata| metadata.len());
    if size > LARGEST_IMAGE {
        return Some(ToolOutput::error(format!(
            "{shown} is an image of {} MB, too large to show; make a smaller copy with bash",
            size.div_ceil(1024 * 1024)
        )));
    }
    let Some(blobs) = context.blobs.as_deref() else {
        return Some(ToolOutput::error(format!(
            "{shown} is an image; images cannot be shown here"
        )));
    };
    let stored = std::fs::read(path)
        .map_err(|error| error.to_string())
        .and_then(|bytes| {
            let extension = media_type.trim_start_matches("image/");
            BlobRef::store(blobs, &bytes, extension)
                .map(|data| (data, png_size(&bytes)))
                .map_err(|error| error.to_string())
        });
    Some(match stored {
        Ok((data, pixels)) => ToolOutput {
            text: format!(
                "image {shown}{}, {} KB",
                pixels.map_or_else(String::new, |pixels| format!(", {pixels}")),
                size.div_ceil(1024)
            ),
            is_error: false,
            images: vec![ContentBlock::Image {
                media_type: media_type.into(),
                data,
            }],
        },
        Err(error) => ToolOutput::error(format!("{shown}: {error}")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_image_comes_back_as_a_picture() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().to_path_buf();
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend([0, 0, 0, 3, 0, 0, 0, 2, 8, 2, 0, 0, 0]);
        std::fs::write(root.join("dot.png"), &png).unwrap();
        let context = ToolContext::new(root.clone(), root.join("spill"));
        let output = read(&root.join("dot.png"), &context).unwrap();
        assert!(output.text.contains("cannot be shown"), "{}", output.text);
        let context = context.with_media(std::sync::Arc::default(), root.join("blobs"));
        let output = read(&root.join("dot.png"), &context).unwrap();
        assert_eq!(output.text, "image dot.png, 3x2, 1 KB");
        assert_eq!(output.images.len(), 1);
        std::fs::write(root.join("note.txt"), "hello").unwrap();
        assert!(read(&root.join("note.txt"), &context).is_none());
    }
}
