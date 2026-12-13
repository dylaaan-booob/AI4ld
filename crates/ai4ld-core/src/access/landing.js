// Only a classification may leave the document. Never read form values.
(() => {
  const visible = el => el.checkVisibility({opacityProperty:true, visibilityProperty:true}) &&
    el.getClientRects().length > 0;
  const any = (selector, test = visible) => [...document.querySelectorAll(selector)].some(test);
  const title = document.title.trim();
  const content = any('article,main,[role=main]', el => visible(el) &&
    !!el.querySelector('p,section,table,li') && !!el.innerText.trim());
  const blocking = el => visible(el) && (!content || !!el.closest('[aria-modal=true],dialog[open]'));
  if (document.readyState !== "complete") return "loading";
  if (any('input[type=password],input[autocomplete=one-time-code]', blocking) ||
      any('iframe[src*="challenges.cloudflare.com/"],iframe[src*="hcaptcha.com/"],iframe[src*="/recaptcha/"]', blocking) ||
      (!content && (/^(sign in|log in|login|authentication required|verify you are human|just a moment|安全验证|登录|统一身份认证)/i.test(title) ||
        any('#challenge-form,.g-recaptcha,.h-captcha', blocking)))) return "authentication";
  if (!content && /^(access denied|forbidden|unusual traffic detected|internal server error|访问被拒绝)/i.test(title))
    return "error";
  if (!document.body || !(document.body.innerText.trim() || any('iframe,img,embed,video,canvas')))
    return "empty";
  return "target";
})()
