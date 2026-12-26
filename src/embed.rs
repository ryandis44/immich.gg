//! Open Graph tags for share pages. Discord and other sites read them without running scripts,
//! so they are written into the app shell on the server.

use std::fmt::Write;

use crate::{shares::Shared, video::Format};

/// Discord's accent stripe.
const ACCENT: &str = "#7c5cff";
/// Larger screenshots are embedded as Immich's preview, which Discord loads reliably.
const MAX_EMBEDDED_ORIGINAL: i64 = 10_000_000;
/// Discord plays nothing larger than this.
const MAX_VIDEO: i64 = 500 * MIB;
const MIB: i64 = 1024 * 1024;

/// The file a video embed plays.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    /// Full quality.
    Original,
    /// Immich's H.264 copy.
    Copy,
    /// Too large to play: the picture alone.
    Poster,
}

/// `limit` is the largest original to embed, in MiB.
pub fn source(shared: &Shared, format: Format, limit: i64) -> Source {
    let limit = limit.saturating_mul(MIB).min(MAX_VIDEO);
    let original_fits = shared.size_bytes.is_some_and(|size| size <= limit);
    if format.h264 == Some(true) && original_fits {
        Source::Original
    } else if format.copy_bytes.is_none_or(|size| size <= MAX_VIDEO) {
        Source::Copy
    } else {
        Source::Poster
    }
}

fn escape(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '&' => "&amp;".to_owned(),
            '<' => "&lt;".to_owned(),
            '>' => "&gt;".to_owned(),
            '"' => "&quot;".to_owned(),
            '\'' => "&#39;".to_owned(),
            c => c.to_string(),
        })
        .collect()
}

pub fn title(shared: &Shared) -> String {
    if let Some(title) = &shared.title {
        return title.clone();
    }
    let kind = if shared.kind == "video" {
        "clip"
    } else {
        "screenshot"
    };
    match shared.games.as_slice() {
        [] => format!("Game {kind}"),
        games => format!("{} {kind}", games.join(", ")),
    }
}

fn description(shared: &Shared) -> String {
    let facts = match shared.duration_ms.filter(|_| shared.kind == "video") {
        Some(ms) => {
            let seconds = (ms + 500) / 1000;
            format!("{}:{:02} · {}", seconds / 60, seconds % 60, shared.taken_on)
        }
        None => shared.taken_on.clone(),
    };
    match &shared.description {
        Some(text) => format!("{text}\n{facts}"),
        None => facts,
    }
}

/// Whether the screenshot itself can be the embedded picture.
fn original_is_embeddable(shared: &Shared) -> bool {
    matches!(
        shared.mime_type.as_deref(),
        Some("image/png" | "image/jpeg" | "image/gif" | "image/webp")
    ) && shared
        .size_bytes
        .is_some_and(|size| size <= MAX_EMBEDDED_ORIGINAL)
}

/// `page` is the absolute address of the share page; media lives below it.
fn tags(shared: &Shared, page: &str, source: Source) -> String {
    let video = shared.kind == "video";
    let player = video && source != Source::Poster;
    let image = if !video && original_is_embeddable(shared) {
        format!("{page}/original")
    } else {
        format!("{page}/image.jpg")
    };
    let mut properties = vec![
        ("og:site_name", "immich.gg".to_owned()),
        ("og:title", title(shared)),
        ("og:description", description(shared)),
        ("og:url", page.to_owned()),
        (
            "og:type",
            if player { "video.other" } else { "website" }.into(),
        ),
        ("og:image", image.clone()),
    ];
    let mut names = names();
    let size = shared.width.zip(shared.height);
    if player {
        let file = if source == Source::Original {
            "original.mp4"
        } else {
            "video.mp4"
        };
        let source = format!("{page}/{file}");
        properties.extend([
            ("og:video", source.clone()),
            ("og:video:url", source.clone()),
            ("og:video:type", "video/mp4".into()),
        ]);
        if source.starts_with("https://") {
            properties.push(("og:video:secure_url", source));
        }
        if let Some((width, height)) = size {
            properties.extend([
                ("og:video:width", width.to_string()),
                ("og:video:height", height.to_string()),
            ]);
        }
    } else {
        names.extend([
            ("twitter:card", "summary_large_image".into()),
            ("twitter:image", image),
        ]);
    }
    if let Some((width, height)) = size {
        properties.extend([
            ("og:image:width", width.to_string()),
            ("og:image:height", height.to_string()),
        ]);
    }

    meta(properties, names)
}

type Pairs = Vec<(&'static str, String)>;

/// What every share page says.
fn names() -> Pairs {
    vec![
        ("theme-color", ACCENT.to_owned()),
        ("robots", "noindex".into()),
    ]
}

fn meta(properties: Pairs, names: Pairs) -> String {
    let mut out = String::new();
    for (attribute, pairs) in [("property", properties), ("name", names)] {
        for (name, value) in pairs {
            let _ = writeln!(
                out,
                r#"<meta {attribute}="{name}" content="{}" />"#,
                escape(&value)
            );
        }
    }
    out
}

/// Puts the tags into the app shell, replacing its own theme colour.
pub fn page(shell: &str, shared: &Shared, url: &str, source: Source) -> String {
    insert(shell, &title(shared), &tags(shared, url, source))
}

/// A shared collection embeds as its name and newest picture.
pub fn collection_page(shell: &str, name: &str, items: &[Shared], url: &str) -> String {
    let videos = items.iter().filter(|i| i.kind == "video").count();
    let count = |n: usize, what: &str| format!("{n} {what}{}", if n == 1 { "" } else { "s" });
    let mut properties = vec![
        ("og:site_name", "immich.gg".to_owned()),
        ("og:title", name.to_owned()),
        (
            "og:description",
            format!(
                "{} · {}",
                count(videos, "clip"),
                count(items.len() - videos, "screenshot")
            ),
        ),
        ("og:url", url.to_owned()),
        ("og:type", "website".into()),
    ];
    let mut names = names();
    if !items.is_empty() {
        let image = format!("{url}/image.jpg");
        properties.push(("og:image", image.clone()));
        names.extend([
            ("twitter:card", "summary_large_image".into()),
            ("twitter:image", image),
        ]);
    }
    insert(shell, name, &meta(properties, names))
}

fn insert(shell: &str, title: &str, tags: &str) -> String {
    let head = format!("<title>{}</title>\n{tags}</head>", escape(title));
    let shell = shell.replace(r##"<meta name="theme-color" content="#0b0d14" />"##, "");
    shell.replacen("</head>", &head, 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shared(kind: &str, mime: &str, game: &str) -> Shared {
        Shared {
            owner: uuid::Uuid::nil(),
            public_id: None,
            asset_id: uuid::Uuid::nil(),
            kind: kind.into(),
            file_name: "f".into(),
            mime_type: Some(mime.into()),
            size_bytes: Some(1000),
            width: Some(1920),
            height: Some(1080),
            duration_ms: Some(95_400),
            taken_at: "2026-01-02T03:04:05Z".into(),
            taken_on: "Jan 2, 2026".into(),
            expires_at: None,
            games: vec![game.into()],
            title: None,
            description: None,
        }
    }

    const SHELL: &str =
        "<head><meta name=\"theme-color\" content=\"#0b0d14\" /></head><body></body>";

    #[test]
    fn videos_embed_a_compatible_player() {
        let html = page(
            SHELL,
            &shared("video", "video/quicktime", "Halo"),
            "https://h/s/t",
            Source::Copy,
        );
        for expected in [
            "<title>Halo clip</title>",
            r#"<meta property="og:video" content="https://h/s/t/video.mp4" />"#,
            r#"<meta property="og:video:secure_url" content="https://h/s/t/video.mp4" />"#,
            r#"<meta property="og:video:type" content="video/mp4" />"#,
            r#"<meta property="og:video:width" content="1920" />"#,
            r#"<meta property="og:image" content="https://h/s/t/image.jpg" />"#,
            r#"<meta property="og:description" content="1:35 · Jan 2, 2026" />"#,
        ] {
            assert!(html.contains(expected), "{expected}\n{html}");
        }
        assert!(!html.contains("#0b0d14"));
    }

    #[test]
    fn screenshots_embed_the_original_when_it_can_be_shown() {
        let html = page(
            SHELL,
            &shared("image", "image/png", "Halo"),
            "http://h/s/t",
            Source::Copy,
        );
        assert!(
            html.contains(r#"content="http://h/s/t/original""#),
            "{html}"
        );
        assert!(!html.contains("og:video"));
        let heic = page(
            SHELL,
            &shared("image", "image/heic", "Halo"),
            "http://h/s/t",
            Source::Copy,
        );
        assert!(heic.contains(r#"content="http://h/s/t/image.jpg""#));
    }

    #[test]
    fn originals_are_embedded_when_discord_can_play_them() {
        let mut video = shared("video", "video/mp4", "Halo");
        video.size_bytes = Some(300 * MIB);
        let h264 = |copy| Format {
            h264: Some(true),
            copy_bytes: Some(copy),
        };
        assert_eq!(source(&video, h264(MIB), 500), Source::Original);
        let html = page(SHELL, &video, "https://h/s/t", Source::Original);
        assert!(
            html.contains(r#"content="https://h/s/t/original.mp4""#),
            "{html}"
        );
        // Over the configured limit, or switched off.
        assert_eq!(source(&video, h264(MIB), 100), Source::Copy);
        assert_eq!(source(&video, h264(MIB), 0), Source::Copy);
        // Not H.264, or not known.
        for h264 in [Some(false), None] {
            let format = Format {
                h264,
                copy_bytes: None,
            };
            assert_eq!(source(&video, format, 500), Source::Copy);
        }
        // Discord's own limit cannot be raised.
        video.size_bytes = Some(600 * MIB);
        assert_eq!(source(&video, h264(MIB), 10_000), Source::Copy);
        assert_eq!(source(&video, h264(600 * MIB), 500), Source::Poster);
        let html = page(SHELL, &video, "https://h/s/t", Source::Poster);
        assert!(!html.contains("og:video"), "{html}");
        assert!(html.contains(r#"content="https://h/s/t/image.jpg""#));
    }

    #[test]
    fn the_owners_words_are_used() {
        let mut video = shared("video", "video/mp4", "Halo");
        video.title = Some("Ace <3".into());
        video.description = Some("Last round".into());
        let html = page(SHELL, &video, "https://h/s/t", Source::Copy);
        assert!(html.contains("<title>Ace &lt;3</title>"), "{html}");
        assert!(
            html.contains("content=\"Last round\n1:35 · Jan 2, 2026\""),
            "{html}"
        );
        let html = collection_page(SHELL, "Best \"26", &[video], "https://h/s/t");
        assert!(html.contains("content=\"Best &quot;26\""), "{html}");
        assert!(html.contains("1 clip · 0 screenshots"), "{html}");
        assert!(html.contains("content=\"https://h/s/t/image.jpg\""));
    }

    #[test]
    fn names_cannot_break_out_of_the_tags() {
        let html = page(
            SHELL,
            &shared("image", "image/png", r#""><script>alert(1)</script>"#),
            "http://h/s/t",
            Source::Copy,
        );
        assert!(!html.contains("<script>"), "{html}");
    }
}
