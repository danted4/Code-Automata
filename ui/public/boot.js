// Before the first paint: the start-up skeleton (index.html's #boot) in the user's theme, with the
// sidebar open or closed as they left it. A plain script from the app itself (the CSP allows no
// inline script), run in <head> before the body exists, so it only sets the root's variables. The
// data comes from the build (vite.config.ts, bootData). lib/boot.ts removes the skeleton once the
// page is ready; if that never comes, it steps aside after 10 seconds.
/* global document, localStorage, location, setTimeout */
(function () {
  var root = document.documentElement;
  var read = function (key) {
    try {
      return JSON.parse(localStorage.getItem(key) || 'null');
    } catch {
      return null;
    }
  };
  try {
    var el = document.getElementById('boot-data');
    var data = el ? JSON.parse(el.textContent) : null;
    if (data) {
      var saved = read('code-automata-theme');
      var name = saved && saved.state && saved.state.currentTheme;
      // Only the build's own themes: a stored name such as __proto__ is no theme.
      var known =
        typeof name === 'string' && Object.prototype.hasOwnProperty.call(data.themes, name);
      var theme = known ? data.themes[name] : data.themes.dark;
      for (var key in theme.vars) root.style.setProperty(key, theme.vars[key]);
      root.style.colorScheme = theme.scheme;
      var sidebar = read('code-automata-sidebar');
      var rail = !!(sidebar && sidebar.state && sidebar.state.collapsed === true);
      root.style.setProperty(
        '--boot-sidebar',
        (rail ? data.sidebar.closed : data.sidebar.open) + 'px'
      );
      if (rail) root.setAttribute('data-boot-rail', '');
      if (location.pathname !== '/') root.setAttribute('data-boot-plain', '');
    }
  } catch {
    // The skeleton then shows in the first-paint (dark) colors.
  }
  setTimeout(function () {
    var boot = document.getElementById('boot');
    if (!boot) return;
    boot.classList.add('boot-out');
    setTimeout(function () {
      boot.remove();
    }, 200);
  }, 10000);
})();
