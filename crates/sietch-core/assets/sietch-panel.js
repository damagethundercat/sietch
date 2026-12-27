// Sietch Plugin Tile SDK v2
(() => {
  "use strict";
  let nextId = 0;

  function connect({ timeoutMs = 300000 } = {}) {
    const host = window.parent;
    const referrer = document.referrer && new URL(document.referrer);
    let origin = referrer && /^https?:$/.test(referrer.protocol) ? referrer.origin : "*";
    let context = null;
    const pending = new Map();
    const listeners = new Map();

    function subscribe(type, callback) {
      if (!listeners.has(type)) listeners.set(type, new Set());
      const set = listeners.get(type);
      set.add(callback);
      return () => set.delete(callback);
    }

    function send(type, fields) {
      if (origin === "*" && type !== "ready") throw new Error("Waiting for Sietch context");
      host.postMessage({ ...fields, type: "sietch:" + type }, origin);
    }

    function request(type, fields) {
      return new Promise((resolve, reject) => {
        const requestId = "panel-" + (++nextId);
        const timer = setTimeout(() => {
          pending.delete(requestId);
          reject(new Error(type + " timed out"));
        }, timeoutMs);
        pending.set(requestId, { resolve, reject, timer });
        try {
          send(type, { ...fields, requestId });
        } catch (error) {
          pending.delete(requestId);
          clearTimeout(timer);
          reject(error);
        }
      });
    }

    window.addEventListener("message", event => {
      if (event.source !== host || !event.origin || event.origin === "null" ||
          (origin !== "*" && event.origin !== origin)) return;
      const msg = event.data;
      if (!msg || typeof msg.type !== "string" || !msg.type.startsWith("sietch:")) return;
      const type = msg.type.slice(7);
      if (type === "context") {
        if (msg.sdkVersion !== 2 || typeof msg.spaceDir !== "string" || !msg.spaceDir ||
            !msg.plugin || typeof msg.plugin.id !== "string" || !msg.plugin.id) return;
        origin = event.origin;
        const root = document.documentElement;
        for (const key of Object.keys(context?.cssVars || {})) {
          if (key.startsWith("--") && !(key in (msg.cssVars || {}))) root.style.removeProperty(key);
        }
        for (const [key, value] of Object.entries(msg.cssVars || {})) {
          if (key.startsWith("--")) root.style.setProperty(key, value);
        }
        root.dataset.theme = msg.theme;
        context = msg;
      } else if (!context) {
        return;
      } else if (type === "response") {
        const task = pending.get(msg.requestId);
        if (!task) return;
        pending.delete(msg.requestId);
        clearTimeout(task.timer);
        if (msg.ok === true) task.resolve(msg.result);
        else task.reject(Object.assign(new Error(msg.error || "Request failed"), { toasted: msg.toasted === true }));
        return;
      }
      const payload = type === "progress" ? msg.event : type === "docChanged" ? msg.doc : msg;
      for (const fn of listeners.get(type) || []) fn(payload);
    });

    async function upload(snapshot, blob, meta) {
      const url = context?.urls?.[snapshot ? "snapshotUrl" : "commitUrl"];
      if (!url || new URL(url, location.href).origin !== location.origin) {
        throw new Error("Missing or invalid Sietch upload URL");
      }
      const parts = location.pathname.split("/");
      const ui = parts.indexOf("plugin-ui");
      const panelId = ui >= 0 ? decodeURIComponent(parts[ui + 3] || "") : "";
      const info = {
        ...meta, panelId, spaceDir: context.spaceDir, pluginId: context.plugin.id
      };
      const controller = new AbortController();
      const timer = setTimeout(() => controller.abort(), timeoutMs);
      try {
        const response = await fetch(url, {
          method: "POST", body: blob, signal: controller.signal, redirect: "error",
          headers: {
            "Content-Type": snapshot ? "image/png" : blob.type,
            "X-Sietch-Meta": encodeURIComponent(JSON.stringify(info))
          }
        });
        if (!response.ok) throw new Error("Upload failed (HTTP " + response.status + ")");
        return await response.json();
      } finally {
        clearTimeout(timer);
      }
    }

    window.addEventListener("keydown", event => {
      const { key, code, altKey, shiftKey, ctrlKey, metaKey, target } = event;
      if (!context) return;
      const palette = (ctrlKey || metaKey) && !altKey && !shiftKey && code === "KeyK";
      const tiling = altKey && !ctrlKey && !metaKey && /^(Arrow(Up|Down|Left|Right)|KeyZ|KeyS|Digit[1-9]|Backquote)$/.test(code);
      if (!palette && !tiling) return;
      if (code.startsWith("Arrow") && (target?.isContentEditable ||
          target?.closest?.("input, textarea, select, [role=textbox]"))) return;
      event.preventDefault();
      send("keydown", { key, code, altKey, shiftKey, ctrlKey, metaKey });
    }, true);

    send("ready");
    return {
      controls,
      getContext: () => context,
      onContext: fn => subscribe("context", fn),
      onProgress: fn => subscribe("progress", fn),
      onDocChanged: fn => subscribe("docChanged", fn),
      onLifecycle: fn => subscribe("lifecycle", fn),
      onSnapshotRequest: fn => subscribe("snapshotRequest", fn),
      onOpenDoc: fn => subscribe("openDoc", fn),
      resizeWidget: width => host.postMessage({ type: "sietch:widgetResize", width }, origin),
      togglePopover: open => host.postMessage({ type: "sietch:widgetTogglePopover", open }, origin),
      action: (action, params) => request("action", { action, params }),
      generate: (generatorId, prompt, { referenceIds, params } = {}) =>
        request("generate", { generatorId, prompt, referenceIds, params }),
      cancel: jobId => request("cancel", { jobId }),
      storageGet: (key, scope) => request("storageGet", { key, scope }),
      storageSet: (key, value, scope) => request("storageSet", { key, value, scope }),
      docList: () => request("docList"),
      docRead: path => request("docRead", { path }),
      docWrite: (path, content, expectedRevision) => request("docWrite", { path, content, expectedRevision }),
      commit: (blob, meta) => upload(false, blob, meta),
      snapshot: (blob, meta) => upload(true, blob, meta),
      diagnostics: report => send("diagnostics", report),
      toast: (message, kind = "info") => send("toast", { message, kind }),
      focusArtifact: artifactId => send("focusArtifact", { artifactId })
    };
  }

  const clean = value => typeof value === "string" ? value.trim() : "";
  const hex = value => /^#[0-9a-f]{6}$/i.test(clean(value)) ? clean(value).toLowerCase() : "";
  const copy = value => Array.isArray(value) ? [...value] : value;

  function bounded(spec, number) {
    const { min, max, step } = spec;
    const clamped = Math.max(min, Math.min(max, number));
    const snapped = min + Math.round((clamped - min) / step) * step;
    return Math.max(min, Math.min(max, Number(snapped.toPrecision(14))));
  }

  function checked(spec, value) {
    switch (spec.type) {
      case "range": return Number.isFinite(value) ? bounded(spec, value) : spec.default;
      case "xy": return Array.isArray(value) && value.length === 2 && value.every(Number.isFinite)
        ? value.map(n => bounded(spec, n)) : copy(spec.default);
      case "toggle": return typeof value === "boolean" ? value : spec.default;
      case "select": return spec.options.some(o => o.value === value) ? value : spec.default;
      case "color": return hex(value) || spec.default;
    }
  }

  function normalize(input) {
    const list = Array.isArray(input) ? input : input?.controls;
    if (!Array.isArray(list)) return [];
    const seen = new Set();
    const result = [];
    for (const item of list) {
      const id = clean(item?.id);
      if (!id || seen.has(id)) continue;
      const type = item.type === "slider" ? "range" : item.type;
      const spec = { id, label: clean(item.label) || id, type };
      if (clean(item.group)) spec.group = clean(item.group);
      switch (type) {
        case "range":
        case "xy": {
          spec.min = Number.isFinite(item.min) ? item.min : 0;
          spec.max = Number.isFinite(item.max) ? item.max : 1;
          if (spec.max <= spec.min || !Number.isFinite(spec.max - spec.min)) continue;
          spec.step = Number.isFinite(item.step) && item.step > 0 ? item.step : 0.01;
          if (!Number.isFinite((spec.max - spec.min) / spec.step)) continue;
          if (clean(item.unit)) spec.unit = clean(item.unit);
          const mid = bounded(spec, spec.min + (spec.max - spec.min) / 2);
          spec.default = item.type === "xy" ? [mid, mid] : spec.min;
          break;
        }
        case "select": {
          if (!Array.isArray(item.options)) continue;
          const options = new Map();
          for (const option of item.options) {
            const value = typeof option === "string" ? option : option?.value;
            if (typeof value === "string" && !options.has(value)) {
              options.set(value, { value, label: clean(option?.label) || value });
            }
          }
          spec.options = [...options.values()];
          if (!spec.options.length) continue;
          spec.default = spec.options[0].value;
          break;
        }
        case "toggle": spec.default = false; break;
        case "color": spec.default = "#ffffff"; break;
        case "action": break;
        default: continue;
      }
      if (spec.type !== "action") spec.default = checked(spec, item.default);
      result.push(spec);
      seen.add(id);
    }
    return result;
  }

  function parseShaderPragmas(source) {
    const specs = [];
    const types = { float: "range", bool: "toggle", vec2: "xy", vec3: "color" };
    for (const line of clean(source).split(/\r?\n/)) {
      const match = line.match(/^\s*\/\/\s*@uniform\s+(float|bool|vec2|vec3)\s+(\w+)\s*=\s*(.*)$/);
      if (!match) continue;
      const [, kind, id, tail] = match;
      const spec = { id, type: types[kind] };
      const raw = tail.replace(/\b(step|unit|group)\s*=\s*(?:"([^"]*)"|([^\s"]+))|"([^"]*)"|\[([^,\]]+),([^\]]+)\]/g,
        (_, key, quoted, token, label, min, max) => {
          if (key) spec[key] = key === "step" ? Number(quoted ?? token) : quoted ?? token;
          else if (label !== undefined) spec.label = label;
          else Object.assign(spec, { min: Number(min), max: Number(max) });
          return "";
        }).trim();
      if (kind === "bool" && /^(true|false)$/.test(raw)) spec.default = raw === "true";
      else if (kind === "vec3" && hex(raw)) spec.default = hex(raw);
      else {
        const parts = raw.split(",").map(v => v.trim() ? Number(v) : NaN);
        if (!parts.every(Number.isFinite)) continue;
        if (kind === "float" && parts.length === 1) spec.default = parts[0];
        else if (kind === "vec2" && parts.length === 2) spec.default = parts;
        else if (kind === "vec3" && parts.length === 3) {
          spec.default = "#" + parts.map(v =>
            Math.round(Math.max(0, Math.min(1, v)) * 255).toString(16).padStart(2, "0")).join("");
        } else continue;
      }
      specs.push(spec);
    }
    return normalize(specs);
  }

  function element(parent, tag, name, text) {
    const el = document.createElement(tag);
    el.className = "sietch-controls-" + name;
    if (tag === "button") el.type = "button";
    if (text !== undefined) el.textContent = text;
    parent.append(el);
    return el;
  }

  function renderControl(parent, spec, change, onAction) {
    const row = element(parent, "div", "row");
    const { type, label, id, min, max, step } = spec;
    if (type === "action") {
      element(row, "button", "action", label).onclick = () => onAction?.(id, spec);
      return;
    }
    const caption = element(row, "span", "label", label);
    const field = element(row, "div", "field");
    const widget = tag => {
      const el = element(field, tag, type);
      el.setAttribute("aria-label", label);
      return el;
    };
    if (type === "range") {
      caption.ondblclick = () => change(spec.default);
      const slider = widget("input");
      Object.assign(slider, { type, min, max, step });
      const readout = element(field, "span", "value");
      slider.oninput = () => change(Number(slider.value));
      return value => {
        slider.value = value;
        readout.textContent = value + (spec.unit || "");
      };
    }
    if (type === "toggle") {
      const button = widget("button");
      button.setAttribute("role", "switch");
      button.onclick = () => change(button.getAttribute("aria-checked") !== "true");
      return value => button.setAttribute("aria-checked", String(value));
    }
    if (type === "color") {
      const button = widget("button");
      const input = element(field, "input", "picker");
      input.type = "color";
      input.hidden = true;
      button.onclick = () => input.click();
      input.oninput = () => change(input.value);
      return value => {
        input.value = button.textContent = value;
        button.style.setProperty("--swatch", value);
      };
    }
    if (type === "select") {
      const popup = spec.options.length > 4;
      const trigger = popup && widget("button");
      const list = element(field, "div", popup ? "menu" : "segments");
      list.setAttribute("role", "group");
      list.setAttribute("aria-label", label);
      function open(flag) {
        list.hidden = !flag;
        trigger.setAttribute("aria-expanded", String(flag));
        if (list.showPopover) {
          if (flag) {
            const rect = trigger.getBoundingClientRect();
            const above = rect.top > innerHeight - rect.bottom;
            Object.assign(list.style, {
              left: rect.left + "px", width: rect.width + "px",
              top: above ? "auto" : rect.bottom + "px",
              bottom: above ? innerHeight - rect.top + "px" : "auto",
              maxHeight: Math.min(150, above ? rect.top : innerHeight - rect.bottom) + "px"
            });
            list.showPopover();
          } else if (list.matches(":popover-open")) list.hidePopover();
        }
        if (flag) list.querySelector('[aria-pressed="true"]').focus();
      }
      if (popup) {
        list.popover = "manual";
        open(false);
        // WebKit does not focus buttons on pointer clicks by default.
        field.onpointerdown = event => event.target.closest("button")?.focus();
        trigger.onclick = () => open(list.hidden);
        field.onfocusout = event => {
          if (!field.contains(event.relatedTarget)) open(false);
        };
        field.onkeydown = event => {
          if (event.key === "Escape") { open(false); trigger.focus(); }
        };
      }
      const buttons = spec.options.map(option => {
        const button = element(list, "button", "option", option.label);
        button.onclick = () => {
          if (popup) { open(false); trigger.focus(); }
          change(option.value);
        };
        return button;
      });
      return value => buttons.forEach((button, i) => {
        const selected = spec.options[i].value === value;
        button.setAttribute("aria-pressed", String(selected));
        if (selected && popup) trigger.textContent = button.textContent + " ⌄";
      });
    }
    const pad = widget("div");
    pad.tabIndex = 0;
    pad.setAttribute("role", "group");
    let current;
    function drag(event) {
      const rect = pad.getBoundingClientRect();
      change([min + (event.clientX - rect.left) / rect.width * (max - min),
        min + (event.clientY - rect.top) / rect.height * (max - min)]);
    }
    pad.onpointerdown = event => {
      if (event.button !== 0) return;
      pad.setPointerCapture(event.pointerId);
      drag(event);
    };
    pad.onpointermove = event => { if (pad.hasPointerCapture(event.pointerId)) drag(event); };
    pad.onkeydown = event => {
      if (event.altKey || !/^Arrow(Left|Right|Up|Down)$/.test(event.key)) return;
      event.preventDefault();
      const next = [...current];
      next[/Left|Right/.test(event.key) ? 0 : 1] += /Left|Up/.test(event.key) ? -step : step;
      change(next);
    };
    return value => {
      current = value;
      pad.setAttribute("aria-label", label + " " + value.join(", "));
      value.forEach((n, i) => pad.style.setProperty(i ? "--y" : "--x", (n - min) / (max - min) * 100 + "%"));
    };
  }

  function mount(container, options = {}) {
    let specs, header, body, collapsed = !!options.collapsed;
    const values = new Map();
    const refresh = new Map();
    const getValues = () => Object.fromEntries(Array.from(values, ([id, v]) => [id, copy(v)]));

    function assign(spec, value) {
      const next = checked(spec, value);
      values.set(spec.id, next);
      refresh.get(spec.id)(next);
      return copy(next);
    }
    function setValues(next) {
      for (const spec of specs) {
        if (spec.type !== "action" && next && Object.hasOwn(next, spec.id)) assign(spec, next[spec.id]);
      }
    }
    function setCollapsed(flag) {
      collapsed = !!flag;
      if (!body) return;
      body.hidden = collapsed;
      header.setAttribute("aria-expanded", String(!collapsed));
    }
    function update(input, next) {
      specs = normalize(input);
      values.clear();
      refresh.clear();
      header = body = null;
      container.replaceChildren();
      container.hidden = !specs.length;
      if (!specs.length) return;

      const tray = element(container, "section", "tray");
      const bar = element(tray, "div", "header");
      header = element(bar, "button", "title", options.title || "Controls");
      element(header, "span", "count", String(specs.length));
      header.onclick = () => setCollapsed(!collapsed);
      const reset = element(bar, "button", "reset", "Reset");
      reset.disabled = specs.every(s => s.type === "action");
      reset.onclick = () => {
        for (const spec of specs) if (spec.type !== "action") assign(spec, spec.default);
        options.onReset?.(getValues());
      };
      body = element(tray, "div", "body");
      setCollapsed(collapsed);
      const groups = new Map();
      for (const spec of specs) {
        if (!groups.has(spec.group)) {
          const group = element(body, "div", "group");
          if (spec.group) element(group, "div", "heading", spec.group);
          groups.set(spec.group, group);
        }
        const change = value => {
          const nextValue = assign(spec, value);
          options.onChange?.(spec.id, nextValue, spec);
        };
        const render = renderControl(groups.get(spec.group), spec, change, options.onAction);
        if (render) {
          refresh.set(spec.id, render);
          assign(spec, spec.default);
        }
      }
      setValues(next);
    }
    update(options.specs, options.values);
    return { update, setValues, setCollapsed, getValues, destroy: () => update([]) };
  }

  const controls = { normalize, parseShaderPragmas, mount };
  window.SietchPanel = { connect, controls };
})();
