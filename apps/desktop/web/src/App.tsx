import { getCurrentWebview } from "@tauri-apps/api/webview";
import { Check, ChevronDown, FolderOpen, Loader2, PanelRight, Plus, Settings, Upload } from "lucide-react";
import { useCallback, useEffect, useRef, useState, type PointerEvent as RPointerEvent } from "react";
import { useAgentSession } from "./agentSession";
import { api, blobToBase64, errorText, isTauri, mediaKindForMime, onAgentEvent, onBoardChanged, pickFolder, pickMediaFiles } from "./api";
import { AgentPanel, type AgentPanelHandle } from "./components/AgentPanel";
import { InfiniteCanvas, type CanvasHandle } from "./components/InfiniteCanvas";
import { LightboxModal } from "./components/LightboxModal";
import { MaskEditorModal } from "./components/MaskEditorModal";
import { SettingsModal } from "./components/SettingsModal";
import type { AppSettings, CanvasArtifact, SelectionSnapshot, SpaceBoard, SpaceSummary } from "./types";

const LS_LAST_SPACE = "sietch.lastSpaceDir";
const LS_AGENT_W = "sietch.agentWidth";
const LS_AGENT_OPEN = "sietch.agentOpen";
const DEFAULT_SPACE_TITLE = "첫 번째 Sietch";
const EMPTY_SEL: SelectionSnapshot = { artifactIds: [], noteIds: [] };

interface Toast {
  id: number;
  msg: string;
  kind: "info" | "error";
}

function sameSel(a: SelectionSnapshot, b: SelectionSnapshot) {
  return a.artifactIds.join() === b.artifactIds.join() && a.noteIds.join() === b.noteIds.join();
}

export default function App() {
  const [settings, setSettings] = useState<AppSettings | null>(null);
  const [spaces, setSpaces] = useState<SpaceSummary[]>([]);
  const [board, setBoardState] = useState<SpaceBoard | null>(null);
  const boardRef = useRef<SpaceBoard | null>(null);
  boardRef.current = board;
  const [selection, setSelectionState] = useState<SelectionSnapshot>(EMPTY_SEL);
  const [booting, setBooting] = useState(true);
  const [bootError, setBootError] = useState<string | null>(null);

  const [agentOpen, setAgentOpen] = useState(() => localStorage.getItem(LS_AGENT_OPEN) !== "0");
  const [agentWidth, setAgentWidth] = useState(() => Number(localStorage.getItem(LS_AGENT_W)) || 380);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [maskFor, setMaskFor] = useState<string | null>(null);
  const [lightboxFor, setLightboxFor] = useState<string | null>(null);
  const [spaceMenuOpen, setSpaceMenuOpen] = useState(false);
  const [newSpaceOpen, setNewSpaceOpen] = useState(false);
  const [renaming, setRenaming] = useState(false);
  const [dropActive, setDropActive] = useState(false);
  const [toasts, setToasts] = useState<Toast[]>([]);

  const canvasRef = useRef<CanvasHandle>(null);
  const agentRef = useRef<AgentPanelHandle>(null);
  const fileInputRef = useRef<HTMLInputElement>(null);
  const importAtRef = useRef<{ x: number; y: number } | undefined>(undefined);
  const session = useAgentSession();

  // ------------------------------------------------------------------ helpers

  const toast = useCallback((msg: string, kind: "info" | "error" = "info") => {
    const id = Date.now() + Math.random();
    setToasts((t) => [...t.slice(-3), { id, msg, kind }]);
    window.setTimeout(() => setToasts((t) => t.filter((x) => x.id !== id)), kind === "error" ? 6000 : 2800);
  }, []);

  const setBoard = useCallback((fn: (b: SpaceBoard) => SpaceBoard) => {
    setBoardState((b) => (b ? fn(b) : b));
  }, []);

  const setSelection = useCallback((s: SelectionSnapshot) => {
    setSelectionState((prev) => (sameSel(prev, s) ? prev : s));
  }, []);

  const refreshSpaces = useCallback(() => {
    api.listSpaces().then(setSpaces, () => {});
  }, []);

  const activate = useCallback(
    (b: SpaceBoard) => {
      setBoardState(b);
      setSelectionState(EMPTY_SEL);
      localStorage.setItem(LS_LAST_SPACE, b.spaceDir);
      refreshSpaces();
    },
    [refreshSpaces],
  );

  const openSpace = useCallback(
    async (spaceDir: string) => {
      try {
        activate(await api.openSpace(spaceDir));
        session.reset();
      } catch (err) {
        toast(`Space를 열지 못했습니다: ${errorText(err)}`, "error");
      }
    },
    [activate, session, toast],
  );

  const createSpace = useCallback(
    async (title: string) => {
      try {
        activate(await api.createSpace(title));
        session.reset();
      } catch (err) {
        toast(`Space를 만들지 못했습니다: ${errorText(err)}`, "error");
      }
    },
    [activate, session, toast],
  );

  // ------------------------------------------------------------------ boot

  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        const [s, list] = await Promise.all([api.getSettings(), api.listSpaces()]);
        if (cancelled) return;
        setSettings(s);
        setSpaces(list);
        const last = localStorage.getItem(LS_LAST_SPACE);
        const target = list.find((x) => x.spaceDir === last) ?? list[0];
        let b: SpaceBoard;
        if (target) {
          try {
            b = await api.openSpace(target.spaceDir);
          } catch {
            b = list.length > 1 ? await api.openSpace(list.find((x) => x !== target)!.spaceDir) : await api.createSpace(DEFAULT_SPACE_TITLE);
          }
        } else {
          b = await api.createSpace(DEFAULT_SPACE_TITLE);
        }
        if (cancelled) return;
        activate(b);
      } catch (err) {
        if (!cancelled) setBootError(errorText(err));
      } finally {
        if (!cancelled) setBooting(false);
      }
    })();
    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // ------------------------------------------------------------------ live events

  useEffect(() => {
    let un1: (() => void) | undefined;
    let un2: (() => void) | undefined;
    let disposed = false;
    onBoardChanged((b) => {
      const cur = boardRef.current;
      if (!cur || b.spaceDir !== cur.spaceDir) {
        refreshSpaces();
        return;
      }
      setBoardState(b);
      setSelectionState((s) => {
        const a = new Set(b.artifacts.map((x) => x.id));
        const n = new Set(b.notes.map((x) => x.id));
        const next = { artifactIds: s.artifactIds.filter((id) => a.has(id)), noteIds: s.noteIds.filter((id) => n.has(id)) };
        return sameSel(s, next) ? s : next;
      });
    }).then((u) => (disposed ? u() : (un1 = u)));
    onAgentEvent((e) => session.handleEvent(e)).then((u) => (disposed ? u() : (un2 = u)));
    return () => {
      disposed = true;
      un1?.();
      un2?.();
    };
  }, [refreshSpaces, session.handleEvent]); // eslint-disable-line react-hooks/exhaustive-deps

  // Sync selection to backend (agent context).
  const spaceDir = board?.spaceDir;
  useEffect(() => {
    if (!spaceDir) return;
    api.syncSelection(spaceDir, selection).catch(() => {});
  }, [spaceDir, selection]);

  // ------------------------------------------------------------------ import (dialog / drop / paste)

  const importBlobs = useCallback(
    async (files: { blob: Blob; name: string }[], at?: { x: number; y: number }) => {
      const b = boardRef.current;
      if (!b || !files.length) return;
      const imported: CanvasArtifact[] = [];
      for (let i = 0; i < files.length; i++) {
        const { blob, name } = files[i];
        const mime = blob.type || "application/octet-stream";
        if (!mime.startsWith("image/") && !mime.startsWith("video/")) continue;
        try {
          const a = await api.importBytes({
            spaceDir: b.spaceDir,
            filename: name,
            mimeType: mime,
            bytesBase64: await blobToBase64(blob),
            mediaKind: mediaKindForMime(mime),
            x: at ? Math.round(at.x - 140 + i * 310) : undefined,
            y: at ? Math.round(at.y - 140) : undefined,
          });
          imported.push(a);
        } catch (err) {
          toast(`${name} 가져오기 실패: ${errorText(err)}`, "error");
        }
      }
      if (imported.length) {
        setBoard((cur) => ({ ...cur, artifacts: [...cur.artifacts, ...imported.filter((a) => !cur.artifacts.some((x) => x.id === a.id))] }));
        setSelection({ artifactIds: imported.map((a) => a.id), noteIds: [] });
      }
    },
    [setBoard, setSelection, toast],
  );

  const importPaths = useCallback(
    async (paths: string[], at?: { x: number; y: number }) => {
      const b = boardRef.current;
      if (!b || !paths.length) return;
      try {
        const arts = await api.importFiles(b.spaceDir, paths, at ? Math.round(at.x - 140) : undefined, at ? Math.round(at.y - 140) : undefined);
        setBoard((cur) => ({ ...cur, artifacts: [...cur.artifacts, ...arts.filter((a) => !cur.artifacts.some((x) => x.id === a.id))] }));
        if (arts.length) setSelection({ artifactIds: arts.map((a) => a.id), noteIds: [] });
      } catch (err) {
        toast(`가져오기 실패: ${errorText(err)}`, "error");
      }
    },
    [setBoard, setSelection, toast],
  );

  const importViaPicker = useCallback(
    async (at?: { x: number; y: number }) => {
      const where = at ?? canvasRef.current?.viewportCenter();
      if (isTauri) {
        try {
          const paths = await pickMediaFiles();
          if (paths?.length) await importPaths(paths, where);
        } catch (err) {
          toast(errorText(err), "error");
        }
        return;
      }
      importAtRef.current = where;
      fileInputRef.current?.click();
    },
    [importPaths, toast],
  );

  // Native Tauri drag & drop (gives absolute paths).
  useEffect(() => {
    if (!isTauri) return;
    let un: (() => void) | undefined;
    let disposed = false;
    getCurrentWebview()
      .onDragDropEvent((ev) => {
        const p = ev.payload;
        if (p.type === "enter" || p.type === "over") setDropActive(true);
        else if (p.type === "leave") setDropActive(false);
        else if (p.type === "drop") {
          setDropActive(false);
          const dpr = window.devicePixelRatio || 1;
          const at = canvasRef.current?.screenToWorld(p.position.x / dpr, p.position.y / dpr);
          void importPaths(p.paths, at);
        }
      })
      .then((u) => (disposed ? u() : (un = u)), () => {});
    return () => {
      disposed = true;
      un?.();
    };
  }, [importPaths]);

  // Clipboard image paste.
  useEffect(() => {
    const onPaste = (e: ClipboardEvent) => {
      const t = e.target as HTMLElement | null;
      if (t && (t.tagName === "INPUT" || t.tagName === "TEXTAREA" || t.isContentEditable)) return;
      const files = Array.from(e.clipboardData?.files ?? []).filter((f) => f.type.startsWith("image/") || f.type.startsWith("video/"));
      if (!files.length) return;
      e.preventDefault();
      const ext = (m: string) => m.split("/")[1]?.replace("jpeg", "jpg").replace(/\+.*/, "") || "png";
      void importBlobs(
        files.map((f, i) => ({ blob: f, name: f.name && f.name !== "image.png" ? f.name : `paste-${Date.now()}-${i}.${ext(f.type)}` })),
        canvasRef.current?.viewportCenter(),
      );
    };
    window.addEventListener("paste", onPaste);
    return () => window.removeEventListener("paste", onPaste);
  }, [importBlobs]);

  // ------------------------------------------------------------------ agent / canvas bridges

  const focusAgent = useCallback(() => {
    setAgentOpen(true);
    requestAnimationFrame(() => agentRef.current?.focus());
  }, []);

  const focusArtifact = useCallback(
    (id: string) => {
      setSelection({ artifactIds: [id], noteIds: [] });
      canvasRef.current?.centerOn(id);
    },
    [setSelection],
  );

  const onMaskSaved = useCallback(
    (mask: CanvasArtifact) => {
      const baseId = mask.maskForId ?? maskFor;
      setMaskFor(null);
      setBoard((cur) => (cur.artifacts.some((a) => a.id === mask.id) ? cur : { ...cur, artifacts: [...cur.artifacts, mask] }));
      setSelection({ artifactIds: baseId ? [baseId, mask.id] : [mask.id], noteIds: [] });
      toast("마스크를 추가하고 에이전트에 첨부했습니다");
      focusAgent();
    },
    [maskFor, setBoard, setSelection, toast, focusAgent],
  );

  useEffect(() => localStorage.setItem(LS_AGENT_OPEN, agentOpen ? "1" : "0"), [agentOpen]);

  // Split-pane resizer.
  const startResize = (e: RPointerEvent) => {
    e.preventDefault();
    const startX = e.clientX;
    const w0 = agentWidth;
    let latest = w0;
    const move = (ev: PointerEvent) => {
      latest = Math.round(Math.max(300, Math.min(Math.min(760, window.innerWidth - 420), w0 + (startX - ev.clientX))));
      setAgentWidth(latest);
    };
    const up = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      document.body.style.cursor = "";
      localStorage.setItem(LS_AGENT_W, String(latest));
    };
    document.body.style.cursor = "col-resize";
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  };

  const maskArtifact = maskFor ? board?.artifacts.find((a) => a.id === maskFor) : undefined;
  const lightboxArtifact = lightboxFor ? board?.artifacts.find((a) => a.id === lightboxFor) : undefined;
  const modalOpen = settingsOpen || !!maskArtifact || !!lightboxArtifact || newSpaceOpen;

  // ------------------------------------------------------------------ render

  return (
    <div
      className="flex h-full flex-col bg-obsidian"
      onDragOver={(e) => {
        if (isTauri || !e.dataTransfer.types.includes("Files")) return;
        e.preventDefault();
        setDropActive(true);
      }}
      onDragLeave={(e) => {
        if (!isTauri && e.currentTarget === e.target) setDropActive(false);
      }}
      onDrop={(e) => {
        if (isTauri) return;
        e.preventDefault();
        setDropActive(false);
        const files = Array.from(e.dataTransfer.files);
        void importBlobs(
          files.map((f) => ({ blob: f, name: f.name })),
          canvasRef.current?.screenToWorld(e.clientX, e.clientY),
        );
      }}
    >
      {/* Top bar */}
      <header className="relative z-50 flex h-11 shrink-0 items-center gap-2 border-b border-hairline bg-basalt px-3">
        <SietchMark />
        <div className="mx-1 h-4 w-px bg-hairline-2" />

        <div className="relative">
          <button
            className="flex items-center gap-1 rounded-[7px] px-1.5 py-1 text-[11.5px] text-mute transition-colors hover:bg-ash hover:text-dust"
            onClick={() => {
              refreshSpaces();
              setSpaceMenuOpen((o) => !o);
            }}
          >
            Spaces <ChevronDown size={12} />
          </button>
          {spaceMenuOpen && (
            <>
              <div className="fixed inset-0 z-40" onPointerDown={() => setSpaceMenuOpen(false)} />
              <div className="menu pop-in absolute top-9 left-0 z-50 w-[300px]">
                <div className="scroll-thin max-h-[320px] overflow-y-auto">
                  {spaces.map((s) => (
                    <button
                      key={s.spaceDir}
                      className="menu-item"
                      onClick={() => {
                        setSpaceMenuOpen(false);
                        if (s.spaceDir !== board?.spaceDir) void openSpace(s.spaceDir);
                      }}
                      title={s.spaceDir}
                    >
                      <span className="flex w-4 justify-center">{s.spaceDir === board?.spaceDir && <Check size={13} className="text-sand" />}</span>
                      <span className="min-w-0 flex-1 truncate">{s.title}</span>
                      <span className="kbd">{s.artifactCount}</span>
                    </button>
                  ))}
                  {!spaces.length && <div className="px-3 py-2 text-[12px] text-mute">Space가 없습니다</div>}
                </div>
                <div className="menu-sep" />
                <button
                  className="menu-item"
                  onClick={() => {
                    setSpaceMenuOpen(false);
                    setNewSpaceOpen(true);
                  }}
                >
                  <span className="flex w-4 justify-center">
                    <Plus size={13} />
                  </span>
                  새 Space 만들기
                </button>
                <button
                  className="menu-item"
                  disabled={!isTauri}
                  onClick={async () => {
                    setSpaceMenuOpen(false);
                    const dir = await pickFolder("Space 폴더 열기");
                    if (dir) void openSpace(dir);
                  }}
                >
                  <span className="flex w-4 justify-center">
                    <FolderOpen size={13} />
                  </span>
                  폴더 열기...
                </button>
              </div>
            </>
          )}
        </div>

        <span className="text-mute">/</span>
        {board &&
          (renaming ? (
            <TitleEditor
              initial={board.title}
              onDone={async (title) => {
                setRenaming(false);
                const t = title.trim();
                if (!t || t === board.title) return;
                setBoard((b) => ({ ...b, title: t }));
                try {
                  const nb = await api.renameSpace(board.spaceDir, t);
                  setBoard((b) => ({ ...b, title: nb.title }));
                  refreshSpaces();
                } catch (err) {
                  toast(`이름을 바꾸지 못했습니다: ${errorText(err)}`, "error");
                }
              }}
            />
          ) : (
            <button className="truncate rounded-[6px] px-1.5 py-0.5 text-[13px] font-medium text-ink hover:bg-ash" onClick={() => setRenaming(true)} title="클릭해서 이름 변경">
              {board.title}
            </button>
          ))}

        {!isTauri && <span className="ml-2 rounded-full border border-hairline-2 px-2 py-0.5 text-[10.5px] text-mute">브라우저 미리보기</span>}

        <div className="ml-auto flex items-center gap-1">
          <button className="icon-btn" title="파일 가져오기" onClick={() => void importViaPicker()}>
            <Upload size={15} />
          </button>
          <button className="icon-btn" title="설정" onClick={() => setSettingsOpen(true)}>
            <Settings size={15} />
          </button>
          <button
            className={`ml-1 flex h-7 items-center gap-1.5 rounded-[7px] border px-2.5 text-[12px] transition-colors ${
              agentOpen ? "border-sand/40 bg-sand/10 text-sand-2" : "border-hairline-2 text-dust hover:text-ink"
            }`}
            onClick={() => setAgentOpen((o) => !o)}
            title="에이전트 패널"
          >
            <PanelRight size={14} /> 에이전트
            {session.running && <span className="pulse-dot h-1.5 w-1.5 rounded-full bg-sand" />}
          </button>
        </div>
      </header>

      {/* Body */}
      <div className="flex min-h-0 flex-1">
        <main className="relative min-w-0 flex-1">
          {board ? (
            <InfiniteCanvas
              ref={canvasRef}
              board={board}
              setBoard={setBoard}
              selection={selection}
              setSelection={setSelection}
              settings={settings}
              shortcutsEnabled={!modalOpen}
              onImport={(at) => void importViaPicker(at)}
              onFocusAgent={focusAgent}
              onOpenMask={(id) => {
                setLightboxFor(null);
                setMaskFor(id);
              }}
              onOpenLightbox={setLightboxFor}
              onToast={toast}
            />
          ) : (
            <div className="flex h-full items-center justify-center text-[13px] text-mute">
              {booting ? (
                <span className="flex items-center gap-2">
                  <Loader2 size={15} className="animate-spin text-sand" /> Space를 여는 중…
                </span>
              ) : (
                <div className="text-center">
                  <div className="mb-3 text-crimson">{bootError ?? "열린 Space가 없습니다"}</div>
                  <button className="btn btn-primary" onClick={() => setNewSpaceOpen(true)}>
                    <Plus size={13} /> 새 Space 만들기
                  </button>
                </div>
              )}
            </div>
          )}

          {dropActive && (
            <div className="pointer-events-none absolute inset-3 z-40 flex items-center justify-center rounded-[14px] border-2 border-dashed border-sand/60 bg-sand/[0.05]">
              <div className="rounded-full bg-black/60 px-4 py-2 text-[13px] text-sand-2 backdrop-blur">여기에 놓아 캔버스에 추가</div>
            </div>
          )}

          {/* Toasts */}
          <div className="pointer-events-none absolute right-4 bottom-4 z-50 flex flex-col items-end gap-2">
            {toasts.map((t) => (
              <div
                key={t.id}
                className={`pop-in max-w-[380px] rounded-[10px] border px-3.5 py-2 text-[12.5px] shadow-[0_12px_32px_rgba(0,0,0,0.5)] backdrop-blur ${
                  t.kind === "error" ? "border-crimson/40 bg-[#2a1413]/95 text-[#f6b8b3]" : "border-hairline-2 bg-[#16161a]/95 text-ink"
                }`}
              >
                {t.msg}
              </div>
            ))}
          </div>
        </main>

        {agentOpen && (
          <>
            <div className="group relative w-px shrink-0 cursor-col-resize bg-hairline" onPointerDown={startResize}>
              <div className="absolute inset-y-0 -right-1.5 -left-1.5 z-10 transition-colors group-hover:bg-sand/25" />
            </div>
            <aside className="min-h-0 shrink-0" style={{ width: agentWidth }}>
              <AgentPanel
                ref={agentRef}
                session={session}
                settings={settings}
                board={board}
                selection={selection}
                onOpenSettings={() => setSettingsOpen(true)}
                onFocusArtifact={focusArtifact}
              />
            </aside>
          </>
        )}
      </div>

      {/* Hidden browser file input (preview mode) */}
      <input
        ref={fileInputRef}
        type="file"
        accept="image/*,video/*"
        multiple
        className="hidden"
        onChange={(e) => {
          const files = Array.from(e.target.files ?? []);
          e.target.value = "";
          void importBlobs(
            files.map((f) => ({ blob: f, name: f.name })),
            importAtRef.current,
          );
        }}
      />

      {/* Modals */}
      {maskArtifact && board && (
        <MaskEditorModal key={maskArtifact.id} artifact={maskArtifact} spaceDir={board.spaceDir} onClose={() => setMaskFor(null)} onSaved={onMaskSaved} onToast={toast} />
      )}
      {lightboxArtifact && (
        <LightboxModal
          artifact={lightboxArtifact}
          onClose={() => setLightboxFor(null)}
          onOpenMask={(id) => {
            setLightboxFor(null);
            setMaskFor(id);
          }}
        />
      )}
      {settingsOpen && <SettingsModal settings={settings} onChange={setSettings} onClose={() => setSettingsOpen(false)} onToast={toast} />}
      {newSpaceOpen && (
        <NewSpaceModal
          onClose={() => setNewSpaceOpen(false)}
          onCreate={async (title) => {
            setNewSpaceOpen(false);
            await createSpace(title);
          }}
        />
      )}
    </div>
  );
}

function SietchMark() {
  return (
    <div className="flex items-center gap-2 pl-0.5">
      <svg viewBox="0 0 32 32" className="h-[18px] w-[18px]">
        <path d="M5 23c4.5-6.5 8.5-9.5 11-9.5s6.5 3 11 9.5" fill="none" stroke="#d99b52" strokeWidth="2.6" strokeLinecap="round" />
        <circle cx="16" cy="8.5" r="2.6" fill="#eab676" />
      </svg>
      <span className="text-[13px] font-semibold tracking-[0.02em] text-ink">Sietch</span>
    </div>
  );
}

function TitleEditor({ initial, onDone }: { initial: string; onDone: (title: string) => void }) {
  const [value, setValue] = useState(initial);
  const done = useRef(false);
  const finish = (v: string) => {
    if (done.current) return;
    done.current = true;
    onDone(v);
  };
  return (
    <input
      autoFocus
      value={value}
      onFocus={(e) => e.currentTarget.select()}
      onChange={(e) => setValue(e.target.value)}
      onBlur={() => finish(value)}
      onKeyDown={(e) => {
        if (e.nativeEvent.isComposing || e.keyCode === 229) return;
        if (e.key === "Enter") finish(value);
        if (e.key === "Escape") finish(initial);
      }}
      className="field w-[240px] px-2! py-0.5! text-[13px] font-medium"
    />
  );
}

function NewSpaceModal({ onClose, onCreate }: { onClose: () => void; onCreate: (title: string) => void }) {
  const [title, setTitle] = useState("");
  return (
    <div className="fixed inset-0 z-[70] flex items-start justify-center bg-black/55 pt-[18vh] backdrop-blur-[2px]" onPointerDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="pop-in w-[380px] rounded-[14px] border border-hairline-2 bg-basalt p-4 shadow-[0_30px_90px_rgba(0,0,0,0.6)]">
        <div className="mb-3 text-[14px] font-semibold text-ink">새 Space</div>
        <input
          autoFocus
          className="field mb-3"
          placeholder="Space 이름"
          value={title}
          onChange={(e) => setTitle(e.target.value)}
          onKeyDown={(e) => {
            if (e.nativeEvent.isComposing || e.keyCode === 229) return;
            if (e.key === "Enter" && title.trim()) onCreate(title.trim());
            if (e.key === "Escape") onClose();
          }}
        />
        <div className="flex justify-end gap-2">
          <button className="btn" onClick={onClose}>
            취소
          </button>
          <button className="btn btn-primary" disabled={!title.trim()} onClick={() => onCreate(title.trim())}>
            만들기
          </button>
        </div>
      </div>
    </div>
  );
}
