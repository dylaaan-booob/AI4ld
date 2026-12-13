// CARSI DOM and jQuery contract adapted from Allfold 336f47f2 page-actions.cjs.
// Copyright 2026 Adrian Gao. Modified 2026-12-13. See tools/carsi/README.md.
async ({origin, production, timeout}) => {
  const onPortal = () => self === top && location.origin === origin &&
    location.pathname === "/resource/resource.php";
  const visible = el => el.checkVisibility({opacityProperty:true, visibilityProperty:true});
  const usable = el => visible(el) && !el.matches(":disabled,[aria-disabled=true]") &&
    !el.readOnly && getComputedStyle(el).pointerEvents !== "none";
  const unique = selector => {
    const items = [...document.querySelectorAll(selector)].filter(usable);
    if (items.length === 1) return items[0];
  };
  const controls = () => {
    if (!onPortal() || document.readyState !== "complete" ||
        [...document.querySelectorAll(".x-container.shade,.loading-unit")].some(visible)) return;
    const input = unique("input#searchKey.searchInput");
    const button = unique("button.Btn1.searBtn");
    const school = unique('input[type=checkbox]#onlyMySchool[name="onlyMySchool"]');
    const jq = window.jQuery;
    if (input && button && school && typeof jq === "function" &&
        typeof jq.fn?.on === "function" && typeof jq.fn?.off === "function")
      return {input, button, school, jq};
  };
  const pause = () => new Promise(resolve => setTimeout(resolve, 50));
  const matches = new Map();
  async function refresh(search) {
    const {input, button, school, jq} = controls();
    const query = search ? production.split("&").at(-1).trim() : input.value;
    if (search) Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(input, query);
    const expected = () => !school.checked && input.value === query &&
      document.querySelector("#isShowAll")?.value === "y";
    const pending = new Map();
    const events = jq(document);
    const ns = ".ai4ldResource";
    let wake;
    const complete = new Promise(resolve => { wake = resolve });
    let seen = false, error;
    try {
      events.on("ajaxSend"+ns, (_, xhr, settings) => {
        if (!URL.canParse(settings.url, location.href)) return;
        const url = new URL(settings.url, location.href);
        if (url.origin !== origin || url.username || url.password ||
            url.pathname !== "/resource/getResource.php" ||
            url.searchParams.getAll("searchKey").length !== 1 ||
            url.searchParams.getAll("isShowAll").length !== 1 ||
            (settings.type || "GET").toUpperCase() !== "GET" ||
            url.searchParams.get("searchKey") !== query ||
            url.searchParams.get("isShowAll") !== "y") return;
        seen = true;
        // jqXHR may omit responseURL. Capture the site's native XHR for
        // this request only, including the final URL after redirects.
        const request = {success:false};
        pending.set(xhr, request);
        const create = settings.xhr || jq.ajaxSettings?.xhr;
        if (typeof create === "function") settings.xhr = function(...args) {
          return request.native = create.apply(this, args);
        };
      });
      events.on("ajaxSuccess"+ns, (_, xhr, settings, data) => {
        const request = pending.get(xhr);
        if (!request) return;
        try {
          if (!Array.isArray(data)) throw Error();
          let found = false;
          for (const item of data) {
            if (!item || typeof item !== "object" || !Object.hasOwn(item, "res")) continue;
            if (!Array.isArray(item.res)) throw Error();
            found = true;
            for (const encoded of item.res) {
              if (typeof encoded !== "string") throw Error();
              const record = JSON.parse(encoded);
              if (!record || typeof record.id !== "string" || !record.id.trim() ||
                  typeof record.name !== "string") throw Error();
              if (search && record.name === production) {
                if (matches.has(record.id) && matches.get(record.id) !== record.wayfless) throw Error();
                matches.set(record.id, record.wayfless);
              }
            }
          }
          if (!found) throw Error();
          request.success = true;
        } catch { error = "damaged" }
      });
      events.on("ajaxComplete"+ns, (_, xhr) => {
        if (!pending.has(xhr)) return;
        const request = pending.get(xhr);
        const response = request.native || xhr;
        if (URL.canParse(response.responseURL)) {
          const url = new URL(response.responseURL);
          if (url.origin === origin && !url.username && !url.password && url.pathname === "/login/index.html")
            error = "expired";
        }
        if (!request.success || !(response.status >= 200 && response.status < 300))
          error ||= "failed";
        pending.delete(xhr);
        if (!pending.size) wake();
      });
      (search ? button : school).click();
      const until = Date.now() + timeout;
      await Promise.race([complete, new Promise(resolve => setTimeout(resolve, timeout))]);
      while (Date.now() < until && onPortal()) {
        if (error && !pending.size) return error;
        if (seen && !pending.size && controls()) return expected() ? null : "changed";
        await pause();
      }
      return "incomplete";
    } finally { events.off(ns) }
  }
  const until = Date.now() + timeout;
  while (!controls() && Date.now() < until && onPortal()) await pause();
  if (!controls()) return {error:"uninitialized"};
  if (controls().school.checked) {
    const error = await refresh(false);
    if (error) return {error};
  }
  const error = await refresh(true);
  if (error) return {error};
  if (!matches.size) return {error:"missing"};
  if (matches.size > 1) return {error:"ambiguous"};
  const [id, detail] = matches.entries().next().value;
  if (typeof detail !== "string" || !URL.canParse(detail, location.href)) return {error:"invalid_detail"};
  const url = new URL(detail, location.href);
  const ids = url.searchParams.getAll("id");
  if (ids.length !== 1 || ids[0] !== id) return {error:"invalid_detail"};
  return {id, detail:url.href};
}
