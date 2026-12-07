(function () {
  var params = new URLSearchParams(location.search);
  var packs = window.givreI18n || {};
  var requested = (params.get("lang") || "en").toLowerCase().split("-")[0];
  var lang = packs[requested] ? requested : "en";
  var theme = params.get("theme") || "auto";
  if (theme !== "light" && theme !== "dark") theme = "auto";
  document.documentElement.lang = lang;
  document.documentElement.dir = lang === "ar" || lang === "ur" ? "rtl" : "ltr";
  document.documentElement.dataset.theme = theme;
  var en = packs.en || {};
  var dict = packs[lang] || en;
  document.querySelectorAll("[data-i18n]").forEach(function (el) {
    var key = el.getAttribute("data-i18n");
    var text = dict[key] || en[key];
    if (text) el.textContent = text;
  });
  document.querySelectorAll("time[datetime]").forEach(function (el) {
    var date = new Date(el.getAttribute("datetime"));
    if (!isNaN(date.getTime())) {
      el.textContent = new Intl.DateTimeFormat(lang, {
        dateStyle: "medium",
        timeStyle: "short"
      }).format(date);
    }
  });
  var html = document.getElementById("givre-html");
  var text = document.getElementById("givre-text");
  if (html && text) {
    var showText = params.get("part") === "text";
    html.hidden = showText;
    text.hidden = !showText;
  }
})();
