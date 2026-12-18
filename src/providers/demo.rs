use crate::analytics::{compute_content_er, extract_hashtags, score_comment_sentiment};
use crate::models::{
    CommentItem, ContentItem, DailyInsightPoint, OAuthAccountView, ParsedTarget, Platform,
    PrivateInsightsReport, PrivateSummary, ProfileMetrics, ProfileReport, RegionMetric, TargetKind,
};
use crate::providers::make_cache_key;
use chrono::{Duration, Utc};

fn fnv1a_hash(input: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in input.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

pub fn generate_report(target: &ParsedTarget, include_comments: bool) -> ProfileReport {
    let handle = target
        .handle
        .clone()
        .unwrap_or_else(|| target.target_id.clone());
    let seed_key = format!("{}:{}", target.platform.as_str(), handle.to_lowercase());
    let seed = fnv1a_hash(&seed_key);

    // Add tiny time-bucket jitter (every 5 min) so repeated Watchlist refreshes show organic growth
    let minute_bucket = (Utc::now().timestamp() / 300) as u64;
    let growth_step = (minute_bucket % 500) * (12 + (seed % 25));

    let base_followers = match target.platform {
        Platform::Youtube => 180_000 + (seed % 4_800_000),
        Platform::Instagram => 120_000 + (seed % 3_500_000),
        Platform::Tiktok => 250_000 + (seed % 7_200_000),
    } + growth_step;

    let following = match target.platform {
        Platform::Youtube => None,
        Platform::Instagram => Some(120 + (seed % 850)),
        Platform::Tiktok => Some(85 + (seed % 640)),
    };

    let total_posts = match target.platform {
        Platform::Youtube => 140 + (seed % 720),
        Platform::Instagram => 210 + (seed % 1400),
        Platform::Tiktok => 190 + (seed % 1100),
    };

    let avg_multiplier = 0.25 + ((seed % 45) as f64 / 100.0);
    let total_views = ((base_followers as f64) * (total_posts as f64) * avg_multiplier * 0.4) as u64;

    let display_name = prettify_handle(&handle, target.platform);
    let (bio, country, category) = match target.platform {
        Platform::Youtube => (
            format!(
                "{display_name} — Teknoloji, bilim, tasarım ve üretkenlik üzerine derinlemesine video analizleri. #teknoloji #yapayzeka"
            ),
            Some("TR".to_string()),
            Some("Bilim & Teknoloji".to_string()),
        ),
        Platform::Instagram => (
            format!(
                "{display_name} | Günlük Reels, sahne arkası ve kısa görsel hikayeler. İş birlikleri: iletisim@{handle}.com"
            ),
            Some("TR".to_string()),
            Some("Dijital İçerik Üreticisi".to_string()),
        ),
        Platform::Tiktok => (
            format!(
                "{display_name} • Kısa format ipuçları, hızlı kurgu ve günlük trendler #kesfet #turkiye"
            ),
            Some("TR".to_string()),
            Some("Eğlence & Eğitim".to_string()),
        ),
    };

    let profile = ProfileMetrics {
        id: format!("demo_{}_{:08x}", target.platform.as_str(), seed & 0xffff_ffff),
        handle: handle.clone(),
        display_name: display_name.clone(),
        bio,
        avatar_url: None,
        profile_url: target.original_url.clone(),
        verified: (seed % 3) != 0,
        followers: Some(base_followers),
        following,
        total_views: Some(total_views),
        total_posts: Some(total_posts),
        country,
        category,
    };

    let topic_bank = [
        ("1 GB RAM VPS Üzerinde Rust Mimarisi", "#rust #vps #performans"),
        ("Yapay Zeka Araçlarıyla İçerik Üretimi", "#yapayzeka #verimlilik #teknoloji"),
        ("2026 Algoritma Değişiklikleri Analizi", "#algoritma #büyüme #sosyalmedya"),
        ("Kamera Arkası ve Ekipman Kurulumu", "#ekipman #stüdyo #kurgu"),
        ("En Çok İzlenen İçeriğin Anatomisi", "#analiz #trend #kesfet"),
        ("Hızlı Kurgu & Ses Tasarımı İpuçları", "#kurgu #ses #prodüksiyon"),
        ("Soru-Cevap: İzleyici Yorumlarını İnceliyoruz", "#topluluk #sorucevap"),
        ("Haftalık Özet ve Önemli Gelişmeler", "#gündem #özet #haber"),
        ("Veri Odaklı İçerik Stratejisi Rehberi", "#veri #strateji #pazarlama"),
        ("Minimalist Çalışma Masası Turu", "#minimalizm #tasarım #kurulum"),
        ("Canlı Yayın Kesiti: Viral Anlar", "#canlı #kesit #trend"),
        ("Gelecek 6 Ay İçin Yol Haritası", "#planlama #hedef #girişim"),
    ];

    let now = Utc::now();
    let count = if target.kind == TargetKind::Content {
        6
    } else {
        12
    };

    let mut contents = Vec::with_capacity(count);
    for i in 0..count {
        let idx = ((seed as usize) + i) % topic_bank.len();
        let (title_base, tags_str) = topic_bank[idx];
        let is_viral = i == 2 || (i == 7 && seed % 2 == 0);
        let base_view_factor = 0.14 + (((seed >> (i % 16)) % 30) as f64 / 100.0);
        let viral_boost = if is_viral { 3.4 } else { 1.0 };
        let views = ((base_followers as f64) * base_view_factor * viral_boost).max(1_200.0) as u64;
        let likes = ((views as f64) * (0.042 + ((seed + i as u64) % 30) as f64 / 1000.0)) as u64;
        let comments_cnt = ((likes as f64) * 0.065).max(8.0) as u64;
        let shares = if target.platform == Platform::Youtube {
            Some(((likes as f64) * 0.03) as u64)
        } else {
            Some(((likes as f64) * 0.14) as u64)
        };
        let saves = if target.platform == Platform::Instagram {
            Some(((likes as f64) * 0.28) as u64)
        } else {
            None
        };

        let content_type = match target.platform {
            Platform::Youtube => {
                if i % 3 == 1 {
                    "short".to_string()
                } else {
                    "video".to_string()
                }
            }
            Platform::Instagram => {
                if i % 4 == 3 {
                    "carousel".to_string()
                } else {
                    "reel".to_string()
                }
            }
            Platform::Tiktok => "tiktok".to_string(),
        };

        let duration_sec = match content_type.as_str() {
            "short" | "reel" | "tiktok" => Some(28 + ((seed + i as u64 * 7) % 32)),
            "carousel" => None,
            _ => Some(420 + ((seed + i as u64 * 43) % 720)),
        };

        let title = if i == 0 && target.kind == TargetKind::Content {
            format!("Seçili İçerik ({}) — {title_base}", target.target_id)
        } else {
            title_base.to_string()
        };
        let caption = format!("{title} • Detaylı inceleme ve öne çıkan notlar. {tags_str}");
        let hashtags = extract_hashtags(&caption);
        let er = compute_content_er(
            Some(views),
            Some(likes),
            Some(comments_cnt),
            shares,
            Some(base_followers),
        );

        let content_id = if i == 0 && target.kind == TargetKind::Content {
            target.target_id.clone()
        } else {
            format!("demo_{}_{}", i + 1, (seed + i as u64) % 9999)
        };

        let url = match target.platform {
            Platform::Youtube => format!("https://www.youtube.com/watch?v={content_id}"),
            Platform::Instagram => format!("https://www.instagram.com/reel/{content_id}/"),
            Platform::Tiktok => format!("https://www.tiktok.com/@{handle}/video/{content_id}"),
        };

        let published_at = (now - Duration::days((i as i64) * 3 + 1) - Duration::hours((seed % 12) as i64))
            .to_rfc3339();

        contents.push(ContentItem {
            id: content_id,
            content_type,
            title,
            caption,
            url,
            thumbnail_url: None,
            published_at: Some(published_at),
            duration_sec,
            views: Some(views),
            likes: Some(likes),
            comments: Some(comments_cnt),
            shares,
            saves,
            hashtags,
            engagement_rate_pct: er,
        });
    }

    let comments = if include_comments {
        let sample_comments = [
            ("merve_kaya", "Anlatım temposu ve görseller gerçekten harika, eline sağlık!"),
            ("kaan_dev", "Bu kadar net veri analizi görmek çok başarılı olmuş, devamını bekliyoruz."),
            ("tech_yorum", "Ses kalitesi önceki bölüme göre süper iyileşmiş, tebrikler."),
            ("selin_oz", "Kısa format yerine biraz daha uzun teknik detay da ekleyebilir misin?"),
            ("burak_tr", "Başlangıçtaki grafik kısmı çok açıklayıcıydı, teşekkürler."),
            ("ayse_design", "Renk paleti ve tipografi çok temiz görünüyor, bayıldım."),
            ("mertcan88", "Keşke kaynak kodları ve benchmark değerlerini de paylaşsanız."),
            ("emir_y", "Bazı kısımlar biraz hızlı geçmiş, tekrar izlemek gerekti."),
            ("deniz_ak", "Mükemmel tespitler! Özellikle algoritma yorumuna katılıyorum."),
            ("tuna_k", "Çok sıkıcı değil ama giriş bölümü gereksiz uzun kalmış bence."),
            ("zeynep_m", "Oracle ücretsiz katmanında denedim, gerçekten sorunsuz ve kaliteli."),
            ("hakan_b", "Efsane içerik 🔥 Kaydettim, hafta sonu tekrar inceleyeceğim."),
        ];
        sample_comments
            .iter()
            .enumerate()
            .map(|(idx, (author, text))| CommentItem {
                id: format!("demo_c_{idx}"),
                author: (*author).to_string(),
                text: (*text).to_string(),
                likes: 12 + ((seed + idx as u64 * 19) % 420),
                published_at: Some((now - Duration::hours((idx as i64 + 1) * 5)).to_rfc3339()),
                sentiment: score_comment_sentiment(text).to_string(),
            })
            .collect()
    } else {
        vec![]
    };

    ProfileReport {
        cache_key: make_cache_key(target),
        platform: target.platform,
        provider_used: "demo_simulator".to_string(),
        is_demo: true,
        cached: false,
        fetched_at: now.to_rfc3339(),
        target: target.clone(),
        profile,
        analytics: Default::default(),
        contents,
        comments,
    }
}

pub fn generate_private_insights(account: &OAuthAccountView, days: u32) -> PrivateInsightsReport {
    let seed = fnv1a_hash(&account.external_account_id);
    let period = days.clamp(7, 90);
    let today = Utc::now().date_naive();

    let mut daily = Vec::with_capacity(period as usize);
    let mut sum_reach = 0u64;
    let mut sum_views = 0u64;
    let mut sum_engagements = 0u64;
    let mut sum_followers = 0i64;

    for offset in (0..period).rev() {
        let day_date = today - Duration::days(offset as i64);
        let wave = ((offset as u64 * 37 + seed) % 60) as f64 / 100.0;
        let views = (4_500.0 * (0.7 + wave)) as u64;
        let reach = (views as f64 * 0.78) as u64;
        let engagements = (views as f64 * 0.064) as u64;
        let net_followers = ((views / 220) as i64) - ((seed % 7) as i64);

        sum_views += views;
        sum_reach += reach;
        sum_engagements += engagements;
        sum_followers += net_followers;

        daily.push(DailyInsightPoint {
            date: day_date.format("%Y-%m-%d").to_string(),
            views,
            reach,
            engagements,
            net_followers,
        });
    }

    PrivateInsightsReport {
        account: account.clone(),
        period_days: period,
        provider_used: "demo_oauth_simulator".to_string(),
        is_demo: true,
        summary: PrivateSummary {
            reach: sum_reach,
            impressions: (sum_views as f64 * 1.32) as u64,
            watch_time_minutes: (sum_views as f64 * 2.4) as u64,
            profile_views: sum_reach / 9,
            saves: sum_engagements / 4,
            net_followers: sum_followers,
        },
        daily,
        top_regions: vec![
            RegionMetric {
                region: "Türkiye (TR)".into(),
                views: (sum_views as f64 * 0.62) as u64,
                share_pct: 62.0,
            },
            RegionMetric {
                region: "Almanya (DE)".into(),
                views: (sum_views as f64 * 0.14) as u64,
                share_pct: 14.0,
            },
            RegionMetric {
                region: "Birleşik Krallık (GB)".into(),
                views: (sum_views as f64 * 0.09) as u64,
                share_pct: 9.0,
            },
            RegionMetric {
                region: "ABD (US)".into(),
                views: (sum_views as f64 * 0.08) as u64,
                share_pct: 8.0,
            },
            RegionMetric {
                region: "Diğer".into(),
                views: (sum_views as f64 * 0.07) as u64,
                share_pct: 7.0,
            },
        ],
    }
}

fn prettify_handle(handle: &str, platform: Platform) -> String {
    let clean = handle.trim_start_matches('@').replace(['.', '_', '-'], " ");
    let titled: String = clean
        .split_whitespace()
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                None => String::new(),
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    if titled.is_empty() {
        format!("{} Kanalı", platform.display_name())
    } else {
        titled
    }
}
