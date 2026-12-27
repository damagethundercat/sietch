import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { createServer } from "vite";

const serve = () => createServer({ configFile: false, server: { middlewareMode: true, hmr: false, ws: false }, optimizeDeps: { noDiscovery: true } });
const PROXY = { baseUrl: "http://127.0.0.1:5123", nonce: "n0nce" };

const servers = [];
/** The module inside a fake Tauri webview, and in a plain browser preview. */
let tauri, mock, hosts;
const calls = [];
const listeners = new Map();
/** What the Rust side does with `app.emit`. */
const emit = (event, payload) => [...(listeners.get(event) ?? [])].forEach((fn) => fn({ event, id: 0, payload }));
const hostEvent = (hostId, event, payload) => emit("sietch:host-event", { hostId, event, payload });

before(async () => {
  const [a, b] = await Promise.all([serve(), serve()]);
  servers.push(a, b);
  mock = await b.ssrLoadModule("/src/api.ts");
  hosts = await b.ssrLoadModule("/src/lib/hosts.ts");

  const callbacks = new Map();
  let next = 1;
  globalThis.window = {
    location: { search: "" },
    __TAURI_INTERNALS__: {
      transformCallback: (fn) => (callbacks.set(next, fn), next++),
      unregisterCallback: (id) => callbacks.delete(id),
      convertFileSrc: (path) => `asset://${path}`,
      invoke: async (cmd, args) => {
        if (cmd === "plugin:event|listen") {
          const list = listeners.get(args.event) ?? [];
          listeners.set(args.event, [...list, callbacks.get(args.handler)]);
          return next++;
        }
        calls.push({ cmd, args });
        return cmd === "get_proxy_info" ? PROXY : cmd === "list_hosts" ? [] : null;
      },
    },
    __TAURI_EVENT_PLUGIN_INTERNALS__: { unregisterListener() {} },
  };
  tauri = await a.ssrLoadModule("/src/api.ts");
  assert.equal(tauri.isTauri, true);
  assert.equal(mock.isTauri, false);
});
after(() => Promise.all(servers.map((s) => s.close())));

test("mediaSrc follows the active host while localMediaSrc stays on this device", async () => {
  const path = "D:\\한글 폴더\\a&b.png";
  tauri.setActiveSpaceContext("local", "D:\\space");
  assert.equal(tauri.mediaSrc(path), `asset://${path}`);

  tauri.setActiveSpaceContext("host-1", "D:\\space & co");
  assert.equal(tauri.mediaSrc(path), "", "a remote path must never be read from the local disk");
  assert.deepEqual(await tauri.initProxyInfo(), PROXY);
  const url = new URL(tauri.mediaSrc(path));
  assert.equal(url.origin + url.pathname, "http://127.0.0.1:5123/proxy/n0nce/hosts/host-1/file");
  assert.equal(url.searchParams.get("space"), "D:\\space & co");
  assert.equal(url.searchParams.get("path"), path);
  assert.equal(tauri.localMediaSrc(path), `asset://${path}`);

  await tauri.initProxyInfo();
  assert.equal(calls.filter((c) => c.cmd === "get_proxy_info").length, 1);
  tauri.setActiveSpaceContext("local", "D:\\space");
  assert.equal(tauri.mediaSrc(path), `asset://${path}`);
});

test("commands carry the active host, or the one an API is bound to", async () => {
  const last = () => calls.at(-1);
  tauri.setActiveHostId("host-1");
  await tauri.api.openArtifactExternal("/s", "a");
  assert.deepEqual(last(), { cmd: "open_artifact_external", args: { spaceDir: "/s", artifactId: "a", _hostId: "host-1" } });
  await tauri.api.broadcastActiveSpace("/s");
  assert.equal(last().args.hostId, "host-1");
  await tauri.api.openPanelWindow({ panelId: "agent", title: "t", spaceDir: "/s" });
  assert.equal(last().args.hostId, "host-1");

  const pinned = tauri.apiFor("host-1");
  tauri.setActiveHostId("local");
  await pinned.getBoard("/s");
  assert.equal(last().args._hostId, "host-1");
  await tauri.api.getBoard("/s");
  assert.equal(last().args._hostId, "local");
  await tauri.api.listHosts();
  assert.equal(last().args?._hostId, undefined);
});

test("host events reach subscribers only from the active host", async () => {
  tauri.setActiveHostId("local");
  const boards = [];
  const terminal = [];
  const offBoards = await tauri.onBoardChanged((b) => boards.push(b.title));
  const offTerminal = await tauri.onTerminalData((d) => terminal.push(d.data));
  assert.equal(listeners.get("sietch:host-event").length, 1, "one shared listener");

  hostEvent("local", "sietch:board-changed", { title: "local" });
  hostEvent("host-1", "sietch:board-changed", { title: "remote" });
  assert.deepEqual(boards, ["local"]);
  tauri.setActiveHostId("host-1");
  hostEvent("local", "sietch:board-changed", { title: "late local" });
  hostEvent("host-10", "sietch:board-changed", { title: "other" });
  hostEvent("host-1", "sietch:board-changed", { title: "remote" });
  assert.deepEqual(boards, ["local", "remote"]);
  assert.deepEqual(terminal, []);

  offBoards();
  hostEvent("host-1", "sietch:board-changed", { title: "after off" });
  hostEvent("host-1", "sietch:terminal-data", { id: "t", data: "x" });
  assert.deepEqual(boards, ["local", "remote"]);
  assert.deepEqual(terminal, ["x"]);
  offTerminal();

  const spaces = [];
  await tauri.onSpaceChanged((e) => spaces.push(e.hostId));
  emit("sietch:space-changed", { hostId: "local", spaceDir: "/s" });
  assert.deepEqual(spaces, ["local"], "window events are not filtered here");
});

test("a host switch shows the GPU state from the latest host list", async () => {
  tauri.setActiveHostId("local");
  await tauri.onHostsChanged(() => {});
  const busy = [];
  const off = await tauri.onGpuBusy((e) => busy.push(e.busy));
  emit("sietch:hosts-changed", [{ id: "local", gpuBusy: false }, { id: "host-1", gpuBusy: true }]);
  tauri.setActiveHostId("host-1");
  tauri.setActiveHostId("local");
  assert.deepEqual(busy, [true, false]);
  off();
});

test("preview: pairing adds a host with its own Spaces", async () => {
  const { api } = mock;
  const seen = [];
  await mock.onHostsChanged((list) => seen.push(list.length));
  const [local, ...rest] = await api.listHosts();
  assert.equal(local.id, "local");
  assert.equal(local.isLocal, true);
  assert.equal(rest.length, 0);

  await assert.rejects(api.createPairingOffer(300));
  await api.setRemoteAccess({ enabled: true, port: 4790 });
  const { offerUri } = await api.createPairingOffer(300);
  assert.match(offerUri, /^sietch:\/\/pair#offer=/);

  await assert.rejects(api.pairRemoteHost("https://example.com"));
  await assert.rejects(api.pairRemoteHost("sietch://pair#offer=%%%"));
  const host = await api.pairRemoteHost(offerUri, "작업실 PC");
  assert.equal(host.name, "작업실 PC");
  assert.equal(host.status, "online");
  assert.deepEqual((await api.listHosts()).map((h) => h.id), ["local", host.id]);
  assert.equal(seen.at(-1), 2);

  const remote = await api.listHostSpaces(host.id);
  const localDirs = new Set((await api.listHostSpaces("local")).map((s) => s.spaceDir));
  assert.ok(remote.length > 0);
  mock.setActiveHostId(host.id);
  assert.equal((await api.openSpace(remote[0].spaceDir)).title, remote[0].title);
  assert.equal((await api.listSpaces()).length, remote.length);
  mock.setActiveHostId("local");
  assert.equal((await api.listSpaces()).length, localDirs.size);

  assert.equal((await api.renameRemoteHost(host.id, "새 이름")).name, "새 이름");
  await api.removeRemoteHost(host.id);
  assert.deepEqual((await api.listHosts()).map((h) => h.id), ["local"]);
});

test("a pairing code is checked before it is sent", () => {
  const offer = { v: 1, serverId: "s", name: "작업실", platform: "macos", daemonPubKey: "k", directUrls: ["ws://10.0.0.2:4790/ws/remote"], pairingToken: "t", expiresAt: new Date(1000).toISOString() };
  const uri = hosts.formatPairingOffer(offer);
  assert.equal(hosts.parsePairingOffer(`  ${uri}\n`, 0).name, "작업실");
  assert.throws(() => hosts.parsePairingOffer(uri, 1000), /만료/);
  assert.throws(() => hosts.parsePairingOffer(uri.slice(0, -9), 0), /손상/);
  assert.throws(() => hosts.parsePairingOffer(hosts.formatPairingOffer({ ...offer, pairingToken: "" }), 0), /손상/);
});

test("a pairing code needs a direct address or a relay", async () => {
  const offer = { v: 1, serverId: "relay-host", name: "작업실", platform: "linux", daemonPubKey: "k", directUrls: [], pairingToken: "t", expiresAt: new Date(Date.now() + 60_000).toISOString() };
  const parse = (patch) => hosts.parsePairingOffer(hosts.formatPairingOffer({ ...offer, ...patch }));
  for (const relayUrl of ["wss://relay.example.com", "ws://10.0.0.5:8787"]) {
    const parsed = parse({ relayUrl });
    assert.equal(parsed.relayUrl, relayUrl);
    assert.deepEqual(parsed.directUrls, []);
  }
  assert.equal(parse({ directUrls: ["ws://10.0.0.2:4790/ws/remote"], relayUrl: null }).relayUrl, undefined);

  for (const relayUrl of [undefined, null, ""]) assert.throws(() => parse({ relayUrl }), /주소가 없습니다/);
  for (const relayUrl of ["https://relay.example.com", "relay.example.com", "wss://", "wss://relay.example.com?x=1", "wss://user@relay.example.com"])
    assert.throws(() => parse({ relayUrl }), /올바르지 않습니다/);
  assert.throws(() => parse({ directUrls: ["http://10.0.0.2"] }), /올바르지 않습니다/);

  const host = await mock.api.pairRemoteHost(hosts.formatPairingOffer({ ...offer, relayUrl: "wss://relay.example.com" }));
  assert.equal(host.transport, "relay");
  assert.equal(host.relayUrl, "wss://relay.example.com");
  assert.deepEqual(host.directUrls, []);
  await mock.api.removeRemoteHost(host.id);
});

test("preview: relay settings keep the secret write-only", async () => {
  const { api } = mock;
  const relayUrl = "wss://relay.example.com";
  let status = await api.setRemoteAccess({ enabled: false, relayUrl, relaySecret: "hunter2" });
  assert.equal(status.relayConnected, false);
  assert.equal(status.relaySecretConfigured, true);
  assert.ok(!JSON.stringify(status).includes("hunter2"));

  status = await api.setRemoteAccess({ enabled: true });
  assert.equal(status.relayUrl, relayUrl, "left out means unchanged");
  assert.equal(status.relayConnected, true);
  assert.equal(status.relaySecretConfigured, true);
  const parsed = hosts.parsePairingOffer((await api.createPairingOffer()).offerUri);
  assert.equal(parsed.relayUrl, relayUrl);
  assert.ok(parsed.directUrls.length > 0);

  status = await api.setRemoteAccess({ enabled: true, relaySecret: "" });
  assert.equal(status.relaySecretConfigured, false);
  assert.equal(status.relayConnected, true);
  await assert.rejects(api.setRemoteAccess({ enabled: true, relayUrl: "https://relay.example.com" }));
  status = await api.setRemoteAccess({ enabled: true, relayUrl: null });
  assert.equal(status.relayConnected, false);
  assert.deepEqual(await api.getRemoteDaemonStatus(), status);
});
