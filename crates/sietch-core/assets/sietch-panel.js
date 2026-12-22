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
      const info = {
        panelId: decodeURIComponent(location.pathname.split("/")[4] || ""),
        ...meta, spaceDir: context.spaceDir, pluginId: context.plugin.id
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
      if (!altKey || !context || !/^(Arrow(Up|Down|Left|Right)|KeyZ|Digit[1-9]|Backquote)$/.test(code)) return;
      if (code.startsWith("Arrow") && (target?.isContentEditable ||
          target?.closest?.("input, textarea, select, [role=textbox]"))) return;
      event.preventDefault();
      send("keydown", { key, code, altKey, shiftKey, ctrlKey, metaKey });
    }, true);

    send("ready");
    return {
      getContext: () => context,
      onContext: fn => subscribe("context", fn),
      onProgress: fn => subscribe("progress", fn),
      onDocChanged: fn => subscribe("docChanged", fn),
      onLifecycle: fn => subscribe("lifecycle", fn),
      onSnapshotRequest: fn => subscribe("snapshotRequest", fn),
      onOpenDoc: fn => subscribe("openDoc", fn),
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

  window.SietchPanel = { connect };
})();
