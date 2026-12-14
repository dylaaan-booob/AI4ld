// Prepare checks only the service landing. Query owns the database and editor.
(() => {
  const state = LANDING;
  if (state !== "empty" && state !== "target") return state;
  const text = document.body?.innerText.trim() || "";
  if (text.includes("Server.unexpectedError")) return "error";
  if (/^(loading|加载中)[.…\s]*$/i.test(text)) return "loading";
  if (text) return state;
  // The application shell can be ready before any visible text is painted.
  if (/^\/wos\/(woscc|alldb)\/(smart-search|basic-search|advanced-search)\/?$/.test(location.pathname)
      && document.title.trim() && document.querySelector('app-root,script[src]:not([src=""])')) return "wos_shell";
  return "empty";
})()
