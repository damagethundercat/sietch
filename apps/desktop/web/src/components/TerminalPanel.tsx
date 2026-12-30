import "@xterm/xterm/css/xterm.css";
import { FitAddon } from "@xterm/addon-fit";
import { Terminal, type ITheme } from "@xterm/xterm";
import { RotateCcw, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { useHostApi } from "../lib/useHostApi";
import { errorText, onTerminalData, onTerminalExit } from "../api";
import { isGlassTheme, useTheme } from "../lib/theme";
import type { BuiltinTheme, PluginThemeSpec } from "../types";

interface Props {
  tileId: string;
  /** The shell starts here. */
  spaceDir: string;
  theme: BuiltinTheme;
  /** Height covered by the floating tile header. */
  topInset?: number;
  onClose: () => void;
}

const FONT = '"JetBrains Mono", "Cascadia Mono", Consolas, ui-monospace, SFMono-Regular, Menlo, "Malgun Gothic", "Apple SD Gothic Neo", monospace';
const IS_MAC = /Mac/i.test(navigator.platform || navigator.userAgent);
const FALLBACK_SIZE = { cols: 80, rows: 24 };
/** Tiles animate their size. The shell redraws once they settle. */
const RESIZE_MS = 60;

const ACCENT = { cursor: "#5bb0ff", selectionBackground: "rgba(91, 176, 255, 0.32)", selectionInactiveBackground: "rgba(91, 176, 255, 0.2)" };
const slider = (rgb: string) => ({
  scrollbarSliderBackground: `rgba(${rgb}, 0.14)`, scrollbarSliderHoverBackground: `rgba(${rgb}, 0.22)`, scrollbarSliderActiveBackground: `rgba(${rgb}, 0.3)`,
});
/** Muted ANSI colors, so shell output stays as quiet as the rest of the app. */
const DARK: ITheme = {
  ...ACCENT, ...slider("255, 255, 255"), background: "#111113", foreground: "#e4e4e7", cursorAccent: "#111113",
  black: "#3d3d41", red: "#f0807b", green: "#9cc5a1", yellow: "#cfcab4", blue: "#8ab8e6", magenta: "#c0aad8", cyan: "#93c3c9", white: "#d4d4d8",
  brightBlack: "#8b8b93", brightRed: "#ff9a95", brightGreen: "#b5d8b9", brightYellow: "#e2ddc9", brightBlue: "#a9cdf2", brightMagenta: "#d3c1e6", brightCyan: "#afd6db", brightWhite: "#fafafa",
};
const LIGHT: ITheme = {
  ...ACCENT, ...slider("0, 0, 0"), background: "#f7f7f8", foreground: "#18181b", cursorAccent: "#f7f7f8",
  black: "#18181b", red: "#b3312c", green: "#35693c", yellow: "#66603f", blue: "#1f5c9e", magenta: "#6f4b94", cyan: "#256570", white: "#6b6b73",
  brightBlack: "#6b6b73", brightRed: "#c43c36", brightGreen: "#3f7a47", brightYellow: "#716a48", brightBlue: "#2a6cb5", brightMagenta: "#7f59a6", brightCyan: "#2e7481", brightWhite: "#3d3d41",
};
/** Fully transparent on glass: the tile behind already carries the tint. */
const GLASS: ITheme = { ...DARK, background: "rgba(0, 0, 0, 0)", foreground: "#f2f2f5", brightBlack: "#b4b4bd" };
const HEX = /^#[0-9a-f]{6}$/i;
function xtermTheme(theme: BuiltinTheme, plugin?: PluginThemeSpec): ITheme {
  const base = theme === "light" ? LIGHT : isGlassTheme(theme) ? GLASS : DARK;
  // xterm takes no CSS variables. Plain hex colors keep the terminal in step with the tile around it.
  const { "--color-sheet": sheet = "", "--color-fg": fg = "" } = plugin?.tokens ?? {};
  return { ...base, ...(HEX.test(sheet) ? { background: sheet, cursorAccent: sheet } : {}), ...(HEX.test(fg) ? { foreground: fg } : {}) };
}

/** Spawns and closes of one id run in order. A remounted tile reuses its id, so a late close would end the new shell. */
const queues = new Map<string, Promise<void>>();
function enqueue(id: string, job: () => Promise<void>) {
  const next = (queues.get(id) ?? Promise.resolve()).then(job).catch(() => {});
  queues.set(id, next);
}

export function TerminalPanel({ tileId, spaceDir, theme, topInset = 0, onClose }: Props) {
  const api = useHostApi();
  const host = useRef<HTMLDivElement>(null);
  const terminal = useRef<Terminal | null>(null);
  const restart = useRef(() => {});
  /** Why there is no shell, or null while one runs. */
  const [ended, setEnded] = useState<string | null>(null);
  const { pluginTheme } = useTheme();
  const initialTheme = useRef(xtermTheme(theme, pluginTheme));

  useEffect(() => {
    const ptyId = `${tileId}-${crypto.randomUUID().slice(0, 8)}`;
    const el = host.current!;
    const term = new Terminal({
      allowTransparency: true, cursorBlink: true, fontFamily: FONT, fontSize: 13, lineHeight: 1.25,
      minimumContrastRatio: 4.5, scrollback: 5000, theme: initialTheme.current,
    });
    terminal.current = term;
    const fitter = new FitAddon();
    term.loadAddon(fitter);
    term.open(el);

    let disposed = false;
    let running = false;
    let stopped = false;
    let sent = FALLBACK_SIZE;
    const fit = () => {
      if (el.clientWidth && el.clientHeight) fitter.fit();
      const { cols, rows } = term;
      if (!running || (cols === sent.cols && rows === sent.rows)) return;
      sent = { cols, rows };
      void api.resizeTerminal(ptyId, cols, rows).catch(() => {});
    };

    // One write at a time: concurrent calls could swap fast keystrokes.
    let input = "";
    let writing = false;
    const flush = async () => {
      if (writing) return;
      writing = true;
      while (running && input) {
        const data = input;
        input = "";
        await api.writeTerminal(ptyId, data).catch(() => {});
      }
      writing = false;
    };

    const subscriptions = [
      onTerminalData((e) => {
        if (!disposed && e.id === ptyId) term.write(e.data);
      }),
      onTerminalExit((e) => {
        if (disposed || e.id !== ptyId || !running) return;
        running = false;
        stopped = true;
        input = "";
        setEnded("터미널 종료" + (e.exitCode ? ` (코드 ${e.exitCode})` : ""));
      }),
    ];
    const spawn = () =>
      enqueue(ptyId, async () => {
        if (disposed || running) return;
        try {
          // The first output can arrive before the spawn call returns.
          await Promise.all(subscriptions);
          fit();
          sent = { cols: term.cols, rows: term.rows };
          running = true;
          await api.spawnTerminal({ id: ptyId, cwd: spaceDir, ...sent });
          fit();
          void flush();
        } catch (e) {
          running = false;
          stopped = true;
          if (!disposed) setEnded("터미널을 열지 못했습니다: " + errorText(e));
        }
      });
    restart.current = () => {
      setEnded(null);
      stopped = false;
      input = "";
      term.reset();
      term.focus();
      spawn();
    };

    term.onData((data) => {
      // Keys typed after the shell ended must not reach the next one.
      if (stopped) return;
      input += data;
      void flush();
    });
    term.attachCustomKeyEventHandler((e) => {
      // Tiling shortcuts belong to the dock.
      if (e.altKey && !e.ctrlKey && !e.metaKey && (e.code.startsWith("Arrow") || (e.code === "KeyZ" && !e.shiftKey))) return false;
      // Left to the webview, which pastes or copies. macOS uses Cmd for that. Without a selection Ctrl+C still interrupts.
      if (!IS_MAC && e.ctrlKey && !e.altKey && !e.metaKey && e.type === "keydown") {
        if (e.code === "KeyV") return false;
        if (e.code === "KeyC" && term.hasSelection()) {
          setTimeout(() => term.clearSelection());
          return false;
        }
      }
      return true;
    });
    spawn();

    let timer = 0;
    const observer = new ResizeObserver(() => {
      clearTimeout(timer);
      timer = window.setTimeout(fit, RESIZE_MS);
    });
    observer.observe(el);

    const close = () => (running ? api.closeTerminal(ptyId) : Promise.resolve());
    // A closed pop-out window never unmounts.
    const leave = () => void close().catch(() => {});
    window.addEventListener("pagehide", leave);
    return () => {
      disposed = true;
      terminal.current = null;
      clearTimeout(timer);
      observer.disconnect();
      window.removeEventListener("pagehide", leave);
      subscriptions.forEach((s) => void s.then((off) => off(), () => {}));
      enqueue(ptyId, close);
      term.dispose();
    };
  }, [tileId, spaceDir]);

  useEffect(() => {
    if (terminal.current) terminal.current.options.theme = xtermTheme(theme, pluginTheme);
  }, [theme, pluginTheme]);

  return (
    <div className="terminal-panel flex h-full min-h-0 flex-col bg-sheet" style={{ paddingTop: topInset }}>
      <div className="min-h-0 flex-1 overflow-hidden py-2 pr-1 pl-3">
        <div ref={host} className="h-full w-full overflow-hidden" />
      </div>
      {ended !== null && (
        <div role="status" className="flex h-[32px] shrink-0 items-center gap-1 border-t-[0.5px] border-line pr-1.5 pl-3 text-[12px] text-fg-muted">
          <span className="min-w-0 truncate" title={ended}>{ended}</span>
          <span aria-hidden>·</span>
          <button className="pill-btn" onClick={() => restart.current()}>
            <RotateCcw size={12} />다시 시작
          </button>
          <button className="icon-btn ml-auto size-[24px]!" title="타일 닫기" aria-label="터미널 타일 닫기" onClick={onClose}>
            <X size={13} />
          </button>
        </div>
      )}
    </div>
  );
}
