//! Just enough MP4/MOV parsing to say whether a video plays as it is, without downloading it.
//! Immich does not report codecs, so the file's own header is read in a few small pieces.

/// Longer headers than this are not worth fetching.
const MAX_HEADER: u64 = 32 * 1024 * 1024;
/// Top-level boxes looked at before giving up.
const MAX_BOXES: u32 = 64;
/// H.264 profiles that browsers and Discord decode: the 8-bit 4:2:0 ones.
const PROFILES: [u8; 4] = [66, 77, 88, 100];
/// Bytes of a video sample entry before its child boxes.
const VISUAL_FIELDS: usize = 78;

/// Where the file is read from. Ranges may run past the end; return what there is.
pub trait Source {
    fn read(
        &mut self,
        from: u64,
        length: u64,
    ) -> impl Future<Output = anyhow::Result<Vec<u8>>> + Send;
}

/// Whether the video is 8-bit H.264 with AAC (or MP3) sound, or none.
pub async fn is_h264(source: &mut impl Source) -> anyhow::Result<bool> {
    let mut offset = 0;
    for _ in 0..MAX_BOXES {
        let header = source.read(offset, 16).await?;
        let Some((size, kind, header_length)) = box_header(&header) else {
            break;
        };
        // A size of zero means "to the end of the file".
        let size = if size == 0 { MAX_HEADER } else { size };
        if size < header_length {
            break;
        }
        if &kind == b"moov" {
            if size > MAX_HEADER {
                break;
            }
            let moov = source.read(offset, size).await?;
            return Ok(plays(
                &moov[header_length.min(moov.len() as u64) as usize..],
            ));
        }
        let Some(next) = offset.checked_add(size) else {
            break;
        };
        offset = next;
    }
    Ok(false)
}

/// `(size, type, header length)`.
fn box_header(data: &[u8]) -> Option<(u64, [u8; 4], u64)> {
    let size = u32::from_be_bytes(data.get(0..4)?.try_into().ok()?);
    let kind = data.get(4..8)?.try_into().ok()?;
    if size == 1 {
        let large = u64::from_be_bytes(data.get(8..16)?.try_into().ok()?);
        Some((large, kind, 16))
    } else {
        Some((u64::from(size), kind, 8))
    }
}

/// The boxes directly inside `data`, as `(type, body)`. Stops at anything malformed.
fn boxes(mut data: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    std::iter::from_fn(move || {
        let (size, kind, header) = box_header(data)?;
        let end = usize::try_from(size).ok()?;
        let body = data.get(header as usize..end)?;
        data = &data[end..];
        Some((kind, body))
    })
}

fn child<'a>(data: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    boxes(data).find(|(k, _)| k == kind).map(|(_, body)| body)
}

fn plays(moov: &[u8]) -> bool {
    let mut pictures = false;
    for (_, track) in boxes(moov).filter(|(kind, _)| kind == b"trak") {
        let Some(media) = child(track, b"mdia") else {
            continue;
        };
        let handler = child(media, b"hdlr").and_then(|h| h.get(8..12));
        // Sample descriptions: version, flags and count, then one box per format.
        let Some(formats) = child(media, b"minf")
            .and_then(|m| child(m, b"stbl"))
            .and_then(|s| child(s, b"stsd"))
            .and_then(|s| s.get(8..))
        else {
            continue;
        };
        match handler {
            Some(b"vide") => {
                pictures = true;
                let decodable = boxes(formats).all(|(format, entry)| {
                    matches!(&format, b"avc1" | b"avc3")
                        && entry
                            .get(VISUAL_FIELDS..)
                            .and_then(|children| child(children, b"avcC"))
                            .and_then(|config| config.get(1))
                            .is_some_and(|profile| PROFILES.contains(profile))
                });
                if !decodable {
                    return false;
                }
            }
            Some(b"soun") if boxes(formats).any(|(format, _)| &format != b"mp4a") => return false,
            _ => {}
        }
    }
    pictures
}

#[cfg(test)]
mod tests {
    use super::*;

    const H264: &[u8] = include_bytes!("../web/e2e/fixtures/clip.mp4");
    const HEVC: &[u8] = include_bytes!("../web/e2e/fixtures/clip-hevc.mp4");

    struct Bytes {
        data: Vec<u8>,
        read: u64,
    }

    impl Source for Bytes {
        async fn read(&mut self, from: u64, length: u64) -> anyhow::Result<Vec<u8>> {
            let from = (from as usize).min(self.data.len());
            let to = (from + length as usize).min(self.data.len());
            self.read += (to - from) as u64;
            Ok(self.data[from..to].to_vec())
        }
    }

    async fn check(data: &[u8]) -> bool {
        let mut source = Bytes {
            data: data.to_vec(),
            read: 0,
        };
        is_h264(&mut source).await.unwrap()
    }

    /// The same boxes with the header last, as cameras and recorders often write it.
    fn header_last(data: &[u8]) -> Vec<u8> {
        let mut rest = data;
        let (mut first, mut last) = (Vec::new(), Vec::new());
        while let Some((size, kind, _)) = box_header(rest) {
            let (whole, after) = rest.split_at(size as usize);
            if &kind == b"moov" {
                last.extend_from_slice(whole);
            } else {
                first.extend_from_slice(whole);
            }
            rest = after;
        }
        first.extend(last);
        first
    }

    fn replace(data: &[u8], find: &[u8], at: usize, with: &[u8]) -> Vec<u8> {
        let start = data.windows(find.len()).position(|w| w == find).unwrap() + at;
        let mut out = data.to_vec();
        out[start..start + with.len()].copy_from_slice(with);
        out
    }

    #[tokio::test]
    async fn tells_h264_from_hevc() {
        assert!(check(H264).await);
        assert!(!check(HEVC).await);
    }

    #[tokio::test]
    async fn finds_a_header_at_the_end_without_reading_the_video() {
        let data = header_last(H264);
        assert_ne!(data, H264);
        let mut source = Bytes { data, read: 0 };
        assert!(is_h264(&mut source).await.unwrap());
        assert!(source.read < H264.len() as u64);
    }

    #[tokio::test]
    async fn refuses_what_players_cannot_decode() {
        // 10-bit H.264 (High 10).
        assert!(!check(&replace(H264, b"avcC", 5, &[110])).await);
        // Sound that is not AAC.
        assert!(!check(&replace(H264, b"mp4a", 0, b"sowt")).await);
    }

    #[tokio::test]
    async fn garbage_is_not_h264() {
        for data in [
            &b""[..],
            b"short",
            &[0xff; 64],
            &[0; 64],
            &H264[..H264.len() / 8],
        ] {
            assert!(!check(data).await, "{:?}", &data[..data.len().min(8)]);
        }
    }
}
