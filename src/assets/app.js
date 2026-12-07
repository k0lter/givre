(function () {
  var ROW = 58;
  var I18N = window.givreI18n || {};
  var STAR = '<svg class="icon star" viewBox="0 0 16 16" aria-hidden="true"><path fill="currentColor" d="M8 1.4l1.7 3.5 3.9.6-2.8 2.7.7 3.9L8 10.2 4.5 12.1l.7-3.9L2.4 5.5l3.9-.6z"/></svg>';
  var CLIP = '<svg class="icon" viewBox="0 0 16 16" aria-hidden="true"><path fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" d="M10.2 6.2l-3.6 3.6a1.8 1.8 0 1 1-2.5-2.5l4-4a2.6 2.6 0 0 1 3.7 3.7l-4.1 4.1"/></svg>';
  var FOLDER_ICON = {
    inbox: '<svg class="icon" viewBox="0 0 16 16" aria-hidden="true"><path fill="none" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round" stroke-linecap="round" d="M2.2 6.4h11.6V13H2.2zM2.2 6.4 4.4 3h7.2l2.2 3.4M6.4 9.2h3.2"/></svg>',
    drafts: '<svg class="icon" viewBox="0 0 16 16" aria-hidden="true"><path fill="none" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round" stroke-linecap="round" d="M9.6 2.6 13.4 6.4 5.8 14H2v-3.8zM8.4 3.8l3.8 3.8"/></svg>',
    sent: '<svg class="icon" viewBox="0 0 16 16" aria-hidden="true"><path fill="none" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round" stroke-linecap="round" d="M3.2 12.8 12.8 3.2M6.4 3.2h6.4v6.4"/></svg>',
    archive: '<svg class="icon" viewBox="0 0 16 16" aria-hidden="true"><path fill="none" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round" stroke-linecap="round" d="M2.2 3h11.6v2.4H2.2zM3.2 5.4V13h9.6V5.4M6.2 8.6h3.6"/></svg>',
    junk: '<svg class="icon" viewBox="0 0 16 16" aria-hidden="true"><circle cx="8" cy="8" r="5.2" fill="none" stroke="currentColor" stroke-width="1.4"/><path fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" d="M4.4 4.4l7.2 7.2"/></svg>',
    trash: '<svg class="icon" viewBox="0 0 16 16" aria-hidden="true"><path fill="none" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round" stroke-linecap="round" d="M3 4.2h10M6.2 4.2V2.8h3.6v1.4M4.4 4.2l.7 9h5.8l.7-9M6.6 6.6v4.2M9.4 6.6v4.2"/></svg>'
  };

  var html = document.documentElement;
  var pageSize = Number(html.dataset.pageSize || "0");
  if (!isFinite(pageSize) || pageSize < 0) pageSize = 0;
  var state = {
    tree: null,
    lang: storedLang() || browserLang(),
    theme: stored("givre.theme") || "auto",
    part: "html",
    folder: null,
    messages: [],
    visible: [],
    msg: null,
    page: 0,
    filter: "",
    folderFilter: "",
    started: false,
    booted: document.readyState !== "loading"
  };
  var cache = new Map();
  var waiters = new Map();
  var token = 0;
  var collapsed = new Set();
  var narrowMq = window.matchMedia("(max-width: 800px)");

  function storedLang() {
    var code = stored("givre.lang");
    return code && I18N[code] ? code : "";
  }

  function browserLang() {
    var prefs = navigator.languages && navigator.languages.length
      ? navigator.languages
      : [navigator.language || ""];
    for (var i = 0; i < prefs.length; i++) {
      var tag = String(prefs[i] || "").toLowerCase();
      var primary = tag.split("-")[0];
      if (I18N[primary]) return primary;
      if (I18N[tag]) return tag;
    }
    return "en";
  }

  function t(key) {
    var en = I18N.en || {};
    var pack = I18N[state.lang] || en;
    return pack[key] || en[key] || key;
  }

  function stored(key) {
    try { return localStorage.getItem(key); } catch (err) { return null; }
  }
  function store(key, value) {
    try { localStorage.setItem(key, value); } catch (err) { /* file:// may refuse */ }
  }

  window.givreTree = function (nodes) {
    state.tree = nodes;
    if (state.booted) boot();
  };
  window.givreFolder = function (id, messages) {
    cache.set(id, messages);
    var list = waiters.get(id) || [];
    waiters.delete(id);
    list.forEach(function (resolve) { resolve(messages); });
  };

  document.addEventListener("DOMContentLoaded", function () {
    state.booted = true;
    if (state.tree) boot();
  });

  function boot() {
    if (state.started) return;
    state.started = true;
    restoreWidths();
    bind();
    applyTheme(false);
    applyLang(false);
    renderTree();
    route();
    window.addEventListener("hashchange", function () { route(); });
    narrowMq.addEventListener("change", function () {
      if (narrowMq.matches) {
        document.querySelector(".panes").dataset.pane = state.msg ? "message" : "list";
      }
      updateBack();
    });
  }

  function bind() {
    document.querySelectorAll(".menu").forEach(function (menu) {
      menu.querySelector(".iconbtn").addEventListener("click", function () {
        toggleMenu(menu);
      });
    });
    document.addEventListener("click", function (event) {
      if (!event.target.closest(".menu")) closeMenus();
    });
    document.querySelectorAll("button[data-lang]").forEach(function (button) {
      button.addEventListener("click", function () {
        state.lang = button.dataset.lang;
        applyLang(true);
        closeMenus();
      });
    });
    document.querySelectorAll("button[data-part]").forEach(function (button) {
      button.addEventListener("click", function () {
        state.part = button.dataset.part;
        markPart();
        refreshFrame();
        closeMenus();
      });
    });
    document.querySelectorAll("button[data-theme]").forEach(function (button) {
      button.addEventListener("click", function () {
        state.theme = button.dataset.theme;
        applyTheme(true);
        closeMenus();
      });
    });
    document.getElementById("back").addEventListener("click", function () {
      var panes = document.querySelector(".panes");
      panes.dataset.pane = panes.dataset.pane === "message" ? "list" : "folders";
      updateBack();
    });
    var filter = document.getElementById("filter");
    var filterTimer = 0;
    filter.addEventListener("input", function () {
      clearTimeout(filterTimer);
      filterTimer = setTimeout(function () {
        state.filter = filter.value;
        state.page = 0;
        var matches = filtered();
        var still = matches.some(function (item) { return item.id === state.msg; });
        if (!still && matches[0] && state.folder) {
          location.hash = hashFor(state.folder, matches[0].id);
        } else if (!matches.length) {
          state.msg = null;
          renderList({ keepScroll: false });
          refreshFrame();
        } else {
          renderList({ keepScroll: false });
        }
      }, 80);
    });
    document.getElementById("list").addEventListener("scroll", function () {
      paintWindow();
    });
    document.getElementById("list").addEventListener("click", function (event) {
      var row = event.target.closest(".row");
      if (!row) return;
      location.hash = hashFor(state.folder, row.dataset.id);
    });
    var folderFilter = document.getElementById("folderfilter");
    var folderTimer = 0;
    folderFilter.addEventListener("input", function () {
      clearTimeout(folderTimer);
      folderTimer = setTimeout(function () {
        state.folderFilter = folderFilter.value;
        renderTree();
      }, 80);
    });
    document.getElementById("prev").addEventListener("click", function () { turnPage(-1); });
    document.getElementById("next").addEventListener("click", function () { turnPage(1); });
    document.querySelectorAll(".gutter").forEach(bindGutter);
    document.addEventListener("keydown", onKey);
  }

  function closeMenus() {
    document.querySelectorAll(".menu").forEach(function (menu) {
      menu.querySelector(".pop").hidden = true;
      menu.querySelector(".iconbtn").setAttribute("aria-expanded", "false");
    });
  }

  function toggleMenu(menu) {
    var pop = menu.querySelector(".pop");
    var willOpen = pop.hidden;
    closeMenus();
    if (willOpen) {
      pop.hidden = false;
      menu.querySelector(".iconbtn").setAttribute("aria-expanded", "true");
    }
  }

  function onKey(event) {
    var target = event.target;
    var typing = target && target.closest && target.closest("input, textarea");
    if (event.key === "Escape" && document.querySelector(".pop:not([hidden])")) {
      closeMenus();
      return;
    }
    if (event.key === "/" && !typing) {
      event.preventDefault();
      document.getElementById("filter").focus();
      return;
    }
    if (event.key === "Escape" && event.target === document.getElementById("folderfilter")) {
      var folderFilter = document.getElementById("folderfilter");
      if (folderFilter.value) {
        folderFilter.value = "";
        state.folderFilter = "";
        renderTree();
      } else {
        event.target.blur();
      }
      return;
    }
    if (event.key === "Escape" && event.target === document.getElementById("filter")) {
      if (document.getElementById("filter").value) {
        document.getElementById("filter").value = "";
        state.filter = "";
        state.page = 0;
        renderList({ keepScroll: false });
      } else {
        event.target.blur();
      }
      return;
    }
    if (typing) return;
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      move(event.key === "ArrowDown" ? 1 : -1);
    }
  }

  function move(delta) {
    var all = filtered();
    if (!all.length || !state.folder) return;
    var index = all.findIndex(function (item) { return item.id === state.msg; });
    if (index < 0) index = 0;
    else index = Math.max(0, Math.min(all.length - 1, index + delta));
    location.hash = hashFor(state.folder, all[index].id);
  }

  function turnPage(delta) {
    var all = filtered();
    if (pageSize <= 0 || !all.length) return;
    var pages = Math.max(1, Math.ceil(all.length / pageSize));
    var page = Math.max(0, Math.min(pages - 1, state.page + delta));
    var item = all[page * pageSize];
    if (item) location.hash = hashFor(state.folder, item.id);
  }

  function applyTheme(refresh) {
    if (state.theme !== "light" && state.theme !== "dark") state.theme = "auto";
    html.dataset.theme = state.theme;
    store("givre.theme", state.theme);
    document.querySelectorAll("button[data-theme]").forEach(function (button) {
      button.setAttribute("aria-checked", button.dataset.theme === state.theme ? "true" : "false");
    });
    if (refresh) refreshFrame();
  }

  function applyLang(refresh) {
    if (!I18N[state.lang]) state.lang = "en";
    html.lang = state.lang;
    html.dir = state.lang === "ar" || state.lang === "ur" ? "rtl" : "ltr";
    store("givre.lang", state.lang);
    document.querySelectorAll("[data-i18n]").forEach(function (el) {
      el.textContent = t(el.getAttribute("data-i18n"));
    });
    document.querySelectorAll("[data-i18n-placeholder]").forEach(function (el) {
      el.placeholder = t(el.getAttribute("data-i18n-placeholder"));
    });
    document.querySelectorAll("[data-i18n-label]").forEach(function (el) {
      el.setAttribute("aria-label", t(el.getAttribute("data-i18n-label")));
    });
    document.querySelectorAll("button[data-lang]").forEach(function (button) {
      button.setAttribute("aria-checked", button.dataset.lang === state.lang ? "true" : "false");
    });
    applyTheme(false);
    markPart();
    if (state.tree) renderTree();
    renderList({ keepScroll: true });
    if (refresh) refreshFrame();
  }

  function markPart() {
    document.querySelectorAll("button[data-part]").forEach(function (button) {
      button.setAttribute("aria-checked", button.dataset.part === state.part ? "true" : "false");
    });
  }

  function renderTree() {
    var nav = document.getElementById("folders");
    nav.innerHTML = "";
    var query = fold(state.folderFilter.trim());
    var ul = document.createElement("ul");
    ul.className = "tree";
    var any = false;
    state.tree.forEach(function (node) {
      var item = treeItem(node, node.name, query, false);
      if (item) {
        any = true;
        ul.appendChild(item);
      }
    });
    if (!any) {
      var empty = document.createElement("p");
      empty.className = "empty";
      empty.textContent = t("noFolderMatch");
      nav.appendChild(empty);
      return;
    }
    nav.appendChild(ul);
  }

  // NFD splits é into e plus a mark. Ligatures that do not decompose (œ, æ)
  // and ß stay distinct. Map those explicitly if a search needs them.
  function fold(value) {
    return String(value).toLocaleLowerCase(state.lang).normalize("NFD").replace(/\p{M}/gu, "");
  }

  function folderName(node) {
    return node.root ? t("inbox") : node.name;
  }

  function nameMatches(node, query) {
    return fold(folderName(node)).indexOf(query) !== -1;
  }

  function branchMatches(node, query) {
    if (nameMatches(node, query)) return true;
    var children = node.children || [];
    for (var i = 0; i < children.length; i++) {
      if (branchMatches(children[i], query)) return true;
    }
    return false;
  }

  function treeItem(node, path, query, showAll) {
    var filtering = query.length > 0;
    var matched = filtering && nameMatches(node, query);
    var includeAll = !filtering || showAll || matched;
    if (filtering && !includeAll && !branchMatches(node, query)) return null;
    var open = filtering || !collapsed.has(path);
    var li = document.createElement("li");
    var wrap = document.createElement("div");
    wrap.className = "node";
    if (node.children && node.children.length) {
      var twist = document.createElement("button");
      twist.type = "button";
      twist.className = "twist";
      twist.setAttribute("aria-expanded", open ? "true" : "false");
      twist.addEventListener("click", function () {
        if (state.folderFilter.trim()) return;
        if (collapsed.has(path)) collapsed.delete(path); else collapsed.add(path);
        renderTree();
      });
      wrap.appendChild(twist);
    } else {
      var spacer = document.createElement("span");
      spacer.className = "twistspace";
      wrap.appendChild(spacer);
    }
    var button = document.createElement("button");
    button.type = "button";
    button.className = "folder";
    if (node.id) {
      button.dataset.id = node.id;
      if (node.id === state.folder) button.classList.add("current");
      button.addEventListener("click", function () {
        location.hash = hashFor(node.id, null);
      });
    } else {
      button.disabled = true;
    }
    var label = document.createElement("span");
    label.className = "flabel";
    if (node.kind && FOLDER_ICON[node.kind]) {
      label.insertAdjacentHTML("beforeend", FOLDER_ICON[node.kind]);
    }
    var name = document.createElement("span");
    name.className = "fname";
    name.textContent = node.root ? t("inbox") : node.name;
    label.appendChild(name);
    var count = document.createElement("span");
    count.className = "count" + (node.unread > 0 ? " unread" : "");
    count.textContent = String(node.unread > 0 ? node.unread : node.count);
    button.appendChild(label);
    button.appendChild(count);
    wrap.appendChild(button);
    li.appendChild(wrap);
    if (node.children && node.children.length && open) {
      var ul = document.createElement("ul");
      node.children.forEach(function (child) {
        var item = treeItem(child, path + "/" + child.name, query, includeAll);
        if (item) ul.appendChild(item);
      });
      li.appendChild(ul);
    }
    return li;
  }

  function loadFolder(id) {
    if (cache.has(id)) return Promise.resolve(cache.get(id));
    return new Promise(function (resolve, reject) {
      var list = waiters.get(id);
      if (!list) {
        list = [];
        waiters.set(id, list);
        var script = document.createElement("script");
        script.src = "data/folders/" + encodeURIComponent(id) + ".js";
        script.onerror = function () {
          waiters.delete(id);
          list.forEach(function () {});
          reject(new Error(id));
        };
        document.head.appendChild(script);
      }
      list.push(resolve);
    });
  }

  async function route() {
    var mine = ++token;
    var parsed = parseHash();
    var folder = parsed.folder && findId(state.tree, parsed.folder) ? parsed.folder : firstId(state.tree);
    if (!folder) return;
    var changed = state.folder !== folder;
    if (changed) {
      state.folder = folder;
      state.page = 0;
      state.filter = "";
      document.getElementById("filter").value = "";
      try {
        state.messages = await loadFolder(folder);
      } catch (err) {
        state.messages = [];
        document.getElementById("listmeta").textContent = t("loadError");
      }
      if (mine !== token) return;
    }
    var known = parsed.msg && state.messages.some(function (item) { return item.id === parsed.msg; });
    state.msg = known ? parsed.msg : (state.messages[0] ? state.messages[0].id : null);
    if (pageSize > 0 && state.msg) {
      var index = filtered().findIndex(function (item) { return item.id === state.msg; });
      state.page = index >= 0 ? Math.floor(index / pageSize) : 0;
    }
    var want = hashFor(folder, state.msg);
    if (location.hash !== want) history.replaceState(null, "", want);
    markCurrent();
    renderList({ keepScroll: !changed });
    var index = state.visible.findIndex(function (item) { return item.id === state.msg; });
    if (index >= 0) reveal(index);
    refreshFrame();
    if (narrowMq.matches) {
      document.querySelector(".panes").dataset.pane = parsed.msg && known ? "message" : "list";
    }
    updateBack();
  }

  function markCurrent() {
    document.querySelectorAll(".folder").forEach(function (button) {
      button.classList.toggle("current", button.dataset.id === state.folder);
    });
  }

  function filtered() {
    var query = fold(state.filter.trim());
    if (!query) return state.messages;
    return state.messages.filter(function (item) {
      return fold(item.from + "\n" + item.to + "\n" + item.subject).indexOf(query) !== -1;
    });
  }

  function renderList(options) {
    var all = filtered();
    var slice = all;
    var pages = 1;
    var pager = document.getElementById("pager");
    if (pageSize > 0) {
      pages = Math.max(1, Math.ceil(all.length / pageSize));
      if (state.page >= pages) state.page = pages - 1;
      if (state.page < 0) state.page = 0;
      slice = all.slice(state.page * pageSize, (state.page + 1) * pageSize);
      pager.hidden = pages <= 1 && all.length <= pageSize;
      document.getElementById("pagelabel").textContent = t("page") + " " + (state.page + 1) + " / " + pages;
      document.getElementById("prev").disabled = state.page === 0;
      document.getElementById("next").disabled = state.page >= pages - 1;
    } else {
      pager.hidden = true;
    }
    state.visible = slice;
    var total = state.messages.length;
    var meta = document.getElementById("listmeta");
    if (!meta.textContent || meta.textContent !== t("loadError") || slice.length || total) {
      meta.textContent = all.length === total ? String(total) : all.length + " / " + total;
    }
    var scroller = document.getElementById("list");
    var inner = document.getElementById("listinner");
    if (!options || !options.keepScroll) scroller.scrollTop = 0;
    if (!slice.length) {
      inner.style.height = "auto";
      inner.innerHTML = '<p class="empty">' + esc(total ? t("noMatch") : t("emptyFolder")) + "</p>";
      return;
    }
    inner.style.height = (slice.length * ROW) + "px";
    paintWindow();
  }

  function paintWindow() {
    var slice = state.visible;
    if (!slice.length) return;
    var scroller = document.getElementById("list");
    var view = scroller.clientHeight || 400;
    var start = Math.max(0, Math.floor(scroller.scrollTop / ROW) - 6);
    var end = Math.min(slice.length, Math.ceil((scroller.scrollTop + view) / ROW) + 6);
    var htmlRows = [];
    for (var i = start; i < end; i++) htmlRows.push(rowHtml(slice[i], i));
    document.getElementById("listinner").innerHTML = htmlRows.join("");
  }

  function rowHtml(item, index) {
    var classes = "row";
    if (item.unread) classes += " unread";
    if (item.id === state.msg) classes += " selected";
    var from = shortFrom(item.from) || t("unknown");
    var subject = item.subject || t("noSubject");
    var marks = (item.flag ? STAR : "") + (item.att ? CLIP : "");
    return '<button type="button" class="' + classes + '" data-id="' + esc(item.id) + '" style="top:' + (index * ROW) + 'px">' +
      '<span class="from">' + esc(from) + "</span>" +
      '<span class="date">' + esc(formatDate(item.ts)) + "</span>" +
      '<span class="subj">' + marks + "<span>" + esc(subject) + "</span></span></button>";
  }

  function shortFrom(value) {
    if (!value) return "";
    var lt = value.indexOf("<");
    if (lt > 0) return value.slice(0, lt).trim();
    return value;
  }

  function formatDate(ts) {
    if (ts == null) return "";
    var date = new Date(ts * 1000);
    if (isNaN(date.getTime())) return "";
    var now = new Date();
    if (date.toDateString() === now.toDateString()) {
      return new Intl.DateTimeFormat(state.lang, { timeStyle: "short" }).format(date);
    }
    if (date.getFullYear() === now.getFullYear()) {
      return new Intl.DateTimeFormat(state.lang, { day: "numeric", month: "short" }).format(date);
    }
    return new Intl.DateTimeFormat(state.lang, { day: "numeric", month: "short", year: "numeric" }).format(date);
  }

  function reveal(index) {
    var scroller = document.getElementById("list");
    var top = index * ROW;
    var bottom = top + ROW;
    if (top < scroller.scrollTop) scroller.scrollTop = top;
    else if (bottom > scroller.scrollTop + scroller.clientHeight) {
      scroller.scrollTop = bottom - scroller.clientHeight;
    }
    paintWindow();
  }

  // Same five-character prefix as message_dir. A shorter id is padded with "_".
  function messageSrc(folder, msg, file, params) {
    var shard = msg.slice(0, 5);
    while (shard.length < 5) shard += "_";
    var parts = [folder];
    for (var i = 0; i < shard.length; i++) parts.push(shard.charAt(i));
    parts.push(msg);
    parts.push(file);
    return "m/" + parts.map(encodeURIComponent).join("/") + "?" + params;
  }

  function refreshFrame() {
    var frame = document.getElementById("frame");
    var empty = document.getElementById("emptyread");
    if (!state.folder || !state.msg) {
      frame.hidden = true;
      empty.hidden = false;
      document.title = "Givre";
      return;
    }
    var params = new URLSearchParams({ theme: state.theme, lang: state.lang });
    var src;
    if (state.part === "source") {
      src = messageSrc(state.folder, state.msg, "source.html", params);
    } else {
      params.set("part", state.part);
      src = messageSrc(state.folder, state.msg, "view.html", params);
    }
    frame.hidden = false;
    empty.hidden = true;
    if (frame.getAttribute("src") !== src) frame.src = src;
    var item = state.messages.find(function (entry) { return entry.id === state.msg; });
    document.title = item && item.subject ? item.subject + " — Givre" : "Givre";
  }

  function parseHash() {
    var raw = location.hash.replace(/^#/, "");
    try { raw = decodeURIComponent(raw); } catch (err) { /* keep raw */ }
    var parts = raw.split("/").filter(Boolean);
    return { folder: parts[0] || null, msg: parts[1] || null };
  }

  function hashFor(folder, msg) {
    var hash = "#/" + encodeURIComponent(folder);
    if (msg) hash += "/" + encodeURIComponent(msg);
    return hash;
  }

  function firstId(nodes) {
    for (var i = 0; i < nodes.length; i++) {
      if (nodes[i].id) return nodes[i].id;
      var child = firstId(nodes[i].children || []);
      if (child) return child;
    }
    return null;
  }

  function findId(nodes, id) {
    for (var i = 0; i < nodes.length; i++) {
      if (nodes[i].id === id) return true;
      if (nodes[i].children && findId(nodes[i].children, id)) return true;
    }
    return false;
  }

  function updateBack() {
    var back = document.getElementById("back");
    var pane = document.querySelector(".panes").dataset.pane;
    back.hidden = !narrowMq.matches || pane === "folders";
  }

  function bindGutter(gutter) {
    gutter.addEventListener("pointerdown", function (event) {
      if (narrowMq.matches) return;
      var pane = document.getElementById(gutter.dataset.gutter === "folders" ? "folderpane" : "listpane");
      var startX = event.clientX;
      var startW = pane.getBoundingClientRect().width;
      gutter.setPointerCapture(event.pointerId);
      function move(ev) {
        var width = Math.max(160, Math.min(560, startW + (ev.clientX - startX)));
        pane.style.width = width + "px";
      }
      function up() {
        gutter.removeEventListener("pointermove", move);
        var folders = document.getElementById("folderpane").getBoundingClientRect().width;
        var list = document.getElementById("listpane").getBoundingClientRect().width;
        store("givre.widths", JSON.stringify([Math.round(folders), Math.round(list)]));
      }
      gutter.addEventListener("pointermove", move);
      gutter.addEventListener("pointerup", up, { once: true });
    });
  }

  function restoreWidths() {
    var raw = stored("givre.widths");
    if (!raw) return;
    try {
      var widths = JSON.parse(raw);
      if (widths[0]) document.getElementById("folderpane").style.width = widths[0] + "px";
      if (widths[1]) document.getElementById("listpane").style.width = widths[1] + "px";
    } catch (err) { /* ignore a bad value */ }
  }

  function esc(value) {
    return String(value).replace(/[&<>"']/g, function (ch) {
      return { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[ch];
    });
  }
})();
