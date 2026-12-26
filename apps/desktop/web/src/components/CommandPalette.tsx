import { useEffect, useMemo, useRef, useState } from "react";
import { flushSync } from "react-dom";
import {
  BookOpen, Bot, FolderKanban, Images, Layers, LayoutGrid, Maximize2, PanelTopClose, Plus, Puzzle, Search, Settings, SquareStack, Terminal, type LucideIcon,
} from "lucide-react";
import { frecency, matchScore, readUsage, recordUsage } from "../lib/paletteSearch";
import { panelSpecs } from "../lib/tileTree";
import { ModalSurface } from "./ModalSurface";
import type { Category } from "./SettingsModal";
import type { Dock } from "./WorkspaceDock";

const RECENT = "최근 사용";
const MAX_RECENT = 4;
const IS_MAC = /Mac/i.test(navigator.platform || navigator.userAgent);
const keycap = "rounded-[5px] border-[0.5px] border-line-2 bg-layer-1 px-1.5 py-px text-[11px] text-fg-muted";

/** Words that find each other. A panel whose name or id holds one of them answers to the whole row. */
const SYNONYMS = [
  ["lora", "로라"], ["studio", "스튜디오"], ["blend", "blender", "블렌더", "블렌드"], ["shader", "셰이더", "쉐이더"],
  ["motion", "모션"], ["timeline", "타임라인"], ["comfy", "comfyui", "컴피"], ["local", "로컬"], ["manager", "매니저"], ["image", "이미지"], ["video", "비디오", "영상"],
];
const synonymsOf = (...names: string[]) => {
  const text = names.join(" ").toLowerCase();
  return SYNONYMS.filter((row) => row.some((word) => text.includes(word))).flat();
};

interface Item {
  id: string;
  group: string;
  title: string;
  icon: LucideIcon;
  aliases: string[];
  keys?: string;
  run: () => unknown;
  /** Opens a tile in the scratchpad instead. */
  park?: () => unknown;
}

function commands(dock: Dock, onOpenSettings: (category: Category) => void, onToggleDrawer: () => void): Item[] {
  const tile = (id: string, title: string, icon: LucideIcon, aliases: string[], run: () => unknown): Item => ({
    id: "tile:" + id, group: "타일 열기", title, icon, aliases,
    run: async () => {
      await run();
      dock.focusStage();
    },
    park: () => dock.openInScratchpad(id),
  });
  const settings = (category: Category, title: string, icon: LucideIcon, aliases: string[]): Item => ({
    id: "settings:" + category, group: "설정 · 도구", title: "설정 열기 — " + title, icon, aliases: ["settings", "preferences", "환경설정", ...aliases],
    run: () => onOpenSettings(category),
  });
  const pad = "스크래치패드", space = "워크스페이스";
  const padWords = ["scratch", "scratchpad", "스크래치", "special"];
  const { focused } = dock;
  return [
    ...(dock.visible.includes("canvas") ? [] : [tile("canvas", "캔버스", Images, ["canvas", "board", "보드"], () => dock.restore("canvas"))]),
    tile("agent", "새 에이전트", Bot, ["agent", "chat", "대화", "채팅"], () => dock.add()),
    tile("terminal", "터미널", Terminal, ["terminal", "shell", "console", "셸", "콘솔"], () => dock.addTerminal()),
    ...[...panelSpecs.values()].map((p) => tile(p.id, p.title, Puzzle, [p.pluginId, p.id, "plugin", "플러그인", ...synonymsOf(p.title, p.id)], () => dock.openPanel(p.id))),
    { id: "scratchpad:toggle", group: pad, title: dock.scratchpad.open ? "스크래치패드 숨기기" : "스크래치패드 열기", icon: Layers, aliases: [...padWords, "toggle"], keys: "Alt+S",
      run: () => dock.toggleScratchpad() },
    ...(focused && !dock.overview ? [{ id: "scratchpad:send", group: pad, title: "포커스 타일을 스크래치패드로 보내기", icon: PanelTopClose, aliases: [...padWords, "send", "park", "move"], keys: "Alt+Shift+S",
      run: () => dock.sendToScratchpad(focused) }] : []),
    ...dock.workspaces.map((w, i) => ({
      id: "workspace:" + w.id, group: space, title: w.name === `워크스페이스 ${i + 1}` ? w.name : `워크스페이스 ${i + 1} · ${w.name}`, icon: SquareStack,
      aliases: ["workspace", "ws" + (i + 1)], keys: i < 9 ? `Alt+${i + 1}` : undefined, run: () => dock.activate(w.id),
    })),
    { id: "workspace-new", group: space, title: "새 워크스페이스 만들기", icon: Plus, aliases: ["new workspace", "create", "추가"], run: dock.createWorkspace },
    { id: "overview", group: space, title: "오버뷰 토글", icon: LayoutGrid, aliases: ["overview", "workspace", "전체 보기"], keys: "Alt+`", run: () => dock.toggleOverview() },
    ...(focused && !dock.overview ? [{ id: "zoom", group: space, title: dock.zoom ? "포커스 타일 확대 해제" : "포커스 타일 확대", icon: Maximize2, aliases: ["zoom", "maximize", "fullscreen", "줌"], keys: "Alt+Z",
      run: () => {
        dock.toggleScratchpad(false);
        dock.setZoom(dock.zoom ? null : focused);
      } }] : []),
    settings("일반", "일반", Settings, ["general"]),
    settings("에이전트", "에이전트·하네스", Bot, ["agent", "harness", "하네스", "프롬프트", "prompt"]),
    settings("플러그인", "플러그인", Puzzle, ["plugin", "extension", "마켓"]),
    settings("스킬", "스킬", BookOpen, ["skill"]),
    { id: "drawer:files", group: "설정 · 도구", title: "파일·작업실 드로어 토글", icon: FolderKanban, aliases: ["files", "drawer", "sidebar", "folder", "사이드바"], run: onToggleDrawer },
  ];
}

interface Props {
  dock: Dock;
  onOpenSettings: (category: Category) => void;
  onToggleDrawer: () => void;
}

export function CommandPalette({ dock, onOpenSettings, onToggleDrawer }: Props) {
  const [query, setQuery] = useState("");
  const [cursor, setCursor] = useState(0);
  const list = useRef<HTMLDivElement>(null);
  const [usage] = useState(readUsage);
  const items = commands(dock, onOpenSettings, onToggleDrawer);
  const searching = !!query.trim();

  const { rows, sections } = useMemo(() => {
    if (searching) {
      const found = items
        .map((item) => ({ item, score: matchScore(query, item.title, [item.id, ...item.aliases]) }))
        .filter((r) => r.score > 0)
        .sort((a, b) => b.score - a.score || frecency(usage, b.item.id) - frecency(usage, a.item.id))
        .map((r) => r.item);
      return { rows: found, sections: [{ label: "", items: found }] };
    }
    const recent = items.filter((i) => usage[i.id]).sort((a, b) => frecency(usage, b.id) - frecency(usage, a.id)).slice(0, MAX_RECENT);
    const rest = items.filter((i) => !recent.includes(i));
    const sections = [
      { label: RECENT, items: recent },
      ...[...new Set(rest.map((i) => i.group))].map((label) => ({ label, items: rest.filter((i) => i.group === label) })),
    ].filter((s) => s.items.length);
    return { rows: sections.flatMap((s) => s.items), sections };
    // `items` is rebuilt on every render.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [query, usage, dock]);
  const index = Math.min(cursor, rows.length - 1);

  useEffect(() => {
    // The first row brings its section label along.
    if (index <= 0) list.current?.scrollTo({ top: 0 });
    else list.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "nearest" });
  }, [index, query]);

  const close = () => dock.setPalette(false);
  function execute(item: Item | undefined, park: boolean) {
    if (!item) return;
    recordUsage(item.id);
    // Closed first: the dialog hands focus back, and the command may then move it on.
    flushSync(close);
    void (park && item.park ? item.park : item.run)();
  }
  const step = (by: number) => rows.length && setCursor((index + by + rows.length) % rows.length);

  let row = -1;
  return (
    <ModalSurface
      aria-label="커맨드 팔레트"
      onCancel={(e) => {
        e.preventDefault();
        close();
      }}
      // Browsers close a dialog without asking when Escape repeats.
      onClose={(e) => { if (!e.currentTarget.open) close(); }}
      onPointerDown={(e) => e.target === e.currentTarget && close()}
      className="fixed inset-0 z-[70] bg-black/35"
    >
      <div className="glass-panel pop-in mx-auto mt-[14vh] flex max-h-[min(460px,72vh)] w-[min(560px,92vw)] flex-col overflow-hidden rounded-[14px] border-[0.5px] border-line-2 bg-sheet/95 shadow-[0_20px_48px_rgb(0_0_0/55%),0_2px_8px_rgb(0_0_0/30%)] backdrop-blur-md">
        <label className="flex h-[44px] shrink-0 items-center gap-2.5 border-b-[0.5px] border-line px-3.5">
          <Search size={15} className="shrink-0 text-fg-muted" />
          <input
            role="combobox"
            aria-label="명령 검색"
            aria-expanded
            aria-controls="palette-list"
            aria-activedescendant={index >= 0 ? `palette-${index}` : undefined}
            placeholder="명령, 패널, 워크스페이스 검색…"
            spellCheck={false}
            autoComplete="off"
            value={query}
            className="min-w-0 flex-1 bg-transparent text-[14px] text-fg outline-none placeholder:text-fg-faint"
            onChange={(e) => {
              setQuery(e.target.value);
              setCursor(0);
            }}
            onKeyDown={(e) => {
              if (e.nativeEvent.isComposing || e.keyCode === 229) return;
              const ctrl = e.ctrlKey && !e.altKey && !e.metaKey;
              const by = e.key === "ArrowDown" || (ctrl && e.code === "KeyN") ? 1 : e.key === "ArrowUp" || (ctrl && e.code === "KeyP") ? -1 : 0;
              if (!by && e.key !== "Enter") return;
              e.preventDefault();
              if (by) step(by);
              else if (!e.repeat) execute(rows[index], e.shiftKey);
            }}
          />
        </label>
        <div ref={list} id="palette-list" role="listbox" aria-label="명령" className="scroll-thin min-h-0 flex-1 overflow-y-auto p-1.5">
          {!rows.length && <p className="px-2.5 py-6 text-center text-[12.5px] text-fg-muted">검색 결과 없음</p>}
          {sections.map(({ label, items }) => (
            <div key={label} role="group" aria-label={label || "검색 결과"}>
              {label && <div className="px-2.5 pt-2 pb-1 text-[11.5px] text-fg-faint">{label}</div>}
              {items.map((item) => {
                const at = ++row;
                const { icon: Icon } = item;
                const selected = at === index;
                return (
                  <div
                    key={item.id}
                    id={`palette-${at}`}
                    role="option"
                    data-command={item.id}
                    aria-selected={selected}
                    // Not on enter: rows scrolling under a resting mouse must not take the selection.
                    onPointerMove={() => at !== index && setCursor(at)}
                    // Keeps the caret in the search field.
                    onPointerDown={(e) => e.preventDefault()}
                    onClick={(e) => execute(item, e.shiftKey)}
                    className={`flex h-[32px] items-center gap-2.5 rounded-[7px] px-2.5 text-[13px] ${selected ? "bg-hover text-fg" : "text-fg-soft"}`}
                  >
                    <Icon size={14} className="shrink-0 text-fg-muted" />
                    <span className="min-w-0 flex-1 truncate">{item.title}</span>
                    {searching && !(selected && item.park) && <span className="shrink-0 text-[11.5px] text-fg-faint">{item.group}</span>}
                    {selected && item.park && <kbd className={keycap} title="스크래치패드에서 열기">⇧↵</kbd>}
                    {item.keys && <kbd className={keycap}>{IS_MAC ? item.keys.replace("Alt", "⌥").replace("Shift", "⇧").replaceAll("+", "") : item.keys}</kbd>}
                  </div>
                );
              })}
            </div>
          ))}
        </div>
        <div className="flex h-[30px] shrink-0 items-center border-t-[0.5px] border-line px-3.5 text-[11.5px] text-fg-faint">
          ↵ 열기 · ⇧↵ 스크래치패드 · ↑↓ 이동 · Esc 닫기
        </div>
      </div>
    </ModalSurface>
  );
}
