//! Length and picture size from an MP4 header, read from the `mvhd` and `tkhd` boxes.

/// What the file says about itself.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mp4Facts {
    pub seconds: Option<f64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

/// `None` when the bytes are not an MP4 file at all.
pub fn mp4_facts(bytes: &[u8]) -> Option<Mp4Facts> {
    if bytes.get(4..8) != Some(b"ftyp") {
        return None;
    }
    let (width, height) = picture_size(bytes).unzip();
    Some(Mp4Facts {
        seconds: duration(bytes),
        width,
        height,
    })
}

fn word(bytes: &[u8], at: usize) -> Option<u32> {
    let slice: [u8; 4] = bytes.get(at..at + 4)?.try_into().ok()?;
    Some(u32::from_be_bytes(slice))
}

fn long(bytes: &[u8], at: usize) -> Option<u64> {
    let slice: [u8; 8] = bytes.get(at..at + 8)?.try_into().ok()?;
    Some(u64::from_be_bytes(slice))
}

fn find(bytes: &[u8], name: [u8; 4], from: usize) -> Option<usize> {
    bytes
        .get(from..)?
        .windows(4)
        .position(|window| window == name.as_slice())
        .map(|position| from + position)
}

/// `mvhd`: version 0 keeps the timescale and duration in 32 bits after two 32-bit dates,
/// version 1 in 64-bit dates and a 64-bit duration.
fn duration(bytes: &[u8]) -> Option<f64> {
    let name = find(bytes, *b"mvhd", 0)?;
    let version = *bytes.get(name + 4)?;
    let (timescale, length) = if version == 1 {
        (word(bytes, name + 24)?, long(bytes, name + 28)?)
    } else {
        (word(bytes, name + 16)?, u64::from(word(bytes, name + 20)?))
    };
    (timescale > 0).then(|| length as f64 / f64::from(timescale))
}

/// The first `tkhd` with a picture: width and height are its last eight bytes, 16.16 fixed.
fn picture_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut from = 0;
    while let Some(name) = find(bytes, *b"tkhd", from) {
        let size = usize::try_from(word(bytes, name.checked_sub(4)?)?).ok()?;
        let end = (name - 4).checked_add(size)?;
        let width = word(bytes, end.checked_sub(8)?)? >> 16;
        let height = word(bytes, end.checked_sub(4)?)? >> 16;
        if width > 0 && height > 0 {
            return Some((width, height));
        }
        from = name + 4;
    }
    None
}
