(async () => {
  const pdfOnly = PDF_ONLY;
  const classify = () => LANDING;
  // Europe PMC renders article metadata and the abstract after the shell loads.
  // Wait inside this document only. Navigation invalidates the pending result.
  const archive = (location.hostname === "europepmc.org" && location.pathname.startsWith("/article/")) ||
    (!document.querySelector("main,article") &&
      [...document.querySelectorAll("li > a.abstract")].some(a => a.innerText.trim() === "Abstract"));
  const archiveText = ":scope > div.abstract, :scope > div.section-content > div > div.abstract";
  if (!pdfOnly && archive && !["authentication", "challenge"].includes(classify())) {
    const deadline = performance.now() + 5000;
    while (!document.querySelector("div#abstract")?.querySelector(archiveText)?.innerText.trim() && performance.now() < deadline)
      await new Promise(resolve => setTimeout(resolve, 100));
  }
  const landing = classify();
  const dois = [];
  let abstracts = [], dates = [];
  for (const meta of document.head.querySelectorAll("meta[content]")) {
    const key = (meta.name || meta.getAttribute("property") || "").toLowerCase();
    const value = meta.content.trim();
    if (!value) continue;
    if (["citation_doi", "bepress_citation_doi", "prism.doi", "dc.identifier.doi"].includes(key) ||
        key === "dc.identifier" && /^(doi:|https?:\/\/doi.org\/|10\.)/i.test(value)) dois.push(value);
    if (pdfOnly) continue;
    if (["citation_abstract", "dcterms.abstract", "dc.description.abstract"].includes(key))
      abstracts.push(value);
    if (/^(citation_(publication_|online_|cover_|received_|accepted_)?date|dc\.date|prism\.publicationdate)$/.test(key))
      dates.push([key, value]);
  }
  const visible = el => el.checkVisibility({opacityProperty:true, visibilityProperty:true}) &&
    el.getClientRects().length > 0;
  const related = "aside,nav,footer,.references,.related,.recommendations,.c-article-recommendations,[role=doc-bibliography]";
  const roots = [...document.querySelectorAll("article,main")].filter(el =>
    visible(el) && !el.closest(related) &&
    ![...el.querySelectorAll("article")].some(child => !child.closest(related)));
  // IEEE renders the publication DOI beside its abstract, not in head metadata.
  const ieee = roots.length === 1 ? [...roots[0].querySelectorAll(
    "xpl-document-abstract > section.document-abstract .abstract-desktop-div"
  )].filter(el => visible(el) && !el.closest(related)) : [];
  if (ieee.length === 1) {
    for (const link of ieee[0].querySelectorAll(".stats-document-abstract-doi a[href]")) {
      if (visible(link) && !link.closest(related)) dois.push(link.href);
    }
  }
  if (!pdfOnly && !abstracts.length) {
    try {
      let candidates = [];
      if (roots.length === 1) {
        const root = roots[0];
        candidates = [...root.querySelectorAll(
          ".abstract-group > section.article-section__abstract,#abstract,.abstract,[role=doc-abstract],[itemprop=abstract]")];
        if (ieee.length === 1) candidates.push(...ieee[0].querySelectorAll(".abstract-text"));
        for (const section of root.querySelectorAll("section[aria-labelledby]")) {
          const heading = document.getElementById(section.getAttribute("aria-labelledby"));
          if (heading?.matches("h2,h3") && section.contains(heading) &&
              heading.innerText.trim().toLowerCase() === "abstract") candidates.push(section);
        }
      } else if (!roots.length && archive) {
        // Europe PMC has no article/main and also uses .abstract on a tab.
        const sections = document.querySelectorAll("div#abstract");
        if (sections.length === 1 &&
            sections[0].querySelector(":scope > h2")?.innerText.trim() === "Abstract") {
          const content = sections[0].querySelectorAll(archiveText);
          if (content.length === 1) candidates = content;
        }
      }
      for (const el of candidates) {
        if (!visible(el) || el.closest(related) || el.querySelector("article,aside,nav,form")) continue;
        const text = roots.length ? el.innerText.replace(/^\s*(abstract\b|摘要)\s*[:：]?\s*/i, "").trim()
                                  : el.innerText.trim();
        if (text && !/(?:\.\.\.|…|show more|read more)$/i.test(text)) abstracts.push(text);
      }
    } catch { abstracts = null; }
  }
  if (!pdfOnly && roots.length === 1) {
    const root = roots[0];
    try {
      const events = new Map([
        ["received", "citation_received_date"], ["accepted", "citation_accepted_date"],
        ["published", "citation_publication_date"], ["published online", "citation_online_date"]
      ]);
      for (const el of root.querySelectorAll("time[datetime]")) {
        if (!visible(el) || el.closest(related)) continue;
        const label = el.previousSibling?.textContent.trim().toLowerCase().replace(/:$/, "");
        const key = events.get(label);
        if (key) dates.push([key, el.dateTime]);
      }
    } catch { dates = null; }
  }
  // A personal account form in site navigation is not a prerequisite for reading.
  let state = landing === "challenge" ? "authentication" : landing;
  // Match the verification prompts recognized in a PDF response only when
  // the live document still has a visible, non-peripheral verification control.
  if (pdfOnly && landing === "target") {
    const prompt = /^(?:verify (?:that )?you are human|are you a robot|human verification|security check|checking your browser|人机验证|安全验证)/i;
    const active = el => visible(el) && !el.closest(related);
    if ((prompt.test(document.title.trim()) ||
         [...document.querySelectorAll("h1,h2")].some(el => active(el) && prompt.test(el.innerText.trim()))) &&
        [...document.querySelectorAll("iframe[src],.h-captcha,.g-recaptcha,#challenge-form")].some(active))
      state = "authentication";
  }
  if (landing === "authentication") {
    const passwords = [...document.querySelectorAll("form input[type=password]")].filter(visible);
    const optional = el => !!el.closest("aside,nav,header,footer") && !el.closest("dialog[open],[aria-modal=true]");
    const required = /^(sign in|log in|login|authentication required|登录|统一身份认证)/i.test(document.title.trim());
    if (passwords.some(el => !optional(el) &&
        (required || !!el.closest("dialog[open],[aria-modal=true]")))) state = "login";
    else if (!required && passwords.length && passwords.every(optional) &&
        (dois.length || abstracts?.length)) state = "target";
  }
  let pdf = null;
  try {
    const excluded = /supplement|supporting (?:information|material|data|pdf)|appendix|entire issue|whole issue|issue pdf|other article/i;
    const labels = el => [el.innerText, el.value, el.title, el.getAttribute("aria-label")]
      .filter(Boolean).map(s => s.trim().replace(/\s+/g, " "));
    const peripheral = el => {
      for (let node=el; node; node=node.parentElement) {
        if (node.matches('footer,aside,[role=doc-bibliography],[role=doc-endnotes],[data-related],[aria-hidden=true]') ||
            /reference|related|recommend/i.test([node.id,node.className,node.title].join(" "))) return true;
        const owner = node.getAttribute("data-doi")?.replace(/^(doi:|https?:\/\/doi.org\/)/i,"").toLowerCase();
        if (owner && !dois.some(d => d.replace(/^(doi:|https?:\/\/doi.org\/)/i,"").toLowerCase() === owner)) return true;
      }
      return false;
    };
    const extra = el => !!el.closest('[class*=supplement i],[id*=supplement i],.supporting-information,.appendix') ||
      labels(el).some(s => excluded.test(s));
    const resolve = value => {
      const url = new URL(value, location.href);
      url.hash = "";
      return url.href;
    };
    const forbidden = new Set();
    for (const a of document.querySelectorAll("main a[href],article a[href]")) {
      if (visible(a) && !peripheral(a) && extra(a)) {
        try { forbidden.add(resolve(a.getAttribute("href"))); } catch {}
      }
    }
    const clues = {meta:[], fulltext:[], links:[], truncated:false, dynamic:false};
    const types = [...document.head.querySelectorAll("meta[content]")].filter(meta =>
      ["citation_type","dc.type"].includes((meta.name || meta.getAttribute("property") || "").toLowerCase()));
    clues.unsupported = types.some(meta => excluded.test(meta.content) || /book|chapter/i.test(meta.content)) ||
      /\/(?:book|books|chapter|chapter-abstract)\//i.test(location.pathname);
    clues.preprint = types.some(meta => /preprint|posted-content/i.test(meta.content));
    // Budget each evidence list for IPC, including space for the location
    // metadata added by Core. Keep scanning after an oversized entry.
    const collector = (list, exclusion = false) => {
      const seen = new Set();
      let remaining = 256 * 1024;
      return value => {
        if (!value) { clues.truncated = true; return; }
        try {
          const url = resolve(value);
          if (!exclusion && forbidden.has(url)) return;
          if (seen.has(url)) return;
          const cost = new TextEncoder().encode(url).length + 128;
          if (cost > remaining) { clues.truncated = true; return; }
          remaining -= cost;
          seen.add(url);
          list.push(url);
        } catch { clues.truncated = true; }
      };
    };
    // Never save a negative role as a URL. It can still exclude a later
    // request in this acquisition, including a newly eligible template.
    if (pdfOnly) {
      const exclude = collector(clues.excluded = [], true);
      for (const url of forbidden) exclude(url);
    }
    const link = collector(clues.links);
    for (const [field, values] of [["citation_pdf_url", clues.meta], ["fulltext_pdf_url", clues.fulltext]]) {
      const add = collector(values);
      for (const el of document.head.querySelectorAll("meta[content]"))
        if ((el.name || el.getAttribute("property") || "").toLowerCase() === field) add(el.content.trim());
    }
    // Only the publisher's documented controls can qualify outside the
    // generic article region. R020 and R037–R061, Allfold 336f47f F6.
    const host = location.hostname;
    const selectors = [
      [/(^|\.)nature\.com$/, "R037", 'a[data-track-action="download pdf"][href]'],
      [/^pubs\.acs\.org$/, "R044", "a.article-pdfLink[href]"],
      [/^pubs\.aip\.org$/, "R045", "a.article-pdfLink[href]"],
      [/^jamanetwork\.com$/, "R046", "a.article-pdfLink[href],a#pdf-link[data-article-url]"],
      [/(^|\.)rupress\.org$/, "R047", "a.article-pdfLink[href]"],
      [/(^|\.)ashpublications\.org$/, "R048", "a.article-pdfLink[href]"],
      [/(^|\.)arvojournals\.org$/, "R049", "a.article-pdfLink[href]"],
      [/^pubs\.geoscienceworld\.org$/, "R050", "a.article-pdfLink[href]"],
      [/^academic\.oup\.com$/, "R020", "a.article-pdfLink[href]"],
      [/^(?:opg\.optica\.org|(?:www\.)?osapublishing\.org)$/, "R053", "a#link-pdf[href]"],
      [/^(?:www\.)?degruyterbrill\.com$/, "R054", "a.downloadPdf[href]"],
      [/^(?:www\.)?emerald\.com$/, "R055", "a.intent_pdf_link[href]"],
      [/(^|\.)elifesciences\.org$/, "R057", ".article-download-list a[href]"],
      [/^epubs\.siam\.org$/, "R061", "a[href]"],
      [/^(?:onlinelibrary\.wiley\.com|journals\.sagepub\.com|www\.tandfonline\.com|www\.annualreviews\.org|pubs\.aiaa\.org|www\.liebertpub\.com|www\.worldscientific\.com)$/, "R039", "a[href]"],
      [/^(?:www\.)?sciencedirect\.com$/, "R024", "a[href]"]
    ];
    const platform = selectors.find(([match]) => match.test(host));
    if (platform) {
      const [, rule, selector] = platform;
      clues.rule = rule;
      const add = collector(clues.platform = []);
      const pii = location.pathname.match(/\/pii\/([SB][0-9]{7}[0-9X][0-9]{7}[0-9X])(?:\/|$)/)?.[1];
      for (const node of document.querySelectorAll(selector)) {
        if (!visible(node) || peripheral(node) || extra(node) || (node.closest("nav") && rule !== "R024")) continue;
        const raw = (rule === "R046" && node.getAttribute("data-article-url")) || node.getAttribute("href");
        if (!raw || raw.trim().startsWith("#")) continue;
        let url;
        try { url = new URL(raw, location.href); } catch { continue; }
        if (rule === "R057" && !labels(node).some(label => /\bpdf\b/i.test(label))) continue;
        if (rule === "R061" || rule === "R039") {
          if (!dois.length || url.hostname !== host || !/^\/doi\/(?:pdf|epdf|pdfplus)\/10(?:\.|%2e)/i.test(url.pathname)) continue;
        }
        if (rule === "R024" && (!pii || !(
          (url.origin === location.origin && ["pdfft","pdf"].some(name => url.pathname === "/science/article/pii/" + pii + "/" + name)) ||
          (url.protocol === "https:" && url.hostname === "pdf.sciencedirectassets.com" && url.pathname.endsWith("/1-s2.0-" + pii + "/main.pdf"))
        ))) continue;
        add(url.href);
      }
      if (rule === "R055" && location.pathname.endsWith("/full/pdf")) add(location.href);
      if (rule === "R024") {
        try {
          if (typeof article !== "undefined" && typeof article?.pdfDownload?.urlMetadata === "string")
            add(article.pdfDownload.urlMetadata);
        } catch { clues.truncated = true; }
        for (const carrier of document.querySelectorAll('script[type="application/json"]')) {
          try {
            const url = JSON.parse(carrier.textContent)?.article?.pdfDownload?.urlMetadata;
            if (typeof url === "string") add(url);
          } catch { clues.truncated = true; }
        }
      }
      if (["R020","R044"].includes(rule) && roots.length === 1) {
        const ids = new Set();
        for (const a of roots[0].querySelectorAll("a[href]")) {
          if (!visible(a) || peripheral(a) || extra(a) || a.closest("nav")) continue;
          try {
            const u = new URL(a.getAttribute("href"), location.href);
            const resources = u.searchParams.getAll("resourceId"), types = u.searchParams.getAll("resourceType");
            if (u.hostname === host && /^\/Citation\/Download\/?$/.test(u.pathname) &&
                types.length === 1 && types[0] === "3" && resources.length === 1 && /^\d{1,16}$/.test(resources[0]))
              ids.add(resources[0]);
          } catch {}
        }
        if (ids.size === 1) clues.resource = [...ids][0];
      }
    }
    // Keep fields in this renderer. Native submission checks the selected
    // controls again in the same document immediately before clicking once.
    const controls = new Set();
    const select = el => {
      const path = [];
      for (; el && el !== document.documentElement; el = el.parentElement)
        path.unshift(el.localName + ":nth-child(" + (1 + [...el.parentElement.children].indexOf(el)) + ")");
      return "html > " + path.join(" > ");
    };
    if (roots.length === 1) {
      for (const el of roots[0].querySelectorAll("a[href],button,input[type=submit]")) {
        if (!visible(el) || peripheral(el) || extra(el) || el.closest("nav") || el.matches(":disabled")) continue;
        if (el.type !== "application/pdf" && !labels(el).some(label =>
            /^(?:(?:download|view)\s+)?(?:(?:full[ -]?text|article)\s+)?pdf(?: download|\s*\([\d. ]+[km]b\))?$/i.test(label))) continue;
        if (el.tagName === "A" && /^https?:/i.test(el.href) && !el.getAttribute("href").trim().startsWith("#")) {
          if (!el.onclick && !el.closest("form")) link(el.getAttribute("href"));
          else controls.add(el);
        } else if (el.form && el.type === "submit") controls.add(el);
        else clues.dynamic = true;
      }
    }
    if (/(^|\.)microbiologyresearch\.org$/.test(location.hostname)) {
      for (const form of document.querySelectorAll(".download-pdf form.ft-download-content__form--pdf[action]")) {
        if (!visible(form) || peripheral(form) || extra(form)) continue;
        const buttons = [...form.elements].filter(c => c.type === "submit" && !c.matches(":disabled"));
        for (const el of buttons.length ? buttons : [form]) controls.add(el);
      }
    }
    if (controls.size) {
      clues.dynamic = true;
      if (pdfOnly) {
        const plans = [...controls].map(el => {
          const form = el.form || (el instanceof HTMLFormElement && el);
          const submitter = form && el !== form ? el : null;
          const method = form ? (submitter?.hasAttribute("formmethod") ? el.formMethod : form.method).toUpperCase() : "GET";
          const target = (submitter?.hasAttribute("formtarget") ? el.formTarget : (form || el).target) ||
            document.querySelector("base[target]")?.target || "_self";
          const url = new URL(form ? (submitter?.hasAttribute("formaction") ? el.formAction : form.action) : el.href);
          url.hash = "";
          if (form && method === "GET") url.search = new URLSearchParams(new FormData(form, submitter));
          return {method, target, url:url.href};
        });
        const [plan] = plans;
        if (["GET", "POST"].includes(plan.method) && !forbidden.has(plan.url) &&
            plans.every(p => p.method === plan.method && p.target === plan.target && p.url === plan.url))
          clues.action = {...plan, selector:[...controls].map(select).join(",")};
      }
    }
    pdf = clues;
  } catch { /* Preserve independently collected metadata. */ }
  return {landing:state, dois, abstracts, dates, pdf};
})()
