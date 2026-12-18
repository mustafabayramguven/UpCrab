# SosyalPulse — 1 GB RAM Oracle VPS İçin Hibrit Sosyal Medya Veri & Analiz Paneli

**SosyalPulse**, YouTube, Instagram ve TikTok platformlarından profil, içerik (video / Shorts / Reels / TikTok), etkileşim oranları ve yorum verilerini çeken; takip listesiyle zaman içi büyüme grafikleri üreten ve sonuçları CSV / JSON olarak dışa aktaran **Rust (Axum + SQLite)** tabanlı hafif bir web uygulamasıdır.

## Öne Çıkan Özellikler

- **Düşük Bellek Tüketimi (~15–35 MB RSS):** `opt-level = "z"`, `rustls-tls` (OpenSSL yok), `TOKIO_WORKER_THREADS=2`, SQLite `cache_size = -4000` & `mmap_size = 0` ve 4 MB yanıt boyutu sınırı ile 1 GB RAM'li Oracle VPS'lerde rahatça çalışır.
- **Hibrit API Mimarisi:**
  - **YouTube:** Resmi YouTube Data API v3 (`forHandle`, `playlistItems` + toplu `videos`, `commentThreads`) + YouTube Analytics OAuth v2 + ScrapeCreators / RapidAPI / Apify / Özel şablon.
  - **Instagram:** Resmi Meta Graph API v21.0 (`business_discovery` + OAuth `insights`) + ScrapeCreators / RapidAPI / Apify / Özel şablon.
  - **TikTok:** Resmi TikTok Display API v2 (PKCE OAuth + kendi videolarınız) + ScrapeCreators / RapidAPI / Apify / Özel şablon.
  - **Anahtarsız Demo Modu:** Hiçbir API anahtarı girilmeden dahi tüm arayüzü, grafikleri ve dışa aktarım akışlarını deterministik demo verilerle anında test edebilirsiniz.
- **Takip Listesi & Zamanlayıcı:** Hesapları 15 dk – 24 saat aralığında sırayla (1 GB RAM korumalı) tarar, SQLite snapshot'larına kaydeder ve takipçi/izlenme farklarını (delta) hesaplar.
- **AES-256-GCM Şifreli Ayarlar & Güvenlik:** Tüm API ve OAuth gizli anahtarları SQLite'a şifreli yazılır; `APP_ADMIN_PASSWORD` / `APP_API_TOKEN` ile panel ve REST API korunur.

## 1 GB RAM Oracle VPS Kurulumu (Docker Compose)

> **Tavsiye:** 1 GB RAM'li bir Oracle VPS üzerinde doğrudan `cargo build` çalıştırmak yerine GitHub Actions ile üretilen hazır imajı çekmek veya yerel makinenizde `docker build` yapıp imajı aktarmak çok daha hızlıdır. Yine de sunucuda derlemek isterseniz önce 2 GB swap açın.

```bash
chmod +x scripts/oracle-vps-setup.sh
./scripts/oracle-vps-setup.sh

cp .env.example .env
# .env dosyasında en azından APP_ADMIN_PASSWORD ve APP_SECRET_KEY değerlerini belirleyin
docker compose up -d
```

### Opsiyonel Caddy ile Otomatik HTTPS

```bash
# .env içinde DOMAIN_NAME=analiz.alanadiniz.com ve PUBLIC_BASE_URL=https://analiz.alanadiniz.com ayarlayın
docker compose --profile tls up -d
```

## Önemli API Uç Noktaları

- `GET /api/v1/health` — Sunucu durumu
- `POST /api/v1/inspect` — Profil veya içerik analizi (`{"query":"https://youtube.com/@barisozcan"}`)
- `GET /api/v1/watchlist` / `POST /api/v1/watchlist` — Takip listesi ve delta hesapları
- `GET /api/v1/watchlist/{id}/snapshots` — Zaman içi snapshot serisi
- `GET /api/v1/oauth/{platform}/start` — OAuth PKCE yetkilendirme URL'si
- `GET /api/v1/export/report/{csv|json}` & `GET /api/v1/export/watchlist/{csv|json}` — CSV / JSON indirme
- `GET /api/v1/system` — Canlı VPS RSS bellek ve SQLite boyut telemetrisi
