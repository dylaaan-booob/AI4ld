(() => {
  const landing = LANDING;
  const dois = [], abstracts = [], dates = [];
  for (const meta of document.head.querySelectorAll("meta[content]")) {
    const key = (meta.name || meta.getAttribute("property") || "").toLowerCase();
    const value = meta.content.trim();
    if (!value) continue;
    if (["citation_doi", "bepress_citation_doi", "prism.doi", "dc.identifier.doi"].includes(key) ||
        key === "dc.identifier" && /^(doi:|https?:\/\/doi.org\/|10\.)/i.test(value)) dois.push(value);
    if (["citation_abstract", "dcterms.abstract", "dc.description.abstract"].includes(key))
      abstracts.push(value);
    if (/^(citation_(publication_|online_|cover_|received_|accepted_)?date|dc\.date|prism\.publicationdate)$/.test(key))
      dates.push([key, value]);
  }
  const visible = el => el.checkVisibility({opacityProperty:true, visibilityProperty:true}) &&
    el.getClientRects().length > 0;
  const related = "aside,nav,footer,.references,.related,.recommendations,[role=doc-bibliography]";
  const roots = [...document.querySelectorAll("article,main")].filter(el =>
    visible(el) && !el.closest(related) && !el.querySelector("article"));
  // Only inspect the article's own abstract and explicitly labelled dates.
  if (roots.length === 1) {
    const root = roots[0];
    if (!abstracts.length) {
      for (const el of root.querySelectorAll("#abstract,.abstract,[role=doc-abstract],[itemprop=abstract]")) {
        if (!visible(el) || el.closest(related) || el.querySelector("article,aside,nav,form")) continue;
        const text = el.innerText.replace(/^\s*(abstract|摘要)\s*[:：]?\s*/i, "").trim();
        if (text && !/(?:\.\.\.|…|show more|read more)$/i.test(text)) abstracts.push(text);
      }
    }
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
  }
  // A personal account form in site navigation is not a prerequisite for reading.
  let state = landing;
  if (landing === "authentication") {
    const passwords = [...document.querySelectorAll("form input[type=password]")].filter(visible);
    const optional = el => !!el.closest("aside,nav,header,footer") && !el.closest("dialog[open],[aria-modal=true]");
    const required = /^(sign in|log in|login|authentication required|登录|统一身份认证)/i.test(document.title.trim());
    if (passwords.some(el => !optional(el) &&
        (required || !!el.closest("dialog[open],[aria-modal=true]")))) state = "login";
    else if (!required && passwords.length && passwords.every(optional) &&
        (dois.length || abstracts.length)) state = "target";
  }
  return {landing:state, dois, abstracts, dates};
})()
