// CARSI can initialize a working directory while its body is transparent.
// Keep checking individual controls and panels, independent of the body fade.
el => {
  if (!el.checkVisibility({visibilityProperty:true})) return false;
  for (let node = el; node; node = node.parentElement) {
    if (node !== document.body && getComputedStyle(node).opacity === "0") return false;
  }
  return true;
}
