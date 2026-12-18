(() => {
  "use strict";

  const state = {
    currentView: "inspect",
    currentReport: null,
    watchlist: [],
    selectedWatchlistId: null,
    selectedSnapshots: [],
    oauthAccounts: [],
    oauthRedirects: {},
    selectedOauthId: null,
    settings: null,
    authEnabled: false,
  };

  // Safe DOM builder — never writes API strings into innerHTML
  function el(tag, attrs = {}, ...children) {
    const node = document.createElement(tag);
    for (const [key, val] of Object.entries(attrs)) {
      if (val === undefined || val === null) continue;
      if (key === "class") {
        node.className = val;
      } else if (key === "dataset") {
        for (const [dk, dv] of Object.entries(val)) {
          node.dataset[dk] = String(dv);
        }
      } else if (key.startsWith("on") && typeof val === "function") {
        node.addEventListener(key.slice(2).toLowerCase(), val);
      } else if (typeof val === "boolean") {
        if (val) node.setAttribute(key, "");
      } else {
        node.setAttribute(key, String(val));
      }
    }
    for (const child of children.flat()) {
      if (child === undefined || child === null || child === false) continue;
      if (typeof child === "string" || typeof child === "number") {
        node.appendChild(document.createTextNode(String(child)));
      } else {
        node.appendChild(child);
      }
    }
    return node;
  }

  function svgEl(tag, attrs = {}, ...children) {
    const node = document.createElementNS("http://www.w3.org/2000/svg", tag);
    for (const [k, v] of Object.entries(attrs)) {
      if (v !== undefined && v !== null) node.setAttribute(k, String(v));
    }
    for (const c of children.flat()) {
      if (c) node.appendChild(c);
    }
    return node;
  }

  const fmtNum = (n) => {
    if (n === null || n === undefined) return "—";
    return new Intl.NumberFormat("tr-TR").format(n);
  };

  const fmtCompact = (n) => {
    if (n === null || n === undefined) return "—";
    if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(2)}M`;
    if (n >= 1_000) return `${(n / 1_000).toFixed(1)}B`;
    return fmtNum(n);
  };

  const fmtDate = (iso) => {
    if (!iso) return "—";
    const d = new Date(iso);
    if (Number.isNaN(d.getTime())) return iso;
    return d.toLocaleString("tr-TR", {
      day: "2-digit",
      month: "short",
      hour: "2-digit",
      minute: "2-digit",
    });
  };

  const platformLabel = (p) =>
    p === "youtube" ? "YouTube" : p === "instagram" ? "Instagram" : "TikTok";

  function showBanner(msg, type = "info") {
    const banner = document.getElementById("alertBanner");
    banner.textContent = msg;
    banner.className = `alert-banner ${type}`;
    banner.hidden = false;
  }

  function clearBanner() {
    const banner = document.getElementById("alertBanner");
    banner.hidden = true;
    banner.textContent = "";
  }

  async function apiFetch(path, opts = {}) {
    const resp = await fetch(path, {
      credentials: "same-origin",
      headers: {
        ...(opts.body ? { "Content-Type": "application/json" } : {}),
        ...(opts.headers || {}),
      },
      ...opts,
    });
    if (resp.status === 401) {
      openLoginModal();
      throw new Error("Oturum açmanız gerekiyor.");
    }
    const text = await resp.text();
    let json = null;
    try {
      json = text ? JSON.parse(text) : null;
    } catch (_) {
      json = null;
    }
    if (!resp.ok) {
      const errMsg = json?.error?.message || `HTTP ${resp.status} hatası`;
      const hint = json?.error?.hint ? ` — ${json.error.hint}` : "";
      throw new Error(`${errMsg}${hint}`);
    }
    return json;
  }

  // ---------------- Dialog Helpers (Modern Web Guidance) ----------------
  function setupDialogFallbacks() {
    if (!("closedBy" in HTMLDialogElement.prototype)) {
      const outside = (e, dialog) => {
        const r = dialog.getBoundingClientRect();
        return e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom;
      };
      for (const dialog of document.querySelectorAll('dialog[closedby="any"]')) {
        let pressedOutside = false;
        dialog.addEventListener("pointerdown", (e) => {
          pressedOutside = outside(e, dialog);
        });
        dialog.addEventListener("pointerup", (e) => {
          if (pressedOutside && outside(e, dialog)) dialog.close();
        });
      }
    }
    for (const dialog of document.querySelectorAll("dialog")) {
      dialog.addEventListener("close", () => {
        dialog.returnValue = "";
      });
    }
    const loginDialog = document.getElementById("loginDialog");
    loginDialog.addEventListener("cancel", (e) => {
      if (state.authEnabled) e.preventDefault();
    });
  }

  function confirmAction(message) {
    return new Promise((resolve) => {
      const dialog = document.getElementById("confirmDialog");
      document.getElementById("confirmDialogMessage").textContent = message;
      const onClose = () => {
        const ok = dialog.returnValue === "confirm";
        dialog.removeEventListener("close", onClose);
        resolve(ok);
      };
      dialog.addEventListener("close", onClose);
      dialog.showModal();
    });
  }

  function openLoginModal() {
    const dialog = document.getElementById("loginDialog");
    if (!dialog.open) {
      document.getElementById("loginErrorMsg").hidden = true;
      dialog.showModal();
    }
  }

  // ---------------- Theme Management (3-state: system, light, dark) ----------------
  function applyThemeChoice(choice) {
    const meta = document.querySelector('meta[name="color-scheme"]');
    if (choice === "light" || choice === "dark") {
      try {
        localStorage.setItem("color-scheme", choice);
      } catch (_) {}
      meta.content = choice;
    } else {
      try {
        localStorage.removeItem("color-scheme");
      } catch (_) {}
      meta.content = "light dark";
    }
    syncThemeButtons();
  }

  function getStoredThemeChoice() {
    try {
      const v = localStorage.getItem("color-scheme");
      if (v === "light" || v === "dark") return v;
    } catch (_) {}
    return "system";
  }

  function syncThemeButtons() {
    const active = getStoredThemeChoice();
    for (const btn of document.querySelectorAll("[data-theme-choice]")) {
      btn.setAttribute("aria-pressed", btn.dataset.themeChoice === active ? "true" : "false");
    }
  }

  // ---------------- Top Navigation ----------------
  function switchView(viewName) {
    state.currentView = viewName;
    for (const btn of document.querySelectorAll(".nav-btn")) {
      if (btn.dataset.view === viewName) {
        btn.setAttribute("aria-current", "page");
      } else {
        btn.removeAttribute("aria-current");
      }
    }
    for (const sec of document.querySelectorAll(".view-section")) {
      sec.hidden = sec.id !== `view-${viewName}`;
    }
    if (viewName === "watchlist") loadWatchlist();
    if (viewName === "oauth") loadOAuthAccounts();
    if (viewName === "api") renderApiReference();
    if (viewName === "settings") {
      loadSettings();
      loadTelemetry();
    }
  }

  // ---------------- Inner Result Tabs (ARIA + hidden="until-found") ----------------
  function setupResultTabs() {
    const tablist = document.getElementById("resultTablist");
    const tabs = Array.from(tablist.querySelectorAll('[role="tab"]'));
    const panels = tabs.map((t) => document.getElementById(t.dataset.panel));

    function selectTab(targetTab, shouldFocus = false) {
      for (let i = 0; i < tabs.length; i++) {
        const isSel = tabs[i] === targetTab;
        tabs[i].setAttribute("aria-selected", isSel ? "true" : "false");
        tabs[i].tabIndex = isSel ? 0 : -1;
        if (isSel) {
          panels[i].removeAttribute("hidden");
          panels[i].tabIndex = 0;
        } else {
          panels[i].setAttribute("hidden", "until-found");
          panels[i].removeAttribute("tabindex");
        }
      }
      if (shouldFocus) targetTab.focus();
    }

    tablist.addEventListener("click", (e) => {
      const btn = e.target.closest('[role="tab"]');
      if (btn) selectTab(btn);
    });

    tablist.addEventListener("keydown", (e) => {
      const idx = tabs.indexOf(document.activeElement);
      if (idx === -1) return;
      let nextIdx = null;
      if (e.key === "ArrowRight") nextIdx = (idx + 1) % tabs.length;
      else if (e.key === "ArrowLeft") nextIdx = (idx - 1 + tabs.length) % tabs.length;
      else if (e.key === "Home") nextIdx = 0;
      else if (e.key === "End") nextIdx = tabs.length - 1;
      if (nextIdx !== null) {
        e.preventDefault();
        selectTab(tabs[nextIdx], true);
      }
    });

    for (let i = 0; i < panels.length; i++) {
      panels[i].addEventListener("beforematch", () => {
        selectTab(tabs[i]);
      });
    }
  }

  // ---------------- View 1: Inspect ----------------
  async function runInspect(query, platform = "", forceRefresh = false) {
    clearBanner();
    const submitBtn = document.getElementById("inspectSubmit");
    submitBtn.disabled = true;
    submitBtn.textContent = "Çekiliyor...";
    try {
      const report = await apiFetch("/api/v1/inspect", {
        method: "POST",
        body: JSON.stringify({
          query,
          platform: platform || null,
          force_refresh: forceRefresh,
          include_comments: true,
        }),
      });
      state.currentReport = report;
      renderInspectReport(report);
      loadHistory();
    } catch (err) {
      showBanner(err.message, "error");
    } finally {
      submitBtn.disabled = false;
      submitBtn.textContent = "Analiz Et";
    }
  }

  function renderInspectReport(rep) {
    document.getElementById("inspectEmpty").hidden = true;
    document.getElementById("inspectResults").hidden = false;

    const p = rep.profile;
    const avatarBox = document.getElementById("profileAvatar");
    avatarBox.replaceChildren();
    if (p.avatar_url) {
      avatarBox.appendChild(el("img", { src: p.avatar_url, alt: p.display_name }));
    } else {
      avatarBox.textContent = (p.display_name || p.handle || "S").slice(0, 2).toUpperCase();
    }

    document.getElementById("profileDisplayName").textContent = p.display_name || p.handle;
    document.getElementById("profileVerified").hidden = !p.verified;

    const platPill = document.getElementById("profilePlatformTag");
    platPill.textContent = platformLabel(rep.platform);
    platPill.dataset.platform = rep.platform;

    const provPill = document.getElementById("profileProviderTag");
    provPill.textContent = rep.is_demo ? "Demo Simülatör" : rep.provider_used;
    provPill.className = `tag-pill ${rep.is_demo ? "demo" : "live"}`;

    document.getElementById("profileCacheTag").hidden = !rep.cached;
    document.getElementById("profileHandle").textContent = `@${p.handle}`;
    document.getElementById("profileMetaCountry").textContent =
      [p.country, p.category].filter(Boolean).join(" • ");
    document.getElementById("profileExternalLink").href = p.profile_url || "#";
    document.getElementById("profileBio").textContent = p.bio || "Biyografi bilgisi bulunamadı.";

    // KPI Cards
    const a = rep.analytics;
    const kpiData = [
      {
        label: rep.platform === "youtube" ? "Abone Sayısı" : "Takipçi Sayısı",
        value: fmtCompact(p.followers),
        sub: p.total_posts !== null && p.total_posts !== undefined ? `${fmtNum(p.total_posts)} toplam içerik` : "Profil özeti",
      },
      {
        label: "Ortalama İzlenme",
        value: fmtCompact(a.avg_views),
        sub: `Medyan: ${fmtCompact(a.median_views)}`,
      },
      {
        label: "Etkileşim Oranı",
        value: `%${a.engagement_rate_pct.toFixed(2)}`,
        sub: `${a.sampled_posts} içerik örneklemi`,
      },
      {
        label: "Yayın Sıklığı",
        value: `${a.posts_per_week.toFixed(1)} / hf`,
        sub: `${a.viral_outliers} viral sıçrama (≥2x medyan)`,
      },
      {
        label: "Beğeni / İzlenme",
        value: `%${a.like_to_view_pct.toFixed(2)}`,
        sub: `Ort. ${fmtCompact(a.avg_likes)} beğeni`,
      },
      {
        label: "Yorum / İzlenme",
        value: `%${a.comment_to_view_pct.toFixed(2)}`,
        sub: `Ort. ${fmtCompact(a.avg_comments)} yorum`,
      },
    ];

    const kpiGrid = document.getElementById("kpiGrid");
    kpiGrid.replaceChildren(
      ...kpiData.map((k) =>
        el(
          "div",
          { class: "kpi-card" },
          el("div", { class: "kpi-label" }, k.label),
          el("div", { class: "kpi-value" }, k.value),
          el("div", { class: "kpi-sub" }, k.sub)
        )
      )
    );

    renderContentsTable(rep.contents || []);
    renderCommentsPanel(rep.comments || [], a.comment_sentiment);
    renderPatternsPanel(a);
    document.getElementById("rawJsonPre").textContent = JSON.stringify(rep, null, 2);
  }

  function renderContentsTable(contents) {
    const sortBy = document.getElementById("contentSortSelect").value;
    const sorted = [...contents].sort((a, b) => {
      if (sortBy === "views") return (b.views || 0) - (a.views || 0);
      if (sortBy === "likes") return (b.likes || 0) - (a.likes || 0);
      if (sortBy === "er") return (b.engagement_rate_pct || 0) - (a.engagement_rate_pct || 0);
      return String(b.published_at || "").localeCompare(String(a.published_at || ""));
    });

    document.getElementById("contentsCountLabel").textContent = `${sorted.length} içerik analiz edildi`;
    const tbody = document.getElementById("contentsTableBody");
    if (sorted.length === 0) {
      tbody.replaceChildren(
        el("tr", {}, el("td", { colspan: 8, class: "muted" }, "Bu sorgu için içerik listesi döndürülmedi."))
      );
      return;
    }

    tbody.replaceChildren(
      ...sorted.map((item) =>
        el(
          "tr",
          {},
          el(
            "td",
            { class: "content-title-cell" },
            el("span", { class: "content-title-link", title: item.title }, item.title)
          ),
          el("td", {}, el("span", { class: "tag-pill" }, item.content_type)),
          el("td", { class: "muted small" }, fmtDate(item.published_at)),
          el("td", { class: "num" }, fmtCompact(item.views)),
          el("td", { class: "num" }, fmtCompact(item.likes)),
          el("td", { class: "num" }, fmtCompact(item.comments)),
          el(
            "td",
            { class: "num" },
            item.engagement_rate_pct !== null && item.engagement_rate_pct !== undefined
              ? `%${item.engagement_rate_pct.toFixed(2)}`
              : "—"
          ),
          el(
            "td",
            {},
            el(
              "button",
              {
                type: "button",
                class: "ghost-btn small-btn",
                onClick: () => openContentDetailModal(item),
              },
              "Detay"
            )
          )
        )
      )
    );
  }

  function openContentDetailModal(item) {
    const dialog = document.getElementById("detailDialog");
    document.getElementById("detailDialogTitle").textContent = item.title;
    const container = document.getElementById("detailDialogContent");
    container.replaceChildren(
      el("p", { class: "muted small" }, `${item.content_type.toUpperCase()} • ${fmtDate(item.published_at)}`),
      el("p", { class: "mt-sm" }, item.caption || "Açıklama yok."),
      el(
        "div",
        { class: "keyword-row mt-sm" },
        ...(item.hashtags || []).map((t) => el("span", { class: "tag-pill" }, t))
      ),
      el(
        "div",
        { class: "telemetry-grid mt-sm" },
        el("div", { class: "telemetry-stat" }, el("div", { class: "kpi-label" }, "İzlenme"), el("strong", {}, fmtNum(item.views))),
        el("div", { class: "telemetry-stat" }, el("div", { class: "kpi-label" }, "Beğeni"), el("strong", {}, fmtNum(item.likes))),
        el("div", { class: "telemetry-stat" }, el("div", { class: "kpi-label" }, "Yorum"), el("strong", {}, fmtNum(item.comments))),
        el("div", { class: "telemetry-stat" }, el("div", { class: "kpi-label" }, "Paylaşım"), el("strong", {}, fmtNum(item.shares)))
      ),
      el(
        "div",
        { class: "dialog-actions" },
        el(
          "a",
          { href: item.url, target: "_blank", rel: "noopener noreferrer", class: "primary-btn" },
          "İçeriğe Git ↗"
        )
      )
    );
    dialog.showModal();
  }

  function renderCommentsPanel(comments, sent) {
    const sumEl = document.getElementById("sentimentSummary");
    const pos = sent?.positive || 0;
    const neu = sent?.neutral || 0;
    const neg = sent?.negative || 0;
    const total = Math.max(pos + neu + neg, 1);

    sumEl.replaceChildren(
      el(
        "div",
        { class: "table-toolbar" },
        el("strong", {}, `Yorum Duygu Dağılımı (${comments.length} yorum)`),
        el(
          "span",
          { class: "muted small" },
          `Olumlu: ${pos}  •  Nötr: ${neu}  •  Olumsuz: ${neg}`
        )
      ),
      el(
        "div",
        { class: "sentiment-bar", role: "img", "aria-label": `Olumlu ${pos}, Nötr ${neu}, Olumsuz ${neg}` },
        el("div", { class: "seg-pos", style: `width:${(pos / total) * 100}%` }),
        el("div", { class: "seg-neu", style: `width:${(neu / total) * 100}%` }),
        el("div", { class: "seg-neg", style: `width:${(neg / total) * 100}%` })
      )
    );

    const kwRow = document.getElementById("keywordsRow");
    const kws = sent?.top_keywords || [];
    kwRow.replaceChildren(
      ...(kws.length
        ? [el("span", { class: "muted small" }, "Sık geçen kelimeler:"), ...kws.map((k) => el("span", { class: "tag-pill" }, k))]
        : [])
    );

    const listEl = document.getElementById("commentsList");
    if (comments.length === 0) {
      listEl.replaceChildren(
        el("p", { class: "muted" }, "Yorum bulunamadı veya bu içerik/sağlayıcı yorum döndürmedi.")
      );
      return;
    }
    listEl.replaceChildren(
      ...comments.map((c) => {
        const sentLabel =
          c.sentiment === "positive" ? "Olumlu" : c.sentiment === "negative" ? "Olumsuz" : "Nötr";
        const sentCls =
          c.sentiment === "positive" ? "live" : c.sentiment === "negative" ? "demo" : "";
        return el(
          "article",
          { class: "comment-card" },
          el(
            "div",
            { class: "comment-head" },
            el("strong", {}, `@${c.author}`),
            el(
              "span",
              { class: "head-actions" },
              el("span", { class: `tag-pill ${sentCls}` }, sentLabel),
              el("span", { class: "muted mono" }, `♥ ${fmtNum(c.likes)}`)
            )
          ),
          el("p", {}, c.text)
        );
      })
    );
  }

  function renderPatternsPanel(analytics) {
    const tagsEl = document.getElementById("hashtagsChart");
    const tags = analytics.top_hashtags || [];
    if (tags.length === 0) {
      tagsEl.replaceChildren(el("p", { class: "muted" }, "İçeriklerde etiket (#hashtag) tespit edilmedi."));
    } else {
      const maxViews = Math.max(...tags.map((t) => t.avg_views || 1), 1);
      tagsEl.replaceChildren(
        ...tags.map((t) =>
          el(
            "div",
            { class: "bar-row" },
            el("span", { class: "mono" }, `${t.tag} (${t.count})`),
            el(
              "div",
              { class: "bar-track" },
              el("div", { class: "bar-fill", style: `width:${Math.max((t.avg_views / maxViews) * 100, 4)}%` })
            ),
            el("span", { class: "mono muted" }, fmtCompact(t.avg_views))
          )
        )
      );
    }

    const daysEl = document.getElementById("daysChart");
    const days = analytics.publish_days || [];
    const maxDayViews = Math.max(...days.map((d) => d.avg_views || 1), 1);
    daysEl.replaceChildren(
      ...days.map((d) =>
        el(
          "div",
          { class: "bar-row" },
          el("span", {}, `${d.day} (${d.posts})`),
          el(
            "div",
            { class: "bar-track" },
            el("div", { class: "bar-fill", style: `width:${d.posts > 0 ? Math.max((d.avg_views / maxDayViews) * 100, 5) : 0}%` })
          ),
          el("span", { class: "mono muted" }, d.posts > 0 ? fmtCompact(d.avg_views) : "—")
        )
      )
    );
  }

  async function loadHistory() {
    try {
      const items = await apiFetch("/api/v1/history");
      const list = document.getElementById("historyList");
      if (!items || items.length === 0) {
        list.replaceChildren(el("span", { class: "muted small" }, "Henüz önbelleğe alınmış sorgu yok."));
        return;
      }
      list.replaceChildren(
        ...items.map((h) =>
          el(
            "button",
            {
              type: "button",
              class: "chip-btn",
              onClick: () => {
                document.getElementById("inspectQuery").value = h.target_display;
                document.getElementById("inspectPlatform").value = h.platform;
                runInspect(h.target_display, h.platform, false);
              },
            },
            `${platformLabel(h.platform)} • @${h.target_display} (${fmtCompact(h.followers)})`
          )
        )
      );
    } catch (_) {}
  }

  // ---------------- View 2: Watchlist & SVG Growth Chart ----------------
  async function loadWatchlist() {
    try {
      const items = await apiFetch("/api/v1/watchlist");
      state.watchlist = items || [];
      renderWatchlistTable();
      if (state.selectedWatchlistId) {
        const stillExists = state.watchlist.some((w) => (w.item || w).id === state.selectedWatchlistId);
        if (stillExists) loadSnapshotsFor(state.selectedWatchlistId);
        else document.getElementById("watchlistChartCard").hidden = true;
      } else if (state.watchlist.length > 0) {
        loadSnapshotsFor((state.watchlist[0].item || state.watchlist[0]).id);
      }
    } catch (err) {
      showBanner(err.message, "error");
    }
  }

  function renderWatchlistTable() {
    const tbody = document.getElementById("watchlistTableBody");
    if (state.watchlist.length === 0) {
      tbody.replaceChildren(
        el(
          "tr",
          {},
          el("td", { colspan: 9, class: "muted" }, "Takip listesi boş. Yukarıdan veya Anlık Sorgu ekranından hesap ekleyin.")
        )
      );
      return;
    }

    tbody.replaceChildren(
      ...state.watchlist.map((entry) => {
        const item = entry.item || entry;
        const { latest, delta_followers, delta_followers_pct, snapshot_count } = entry;
        let deltaNode = el("span", { class: "muted" }, "—");
        if (delta_followers !== null && delta_followers !== undefined) {
          const sign = delta_followers >= 0 ? "+" : "";
          const cls = delta_followers >= 0 ? "up" : "down";
          const pctStr =
            delta_followers_pct !== null && delta_followers_pct !== undefined
              ? ` (${sign}${delta_followers_pct.toFixed(2)}%)`
              : "";
          deltaNode = el("span", { class: `delta-pill ${cls}` }, `${sign}${fmtCompact(delta_followers)}${pctStr}`);
        }

        return el(
          "tr",
          {},
          el(
            "td",
            {},
            el("strong", {}, item.display_name || item.normalized_handle),
            el("div", { class: "muted small mono" }, `@${item.normalized_handle}`)
          ),
          el("td", {}, el("span", { class: "platform-pill", dataset: { platform: item.platform } }, platformLabel(item.platform))),
          el("td", { class: "num" }, fmtCompact(latest?.followers)),
          el("td", { class: "num" }, deltaNode),
          el("td", { class: "num" }, fmtCompact(latest?.avg_views)),
          el(
            "td",
            { class: "num" },
            latest?.engagement_rate_pct !== null && latest?.engagement_rate_pct !== undefined
              ? `%${latest.engagement_rate_pct.toFixed(2)}`
              : "—"
          ),
          el("td", { class: "num" }, String(snapshot_count)),
          el("td", { class: "muted small" }, fmtDate(item.last_checked_at)),
          el(
            "td",
            {},
            el(
              "div",
              { class: "head-actions" },
              el(
                "button",
                { type: "button", class: "secondary-btn small-btn", onClick: () => loadSnapshotsFor(item.id) },
                "Grafik"
              ),
              el(
                "button",
                { type: "button", class: "secondary-btn small-btn", onClick: () => refreshWatchlistItem(item.id) },
                "Güncelle"
              ),
              el(
                "button",
                {
                  type: "button",
                  class: "ghost-btn small-btn",
                  onClick: async () => {
                    const ok = await confirmAction(`@${item.normalized_handle} hesabını ve tüm snapshot geçmişini silmek istediğinizden emin misiniz?`);
                    if (ok) {
                      await apiFetch(`/api/v1/watchlist/${encodeURIComponent(item.id)}`, { method: "DELETE" });
                      showBanner("Takip kaydı silindi.", "success");
                      loadWatchlist();
                    }
                  },
                },
                "Sil"
              )
            )
          )
        );
      })
    );
  }

  async function refreshWatchlistItem(id) {
    try {
      await apiFetch(`/api/v1/watchlist/${encodeURIComponent(id)}/refresh`, { method: "POST" });
      showBanner("Yeni snapshot kaydedildi.", "success");
      await loadWatchlist();
    } catch (err) {
      showBanner(err.message, "error");
    }
  }

  async function loadSnapshotsFor(id) {
    state.selectedWatchlistId = id;
    try {
      const data = await apiFetch(`/api/v1/watchlist/${encodeURIComponent(id)}/snapshots`);
      state.selectedSnapshots = data.snapshots || [];
      document.getElementById("watchlistChartCard").hidden = false;
      document.getElementById("chartAccountTitle").textContent =
        `${data.item.display_name} (@${data.item.normalized_handle})`;
      document.getElementById("chartAccountSubtitle").textContent =
        `${platformLabel(data.item.platform)} • ${state.selectedSnapshots.length} snapshot • Tarama: ${data.item.interval_minutes} dk`;
      renderWatchlistChart();
      renderSnapshotsTable();
    } catch (err) {
      showBanner(err.message, "error");
    }
  }

  function renderWatchlistChart() {
    const svg = document.getElementById("watchlistSvgChart");
    const metric = document.getElementById("chartMetricSelect").value;
    const points = state.selectedSnapshots.map((s) => ({
      label: fmtDate(s.captured_at),
      val: Number(s[metric] ?? 0),
    }));
    drawSvgLineChart(svg, points, document.getElementById("chartTooltip"), (v) =>
      metric === "engagement_rate_pct" ? `%${v.toFixed(2)}` : fmtNum(Math.round(v))
    );
  }

  function drawSvgLineChart(svg, points, tooltipEl, formatValue) {
    svg.replaceChildren();
    const vb = svg.viewBox.baseVal;
    const w = vb.width || 760;
    const h = vb.height || 240;
    const padL = 58;
    const padR = 22;
    const padT = 22;
    const padB = 34;

    if (!points || points.length === 0) {
      svg.appendChild(
        svgEl("text", { x: w / 2, y: h / 2, "text-anchor": "middle", fill: "currentColor", opacity: "0.6" },
          document.createTextNode("Henüz grafik çizilecek veri noktası yok."))
      );
      return;
    }

    const vals = points.map((p) => p.val);
    let minV = Math.min(...vals);
    let maxV = Math.max(...vals);
    if (minV === maxV) {
      minV = Math.max(0, minV - 10);
      maxV = maxV + 10;
    }

    const plotW = w - padL - padR;
    const plotH = h - padT - padB;
    const xFor = (i) => (points.length === 1 ? padL + plotW / 2 : padL + (i / (points.length - 1)) * plotW);
    const yFor = (v) => padT + plotH - ((v - minV) / (maxV - minV)) * plotH;

    // Horizontal grid lines (4 steps)
    for (let g = 0; g <= 3; g++) {
      const ratio = g / 3;
      const y = padT + plotH - ratio * plotH;
      const v = minV + ratio * (maxV - minV);
      svg.appendChild(
        svgEl("line", {
          x1: padL,
          y1: y,
          x2: w - padR,
          y2: y,
          stroke: "var(--border)",
          "stroke-dasharray": "3 3",
        })
      );
      const lbl = svgEl("text", {
        x: padL - 8,
        y: y + 4,
        "text-anchor": "end",
        fill: "var(--muted)",
        "font-size": "11",
      });
      lbl.textContent = v >= 1000 ? fmtCompact(Math.round(v)) : String(Math.round(v * 10) / 10);
      svg.appendChild(lbl);
    }

    const coords = points.map((p, i) => [xFor(i), yFor(p.val)]);
    const pathD = coords.map(([x, y], i) => `${i === 0 ? "M" : "L"}${x.toFixed(1)},${y.toFixed(1)}`).join(" ");

    svg.appendChild(
      svgEl("path", {
        d: pathD,
        fill: "none",
        stroke: "var(--accent)",
        "stroke-width": "2.4",
        "stroke-linecap": "round",
        "stroke-linejoin": "round",
      })
    );

    coords.forEach(([x, y], idx) => {
      const pt = points[idx];
      const dot = svgEl("circle", {
        cx: x,
        cy: y,
        r: points.length > 30 ? "3" : "4.5",
        fill: "var(--surface)",
        stroke: "var(--accent)",
        "stroke-width": "2",
        style: "cursor:pointer",
      });
      if (tooltipEl) {
        dot.addEventListener("mouseenter", () => {
          tooltipEl.textContent = `${pt.label} — ${formatValue(pt.val)}`;
          tooltipEl.hidden = false;
        });
        dot.addEventListener("mouseleave", () => {
          tooltipEl.hidden = true;
        });
      }
      svg.appendChild(dot);

      if (idx === 0 || idx === points.length - 1 || idx === Math.floor(points.length / 2)) {
        const xl = svgEl("text", {
          x,
          y: h - 10,
          "text-anchor": idx === 0 ? "start" : idx === points.length - 1 ? "end" : "middle",
          fill: "var(--muted)",
          "font-size": "10.5",
        });
        xl.textContent = pt.label;
        svg.appendChild(xl);
      }
    });
  }

  function renderSnapshotsTable() {
    const tbody = document.getElementById("snapshotsTableBody");
    const rows = [...state.selectedSnapshots].reverse();
    tbody.replaceChildren(
      ...rows.map((s) =>
        el(
          "tr",
          {},
          el("td", { class: "small" }, fmtDate(s.captured_at)),
          el("td", { class: "small mono" }, s.is_demo ? "demo" : s.provider_used),
          el("td", { class: "num" }, fmtNum(s.followers)),
          el("td", { class: "num" }, fmtCompact(s.total_views)),
          el("td", { class: "num" }, fmtCompact(s.avg_views)),
          el(
            "td",
            { class: "num" },
            s.engagement_rate_pct !== null && s.engagement_rate_pct !== undefined
              ? `%${s.engagement_rate_pct.toFixed(2)}`
              : "—"
          )
        )
      )
    );
  }

  // ---------------- View 3: OAuth Accounts & Private Insights ----------------
  async function loadOAuthAccounts() {
    try {
      const data = await apiFetch("/api/v1/oauth/accounts");
      state.oauthAccounts = data.accounts || [];
      state.oauthRedirects = data.redirect_uris || {};
      renderOAuthPlatformCards();
      renderOAuthAccountsList();
    } catch (err) {
      showBanner(err.message, "error");
    }
  }

  function renderOAuthPlatformCards() {
    const grid = document.getElementById("oauthPlatformCards");
    const specs = [
      {
        platform: "youtube",
        title: "YouTube Analytics OAuth",
        desc: "Kendi kanalınızın izlenme süresi (dk), abone kazanımı/kaybı ve ülke dağılımını çeker.",
      },
      {
        platform: "instagram",
        title: "Instagram Graph OAuth",
        desc: "Meta Business/Creator hesabınızın günlük erişim ve takipçi değişim verilerini çeker.",
      },
      {
        platform: "tiktok",
        title: "TikTok Display API v2",
        desc: "PKCE ile kendi TikTok profiliniz ve son videolarınızın istatistiklerini çeker.",
      },
    ];

    grid.replaceChildren(
      ...specs.map((sp) => {
        const redirect = state.oauthRedirects[sp.platform] || `${location.origin}/oauth/${sp.platform}/callback`;
        return el(
          "article",
          { class: "card stack-form" },
          el(
            "div",
            { class: "card-head-row" },
            el("h3", {}, sp.title),
            el("span", { class: "platform-pill", dataset: { platform: sp.platform } }, platformLabel(sp.platform))
          ),
          el("p", { class: "muted small" }, sp.desc),
          el(
            "div",
            { class: "field" },
            el("span", { class: "field-label" }, "Callback / Redirect URI"),
            el("code", { class: "code-block small" }, redirect)
          ),
          el(
            "div",
            { class: "head-actions" },
            el(
              "button",
              {
                type: "button",
                class: "primary-btn small-btn",
                onClick: async () => {
                  try {
                    const res = await apiFetch(`/api/v1/oauth/${sp.platform}/start`);
                    window.location.href = res.authorize_url;
                  } catch (err) {
                    showBanner(err.message, "error");
                  }
                },
              },
              "OAuth ile Bağla"
            ),
            el(
              "button",
              {
                type: "button",
                class: "secondary-btn small-btn",
                onClick: async () => {
                  try {
                    const acct = await apiFetch(`/api/v1/oauth/demo-connect/${sp.platform}`, { method: "POST" });
                    showBanner(`${platformLabel(sp.platform)} demo OAuth bağlantısı eklendi.`, "success");
                    await loadOAuthAccounts();
                    loadPrivateInsights(acct.id);
                  } catch (err) {
                    showBanner(err.message, "error");
                  }
                },
              },
              "Demo Bağlantı"
            )
          )
        );
      })
    );
  }

  function renderOAuthAccountsList() {
    const list = document.getElementById("oauthAccountsList");
    if (state.oauthAccounts.length === 0) {
      list.replaceChildren(el("p", { class: "muted" }, "Henüz bağlı OAuth hesabı yok. Yukarıdan gerçek OAuth veya Demo Bağlantı oluşturabilirsiniz."));
      return;
    }

    list.replaceChildren(
      ...state.oauthAccounts.map((acc) =>
        el(
          "div",
          { class: "oauth-row" },
          el(
            "div",
            {},
            el(
              "div",
              { class: "profile-title-row" },
              el("strong", {}, acc.display_name),
              el("span", { class: "platform-pill", dataset: { platform: acc.platform } }, platformLabel(acc.platform)),
              el("span", { class: `tag-pill ${acc.is_demo ? "demo" : "live"}` }, acc.is_demo ? "Demo OAuth" : "Canlı OAuth")
            ),
            el("div", { class: "muted small mono" }, `@${acc.handle} • İzinler: ${acc.scopes}`)
          ),
          el(
            "div",
            { class: "head-actions" },
            el(
              "button",
              { type: "button", class: "primary-btn small-btn", onClick: () => loadPrivateInsights(acc.id) },
              "Özel İstatistikler"
            ),
            el(
              "button",
              {
                type: "button",
                class: "ghost-btn small-btn",
                onClick: async () => {
                  const ok = await confirmAction(`@${acc.handle} OAuth bağlantısını kaldırmak istediğinize emin misiniz?`);
                  if (ok) {
                    await apiFetch(`/api/v1/oauth/accounts/${encodeURIComponent(acc.id)}`, { method: "DELETE" });
                    document.getElementById("privateInsightsCard").hidden = true;
                    loadOAuthAccounts();
                  }
                },
              },
              "Kaldır"
            )
          )
        )
      )
    );
  }

  async function loadPrivateInsights(accountId) {
    state.selectedOauthId = accountId;
    const days = document.getElementById("insightsDaysSelect").value;
    try {
      const rep = await apiFetch(`/api/v1/oauth/accounts/${encodeURIComponent(accountId)}/insights?days=${days}`);
      document.getElementById("privateInsightsCard").hidden = false;
      document.getElementById("insightsTitle").textContent =
        `${rep.account.display_name} (@${rep.account.handle}) — Özel Analitik`;
      document.getElementById("insightsSub").textContent =
        `Sağlayıcı: ${rep.provider_used} • Son ${rep.period_days} gün`;

      const s = rep.summary;
      const cards = [
        { label: "Erişim (Reach)", value: fmtCompact(s.reach) },
        { label: "Gösterim (Impressions)", value: fmtCompact(s.impressions) },
        { label: "İzlenme Süresi (dk)", value: fmtNum(s.watch_time_minutes) },
        { label: "Profil Ziyareti", value: fmtCompact(s.profile_views) },
        { label: "Kaydetme", value: fmtCompact(s.saves) },
        { label: "Net Takipçi", value: `${s.net_followers >= 0 ? "+" : ""}${fmtNum(s.net_followers)}` },
      ];
      document.getElementById("insightsKpiGrid").replaceChildren(
        ...cards.map((c) =>
          el("div", { class: "kpi-card" }, el("div", { class: "kpi-label" }, c.label), el("div", { class: "kpi-value" }, c.value))
        )
      );

      drawSvgLineChart(
        document.getElementById("insightsSvgChart"),
        (rep.daily || []).map((d) => ({ label: d.date.slice(5), val: d.views || d.reach })),
        null,
        (v) => fmtNum(Math.round(v))
      );

      const regList = document.getElementById("insightsRegionsList");
      const regions = rep.top_regions || [];
      if (regions.length === 0) {
        regList.replaceChildren(el("p", { class: "muted small" }, "Bu dönem için bölgesel veri dönmedi."));
      } else {
        regList.replaceChildren(
          ...regions.map((r) =>
            el(
              "div",
              { class: "bar-row" },
              el("span", {}, r.region),
              el("div", { class: "bar-track" }, el("div", { class: "bar-fill", style: `width:${r.share_pct}%` })),
              el("span", { class: "mono muted" }, `%${r.share_pct.toFixed(1)}`)
            )
          )
        );
      }
    } catch (err) {
      showBanner(err.message, "error");
    }
  }

  // ---------------- View 4: API & Export ----------------
  function renderApiReference() {
    const origin = location.origin;
    const snippets = [
      {
        title: "Anlık Profil / Video Sorgusu",
        cmd: `curl -s -X POST "${origin}/api/v1/inspect" -H "Content-Type: application/json" -d '{"query":"https://youtube.com/@barisozcan","include_comments":true}'`,
      },
      {
        title: "Takip Listesi & Büyüme Farkları",
        cmd: `curl -s "${origin}/api/v1/watchlist"`,
      },
      {
        title: "Watchlist CSV Dışa Aktarımı",
        cmd: `curl -sL "${origin}/api/v1/export/watchlist/csv" -o watchlist.csv`,
      },
      {
        title: "1 GB VPS Sistem & Bellek Telemetrisi",
        cmd: `curl -s "${origin}/api/v1/system"`,
      },
    ];

    const stack = document.getElementById("apiCurlExamples");
    stack.replaceChildren(
      ...snippets.map((s) =>
        el(
          "div",
          { class: "curl-item" },
          el(
            "div",
            { class: "card-head-row" },
            el("strong", { class: "small" }, s.title),
            el(
              "button",
              {
                type: "button",
                class: "ghost-btn small-btn",
                onClick: async () => {
                  await navigator.clipboard?.writeText(s.cmd);
                  showBanner("cURL komutu panoya kopyalandı.", "success");
                },
              },
              "Kopyala"
            )
          ),
          el("pre", { class: "code-block small" }, s.cmd)
        )
      )
    );
  }

  // ---------------- View 5: Settings & Telemetry ----------------
  async function loadTelemetry() {
    try {
      const t = await apiFetch("/api/v1/system");
      document.getElementById("ramChip").textContent = `RAM: ${t.rss_mb.toFixed(1)} MB`;
      const pct = Math.min((t.rss_mb / t.ram_budget_mb) * 100, 100);
      const panel = document.getElementById("vpsTelemetryPanel");
      panel.replaceChildren(
        el(
          "div",
          { class: "field" },
          el("div", { class: "table-toolbar" }, el("span", { class: "small" }, "Oracle 1 GB VPS Bellek Payı"), el("strong", { class: "mono small" }, `${t.rss_mb.toFixed(2)} / ${t.ram_budget_mb} MB (%${pct.toFixed(1)})`)),
          el("div", { class: "bar-track" }, el("div", { class: "bar-fill", style: `width:${Math.max(pct, 2)}%` }))
        ),
        el(
          "div",
          { class: "telemetry-grid" },
          el("div", { class: "telemetry-stat" }, el("div", { class: "kpi-label" }, "Tepe Bellek (Peak RSS)"), el("strong", { class: "mono" }, `${t.peak_rss_mb.toFixed(2)} MB`)),
          el("div", { class: "telemetry-stat" }, el("div", { class: "kpi-label" }, "SQLite + WAL Boyutu"), el("strong", { class: "mono" }, `${t.db_size_kb + t.wal_size_kb} KB`)),
          el("div", { class: "telemetry-stat" }, el("div", { class: "kpi-label" }, "Önbellek / Takip"), el("strong", { class: "mono" }, `${t.cache_entries} / ${t.watchlist_count}`)),
          el("div", { class: "telemetry-stat" }, el("div", { class: "kpi-label" }, "Çalışma Süresi / Mimari"), el("strong", { class: "mono" }, `${t.uptime_seconds}s • ${t.arch} (${t.tokio_workers}t)`))
        )
      );
    } catch (_) {}
  }

  async function loadSettings() {
    try {
      const s = await apiFetch("/api/v1/settings");
      state.settings = s;
      document.getElementById("cfgSchedulerEnabled").checked = s.scheduler_enabled;
      document.getElementById("cfgDefaultInterval").value = s.default_interval_minutes;
      document.getElementById("cfgCacheTtl").value = s.cache_ttl_minutes;
      renderProviderSettingsGrid(s);
    } catch (err) {
      showBanner(err.message, "error");
    }
  }

  function renderProviderSettingsGrid(s) {
    const grid = document.getElementById("providerSettingsGrid");
    const defs = [
      { key: "youtube", title: "YouTube Sağlayıcısı", cfg: s.youtube, officialLabel: "YouTube Data API v3 Key", extraUserLabel: null },
      { key: "instagram", title: "Instagram Sağlayıcısı", cfg: s.instagram, officialLabel: "Meta Graph Access Token", extraUserLabel: "IG Business User ID" },
      { key: "tiktok", title: "TikTok Sağlayıcısı", cfg: s.tiktok, officialLabel: "Resmi Token (OAuth ile)", extraUserLabel: null },
    ];

    const modeOptions = [
      { value: "demo", label: "Demo Simülatör (Anahtarsız)" },
      { value: "official", label: "Resmi Platform API" },
      { value: "scrapecreators", label: "ScrapeCreators API" },
      { value: "rapidapi", label: "RapidAPI Adaptörü" },
      { value: "apify", label: "Apify Actor API" },
      { value: "custom", label: "Özel Şablon URL" },
    ];

    grid.replaceChildren(
      ...defs.map((d) => {
        const select = el(
          "select",
          { id: `set_${d.key}_mode` },
          ...modeOptions.map((o) =>
            el("option", { value: o.value, selected: d.cfg.mode === o.value }, o.label)
          )
        );

        const card = el(
          "article",
          { class: "card stack-form" },
          el(
            "div",
            { class: "card-head-row" },
            el("h3", {}, d.title),
            el("span", { class: "platform-pill", dataset: { platform: d.key } }, platformLabel(d.key))
          ),
          el("label", { class: "field" }, el("span", { class: "field-label" }, "Veri Kaynağı Modu"), select),
          el(
            "label",
            { class: "field" },
            el(
              "span",
              { class: "field-label" },
              d.cfg.has_official_api_key
                ? `${d.officialLabel} (${d.cfg.official_api_key_masked})`
                : d.officialLabel
            ),
            el("input", {
              id: `set_${d.key}_official_key`,
              type: "password",
              placeholder: d.cfg.has_official_api_key ? "Korumak için boş bırakın" : "Anahtar girin",
            })
          )
        );

        if (d.extraUserLabel) {
          card.appendChild(
            el(
              "label",
              { class: "field" },
              el("span", { class: "field-label" }, d.extraUserLabel),
              el("input", {
                id: `set_${d.key}_official_user_id`,
                type: "text",
                value: d.cfg.official_user_id || "",
                placeholder: "Örn: 1784140...",
              })
            )
          );
        }

        card.append(
          el(
            "label",
            { class: "field" },
            el(
              "span",
              { class: "field-label" },
              d.cfg.has_third_party_api_key
                ? `3. Parti API Key (${d.cfg.third_party_api_key_masked})`
                : "3. Parti API Key (ScrapeCreators / RapidAPI / Apify)"
            ),
            el("input", {
              id: `set_${d.key}_third_party_key`,
              type: "password",
              placeholder: d.cfg.has_third_party_api_key ? "Korumak için boş bırakın" : "x-api-key / token",
            })
          ),
          el(
            "div",
            { class: "inline-pair" },
            el(
              "label",
              { class: "field" },
              el("span", { class: "field-label" }, "RapidAPI Host"),
              el("input", {
                id: `set_${d.key}_rapid_host`,
                type: "text",
                value: d.cfg.rapidapi_host || "",
              })
            ),
            el(
              "label",
              { class: "field" },
              el("span", { class: "field-label" }, "Apify Actor ID"),
              el("input", {
                id: `set_${d.key}_apify_actor`,
                type: "text",
                value: d.cfg.apify_actor_id || "",
              })
            )
          ),
          el(
            "label",
            { class: "field" },
            el("span", { class: "field-label" }, "Özel URL Şablonu ({target} veya {url})"),
            el("input", {
              id: `set_${d.key}_custom_url`,
              type: "text",
              value: d.cfg.custom_endpoint_template || "",
              placeholder: "https://api.example.com/profile?q={target}",
            })
          ),
          el(
            "div",
            { class: "inline-pair" },
            el(
              "label",
              { class: "field" },
              el("span", { class: "field-label" }, "OAuth Client ID"),
              el("input", {
                id: `set_${d.key}_oauth_id`,
                type: "text",
                value: d.cfg.oauth_client_id || "",
              })
            ),
            el(
              "label",
              { class: "field" },
              el(
                "span",
                { class: "field-label" },
                d.cfg.has_oauth_client_secret
                  ? `OAuth Secret (${d.cfg.oauth_client_secret_masked})`
                  : "OAuth Client Secret"
              ),
              el("input", {
                id: `set_${d.key}_oauth_secret`,
                type: "password",
                placeholder: d.cfg.has_oauth_client_secret ? "Mevcut korunur" : "Secret",
              })
            )
          )
        );
        return card;
      })
    );
  }

  // ---------------- Event Wiring & Bootstrap ----------------
  async function init() {
    setupDialogFallbacks();
    setupResultTabs();
    syncThemeButtons();

    window.addEventListener("storage", (e) => {
      if (e.key === "color-scheme") {
        const meta = document.querySelector('meta[name="color-scheme"]');
        meta.content = e.newValue === "light" || e.newValue === "dark" ? e.newValue : "light dark";
        syncThemeButtons();
      }
    });

    for (const btn of document.querySelectorAll(".nav-btn")) {
      btn.addEventListener("click", () => switchView(btn.dataset.view));
    }

    for (const btn of document.querySelectorAll("[data-theme-choice]")) {
      btn.addEventListener("click", () => applyThemeChoice(btn.dataset.themeChoice));
    }

    for (const btn of document.querySelectorAll(".chip-btn[data-sample]")) {
      btn.addEventListener("click", () => {
        document.getElementById("inspectQuery").value = btn.dataset.sample;
        document.getElementById("inspectPlatform").value = btn.dataset.plat || "";
        runInspect(btn.dataset.sample, btn.dataset.plat || "", false);
      });
    }

    document.getElementById("inspectForm").addEventListener("submit", (e) => {
      e.preventDefault();
      runInspect(
        document.getElementById("inspectQuery").value,
        document.getElementById("inspectPlatform").value,
        document.getElementById("forceRefreshCheck").checked
      );
    });

    document.getElementById("contentSortSelect").addEventListener("change", () => {
      if (state.currentReport) renderContentsTable(state.currentReport.contents || []);
    });

    document.getElementById("copyRawJsonBtn").addEventListener("click", async () => {
      const txt = document.getElementById("rawJsonPre").textContent;
      await navigator.clipboard?.writeText(txt);
      showBanner("Ham JSON panoya kopyalandı.", "success");
    });

    document.getElementById("addToWatchlistBtn").addEventListener("click", async () => {
      if (!state.currentReport) return;
      try {
        await apiFetch("/api/v1/watchlist", {
          method: "POST",
          body: JSON.stringify({
            query: state.currentReport.target.original_url || state.currentReport.profile.handle,
            platform: state.currentReport.platform,
          }),
        });
        showBanner(`@${state.currentReport.profile.handle} takip listesine eklendi.`, "success");
      } catch (err) {
        showBanner(err.message, "error");
      }
    });

    document.getElementById("exportReportCsvBtn").addEventListener("click", () => {
      if (!state.currentReport) return;
      window.location.href = `/api/v1/export/report/csv?cache_key=${encodeURIComponent(state.currentReport.cache_key)}`;
    });

    document.getElementById("exportReportJsonBtn").addEventListener("click", () => {
      if (!state.currentReport) return;
      window.location.href = `/api/v1/export/report/json?cache_key=${encodeURIComponent(state.currentReport.cache_key)}`;
    });

    document.getElementById("reloadHistoryBtn").addEventListener("click", loadHistory);

    // Watchlist handlers
    document.getElementById("watchlistAddForm").addEventListener("submit", async (e) => {
      e.preventDefault();
      try {
        await apiFetch("/api/v1/watchlist", {
          method: "POST",
          body: JSON.stringify({
            query: document.getElementById("wlQuery").value,
            platform: document.getElementById("wlPlatform").value || null,
            interval_minutes: Number(document.getElementById("wlInterval").value),
          }),
        });
        document.getElementById("wlQuery").value = "";
        showBanner("Hesap takip listesine eklendi ve ilk snapshot alındı.", "success");
        loadWatchlist();
      } catch (err) {
        showBanner(err.message, "error");
      }
    });

    document.getElementById("refreshAllWatchlistBtn").addEventListener("click", async () => {
      try {
        const res = await apiFetch("/api/v1/watchlist/refresh-all", { method: "POST" });
        showBanner(`${res.refreshed} hesap güncellendi (${res.failed} hata).`, "success");
        loadWatchlist();
      } catch (err) {
        showBanner(err.message, "error");
      }
    });

    document.getElementById("chartMetricSelect").addEventListener("change", renderWatchlistChart);
    document.getElementById("exportSnapshotsCsvBtn").addEventListener("click", () => {
      if (!state.selectedWatchlistId) return;
      window.location.href = `/api/v1/export/watchlist/${encodeURIComponent(state.selectedWatchlistId)}/snapshots/csv`;
    });

    // OAuth handlers
    document.getElementById("reloadOauthBtn").addEventListener("click", loadOAuthAccounts);
    document.getElementById("insightsDaysSelect").addEventListener("change", () => {
      if (state.selectedOauthId) loadPrivateInsights(state.selectedOauthId);
    });

    // API Tester
    document.getElementById("apiTesterForm").addEventListener("submit", async (e) => {
      e.preventDefault();
      const method = document.getElementById("apiTestMethod").value;
      const path = document.getElementById("apiTestPath").value.trim();
      const bodyStr = document.getElementById("apiTestBody").value;
      const statusEl = document.getElementById("apiTestStatus");
      const outEl = document.getElementById("apiTestOutput");
      try {
        const resp = await fetch(path, {
          method,
          credentials: "same-origin",
          headers: method === "POST" ? { "Content-Type": "application/json" } : {},
          body: method === "POST" ? bodyStr : undefined,
        });
        statusEl.textContent = `HTTP ${resp.status}`;
        const text = await resp.text();
        try {
          outEl.textContent = JSON.stringify(JSON.parse(text), null, 2);
        } catch (_) {
          outEl.textContent = text;
        }
      } catch (err) {
        statusEl.textContent = "Hata";
        outEl.textContent = err.message;
      }
    });

    // Settings Form
    document.getElementById("refreshTelemetryBtn").addEventListener("click", loadTelemetry);
    document.getElementById("settingsForm").addEventListener("submit", async (e) => {
      e.preventDefault();
      const readPlatform = (key) => {
        const g = (id) => document.getElementById(`set_${key}_${id}`)?.value ?? undefined;
        return {
          mode: g("mode"),
          official_api_key: g("official_key") || undefined,
          official_user_id: g("official_user_id"),
          third_party_api_key: g("third_party_key") || undefined,
          rapidapi_host: g("rapid_host"),
          apify_actor_id: g("apify_actor"),
          custom_endpoint_template: g("custom_url"),
          oauth_client_id: g("oauth_id"),
          oauth_client_secret: g("oauth_secret") || undefined,
        };
      };

      try {
        const updated = await apiFetch("/api/v1/settings", {
          method: "PUT",
          body: JSON.stringify({
            scheduler_enabled: document.getElementById("cfgSchedulerEnabled").checked,
            default_interval_minutes: Number(document.getElementById("cfgDefaultInterval").value),
            cache_ttl_minutes: Number(document.getElementById("cfgCacheTtl").value),
            youtube: readPlatform("youtube"),
            instagram: readPlatform("instagram"),
            tiktok: readPlatform("tiktok"),
          }),
        });
        state.settings = updated;
        renderProviderSettingsGrid(updated);
        showBanner("Ayarlar şifrelenerek SQLite veritabanına kaydedildi.", "success");
      } catch (err) {
        showBanner(err.message, "error");
      }
    });

    // Auth Login / Logout
    document.getElementById("loginForm").addEventListener("submit", async (e) => {
      e.preventDefault();
      const pw = document.getElementById("loginPasswordInput").value;
      const errEl = document.getElementById("loginErrorMsg");
      try {
        await apiFetch("/api/v1/auth/login", {
          method: "POST",
          body: JSON.stringify({ password: pw }),
        });
        document.getElementById("loginDialog").close();
        document.getElementById("logoutBtn").hidden = !state.authEnabled;
        loadTelemetry();
        loadHistory();
      } catch (err) {
        errEl.textContent = err.message;
        errEl.hidden = false;
      }
    });

    document.getElementById("logoutBtn").addEventListener("click", async () => {
      await fetch("/api/v1/auth/logout", { method: "POST", credentials: "same-origin" });
      openLoginModal();
    });

    // Check Auth Status + Boot
    try {
      const auth = await apiFetch("/api/v1/auth/status");
      state.authEnabled = auth.auth_enabled;
      document.getElementById("logoutBtn").hidden = !(auth.auth_enabled && auth.authenticated);
      if (auth.auth_enabled && !auth.authenticated) {
        openLoginModal();
        return;
      }
    } catch (_) {}

    if (location.hash === "#oauth") {
      switchView("oauth");
    } else if (location.hash === "#watchlist") {
      switchView("watchlist");
    }
    loadTelemetry();
    loadHistory();
  }

  document.addEventListener("DOMContentLoaded", init);
})();
