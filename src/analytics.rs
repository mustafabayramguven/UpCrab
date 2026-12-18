use crate::models::{
    CommentItem, ContentItem, DayBucket, DerivedAnalytics, ProfileMetrics, SentimentBreakdown, TagStat,
};
use chrono::{DateTime, Datelike, Utc, Weekday};
use std::collections::HashMap;

pub fn parse_iso8601_duration(iso: &str) -> Option<u64> {
    let s = iso.trim();
    if !s.starts_with('P') {
        return None;
    }
    let mut total_secs: u64 = 0;
    let mut in_time = false;
    let mut num_buf = String::new();

    for ch in s[1..].chars() {
        if ch == 'T' {
            in_time = true;
            num_buf.clear();
            continue;
        }
        if ch.is_ascii_digit() {
            num_buf.push(ch);
            continue;
        }
        let val: u64 = num_buf.parse().ok()?;
        num_buf.clear();
        match (in_time, ch) {
            (false, 'D') => total_secs = total_secs.saturating_add(val * 86_400),
            (false, 'W') => total_secs = total_secs.saturating_add(val * 604_800),
            (true, 'H') => total_secs = total_secs.saturating_add(val * 3_600),
            (true, 'M') => total_secs = total_secs.saturating_add(val * 60),
            (true, 'S') => total_secs = total_secs.saturating_add(val),
            _ => {}
        }
    }

    Some(total_secs)
}

pub fn extract_hashtags(text: &str) -> Vec<String> {
    let mut tags = Vec::new();
    let mut chars = text.char_indices().peekable();
    while let Some((_, ch)) = chars.next() {
        if ch == '#' {
            let mut tag = String::new();
            while let Some(&(_, next_ch)) = chars.peek() {
                if next_ch.is_alphanumeric() || next_ch == '_' {
                    tag.push(next_ch);
                    chars.next();
                } else {
                    break;
                }
            }
            if !tag.is_empty() && !tag.chars().all(|c| c.is_ascii_digit()) {
                let lower = format!("#{}", tag.to_lowercase());
                if !tags.contains(&lower) {
                    tags.push(lower);
                }
            }
        }
    }
    tags
}

pub fn score_comment_sentiment(text: &str) -> &'static str {
    let lower = text.to_lowercase();
    const POSITIVE: &[&str] = &[
        "harika", "mükemmel", "süper", "efsane", "güzel", "başarılı", "tebrik", "sevdim",
        "bayıldım", "muhteşem", "teşekkür", "eline sağlık", "kaliteli", "bravo", "amazing",
        "awesome", "great", "love", "best", "nice", "perfect", "helpful", "fire", "🔥", "❤️",
        "👏", "😍",
    ];
    const NEGATIVE: &[&str] = &[
        "kötü", "berbat", "rezalet", "saçma", "beğenmedim", "sıkıcı", "yanlış", "boş",
        "kalitesiz", "reklam", "çöp", "hata", "yalan", "worst", "bad", "boring", "hate",
        "terrible", "fake", "spam", "disappointed", "awful", "👎", "😡",
    ];

    let mut score: i32 = 0;
    for kw in POSITIVE {
        if lower.contains(kw) {
            score += 1;
        }
    }
    for kw in NEGATIVE {
        if lower.contains(kw) {
            score -= 1;
        }
    }

    if score > 0 {
        "positive"
    } else if score < 0 {
        "negative"
    } else {
        "neutral"
    }
}

pub fn compute_content_er(
    views: Option<u64>,
    likes: Option<u64>,
    comments: Option<u64>,
    shares: Option<u64>,
    followers: Option<u64>,
) -> Option<f64> {
    let interactions = likes.unwrap_or(0) + comments.unwrap_or(0) + shares.unwrap_or(0);
    let denom = views
        .filter(|&v| v > 0)
        .or_else(|| followers.filter(|&f| f > 0))?;
    let pct = (interactions as f64 / denom as f64) * 100.0;
    Some((pct * 100.0).round() / 100.0)
}

pub fn compute_analytics(
    profile: &ProfileMetrics,
    contents: &[ContentItem],
    comments: &[CommentItem],
) -> DerivedAnalytics {
    let sampled_posts = contents.len() as u32;
    let mut views_vec: Vec<u64> = contents.iter().filter_map(|c| c.views).collect();
    views_vec.sort_unstable();

    let avg_views = if views_vec.is_empty() {
        0
    } else {
        views_vec.iter().sum::<u64>() / views_vec.len() as u64
    };

    let median_views = if views_vec.is_empty() {
        0
    } else if views_vec.len() % 2 == 1 {
        views_vec[views_vec.len() / 2]
    } else {
        let mid = views_vec.len() / 2;
        (views_vec[mid - 1] + views_vec[mid]) / 2
    };

    let avg_opt = |vals: Vec<u64>| -> u64 {
        if vals.is_empty() {
            0
        } else {
            vals.iter().sum::<u64>() / vals.len() as u64
        }
    };

    let avg_likes = avg_opt(contents.iter().filter_map(|c| c.likes).collect());
    let avg_comments = avg_opt(contents.iter().filter_map(|c| c.comments).collect());
    let avg_shares = avg_opt(contents.iter().filter_map(|c| c.shares).collect());

    let total_sampled_views: u64 = contents.iter().filter_map(|c| c.views).sum();
    let total_sampled_likes: u64 = contents.iter().filter_map(|c| c.likes).sum();
    let total_sampled_comments: u64 = contents.iter().filter_map(|c| c.comments).sum();
    let total_sampled_shares: u64 = contents.iter().filter_map(|c| c.shares).sum();
    let total_interactions = total_sampled_likes + total_sampled_comments + total_sampled_shares;

    let engagement_rate_pct = if total_sampled_views > 0 {
        round2((total_interactions as f64 / total_sampled_views as f64) * 100.0)
    } else if let Some(followers) = profile.followers.filter(|&f| f > 0 && sampled_posts > 0) {
        let avg_interactions = total_interactions as f64 / sampled_posts as f64;
        round2((avg_interactions / followers as f64) * 100.0)
    } else {
        0.0
    };

    let like_to_view_pct = if total_sampled_views > 0 {
        round2((total_sampled_likes as f64 / total_sampled_views as f64) * 100.0)
    } else {
        0.0
    };
    let comment_to_view_pct = if total_sampled_views > 0 {
        round2((total_sampled_comments as f64 / total_sampled_views as f64) * 100.0)
    } else {
        0.0
    };

    // Viral outliers: views >= 2 * median_views (when median > 0)
    let viral_outliers = if median_views > 0 {
        contents
            .iter()
            .filter(|c| c.views.unwrap_or(0) >= median_views.saturating_mul(2))
            .count() as u32
    } else {
        0
    };

    // Posts per week from timestamps
    let mut parsed_dates: Vec<DateTime<Utc>> = contents
        .iter()
        .filter_map(|c| c.published_at.as_deref())
        .filter_map(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|d| d.with_timezone(&Utc))
        .collect();
    parsed_dates.sort_unstable();

    let posts_per_week = if parsed_dates.len() >= 2 {
        let span_secs = parsed_dates
            .last()
            .unwrap()
            .signed_duration_since(*parsed_dates.first().unwrap())
            .num_seconds()
            .max(86_400);
        let weeks = (span_secs as f64) / 604_800.0;
        round2((parsed_dates.len() as f64) / weeks.max(0.14))
    } else if parsed_dates.len() == 1 {
        1.0
    } else {
        0.0
    };

    // Top hashtags
    let mut tag_map: HashMap<String, (u32, u64)> = HashMap::new();
    for item in contents {
        let item_views = item.views.unwrap_or(0);
        for tag in &item.hashtags {
            let entry = tag_map.entry(tag.clone()).or_insert((0, 0));
            entry.0 += 1;
            entry.1 = entry.1.saturating_add(item_views);
        }
    }
    let mut top_hashtags: Vec<TagStat> = tag_map
        .into_iter()
        .map(|(tag, (count, sum_views))| TagStat {
            tag,
            count,
            avg_views: if count > 0 {
                sum_views / count as u64
            } else {
                0
            },
        })
        .collect();
    top_hashtags.sort_by(|a, b| {
        b.count
            .cmp(&a.count)
            .then_with(|| b.avg_views.cmp(&a.avg_views))
    });
    top_hashtags.truncate(10);

    // Day-of-week distribution (Pzt..Paz)
    let mut day_counts = [(0u32, 0u64); 7];
    for item in contents {
        if let Some(dt) = item
            .published_at
            .as_deref()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        {
            let idx = match dt.weekday() {
                Weekday::Mon => 0,
                Weekday::Tue => 1,
                Weekday::Wed => 2,
                Weekday::Thu => 3,
                Weekday::Fri => 4,
                Weekday::Sat => 5,
                Weekday::Sun => 6,
            };
            day_counts[idx].0 += 1;
            day_counts[idx].1 = day_counts[idx].1.saturating_add(item.views.unwrap_or(0));
        }
    }
    let day_labels = ["Pzt", "Sal", "Çar", "Per", "Cum", "Cmt", "Paz"];
    let publish_days = day_labels
        .iter()
        .enumerate()
        .map(|(i, label)| {
            let (posts, sum_views) = day_counts[i];
            DayBucket {
                day: (*label).to_string(),
                posts,
                avg_views: if posts > 0 {
                    sum_views / posts as u64
                } else {
                    0
                },
            }
        })
        .collect();

    // Comment sentiment & keywords
    let mut pos = 0u32;
    let mut neu = 0u32;
    let mut neg = 0u32;
    let mut word_freq: HashMap<String, u32> = HashMap::new();

    for c in comments {
        match c.sentiment.as_str() {
            "positive" => pos += 1,
            "negative" => neg += 1,
            _ => neu += 1,
        }
        for raw_word in c.text.split(|ch: char| !ch.is_alphanumeric()) {
            let w = raw_word.to_lowercase();
            if w.chars().count() < 4 || is_stop_word(&w) || w.chars().all(|ch| ch.is_ascii_digit())
            {
                continue;
            }
            *word_freq.entry(w).or_insert(0) += 1;
        }
    }

    let mut kw_pairs: Vec<(String, u32)> = word_freq.into_iter().collect();
    kw_pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let top_keywords = kw_pairs.into_iter().take(8).map(|(w, _)| w).collect();

    DerivedAnalytics {
        sampled_posts,
        engagement_rate_pct,
        avg_views,
        median_views,
        avg_likes,
        avg_comments,
        avg_shares,
        like_to_view_pct,
        comment_to_view_pct,
        posts_per_week,
        viral_outliers,
        top_hashtags,
        publish_days,
        comment_sentiment: SentimentBreakdown {
            positive: pos,
            neutral: neu,
            negative: neg,
            top_keywords,
        },
    }
}

fn round2(val: f64) -> f64 {
    if !val.is_finite() {
        return 0.0;
    }
    (val * 100.0).round() / 100.0
}

fn is_stop_word(w: &str) -> bool {
    matches!(
        w,
        "için"
            | "gibi"
            | "daha"
            | "kadar"
            | "olan"
            | "olarak"
            | "ama"
            | "fakat"
            | "çünkü"
            | "bile"
            | "çok"
            | "az"
            | "bu"
            | "şu"
            | "bir"
            | "ben"
            | "sen"
            | "biz"
            | "siz"
            | "onlar"
            | "video"
            | "this"
            | "that"
            | "with"
            | "from"
            | "have"
            | "they"
            | "your"
            | "what"
            | "about"
            | "really"
            | "just"
            | "very"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_iso_durations_and_hashtags() {
        assert_eq!(parse_iso8601_duration("PT1H2M3S"), Some(3723));
        assert_eq!(parse_iso8601_duration("PT45S"), Some(45));
        assert_eq!(parse_iso8601_duration("PT12M"), Some(720));

        let tags = extract_hashtags("Yeni bölüm yayında! #YapayZeka #Türkiye #2026 #yapayzeka");
        assert_eq!(tags, vec!["#yapayzeka", "#türkiye"]);
    }

    #[test]
    fn sentiment_and_analytics_compute_accurately() {
        assert_eq!(
            score_comment_sentiment("Gerçekten harika ve çok kaliteli içerik ❤️"),
            "positive"
        );
        assert_eq!(
            score_comment_sentiment("Çok sıkıcı ve berbat bir kurgu olmuş"),
            "negative"
        );

        let profile = ProfileMetrics {
            id: "1".into(),
            handle: "test".into(),
            display_name: "Test".into(),
            bio: "".into(),
            avatar_url: None,
            profile_url: "".into(),
            verified: false,
            followers: Some(10_000),
            following: None,
            total_views: Some(100_000),
            total_posts: Some(3),
            country: None,
            category: None,
        };

        let contents = vec![
            ContentItem {
                id: "1".into(),
                content_type: "video".into(),
                title: "A".into(),
                caption: "#rust".into(),
                url: "".into(),
                thumbnail_url: None,
                published_at: Some("2026-12-01T12:00:00Z".into()),
                duration_sec: Some(120),
                views: Some(1000),
                likes: Some(100),
                comments: Some(10),
                shares: Some(5),
                saves: None,
                hashtags: vec!["#rust".into()],
                engagement_rate_pct: Some(11.5),
            },
            ContentItem {
                id: "2".into(),
                content_type: "short".into(),
                title: "B".into(),
                caption: "#rust #vps".into(),
                url: "".into(),
                thumbnail_url: None,
                published_at: Some("2026-12-08T12:00:00Z".into()),
                duration_sec: Some(35),
                views: Some(5000),
                likes: Some(400),
                comments: Some(40),
                shares: Some(15),
                saves: None,
                hashtags: vec!["#rust".into(), "#vps".into()],
                engagement_rate_pct: Some(9.1),
            },
        ];

        let comments = vec![CommentItem {
            id: "c1".into(),
            author: "ali".into(),
            text: "Harika anlatım olmuş teşekkürler".into(),
            likes: 12,
            published_at: None,
            sentiment: "positive".into(),
        }];

        let a = compute_analytics(&profile, &contents, &comments);
        assert_eq!(a.sampled_posts, 2);
        assert_eq!(a.avg_views, 3000);
        assert_eq!(a.median_views, 3000);
        assert_eq!(a.viral_outliers, 0);
        assert_eq!(a.top_hashtags[0].tag, "#rust");
        assert_eq!(a.comment_sentiment.positive, 1);
    }
}
