import { useEffect, useRef, useState } from "react";
import { Copy, FlipHorizontal2, Pencil, Plus, RotateCcw, Trash2 } from "lucide-react";
import { isAgentId, type AgentSession } from "../agentSession";
import type { SpaceWorkspaceItem } from "../types";
import { computeLayout, computePlacedBox, isSpacer, leaves, pixels } from "../lib/tileTree";
import { Menu } from "./AgentControls";
import type { Dock } from "./WorkspaceDock";

type Title = (tile: { id: string; panelId?: string }) => string;

export function WorkspaceOverview({ dock, session, title }: { dock: Dock; session: AgentSession; title: Title }) {
  const root = useRef<HTMLDivElement>(null);
  const close = useRef(() => {});
  close.current = () => dock.toggleOverview(false);
  useEffect(() => {
    root.current?.focus({ preventScroll: true });
    function keydown(e: KeyboardEvent) {
      // A rename field or an open menu takes the first Escape for itself.
      if (e.key !== "Escape" || e.target instanceof HTMLInputElement || document.querySelector(":popover-open, dialog[open]")) return;
      e.preventDefault();
      e.stopPropagation();
      close.current();
    }
    window.addEventListener("keydown", keydown, true);
    return () => window.removeEventListener("keydown", keydown, true);
  }, []);

  const closed = ["canvas", ...session.sessions.map((s) => s.id)].filter(
    (id) => !dock.visible.includes(id) && !dock.popped.some((p) => p.id === id),
  );
  return (
    <div
      ref={root}
      tabIndex={-1}
      role="dialog"
      aria-label="워크스페이스 오버뷰"
      className="pop-in scroll-thin absolute inset-0 z-30 overflow-y-auto rounded-[12px] border-[0.5px] border-line bg-band/95 p-4 outline-none!"
      onClick={(e) => {
        if (!(e.target as Element).closest("[data-keep-open]")) close.current();
      }}
    >
      <header className="mb-4 flex flex-wrap items-center gap-1.5" data-keep-open>
        <h2 className="mr-auto text-[13px] font-medium text-fg">워크스페이스 오버뷰</h2>
        <button className="btn" title="현재 워크스페이스를 기본 배치로 초기화" onClick={() => void dock.reset()}>
          <RotateCcw size={13} /> 초기화
        </button>
        <button className="btn" title="현재 워크스페이스 좌우 반전" disabled={!dock.tree} onClick={dock.flip}>
          <FlipHorizontal2 size={13} /> 좌우 반전
        </button>
        <Menu title="별도 창 분리/복귀" trigger="타일 · 별도 창">
          {dock.popped.map((p) => (
            <button key={p.id} className="menu-item" onClick={() => void dock.restore(p.id)}>
              {title(p)} 복귀
            </button>
          ))}
          {dock.visible.map((id) => (
            <button key={id} className="menu-item" onClick={() => void dock.detach(id)}>
              {title({ id, panelId: dock.panelOf(id) })} 별도 창으로 분리
            </button>
          ))}
          {closed.length > 0 && <div className="menu-sep" />}
          {closed.map((id) => (
            <button key={id} className="menu-item" onClick={() => dock.open(id)}>
              {title({ id })} 열기
            </button>
          ))}
        </Menu>
        <button className="btn" onClick={dock.createWorkspace}>
          <Plus size={13} /> 새 워크스페이스
        </button>
      </header>
      <div className="grid grid-cols-[repeat(auto-fill,minmax(min(230px,100%),1fr))] gap-3">
        {dock.workspaces.map((w, i) => (
          <Card key={w.id} dock={dock} workspace={w} index={i} title={title} />
        ))}
      </div>
    </div>
  );
}

function Card({ dock, workspace, index, title }: { dock: Dock; workspace: SpaceWorkspaceItem; index: number; title: Title }) {
  const [renaming, setRenaming] = useState(false);
  const active = workspace === dock.workspace;
  const { name } = workspace;
  const count = leaves(workspace.tree).filter((l) => !isSpacer(l)).length;
  return (
    <section
      data-keep-open
      aria-label={name}
      className={`group flex min-w-0 flex-col gap-1.5 rounded-[10px] border-[0.5px] bg-sheet p-2 ${active ? "border-accent" : "border-line hover:border-line-3"}`}
    >
      <button
        className="relative block aspect-[16/10] w-full overflow-hidden rounded-[6px] bg-band"
        aria-label={name + " 열기"}
        aria-current={active || undefined}
        onClick={() => dock.activate(workspace.id)}
      >
        <Miniature dock={dock} workspace={workspace} title={title} />
      </button>
      <div className="flex h-[26px] items-center gap-1 pl-1 text-[12px]">
        {renaming ? (
          <NameInput
            initial={name}
            done={(value) => {
              setRenaming(false);
              dock.renameWorkspace(workspace.id, value);
            }}
          />
        ) : (
          <span className="min-w-0 truncate font-medium text-fg-soft" title="더블클릭해서 이름 변경" onDoubleClick={() => setRenaming(true)}>
            {name}
          </span>
        )}
        {!renaming && (
          <>
            <span className="shrink-0 text-[11px] text-fg-faint">타일 {count}개</span>
            {index < 9 && <span className="ml-auto shrink-0 text-[11px] text-fg-muted tabular-nums">Alt+{index + 1}</span>}
            <span className={`flex shrink-0 ${index < 9 ? "" : "ml-auto"}`}>
              <button className="icon-btn size-[24px]!" title="이름 변경" onClick={() => setRenaming(true)}>
                <Pencil size={12} />
              </button>
              <button className="icon-btn size-[24px]!" title="복제" onClick={() => dock.duplicateWorkspace(workspace.id)}>
                <Copy size={12} />
              </button>
              <button
                className="icon-btn size-[24px]!"
                title="삭제"
                disabled={dock.workspaces.length < 2}
                onClick={() => dock.deleteWorkspace(workspace.id)}
              >
                <Trash2 size={12} />
              </button>
            </span>
          </>
        )}
      </div>
    </section>
  );
}

function Miniature({ dock, workspace, title }: { dock: Dock; workspace: SpaceWorkspaceItem; title: Title }) {
  // Lay out at the real stage size so minimum widths match, then scale to percentages.
  const w = dock.stageSize.w || 1600,
    h = dock.stageSize.h || 1000;
  const { panes } = computeLayout(workspace.tree, w, h);
  if (!panes.length) return <span className="absolute inset-0 grid place-items-center text-[11px] text-fg-faint">빈 워크스페이스</span>;
  return panes.map((pane) => {
    const box = computePlacedBox(pixels(pane.rect, w, h), pane.spacer ? undefined : pane.placement);
    return (
      <span
        key={pane.id}
        className={`absolute flex items-center justify-center overflow-hidden rounded-[4px] border-[0.5px] px-1 text-[10px] text-fg-muted ${pane.spacer ? "border-dashed border-line-3" : isAgentId(pane.id) ? "border-line bg-sheet" : "border-line bg-base"}`}
        style={{ left: (box.x / w) * 100 + "%", top: (box.y / h) * 100 + "%", width: (box.w / w) * 100 + "%", height: (box.h / h) * 100 + "%" }}
      >
        {!pane.spacer && <span className="truncate">{title(pane)}</span>}
      </span>
    );
  });
}

function NameInput({ initial, done }: { initial: string; done: (value: string) => void }) {
  const [value, setValue] = useState(initial);
  const finished = useRef(false);
  const finish = (next: string) => {
    if (finished.current) return;
    finished.current = true;
    done(next);
  };
  return (
    <input
      autoFocus
      aria-label="워크스페이스 이름"
      value={value}
      maxLength={60}
      className="field h-[24px] w-full px-1.5! text-[12px]"
      onFocus={(e) => e.currentTarget.select()}
      onChange={(e) => setValue(e.target.value)}
      onBlur={() => finish(value)}
      onKeyDown={(e) => {
        e.stopPropagation();
        if (e.nativeEvent.isComposing || e.keyCode === 229) return;
        if (e.key === "Enter") finish(value);
        if (e.key === "Escape") finish(initial);
      }}
    />
  );
}
