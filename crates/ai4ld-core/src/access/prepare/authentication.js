// One synchronous observation or action in the exact top-level context.
// Results are fixed categories. Keep all form data in the browser.
function institution(address, expected, credentials) {
  if (window.top !== window || location.href !== address || document.readyState !== "complete") return "manual";
  const usable = el => el.isConnected && !el.matches(":disabled,[readonly],[aria-disabled=true]") &&
    el.checkVisibility({opacityProperty:true, visibilityProperty:true}) && el.getClientRects().length;
  const fields = [...document.querySelectorAll("input")].filter(usable);
  const messages = [...document.querySelectorAll('[role=alert],[role=status],[aria-live],[class*=error],[id*=error i],form span,form p,form div')]
    .filter(el => usable(el) && (el.matches('[role=alert],[role=status],[aria-live],[class*=error],[id*=error i]') || !el.children.length))
    .map(el => el.innerText.trim());
  const rejected = /(?:账号|帐号|账户|用户|学号|工号|密码|口令).{0,24}(?:错误|不正确|有误|不存在|无效|不匹配)|(?:错误|无效)的?(?:账号|用户|密码)|(?:invalid|incorrect|unknown|wrong)\s+(?:user|account|password|credentials?)|(?:user|account|password|credentials?).{0,30}(?:invalid|incorrect|not (?:correct|valid|found)|does not (?:match|exist))/i;
  if (messages.some(text => rejected.test(text) && !/如果|若|将会|错误.{0,6}次数|超过.{0,6}次|\b(if|will)\b/i.test(text))) return "rejected";
  const challenge = /验证码|动态码|一次性(?:密码|口令)|captcha|\botp\b|totp|one.time.(?:password|code)|verification.code/i;
  if (fields.some(el => el.autocomplete === "one-time-code" ||
      challenge.test([el.id, el.name, el.placeholder, el.ariaLabel, ...[...el.labels].map(l => l.innerText)].join(" "))) ||
      [...document.querySelectorAll('iframe[src*=captcha],.g-recaptcha,.h-captcha,#challenge-form')].some(usable) ||
      /双因素|多因素|二次验证|扫码确认|verify your identity|two.factor authentication/i.test(document.body.innerText))
    return "manual";
  const passwords = fields.filter(el => el.type === "password");
  function localPost(submit, form) {
    const url = new URL(submit.hasAttribute("formaction") ? submit.formAction : form.action);
    const method = submit.hasAttribute("formmethod") ? submit.formMethod : form.method;
    return location.href === address && url.origin === location.origin && !url.username && !url.password &&
      method === "post" && !submit.hasAttribute("formtarget") && ["","_self"].includes(form.target);
  }
  const terms = document.querySelector('[name="_eventId_TermsRejected"]');
  const release = document.querySelector('[name="_eventId_AttributeReleaseRejected"]');
  if (terms || release) {
    if (!location.pathname.startsWith("/idp/profile/")) return "manual";
    const proceed = [...document.querySelectorAll('[name="_eventId_proceed"]')].filter(el => el.type === "submit");
    if (passwords.length || (terms && release) || proceed.length !== 1 || !usable(proceed[0])) return "manual";
    const [button] = proceed, form = button.form;
    if (!form || !localPost(button, form) || form.enctype !== "application/x-www-form-urlencoded" ||
        button.hasAttribute("formenctype") || form.querySelector('input[type=file]')) return "manual";
    const choices = [...form.elements].filter(el => terms ?
      el.name === "_shib_idp_consentIds" && (el.required || el.ariaRequired === "true") :
      el.name === "_shib_idp_consentOptions" && el.value === "_shib_idp_globalConsent");
    if ((terms ? !choices.length : choices.length > 1) ||
        choices.some(el => el.type !== (terms ? "checkbox" : "radio") || !usable(el))) return "manual";
    const step = terms ? "terms" : "release";
    if (expected === null) return step;
    if (expected !== step || credentials) return "manual";
    for (const el of choices) el.checked = true;
    // Match Allfold's same-origin POST including the submitter, without
    // transporting the form data outside this document or replaying a click.
    if (!form.checkValidity() || !localPost(button, form)) return "manual";
    const data = new FormData(form, button);
    if (!localPost(button, form) || [...data.values()].some(value => typeof value !== "string")) return "manual";
    const post = document.createElement("form");
    post.hidden = true;
    post.method = "post";
    post.target = "_self";
    post.action = button.hasAttribute("formaction") ? button.formAction : form.action;
    for (const [name, value] of data) {
      const input = document.createElement("input");
      input.type = "hidden";
      input.name = name;
      input.value = value;
      post.append(input);
    }
    document.body.append(post);
    HTMLFormElement.prototype.submit.call(post);
    return "submitted";
  }
  if (!passwords.length) {
    const options = [...document.querySelectorAll("button,[role=button],a,input[type=button]")].filter(el =>
      usable(el) && !(el.form && el.type === "submit") && /密码登[录陆]|账[户号]登录|帐号登录|账号密码|password\s+(login|sign.in)|(?:use|sign.in.with).{0,15}password/i
        .test([el.innerText, el.ariaLabel, el.tagName === "INPUT" ? el.value : ""].join(" ")));
    if (!options.length && /^\/authserver\/login\/?$/.test(location.pathname)) return "pending";
    if (options.length !== 1) return "manual";
    if (expected === null) return "account";
    if (expected !== "account" || credentials) return "manual";
    options[0].click();
    return "switched";
  }
  if (passwords.length !== 1 || passwords[0].autocomplete === "new-password") return "manual";
  const password = passwords[0], form = password.form;
  if (!form || form.querySelector('[aria-invalid=true]') ||
      messages.some(text => /失败|错误|异常|不可用|\b(?:error|failed|failure|unavailable|invalid|incorrect|denied)\b/i.test(text)))
    return "manual";
  const users = fields.filter(el => el.form === form && ["text","email","tel","number"].includes(el.type));
  const buttons = [...form.querySelectorAll("button,input[type=submit],input[type=button],a")]
    .filter(el => usable(el) && /登录|登陆|sign\s*in|log\s*in|提交|submit/i.test(el.innerText || el.value || el.ariaLabel));
  if (users.length !== 1 || buttons.length !== 1) return "manual";
  const submit = buttons[0];
  if (submit.tagName === "A" ?
      !(/^\/authserver\/login\/?$/.test(location.pathname) && form.id === "pwdFromId" && submit.id === "login_submit" && /^javascript:\s*void\s*\(\s*0\s*\)\s*;?$/i.test(submit.getAttribute("href")))
      : submit.form !== form) return "manual";
  if (!localPost(submit, form)) return "manual";
  if (expected === null) return "login";
  if (expected !== "login" || !credentials) return "manual";
  const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set;
  for (const [node, value] of [[users[0], credentials[0]], [password, credentials[1]]]) {
    if (!usable(node) || node.form !== form || !localPost(submit, form)) return "manual";
    node.focus();
    set.call(node, value);
    node.dispatchEvent(new Event("input", {bubbles:true}));
    node.dispatchEvent(new Event("change", {bubbles:true}));
    node.blur();
  }
  if (!usable(submit) || !localPost(submit, form)) return "manual";
  submit.click();
  return "submitted";
}
