use crate::error::{AppError, AppResult};
use crate::models::{ParsedTarget, Platform, TargetKind};
use url::Url;

pub fn parse_target(input: &str, platform_hint: Option<Platform>) -> AppResult<ParsedTarget> {
    let raw = input.trim();
    if raw.is_empty() {
        return Err(AppError::bad_request(
            "Lütfen bir profil URL'si, video bağlantısı veya kullanıcı adı (@handle) girin.",
            Some("Örnek: https://youtube.com/@barisozcan, instagram.com/nasa veya @khaby.lame".to_string()),
        ));
    }

    let looks_like_url = raw.contains("://")
        || raw.contains("youtube.com")
        || raw.contains("youtu.be")
        || raw.contains("instagram.com")
        || raw.contains("tiktok.com");

    if looks_like_url {
        let with_scheme = if raw.contains("://") {
            raw.to_string()
        } else {
            format!("https://{raw}")
        };
        if let Ok(url) = Url::parse(&with_scheme) {
            if let Some(parsed) = parse_url(&url)? {
                return Ok(parsed);
            }
        }
    }

    // Raw handle / ID fallback
    let clean = raw
        .trim_start_matches('@')
        .trim_end_matches('/')
        .split('?')
        .next()
        .unwrap_or("")
        .trim();

    if clean.is_empty() {
        return Err(AppError::bad_request(
            "Geçerli bir kullanıcı adı veya içerik kimliği bulunamadı.",
            None,
        ));
    }

    let platform = platform_hint.unwrap_or_else(|| infer_platform_from_raw(clean));

    match platform {
        Platform::Youtube => {
            if clean.starts_with("UC") && clean.len() >= 20 && !clean.contains(' ') {
                Ok(ParsedTarget {
                    platform,
                    kind: TargetKind::Profile,
                    handle: None,
                    target_id: clean.to_string(),
                    original_url: format!("https://www.youtube.com/channel/{clean}"),
                })
            } else if clean.len() == 11
                && !raw.starts_with('@')
                && clean
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
                && platform_hint == Some(Platform::Youtube)
                && (clean.contains('-') || clean.contains('_'))
            {
                Ok(ParsedTarget {
                    platform,
                    kind: TargetKind::Content,
                    handle: None,
                    target_id: clean.to_string(),
                    original_url: format!("https://www.youtube.com/watch?v={clean}"),
                })
            } else {
                let handle = clean.to_ascii_lowercase();
                Ok(ParsedTarget {
                    platform,
                    kind: TargetKind::Profile,
                    handle: Some(handle.clone()),
                    target_id: handle.clone(),
                    original_url: format!("https://www.youtube.com/@{handle}"),
                })
            }
        }
        Platform::Instagram => {
            let handle = clean.to_ascii_lowercase();
            Ok(ParsedTarget {
                platform,
                kind: TargetKind::Profile,
                handle: Some(handle.clone()),
                target_id: handle.clone(),
                original_url: format!("https://www.instagram.com/{handle}/"),
            })
        }
        Platform::Tiktok => {
            if clean.chars().all(|c| c.is_ascii_digit()) && clean.len() >= 15 {
                Ok(ParsedTarget {
                    platform,
                    kind: TargetKind::Content,
                    handle: None,
                    target_id: clean.to_string(),
                    original_url: format!("https://www.tiktok.com/video/{clean}"),
                })
            } else {
                let handle = clean.to_ascii_lowercase();
                Ok(ParsedTarget {
                    platform,
                    kind: TargetKind::Profile,
                    handle: Some(handle.clone()),
                    target_id: handle.clone(),
                    original_url: format!("https://www.tiktok.com/@{handle}"),
                })
            }
        }
    }
}

fn infer_platform_from_raw(clean: &str) -> Platform {
    if clean.starts_with("UC") && clean.len() >= 20 {
        Platform::Youtube
    } else {
        Platform::Youtube
    }
}

fn parse_url(url: &Url) -> AppResult<Option<ParsedTarget>> {
    let host = url.host_str().unwrap_or("").to_ascii_lowercase();
    let segments: Vec<&str> = url
        .path_segments()
        .map(|s| s.filter(|p| !p.is_empty()).collect())
        .unwrap_or_default();

    if host.contains("youtu.be") {
        if let Some(vid) = segments.first() {
            return Ok(Some(ParsedTarget {
                platform: Platform::Youtube,
                kind: TargetKind::Content,
                handle: None,
                target_id: (*vid).to_string(),
                original_url: url.to_string(),
            }));
        }
    }

    if host.contains("youtube.com") {
        // /watch?v=VIDEO_ID
        if segments.first().copied() == Some("watch") {
            if let Some((_, v)) = url.query_pairs().find(|(k, _)| k == "v") {
                if !v.is_empty() {
                    return Ok(Some(ParsedTarget {
                        platform: Platform::Youtube,
                        kind: TargetKind::Content,
                        handle: None,
                        target_id: v.into_owned(),
                        original_url: url.to_string(),
                    }));
                }
            }
        }
        // /shorts/VIDEO_ID or /live/VIDEO_ID
        if matches!(segments.first().copied(), Some("shorts" | "live" | "embed")) {
            if let Some(vid) = segments.get(1) {
                return Ok(Some(ParsedTarget {
                    platform: Platform::Youtube,
                    kind: TargetKind::Content,
                    handle: None,
                    target_id: (*vid).to_string(),
                    original_url: url.to_string(),
                }));
            }
        }
        // /channel/UC...
        if segments.first().copied() == Some("channel") {
            if let Some(cid) = segments.get(1) {
                return Ok(Some(ParsedTarget {
                    platform: Platform::Youtube,
                    kind: TargetKind::Profile,
                    handle: None,
                    target_id: (*cid).to_string(),
                    original_url: url.to_string(),
                }));
            }
        }
        // /@handle
        if let Some(first) = segments.first() {
            if let Some(h) = first.strip_prefix('@') {
                let handle = h.to_ascii_lowercase();
                return Ok(Some(ParsedTarget {
                    platform: Platform::Youtube,
                    kind: TargetKind::Profile,
                    handle: Some(handle.clone()),
                    target_id: handle,
                    original_url: url.to_string(),
                }));
            }
            if matches!(*first, "c" | "user") {
                if let Some(name) = segments.get(1) {
                    let handle = name.to_ascii_lowercase();
                    return Ok(Some(ParsedTarget {
                        platform: Platform::Youtube,
                        kind: TargetKind::Profile,
                        handle: Some(handle.clone()),
                        target_id: handle,
                        original_url: url.to_string(),
                    }));
                }
            }
            let handle = first.to_ascii_lowercase();
            return Ok(Some(ParsedTarget {
                platform: Platform::Youtube,
                kind: TargetKind::Profile,
                handle: Some(handle.clone()),
                target_id: handle,
                original_url: url.to_string(),
            }));
        }
    }

    if host.contains("instagram.com") {
        if let Some(first) = segments.first().copied() {
            if matches!(first, "reel" | "reels" | "p" | "tv") {
                if let Some(shortcode) = segments.get(1) {
                    return Ok(Some(ParsedTarget {
                        platform: Platform::Instagram,
                        kind: TargetKind::Content,
                        handle: None,
                        target_id: (*shortcode).to_string(),
                        original_url: url.to_string(),
                    }));
                }
            }
            if !matches!(first, "explore" | "accounts" | "stories" | "direct") {
                let handle = first.trim_start_matches('@').to_ascii_lowercase();
                return Ok(Some(ParsedTarget {
                    platform: Platform::Instagram,
                    kind: TargetKind::Profile,
                    handle: Some(handle.clone()),
                    target_id: handle,
                    original_url: url.to_string(),
                }));
            }
        }
    }

    if host.contains("tiktok.com") {
        if let Some(first) = segments.first().copied() {
            if let Some(h) = first.strip_prefix('@') {
                let handle = h.to_ascii_lowercase();
                if segments.get(1).copied() == Some("video") {
                    if let Some(vid) = segments.get(2) {
                        return Ok(Some(ParsedTarget {
                            platform: Platform::Tiktok,
                            kind: TargetKind::Content,
                            handle: Some(handle),
                            target_id: (*vid).to_string(),
                            original_url: url.to_string(),
                        }));
                    }
                }
                return Ok(Some(ParsedTarget {
                    platform: Platform::Tiktok,
                    kind: TargetKind::Profile,
                    handle: Some(handle.clone()),
                    target_id: handle,
                    original_url: url.to_string(),
                }));
            }
            // vm.tiktok.com/<short> or /t/<short>
            if host.starts_with("vm.") || host.starts_with("vt.") || first == "t" {
                let code = segments.last().copied().unwrap_or(first);
                return Ok(Some(ParsedTarget {
                    platform: Platform::Tiktok,
                    kind: TargetKind::Content,
                    handle: None,
                    target_id: code.to_string(),
                    original_url: url.to_string(),
                }));
            }
        }
    }

    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_youtube_urls_and_handles() {
        let t = parse_target("https://www.youtube.com/@BarisOzcan/videos", None).unwrap();
        assert_eq!(t.platform, Platform::Youtube);
        assert_eq!(t.kind, TargetKind::Profile);
        assert_eq!(t.handle.as_deref(), Some("barisozcan"));

        let s = parse_target("https://youtube.com/shorts/dQw4w9WgXcQ?feature=share", None).unwrap();
        assert_eq!(s.platform, Platform::Youtube);
        assert_eq!(s.kind, TargetKind::Content);
        assert_eq!(s.target_id, "dQw4w9WgXcQ");

        let c = parse_target("UCv6jcPwFujuTIwFQ1171K6A", None).unwrap();
        assert_eq!(c.platform, Platform::Youtube);
        assert_eq!(c.kind, TargetKind::Profile);
        assert_eq!(c.target_id, "UCv6jcPwFujuTIwFQ1171K6A");
    }

    #[test]
    fn parses_instagram_and_tiktok() {
        let ig = parse_target("instagram.com/nasa/?hl=tr", None).unwrap();
        assert_eq!(ig.platform, Platform::Instagram);
        assert_eq!(ig.kind, TargetKind::Profile);
        assert_eq!(ig.handle.as_deref(), Some("nasa"));

        let reel = parse_target("https://www.instagram.com/reel/C8xYzAbCdEf/", None).unwrap();
        assert_eq!(reel.platform, Platform::Instagram);
        assert_eq!(reel.kind, TargetKind::Content);
        assert_eq!(reel.target_id, "C8xYzAbCdEf");

        let tt = parse_target("https://www.tiktok.com/@khaby.lame/video/7123456789012345678", None)
            .unwrap();
        assert_eq!(tt.platform, Platform::Tiktok);
        assert_eq!(tt.kind, TargetKind::Content);
        assert_eq!(tt.handle.as_deref(), Some("khaby.lame"));
        assert_eq!(tt.target_id, "7123456789012345678");

        let raw_tt = parse_target("@OrkunIsitmak", Some(Platform::Tiktok)).unwrap();
        assert_eq!(raw_tt.platform, Platform::Tiktok);
        assert_eq!(raw_tt.handle.as_deref(), Some("orkunisitmak"));
    }
}
