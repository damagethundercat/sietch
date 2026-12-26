import { useEffect, useRef, type CSSProperties } from "react";
import { ArrowDownLeft, Bot, Images, Minus, Plus, Puzzle, Terminal, X, type LucideIcon } from "lucide-react";
import { chatTitle, isAgentId, type AgentSession } from "../agentSession";
import { isSubagentPanel, isTerminalId, panelSpecs } from "../lib/tileTree";
import { Menu } from "./AgentControls";
import type { Dock } from "./WorkspaceDock";

const W = "min(860px, 82vw, 100% - 32px)";
const H = "min(76vh, 720px, 100% - 32px)";
const HEADER_H = 38;
/** Room panels keep for the floating tile header (TILE_HEADER_H). It lies under the scratchpad's bar. */
const PANEL_INSET = 34;
const frame: CSSProperties = { left: `calc(50% - ${W} / 2)`, top: `calc(50% - ${H} / 2)`, width: `calc(${W})`, height: `calc(${H})` };
/** Where the dock places the parked tile that is shown. */
export const SCRATCHPAD_BODY: CSSProperties = {
  ...frame,
  top: `calc(50% - ${H} / 2 + ${HEADER_H - PANEL_INSET}px)`,
  height: `calc(${H} - ${HEADER_H - PANEL_INSET}px)`,
};

export const panelIcon = (id: string): LucideIcon =>
  id === "canvas" ? Images : isTerminalId(id) ? Terminal : isAgentId(id) || isSubagentPanel(id) ? Bot : Puzzle;

interface Props {
  dock: Dock;
  session: AgentSession;
  /** False while a modal or a rename field owns the keyboard. */
  enabled: boolean;
  title: (id: string, panelId: string) => string;
}

/** The scratchpad's backdrop, bar and empty state. The dock renders the parked tiles themselves, between frame and bar. */
export function ScratchpadOverlay({ dock, session, enabled, title }: Props) {
  const { open, items, activeId } = dock.scratchpad;
  const root = useRef<HTMLDivElement>(null);
  const layer = open ? "open" : "closed";

  useEffect(() => {
    if (!open || !enabled) return;
    const id = requestAnimationFrame(() => {
      // A plugin frame would swallow Alt+S and Escape, so focus stays on the scratchpad itself until it is clicked.
      const field = activeId && (isAgentId(activeId) || isTerminalId(activeId)) &&
        dock.stage.current?.querySelector<HTMLElement>(`[data-tile="${activeId}"] textarea`);
      (field || root.current)?.focus({ preventScroll: true });
    });
    return () => cancelAnimationFrame(id);
    // Not on `enabled`: closing a modal gives focus back by itself.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, activeId]);

  const close = useRef(() => {});
  close.current = () => dock.toggleScratchpad(false);
  useEffect(() => {
    if (!open || !enabled) return;
    let free = false;
    function capture(e: KeyboardEvent) {
      if (e.key !== "Escape") return;
      const target = e.target instanceof Element ? e.target : null;
      free = !e.isComposing && !target?.matches("input") && !document.querySelector(":popover-open, dialog[open]");
      // xterm keeps the key for itself.
      if (free && target?.closest(".xterm")) hide(e);
    }
    // Suggestions and other inner states take the first Escape.
    function bubble(e: KeyboardEvent) {
      if (e.key === "Escape" && free && !e.defaultPrevented) hide(e);
    }
    function hide(e: KeyboardEvent) {
      free = false;
      e.preventDefault();
      e.stopPropagation();
      close.current();
    }
    window.addEventListener("keydown", capture, true);
    window.addEventListener("keydown", bubble);
    return () => {
      window.removeEventListener("keydown", capture, true);
      window.removeEventListener("keydown", bubble);
    };
  }, [open, enabled]);

  const choices = [
    ...[...panelSpecs.values()].map((p) => ({ key: p.id, title: p.title, icon: Puzzle })),
    { key: "terminal", title: "터미널", icon: Terminal },
    { key: "agent", title: "에이전트", icon: Bot },
  ];
  return (
    <>
      <div
        data-scratchpad={layer}
        aria-hidden
        className="scratchpad-layer absolute inset-0 z-[34] rounded-[12px] bg-black/35"
        onClick={() => dock.toggleScratchpad(false)}
      />
      <div
        ref={root}
        data-scratchpad={layer}
        role="region"
        aria-label="스크래치패드"
        tabIndex={-1}
        inert={!open}
        style={frame}
        className="scratchpad-layer glass-panel absolute z-[35] rounded-[14px] border-[0.5px] border-line-2 bg-sheet shadow-[0_20px_48px_rgb(0_0_0/50%),0_2px_8px_rgb(0_0_0/30%)] outline-none!"
      >
        {!items.length && (
          <div className="flex h-full flex-col items-center justify-center gap-4 px-8 pt-[38px] text-center break-keep">
            <p className="text-[13px] text-fg-soft">스크래치패드 · 레이아웃을 유지한 채 잠깐 열어둘 패널을 골라보세요</p>
            <div className="scroll-thin flex max-h-[45%] max-w-[520px] flex-wrap justify-center gap-1.5 overflow-y-auto">
              {choices.map(({ key, title, icon: Icon }) => (
                <button key={key} className="pill-btn border-[0.5px] border-line-2" onClick={() => void dock.openInScratchpad(key)}>
                  <Icon size={13} className="shrink-0" />{title}
                </button>
              ))}
            </div>
            <p className="text-[12px] text-fg-faint">Alt+Shift+S로 현재 타일을 여기로 보낼 수 있습니다</p>
          </div>
        )}
      </div>
      <header
        data-scratchpad={layer}
        inert={!open}
        style={{ ...frame, height: HEADER_H }}
        className="scratchpad-layer absolute z-[37] flex items-center gap-1 rounded-t-[14px] border-[0.5px] border-line-2 border-b-line bg-sheet pr-1.5 pl-2 select-none"
      >
        <div className="flex min-w-0 flex-1 items-center gap-0.5">
          <div role="group" aria-label="보관한 패널" className="flex min-w-0 items-center gap-0.5 overflow-x-auto [scrollbar-width:none]">
            {items.map(({ id, panelId }) => {
              const chat = isAgentId(id) ? session.get(id) : undefined;
              const name = chat ? chatTitle(chat) : title(id, panelId);
              const Icon = panelIcon(panelId);
              const active = id === activeId;
              return (
                <div
                  key={id}
                  data-scratchpad-tab={id}
                  className={`group flex h-[26px] shrink-0 items-center rounded-full pr-1 text-[12px] ${active ? "bg-pressed text-fg" : "text-fg-muted hover:bg-hover hover:text-fg"}`}
                >
                  <button
                    aria-pressed={active}
                    title={name}
                    className="flex h-full items-center gap-1.5 rounded-full pr-1 pl-2.5"
                    onClick={() => dock.selectScratchpadItem(id)}
                  >
                    {chat?.running ? <span className="pulse-dot mx-[3.5px] size-1.5 shrink-0 rounded-full bg-fg" /> : <Icon size={13} className="shrink-0" />}
                    <span className="max-w-[140px] truncate">{name}</span>
                  </button>
                  <button
                    title={`${name} 닫기`}
                    aria-label={`${name} 닫기`}
                    className={`grid size-[18px] shrink-0 place-items-center rounded-full text-fg-muted group-hover:opacity-100 hover:bg-hover hover:text-fg focus-visible:opacity-100 ${active ? "" : "opacity-0"}`}
                    onClick={() => dock.closeScratchpadItem(id)}
                  >
                    <X size={11} />
                  </button>
                </div>
              );
            })}
          </div>
          <Menu below title="스크래치패드에 패널 추가" trigger={<Plus size={14} />}>
            {choices.map(({ key, title, icon: Icon }) => (
              <button key={key} className="menu-item" onClick={() => void dock.openInScratchpad(key, key === "terminal" || key === "agent")}>
                <Icon size={14} className="shrink-0" /><span className="min-w-0 truncate">{title}</span>
              </button>
            ))}
          </Menu>
        </div>
        {activeId && (
          <button className="pill-btn shrink-0" title="활성 패널을 타일로 도킹" onClick={() => dock.dockFromScratchpad(activeId)}>
            <ArrowDownLeft size={13} />타일로 도킹
          </button>
        )}
        <button className="icon-btn" title="숨기기 (Alt+S)" onClick={() => dock.toggleScratchpad(false)}>
          <Minus size={15} />
        </button>
      </header>
    </>
  );
}
