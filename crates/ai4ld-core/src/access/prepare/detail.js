// CARSI Visit control, based on Allfold 336f47f2 page-actions.cjs.
(address, click, visible) => {
  if (self !== top || location.href !== address)
    return false;
  if ([...document.querySelectorAll(".x-container.shade,.loading-unit")].some(visible)) return false;
  const links = [...document.querySelectorAll("a[href]")].filter(link =>
    visible(link) && !link.matches("[disabled],[aria-disabled=true]") &&
    getComputedStyle(link).pointerEvents !== "none" &&
    link.innerText.replace(/^\s+|\s+$/g, "") === "访问资源" &&
    /^javascript:gotoResource\(.+\)\s*;?$/.test(link.getAttribute("href")));
  if (links.length !== 1) return false;
  if (click) links[0].click();
  return true;
}
