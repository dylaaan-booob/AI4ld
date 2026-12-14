// Hidden CEF can leave CARSI's body fade-in at opacity 0 after load.
// Ignore only that transition, never a hidden control or a hidden panel.
el => {
  if (el.checkVisibility({opacityProperty:true, visibilityProperty:true})) return true;
  if (!document.hidden || !el.checkVisibility({visibilityProperty:true})) return false;
  for (let node = el; node; node = node.parentElement) {
    if (getComputedStyle(node).opacity !== "0") continue;
    if (node !== document.body || !node.getAnimations().some(a =>
        a.transitionProperty === "opacity" && a.playState === "running" &&
        Number(a.effect.getKeyframes().at(-1)?.opacity) > 0)) return false;
  }
  return true;
}
