"use strict";
const $ = (id) => document.getElementById(id);
const MIDJOURNEY_URL = "https://www.midjourney.com/imagine";

function showError(text) {
  $("error").textContent = text || "";
  $("error").hidden = !text;
}
function show({ state, connected, needsToken, error }) {
  $("status").textContent = connected ? "연결됨" : needsToken ? "토큰 확인 필요" : "연결 안 됨";
  $("dot").dataset.on = String(!!connected);
  $("queued").textContent = connected ? `대기 프롬프트 ${state?.queuedCount ?? 0}개` : "";
  showError(connected ? "" : error);
}
async function ask(message) {
  const result = await chrome.runtime.sendMessage(message);
  if (!result?.ok) throw new Error(result?.error || "확장을 다시 로드하세요.");
  return result;
}

$("form").onsubmit = async (event) => {
  event.preventDefault();
  $("save").disabled = true;
  $("save").textContent = "연결 중";
  try {
    const result = await ask({ type: "SIETCH_SAVE_SETTINGS", bridgeUrl: $("bridgeUrl").value, token: $("token").value });
    $("bridgeUrl").value = result.settings.bridgeUrl;
    show(result);
  } catch (error) {
    showError(error.message);
  } finally {
    $("save").disabled = false;
    $("save").textContent = "저장 및 연결";
  }
};
$("overlay").onclick = async () => {
  const on = $("overlay").getAttribute("aria-checked") !== "true";
  $("overlay").setAttribute("aria-checked", String(on));
  try {
    await ask({ type: "SIETCH_SAVE_SETTINGS", overlayEnabled: on });
  } catch (error) {
    $("overlay").setAttribute("aria-checked", String(!on));
    showError(error.message);
  }
};
$("open").onclick = async () => {
  const [tab] = await chrome.tabs.query({ url: MJ.TAB_URLS });
  if (tab) {
    await chrome.tabs.update(tab.id, { active: true });
    await chrome.windows.update(tab.windowId, { focused: true });
  } else {
    await chrome.tabs.create({ url: MIDJOURNEY_URL });
  }
  window.close();
};
chrome.runtime.onMessage.addListener((message) => {
  if (message?.type === "SIETCH_STATE") show(message);
  return false;
});

// Read directly, so a slow bridge never overwrites what the user is typing.
chrome.storage.local.get(["bridgeUrl", "token", "overlayEnabled"]).then((stored) => {
  $("bridgeUrl").value = stored.bridgeUrl || $("bridgeUrl").placeholder;
  $("token").value = stored.token || "";
  $("overlay").setAttribute("aria-checked", String(stored.overlayEnabled !== false));
});
ask({ type: "SIETCH_GET_STATE" }).then(show, (error) => show({ connected: false, error: error.message }));
