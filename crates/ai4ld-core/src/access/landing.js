// Only a classification may leave the document. Never read form values.
(() => {
  const visible = el => el.checkVisibility({opacityProperty:true, visibilityProperty:true}) &&
    el.getClientRects().length > 0;
  const any = (selector, test = visible) => [...document.querySelectorAll(selector)].some(test);
  const title = document.title.trim();
  // A challenge can itself be the main content, including explanatory paragraphs.
  const accessHeading = /^(?:sign in(?: to your institution)?|log in|login|authentication required|verify (?:your identity|(?:that )?you are human)|are you a robot|access denied|forbidden|访问被拒绝|安全验证|登录|统一身份认证)[.!?？…\s]*$/i;
  // Clarivate also serves its institutional sign-in error as a normal HTTP 200.
  if (any("h1", el => visible(el) &&
      /^An error has occurred with this Institutional Sign In request\.?$/i.test(el.innerText.trim())))
    return "institutional_sign_in_error";
  const challengeTitle = /^(?:just a moment|attention required)(?:[.!…\s]|$)/i.test(title);
  const content = any('article,main,[role=main]', el => {
    if (!visible(el) || accessHeading.test(el.querySelector('h1,h2,[role=heading]')?.innerText.trim() ?? "")) return false;
    const text = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
    for (let node; node = text.nextNode();) {
      const parent = node.parentElement;
      if (node.data.trim() && !parent.closest('form,aside,nav,dialog,[aria-modal=true],button,label,h1,h2,header,footer,script,style') &&
          visible(parent)) return true;
    }
    return false;
  });
  // A login or challenge may have a title and instructions but no repeated
  // heading. Require a visible control outside peripheral account widgets.
  const primary = el => !el.closest("aside,nav,header,footer");
  const blocking = el => visible(el) && (!content || !!el.closest('[aria-modal=true],dialog[open]') ||
    accessHeading.test(title) && primary(el));
  if (document.readyState !== "complete") return "loading";
  // A visible challenge in the main content can include explanatory text.
  // Keep it distinct from an optional account form on the same page.
  if (any('.h-captcha,iframe[src*="hcaptcha.com/"]', el =>
      blocking(el) || (visible(el) && primary(el))))
    return "challenge";
  if (any('#challenge-form,.g-recaptcha,iframe[src*="/recaptcha/"]', blocking))
    return "challenge";
  const orchestrator = !!document.querySelector('script[src*="/cdn-cgi/challenge-platform/"][src*="orchestrate/chl_page/"]');
  const options = (orchestrator || challengeTitle) && any('script', el => /\b_cf_chl_opt\s*=\s*\{/.test(el.textContent));
  if (challengeTitle && (orchestrator || options) || !content && orchestrator && options ||
      /^(?:just a moment|attention required)[.!…\s]*$/i.test(title)) return "processing";
  if (any('input[type=password],input[autocomplete=one-time-code]', blocking) ||
      any('iframe[src*="challenges.cloudflare.com/"]', blocking) ||
      (!content && /^(sign in|log in|login|authentication required|verify (?:that )?you are human|安全验证|登录|统一身份认证)/i.test(title))) return "authentication";
  if (!content && /^(access denied|forbidden|访问被拒绝)/i.test(title)) return "denied";
  // A longer article title can start with the same words as a rate limit.
  const limit = /^(?:unusual traffic detected|too many requests|rate limit exceeded|请求过于频繁)/i.exec(title);
  if (/^unusual traffic detected\s*\(error 418\)/i.test(title) ||
      limit && (!content || /^[.!。…\s]*$/.test(title.slice(limit[0].length))) ||
      !content && /^internal server error/i.test(title))
    return "error";
  // A download iframe named "body" can shadow document.body.
  const body = document.querySelector('body,frameset');
  if (!body || !(body.innerText.trim() || any('iframe,img,embed,video,canvas')))
    return "empty";
  return "target";
})()
