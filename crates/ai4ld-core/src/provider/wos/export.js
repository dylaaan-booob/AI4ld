// Core Collection controls observed in Allfold 336f47f2, docs/wos-export.md.
// All mutations stay in the captured main-world context.
async ({address, total, first, last, token, phase}, query) => {
  const expected = new URL(address);
  const visible = el => el.checkVisibility({visibilityProperty:true}) && el.getClientRects().length;
  const all = (selector, root=document) => [...root.querySelectorAll(selector)].filter(visible);
  const require = (ok, reason="controls") => { if (!ok) throw reason; };
  const ready = async probe => {
    for (let n=0; n<100; ++n) {
      check();
      const value = probe();
      if (value) return value;
      await new Promise(resolve => setTimeout(resolve, 50));
    }
    throw "controls";
  };
  function check() {
    const overlay = new URL(expected);
    overlay.pathname += "(overlay:export/exp)";
    require(location.href === address || location.href === overlay.href, "results");
    const counts = all('[data-ta="search-info"][data-ta-search-info-count]');
    const count = counts[0]?.getAttribute("data-ta-search-info-count");
    require(counts.length === 1 && /^\d+(?:[,\s]\d{3})*$/.test(count)
      && Number(count.replace(/[,\s]/g,'')) === total
      && !all('[aria-busy="true"],[role="progressbar"]').length, "results");
  }
  const usable = el => {
    require(el && !el.matches(':disabled') && !el.readOnly && !el.closest('[aria-disabled="true"]'));
    return el;
  };
  const unique = list => {
    require(list.length === 1);
    return usable(list[0]);
  };
  const one = (selector, root) => unique(all(selector, root));
  const click = el => { check(); usable(el).click(); };
  const dialog = () => one("app-export-out-details");
  const custom = () => [...document.querySelectorAll("app-custom-field-selection-dialog")]
    .filter(el => visible(el) || (getComputedStyle(el).display === "contents"
      && el.closest('mat-dialog-container[role="dialog"][aria-modal="true"]')?.checkVisibility()));
  const toggle = input => click(visible(input) ? input : [...input.labels].find(visible) || input);
  const set = (input, value) => {
    input.value = String(value);
    for (const event of ["input","change"]) input.dispatchEvent(new Event(event,{bubbles:true}));
  };
  const capacity = () => {
    // WoS exposes the limit before selecting Records from enables the inputs.
    const ends = all('input[name="markTo"]',dialog());
    require(ends.length === 1);
    const label = ends[0].getAttribute('aria-label') || "";
    const matches = [...label.matchAll(/\bmaximum of (\d+|\d{1,3}(?:,\d{3})+) records\b/gi)];
    const cap = Number(matches[0]?.[1].replace(/,/g,""));
    require(matches.length === 1 && Number.isSafeInteger(cap) && cap > 0,"range");
    return cap;
  };
  const range = () => unique([...dialog().querySelectorAll('input[name="outputMethodType"][value="fromRange"]')]);
  const wanted = new Set(["authorTitleSource_AUTHORS","authorTitleSource_TITLE",
    "authorTitleSource_SOURCE","authorTitleSource_ISSN","authorTitleSource_PMID",
    "abstractKeywordAddress_ABSTRACT","abstractKeywordAddress_DOCTYPE","abstractKeywordAddress_KEYWORDS"]);
  // Also verify the inactive controls observed in Allfold's
  // electron/tests/wos-custom.test.cjs. Extra leaves must remain off.
  const inactive = [
    "authorTitleSource_CONFERENCE_INFO","authorTitleSource_CITTIMES","authorTitleSource_AUTHORSIDENTIFIERS",
    "abstractKeywordAddress_ADDRS","abstractKeywordAddress_AFFILIATIONS","abstractKeywordAddress_JCR_CATEGORY",
    "abstractKeywordAddress_SUBJECT_CATEGORY","abstractKeywordAddress_WOS_EDITIONS",
    "citedRefUse_CITREF","citedRefUse_CITREFC","citedRefUse_USAGEIND","citedRefUse_HOT_PAPER","citedRefUse_HIGHLY_CITED",
    "fundingOther_FUNDING","fundingOther_PUBINFO","fundingOther_OPEN_ACCESS","fundingOther_PAGEC",
    "fundingOther_SABBR","fundingOther_IDS","fundingOther_LANG"
  ];
  const fields = () => {
    const leaves = new Map();
    for (const box of unique(custom()).querySelectorAll('input[type="checkbox"]')) {
      const name = box.getAttribute('aria-label');
      require(name && name.trim() === name);
      if (["authorTitleSource","abstractKeywordAddress","citedRefUse","fundingOther"].includes(name)) continue;
      require(name.includes("_"));
      require(!leaves.has(name) && !box.indeterminate);
      leaves.set(name,usable(box));
    }
    for (const name of [...wanted,...inactive]) require(leaves.has(name));
    return leaves;
  };
  const combo = () => one('wos-select button[role="combobox"]',dialog());
  const observe = async button => {
    // Preserve the site's original request. A fragment identifies this
    // dispatch to Chromium without changing the server's request target.
    const proto = HTMLAnchorElement.prototype, original = proto.click;
    // An arbitrary later click on this page is not an export. For an
    // asynchronous Blob require the response from a request started by
    // the Export handler itself. Never issue a request from the observer.
    const xhr = XMLHttpRequest.prototype, response = Response.prototype;
    const send = xhr.send, fetch = window.fetch, blob = response.blob, create = URL.createObjectURL;
    const responses = new WeakSet(), payloads = new WeakSet(), links = new Set();
    let url, active, timer, dispatching = true;
    const local = url => url && new URL(url).origin === location.origin;
    const {promise,resolve} = Promise.withResolvers();
    const tag = anchor => {
      const link = new URL(anchor.href);
      if ((!dispatching && !links.has(link.href)) || url || anchor.ownerDocument !== document || link.origin !== location.origin
          || link.hash || !["https:","http:","blob:"].includes(link.protocol)) {
        url = "invalid";
        resolve();
        return false;
      }
      link.hash = token;
      anchor.href = url = link.href;
      resolve();
      return true;
    };
    const capture = event => {
      const anchor = event.target.closest?.("a[href]");
      if (anchor && anchor !== active && !tag(anchor)) event.preventDefault();
    };
    try {
      proto.click = function() {
        if (!tag(this)) return;
        active = this;
        try { return original.call(this); } finally { active = undefined; }
      };
      document.addEventListener("click",capture,true);
      timer = setTimeout(resolve,15000);
      window.fetch = function(...args) {
        return fetch.apply(this,args).then(reply => {
          if (reply.ok && local(reply.url)) responses.add(reply);
          return reply;
        });
      };
      xhr.send = function(...args) {
        this.addEventListener("load", () => {
          if (this.status >= 200 && this.status < 300 && local(this.responseURL)
              && this.response instanceof Blob) payloads.add(this.response);
        },{capture:true,once:true});
        return send.apply(this,args);
      };
      response.blob = async function() {
        const value = await blob.call(this);
        if (responses.has(this)) payloads.add(value);
        return value;
      };
      URL.createObjectURL = function(value) {
        const href = create.call(this,value);
        if (payloads.has(value)) links.add(href);
        return href;
      };
      try { click(button); } finally {
        dispatching = false;
        window.fetch = fetch;
        xhr.send = send;
      }
      await promise;
      return url || "invalid";
    } finally {
      clearTimeout(timer);
      document.removeEventListener("click",capture,true);
      proto.click = original;
      response.blob = blob;
      URL.createObjectURL = create;
    }
  };
  try {
    if (phase !== "verify" && query(expected.origin, null) === "authentication") return "authentication";
    check();
    if (phase === "verify") return true;
    if (phase === "dispatch") {
      require(!custom().length && combo().innerText.trim() === "Custom selection (8)");
      require(range().checked && last-first+1 <= capacity(), "range");
      for (const [name,value] of [["markFrom",first],["markTo",last]]) {
        const input = one('input[name="'+name+'"]', dialog());
        require(input.value === String(value) && input.validity.valid,"range");
      }
      return await observe(one("button#exportButton", dialog()));
    }
    await ready(()=>all("button#export-trigger-btn").length);
    click(one("button#export-trigger-btn"));
    await ready(()=>all("button#exportToFieldTaggedButton").length);
    click(one("button#exportToFieldTaggedButton"));
    await ready(()=>all('app-export-out-details input[name="markTo"]').length);
    const cap = capacity();
    let names;
    for (const configure of [true,false]) {
      click(combo());
      await ready(()=>all("#option-customFieldSelection").length);
      const edit = one("button.custom-field-selection",one("#option-customFieldSelection"));
      require(edit.innerText.trim() === "Edit");
      click(edit);
      await ready(()=>custom()[0]?.querySelector('input[type="checkbox"]'));
      if (configure) {
        const inputs = fields();
        names = [...inputs.keys()];
        for (const [name,input] of inputs) if (input.checked !== wanted.has(name)) toggle(input);
      }
      const saved = fields();
      require(saved.size === names.length && names.every(name=>saved.get(name)?.checked === wanted.has(name)));
      click(unique(all("button",unique(custom())).filter(el=>el.innerText.trim()==="Save selections")));
      await ready(()=>!custom().length && all('app-export-out-details input[name="markTo"]').length);
    }
    if (!range().checked) toggle(range());
    require(range().checked,"range");
    set(one('input[name="markFrom"]',dialog()),first);
    set(one('input[name="markTo"]',dialog()),Math.min(first+cap-1,last));
    return cap;
  } catch (error) { return typeof error === "string" ? error : "controls"; }
}
