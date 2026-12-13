// Use CARSI's own autocomplete and POST. Adapted from Allfold 336f47f2
// page-actions.cjs, copyright 2026 Adrian Gao. Modified 2026-12-13.
async ({origin, name, idp, timeout}) => {
  const visible = el => el.checkVisibility({opacityProperty:true, visibilityProperty:true});
  const usable = el => visible(el) && !el.matches(":disabled,[aria-disabled=true]") &&
    !el.readOnly && getComputedStyle(el).pointerEvents !== "none";
  const unique = (parent, selector, check = usable) => {
    const items = [...parent.querySelectorAll(selector)].filter(check);
    if (items.length === 1) return items[0];
  };
  const normalize = s => s.replace(/\s+/g, " ").trim().toLowerCase();
  const labelMatches = el => {
    const text = el.textContent.trim();
    const parts = text.match(/^(.*)（(.*)）$/);
    return (parts ? parts : [text]).some(s => normalize(s) === normalize(name));
  };
  const login = () => self === top && location.origin === origin && location.pathname === "/login/index.html";
  const until = Date.now() + timeout;
  let filled;
  while (login() && Date.now() < until) {
    if ([...document.querySelectorAll(".pop-mod.x-show")].some(visible)) break;
    const form = unique(document, "form#idpForm", visible);
    if (form && ![...document.querySelectorAll(".loading-unit,.x-container.shade")].some(visible)) {
      const input = unique(form, "input#show");
      const entity = unique(form, "input#hid-inp", el => !el.disabled);
      const button = unique(form, "#idpSkipButton");
      const valid = () => {
        const url = new URL(form.action);
        return !url.username && !url.password && url.origin === origin &&
          url.pathname === "/Shibboleth.sso/Login" && form.method === "post" &&
          !button.hasAttribute("formaction") && !button.hasAttribute("formmethod");
      };
      if (input && entity && button && valid()) {
        if (!filled) {
          filled = input;
          entity.value = "";
          Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(input, name);
          input.focus();
          for (const event of ["input","change"]) input.dispatchEvent(new Event(event, {bubbles:true}));
        } else if (filled === input && input.value === name) {
          const item = unique(input.parentElement, "ul.typeahead li", el => usable(el) && labelMatches(el));
          const link = item && unique(item,"a");
          if (link) {
            item.dispatchEvent(new MouseEvent("mouseover", {bubbles:true}));
            if (!item.classList.contains("active")) break;
            link.click();
            if (!login() || !valid() || !usable(button) || entity.value !== idp ||
                normalize(input.value) !== normalize(item.textContent)) break;
            button.click();
            return "submitted";
          }
        }
      }
    }
    await new Promise(resolve => setTimeout(resolve, 60));
  }
  return "manual";
}
