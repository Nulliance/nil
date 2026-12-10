// Runs synchronously before first paint (CSP 'self' safe) so theme, skin, color
// and sidebar widths are in place on the very first frame without FOUC or reflow.
(function () {
  try {
    var r = document.documentElement;
    var mode = localStorage.getItem("null-agent.mode");
    var light =
      mode === "Light"
        ? true
        : mode === "Dark"
          ? false
          : !!(window.matchMedia && window.matchMedia("(prefers-color-scheme: light)").matches);
    r.setAttribute("data-theme", light ? "light" : "dark");
    var skin = localStorage.getItem("null-agent.skin");
    // "Default" is what the classic skin was saved as while it was the default
    var classic = skin === "Classic" || skin === "Default";
    r.setAttribute("data-skin", classic ? "classic" : "modern");
    var palette = localStorage.getItem("null-agent.palette") || "Standard";
    r.setAttribute("data-palette", palette.toLowerCase());
    var rail = parseFloat(localStorage.getItem("null-agent.rail-width") || "");
    if (isFinite(rail) && rail >= 180 && rail <= 380) {
      r.style.setProperty("--rail-width", Math.round(rail) + "px");
    }
    var side = parseFloat(localStorage.getItem("null-agent.side-width") || "");
    if (isFinite(side) && side >= 240 && side <= 560) {
      r.style.setProperty("--side-width", Math.round(side) + "px");
    }
  } catch (_) {}
})();
