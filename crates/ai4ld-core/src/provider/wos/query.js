// Core Collection controls from Allfold 336f47f2, page-actions.cjs.
(origin, query, native) => {
  if (location.origin !== origin) return "wrong_origin";
  const landing = LANDING;
  if (["authentication", "challenge", "processing"].includes(landing)) return "authentication";
  if (["error", "denied", "institutional_sign_in_error"].includes(landing)) return "server";
  const nodes = selector => [...document.querySelectorAll(selector)].filter(el =>
    el.checkVisibility({opacityProperty:true,visibilityProperty:true}) && el.getClientRects().length);
  const counts = nodes('[data-ta="search-info"][data-ta-search-info-count]');
  if (document.body?.innerText.includes('Server.unexpectedError')) return "server";
  if (nodes('app-captcha-details,[role="dialog"],[role="alert"]').some(el =>
      /verify (?:that )?you are human|verification required|complete.*captcha|验证码|人机验证|安全验证/i.test(el.innerText)) ||
      nodes('iframe[src*="recaptcha"],iframe[src*="hcaptcha"]').length) return "authentication";
  const advanced = location.pathname === '/wos/woscc/advanced-search';
  const empty = () => advanced && nodes('app-advanced-search-form .search-error[role="alert"] > b')
    .some(el => /^Your search found no results[.!]?$/i.test(el.innerText.trim()));
  if (query !== null) {
    if (empty() || counts.length) return "stale";
    if (!advanced) return "invalid";
    const inputs = nodes('textarea#advancedSearchInputArea');
    const buttons = nodes('button[data-ta="run-search"]');
    if (!inputs.length || !buttons.length) return "waiting";
    if (inputs.length !== 1 || buttons.length !== 1) return "invalid";
    const [field] = inputs, [button] = buttons;
    if (field.disabled || field.readOnly) return "invalid";
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set.call(field,query);
    field.dispatchEvent(new Event('input',{bubbles:true}));
    field.dispatchEvent(new Event('change',{bubbles:true}));
    if (field.value !== query || button.disabled || button.getAttribute('aria-disabled') === 'true')
      return "invalid";
    if (empty()) return "stale";
    button.click();
    return "submitted";
  }
  if (nodes('[aria-busy="true"],[role="progressbar"]').length) return "waiting";
  if (!counts.length && empty()) {
    const inputs = nodes('textarea#advancedSearchInputArea');
    return inputs.length === 1 && inputs[0].value === native ? {total:0} : "invalid";
  }
  if (!counts.length || advanced) return "waiting";
  if (!/^\/wos\/woscc\/summary\/[^/()]+/.test(location.pathname)) return "invalid";
  if (counts.length !== 1) return "waiting";
  const raw = counts[0].getAttribute("data-ta-search-info-count");
  if (!/^\d+(?:[,\s]\d{3})*$/.test(raw)) return "invalid";
  const total = Number(raw.replace(/[,\s]/g,''));
  if (!Number.isSafeInteger(total)) return "invalid";
  if (!total) return "waiting";
  // Report a known route format without depending on localized display controls.
  const route = /^\/wos\/woscc\/summary\/[^/()]+\/([a-z0-9_-]+)\/1$/i.exec(location.pathname);
  return {total, sort:route?.[1] ?? null};
}
