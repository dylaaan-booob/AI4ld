// CARSI Visit control, based on Allfold 336f47f2 page-actions.cjs.
(origin, click) => {
  if (self !== top || location.origin !== origin || location.pathname !== "/resource/resourceDetail.php")
    return false;
  const visible = el => el.checkVisibility({opacityProperty:true, visibilityProperty:true});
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
