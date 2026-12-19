import { createContext, useContext, useEffect, useRef, useState, type ReactNode } from "react";
import { ArrowUpRight, LayoutGrid, Plus } from "lucide-react";
import { DockviewReact } from "dockview-react";
import type { DockviewApi, IDockviewHeaderActionsProps } from "dockview";
import { api, errorText, isTauri, onPanelWindow } from "../api";
import { Menu } from "./AgentControls";

const key = "sietch.dockLayout.v1";
export const titles = { canvas: "캔버스", agent: "에이전트" };
export type Panel = keyof typeof titles;
export function isPanel(id: unknown): id is Panel {
  return id === "canvas" || id === "agent";
}
const ids: Panel[] = ["canvas", "agent"];
const messages = {
  panelOpened: (title: string) => title + " 패널을 열었습니다",
  panelClosed: (title: string) => title + " 패널을 닫았습니다",
  closeTab: (title: string) => title + " 닫기",
  closeTabPlain: () => "닫기",
  groupMaximized: (title: string) => title + " 패널을 최대화했습니다",
  groupRestored: (title: string) => title + " 패널 크기를 복원했습니다",
  groupDocked: (title: string) => title + " 패널을 배치했습니다",
};
const theme = { name: "sietch", className: "dockview-theme-sietch" };

function add(d: DockviewApi, id: Panel, reverse = false) {
  const existing = d.getPanel(id);
  if (existing) {
    existing.api.setActive();
    return;
  }
  const left = (id === "canvas") !== reverse;
  d.addPanel({
    id,
    title: titles[id],
    component: id,
    minimumWidth: id === "agent" ? 320 : 180,
    position: d.panels.length ? { referencePanel: d.panels[0], direction: left ? "left" : "right" } : undefined,
    initialWidth: d.panels.length ? Math.round(d.width * (id === "agent" ? 0.3 : 0.7)) : undefined,
  });
}
function preset(d: DockviewApi, reverse = false) {
  d.clear();
  add(d, "canvas");
  add(d, "agent", reverse);
  d.getPanel("canvas")?.api.setActive();
}

export function useDock(spaceDir: string | undefined, toast: (msg: string, kind?: "error") => void) {
  const dock = useRef<DockviewApi | null>(null);
  const popped = useRef(new Set<Panel>());
  const [visible, setVisible] = useState<string[]>(ids);
  const error = (e: unknown) => toast(errorText(e), "error");
  function ready({ api: d }: { api: DockviewApi }) {
    dock.current = d;
    try {
      const data = JSON.parse(localStorage.getItem(key) ?? "null");
      if (
        data?.popoutGroups?.length ||
        data?.floatingGroups?.length ||
        !data?.panels ||
        !Object.entries(data.panels).every(([id, p]) => isPanel(id) && (p as { contentComponent: string }).contentComponent === id)
      )
        throw Error();
      d.fromJSON(data);
      if (!d.panels.length) throw Error();
    } catch {
      preset(d);
    }
    function save() {
      if (d !== dock.current) return;
      const next = d.panels.map((p) => p.id);
      setVisible((prev) => (prev.join() === next.join() ? prev : next));
      if (popped.current.size) return;
      try {
        localStorage.setItem(key, JSON.stringify(d.toJSON()));
      } catch {
        /* storage disabled */
      }
    }
    d.onDidLayoutChange(save);
    save();
  }
  function mark(id: Panel, open: boolean) {
    const d = dock.current;
    if (!d) return;
    if (open) {
      popped.current.add(id);
      const panel = d.getPanel(id);
      if (panel) d.removePanel(panel);
    } else if (popped.current.delete(id)) add(d, id);
  }
  useEffect(() => {
    if (!isTauri || !spaceDir) return;
    let alive = true;
    const off = onPanelWindow(({ panelId, open }) => {
      if (alive && isPanel(panelId)) mark(panelId, open);
    });
    return () => {
      alive = false;
      void off.then((f) => f());
    };
  }, [spaceDir]);
  async function detach(panelId: Panel) {
    if (!isTauri) return toast("별도 창 분리는 데스크톱 앱에서 지원됩니다");
    if (!spaceDir) return;
    try {
      await api.openPanelWindow({ panelId, title: titles[panelId], spaceDir });
      mark(panelId, true);
    } catch (e) {
      error(e);
    }
  }
  async function restore(id: Panel) {
    try {
      if (popped.current.has(id)) await api.closePanelWindow(id);
      popped.current.delete(id);
      if (dock.current) add(dock.current, id);
    } catch (e) {
      error(e);
    }
  }
  async function reset(reverse = false) {
    try {
      for (const id of [...popped.current]) {
        await api.closePanelWindow(id);
        mark(id, false);
      }
      if (dock.current) preset(dock.current, reverse);
    } catch (e) {
      error(e);
    }
  }
  function focus(id: Panel) {
    if (popped.current.has(id)) return false;
    if (dock.current) add(dock.current, id);
    return true;
  }
  const missing = ids.filter((id) => !visible.includes(id));
  const menu = (
    <Menu below title="레이아웃" trigger={<LayoutGrid size={16} />}>
      {missing.map((id) => (
        <button key={id} className="menu-item" onClick={() => void restore(id)}>
          {titles[id]} 패널 {popped.current.has(id) ? "복귀" : "열기"}
        </button>
      ))}
      {missing.length > 0 && <div className="menu-sep" />}
      <button className="menu-item" onClick={() => void reset()}>
        기본 배치로 초기화
      </button>
      <button className="menu-item" onClick={() => void reset(true)}>
        좌우 반전 (에이전트 좌측)
      </button>
    </Menu>
  );
  return { ready, detach, restore, reset, focus, menu, empty: !visible.length };
}

type Props = { canvas: ReactNode; agent: ReactNode; newChat: () => void; dock: ReturnType<typeof useDock> };
const Context = createContext<Props | null>(null);
const components = {
  canvas: () => <>{useContext(Context)!.canvas}</>,
  agent: () => <>{useContext(Context)!.agent}</>,
};
function Actions({ activePanel }: IDockviewHeaderActionsProps) {
  const { dock, newChat } = useContext(Context)!;
  const id = activePanel?.id;
  if (!isPanel(id)) return null;
  return (
    <div className="flex h-full items-center pr-1">
      {id === "agent" && (
        <button className="agent-picker" onClick={newChat}>
          <Plus size={14} />새 대화
        </button>
      )}
      <button className="icon-btn" title="별도 창으로 분리" onClick={() => void dock.detach(id)}>
        <ArrowUpRight size={16} />
      </button>
    </div>
  );
}
export function WorkspaceDock(props: Props) {
  const { dock } = props;
  return (
    <Context.Provider value={props}>
      <DockviewReact
        components={components}
        theme={theme}
        messages={messages}
        dndStrategy="pointer"
        disableFloatingGroups
        onReady={dock.ready}
        rightHeaderActionsComponent={Actions}
      />
      {dock.empty && (
        <div className="absolute inset-0 flex flex-wrap items-center justify-center gap-2 bg-sheet">
          {ids.map((id) => (
            <button key={id} className="btn" onClick={() => void dock.restore(id)}>
              {titles[id]} 열기
            </button>
          ))}
          <button className="btn btn-ghost" onClick={() => void dock.reset()}>
            레이아웃 초기화
          </button>
        </div>
      )}
    </Context.Provider>
  );
}
