use miniz_oxide::inflate::TINFLStatus;
use miniz_oxide::inflate::core::inflate_flags::{
    TINFL_FLAG_PARSE_ZLIB_HEADER, TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF,
};
use miniz_oxide::inflate::core::{DecompressorOxide, decompress};

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
const MOST_INFLATED_BYTES: usize = 64 << 20;
const BASE85: &[u8] =
    b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz!#$%&()*+-;<=>?@^_`{|}~";
const PIXEL_CHUNKS: [&[u8]; 14] = [
    b"PLTE", b"IDAT", b"tRNS", b"cHRM", b"gAMA", b"sBIT", b"sRGB", b"bKGD", b"hIST", b"pHYs",
    b"tIME", b"cICP", b"mDCV", b"cLLI",
];
const ADAM7: [(usize, usize, usize, usize); 7] = [
    (0, 0, 8, 8),
    (4, 0, 8, 8),
    (0, 4, 4, 8),
    (2, 0, 4, 4),
    (0, 2, 2, 4),
    (1, 0, 2, 2),
    (0, 1, 1, 2),
];

pub fn is_image(bytes: &[u8]) -> bool {
    let Some(mut rest) = bytes.strip_prefix(PNG_SIGNATURE) else {
        return false;
    };
    let mut header = None;
    let mut pixels = Vec::new();
    loop {
        let Some((kind, data, after)) = chunk(rest) else {
            return false;
        };
        rest = after;
        match (header, kind) {
            (None, b"IHDR") => header = Some(data),
            (None, _) | (Some(_), b"IHDR") => return false,
            (Some(header), b"IEND") => {
                let size = pixel_bytes(header);
                let holds_pixels = size.is_some_and(|size| inflate(&pixels, size).is_some());
                return data.is_empty() && rest.is_empty() && holds_pixels;
            }
            (Some(_), b"IDAT") => pixels.extend_from_slice(data),
            (Some(_), kind) if !PIXEL_CHUNKS.contains(&kind) => return false,
            _ => {}
        }
    }
}

pub fn holds_only_images(hunks: &str) -> bool {
    let mut lines = hunks.lines();
    let mut found = false;
    while let Some(header) = lines.next() {
        if header.is_empty() {
            continue;
        }
        let size = header.strip_prefix("literal ").map(str::parse::<usize>);
        let Some(Ok(size)) = size else {
            return false;
        };
        let mut compressed = Vec::new();
        for line in lines.by_ref().take_while(|line| !line.is_empty()) {
            if decode_line(line, &mut compressed).is_none() {
                return false;
            }
        }
        let content = inflate(&compressed, size);
        if !content.is_some_and(|content| content.is_empty() || is_image(&content)) {
            return false;
        }
        found = true;
    }
    found
}

fn chunk(rest: &[u8]) -> Option<(&[u8], &[u8], &[u8])> {
    let length = u32::from_be_bytes(rest.get(..4)?.try_into().ok()?) as usize;
    let body = rest.get(4..8 + length)?;
    let crc = rest.get(8 + length..12 + length)?;
    let (kind, data) = body.split_at(4);
    (crc32(body).to_be_bytes() == crc).then_some((kind, data, &rest[12 + length..]))
}

fn pixel_bytes(header: &[u8]) -> Option<usize> {
    let header: [u8; 13] = header.try_into().ok()?;
    let width = u32::from_be_bytes(header[0..4].try_into().ok()?) as usize;
    let height = u32::from_be_bytes(header[4..8].try_into().ok()?) as usize;
    let [depth, colour, compression, filter, interlace] = header[8..] else {
        return None;
    };
    let channels = match (colour, depth) {
        (0, 1 | 2 | 4 | 8 | 16) | (3, 1 | 2 | 4 | 8) => 1,
        (2, 8 | 16) => 3,
        (4, 8 | 16) => 2,
        (6, 8 | 16) => 4,
        _ => return None,
    };
    if compression != 0 || filter != 0 || width == 0 || height == 0 {
        return None;
    }
    let passes: &[_] = match interlace {
        0 => &[(0, 0, 1, 1)],
        1 => &ADAM7,
        _ => return None,
    };
    let bits = channels * usize::from(depth);
    let mut size = 0usize;
    for (left, top, across, down) in passes {
        let columns = width.saturating_sub(*left).div_ceil(*across);
        let rows = height.saturating_sub(*top).div_ceil(*down);
        if columns == 0 || rows == 0 {
            continue;
        }
        let row = columns.checked_mul(bits)?.div_ceil(8).checked_add(1)?;
        size = size.checked_add(rows.checked_mul(row)?)?;
    }
    Some(size)
}

fn inflate(compressed: &[u8], size: usize) -> Option<Vec<u8>> {
    if size > MOST_INFLATED_BYTES {
        return None;
    }
    let mut out = vec![0; size + 1];
    let mut state = Box::<DecompressorOxide>::default();
    let flags = TINFL_FLAG_PARSE_ZLIB_HEADER | TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF;
    let (status, read, written) = decompress(&mut state, compressed, &mut out, 0, flags);
    let is_whole = status == TINFLStatus::Done && read == compressed.len() && written == size;
    out.truncate(size);
    is_whole.then_some(out)
}

fn decode_line(line: &str, out: &mut Vec<u8>) -> Option<()> {
    let (length, digits) = line.as_bytes().split_first()?;
    let length = match length {
        b'A'..=b'Z' => length - b'A' + 1,
        b'a'..=b'z' => length - b'a' + 27,
        _ => return None,
    };
    let length = usize::from(length);
    if digits.len() != length.div_ceil(4) * 5 {
        return None;
    }
    let mut decoded = Vec::with_capacity(digits.len() / 5 * 4);
    for group in digits.chunks(5) {
        let mut value = 0u32;
        for digit in group {
            let index = BASE85.iter().position(|known| known == digit)?;
            value = value.checked_mul(85)?.checked_add(index as u32)?;
        }
        decoded.extend(value.to_be_bytes());
    }
    out.extend(&decoded[..length]);
    Some(())
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg());
        }
    }
    !crc
}
