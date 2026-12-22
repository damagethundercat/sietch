import { useArtifactSrc } from "../../lib/artifact";
import { SchemaFields, schemaValid, schemaValues } from "../PluginsSettings";
import type { PluginGeneratorSpec } from "../../types";
import { Picker } from "../AgentControls";
import { ArrowUp, FileUp, MessageSquare, StickyNote, X } from "lucide-react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { ASPECT_RATIOS, IMAGE_MODELS, type AppSettings, type CanvasArtifact, type ImageModelId, type ImageSize } from "../../types";

export interface QuickGenerateRequest {
  modelId: ImageModelId;
  prompt: string;
  referenceIds: string[];
  aspectRatio?: string;
  imageSize?: ImageSize;
  params?: Record<string, unknown>;
  jobId?: string;
  pluginId?: string;
}

interface Props {
  generators: PluginGeneratorSpec[];
  left: number;
  top: number;
  /** Height covered by the floating tile header. */
  topInset?: number;
  settings: AppSettings | null;
  references: CanvasArtifact[];
  spaceDir?: string;
  localOnly?: boolean;
  generateOnly?: boolean;
  onGenerate: (req: QuickGenerateRequest) => void;
  onAskAgent: () => void;
  onAddNote: () => void;
  onImport: () => void;
  onClose: () => void;
}

const LS_MODEL = "sietch.quick.model";
const LS_RATIO = "sietch.quick.ratio";
const LS_SIZE = "sietch.quick.size";

export function QuickPopover({ localOnly, generators, left, top, topInset = 0, settings, references, spaceDir, generateOnly, onGenerate, onAskAgent, onAddNote, onImport, onClose }: Props) {
  const available = useMemo(
    () =>
      [...IMAGE_MODELS.filter((m) => !localOnly && (m.provider === "gemini" ? settings?.geminiApiKeyConfigured : settings?.openaiApiKeyConfigured)),
        ...generators.map(g => ({ id: g.modelId, label: g.label }))],
    [settings, generators, localOnly],
  );
  const [modelId, setModelId] = useState<ImageModelId>(() =>
    localStorage.getItem(LS_MODEL) || available[0]?.id || "");
  useEffect(() => {
    if (!modelId || (localOnly && !available.some(m => m.id === modelId))) setModelId(available[0]?.id ?? "");
  }, [available, modelId, localOnly]);
  const canGenerate = available.some(m => m.id === modelId);
  const unavailable = !!modelId && !canGenerate;
  const generator = generators.find(g => g.modelId === modelId);

  // Legacy quick.params stored entire forms, including untouched defaults.
  const storageKey = "sietch.quick.overrides." + modelId;
  const [expanded, setExpanded] = useState(false);
  const [drafts, setDrafts] = useState<Record<string, Record<string, unknown>>>({});
  const saved = useMemo<Record<string, unknown>>(() => {
    try { return JSON.parse(localStorage.getItem(storageKey) ?? "{}") ?? {}; }
    catch { return {}; }
  }, [storageKey]);
  const schema = generator?.paramsSchema ?? [];
  const draft = drafts[storageKey] ?? saved;
  const values = schemaValues(schema, draft);
  const overrides: Record<string, unknown> = {};
  const params: Record<string, unknown> = {};
  for (const field of schema) {
    const key = field.key;
    if (Object.hasOwn(draft, key)) {
      // Keep in-progress edits (including cleared numeric inputs) visible.
      if (draft !== saved) values[key] = draft[key];
      if (values[key] != null) overrides[key] = values[key];
    }
    if (values[key] != null && (Object.hasOwn(overrides, key) || (field.required && field.defaultValue == null))) {
      params[key] = values[key];
    }
  }
  const valid = schemaValid(schema, values);
  const [ratio, setRatio] = useState<string>(() => localStorage.getItem(LS_RATIO) ?? "auto");
  const [size, setSize] = useState<ImageSize>(() => (localStorage.getItem(LS_SIZE) as ImageSize | null) ?? "1K");
  const [prompt, setPrompt] = useState("");
  const taRef = useRef<HTMLTextAreaElement>(null);

  const [candidates, setCandidates] = useState(references);
  const kinds = !generator ? ["image"] : !generator.supportsReferences ? []
    : generator.acceptedReferenceKinds ?? (generator.supportsMask ? ["image", "mask"] : ["image"]);
  const refs = canGenerate ? candidates.filter(a => kinds.includes(a.mediaKind))
    .slice(0, Math.max(0, generator?.maxReferences ?? candidates.length)) : [];

  // Keep @mentions attached to the same artifacts when filtering or removing references.
  const previous = useRef<CanvasArtifact[]>([]);
  useLayoutEffect(() => {
    if (!canGenerate) return;
    const before = previous.current;
    previous.current = refs;
    if (before.every((a, i) => refs[i]?.id === a.id)) return;
    setPrompt(text => text.replace(/@(\d+)\b/g, (token, digits) => {
      const artifact = before[Number(digits) - 1];
      if (!artifact) return token;
      const index = refs.findIndex(a => a.id === artifact.id);
      return index < 0 ? "" : "@" + (index + 1);
    }));
  }, [canGenerate, refs]);
  const panel = useRef<HTMLDivElement>(null);

  useEffect(() => {
    (taRef.current ?? panel.current)?.focus({ preventScroll: true });
  }, [left, top]);

  useLayoutEffect(() => {
    const el = panel.current!;
    const canvas = el.closest<HTMLElement>(".dot-grid");
    if (!canvas) return;
    const place = () => {
      el.style.top = Math.max(topInset + 8, Math.min(top, canvas.clientHeight - el.offsetHeight - 8)) + "px";
      el.style.left = Math.max(8, Math.min(left, canvas.clientWidth - el.offsetWidth - 8)) + "px";
    };
    const observer = new ResizeObserver(place);
    observer.observe(canvas);
    observer.observe(el);
    place();
    return () => observer.disconnect();
  }, [left, top]);

  useLayoutEffect(() => {
    const el = taRef.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = Math.min(200, el.scrollHeight) + "px";
  }, [prompt, available.length]);

  function insertRef(index: number) {
    const el = taRef.current;
    if (!el) return;
    el.focus();
    el.setRangeText(`@${index + 1} `, el.selectionStart, el.selectionEnd, "end");
    setPrompt(el.value);
  }

  const submit = () => {
    const p = prompt.trim();
    if (!p || !canGenerate) return;
    if (!valid) { setExpanded(true); return; }
    try {
      localStorage.setItem(LS_MODEL, modelId);
      if (generator) localStorage.setItem(storageKey, JSON.stringify(overrides));
      else {
        localStorage.setItem(LS_RATIO, ratio);
        localStorage.setItem(LS_SIZE, size);
      }
    } catch { /* 저장 공간이 부족해도 생성은 계속합니다. */ }
    if (generator) {
      onGenerate({ referenceIds: refs.map(a => a.id), modelId, prompt: p, params,
        pluginId: generator.pluginId, jobId: crypto.randomUUID() });
      return;
    }
    onGenerate({ referenceIds: refs.map((a) => a.id), modelId, prompt: p, aspectRatio: ratio === "auto" ? undefined : ratio, imageSize: size });
  };

  return (
    <div
      ref={panel}
      tabIndex={-1}
      role="group"
      aria-label="캔버스 작업"
      className="menu pop-in absolute z-40 w-[360px] max-w-[calc(100%-16px)] max-h-[calc(100%-16px)] overflow-y-auto scroll-thin rounded-[10px]! bg-sheet! p-2! outline-none!"
      onPointerDown={(e) => e.stopPropagation()}
      onDoubleClick={(e) => e.stopPropagation()}
      onContextMenu={(e) => e.stopPropagation()}
      onKeyDown={(e) => {
        e.stopPropagation();
        if (e.key === "Escape" && !e.currentTarget.querySelector(":popover-open") && !e.nativeEvent.isComposing) onClose();
      }}
    >
      {localOnly && !available.length && <p className="p-2 text-xs text-fg-muted">사용 가능한 로컬 생성기가 없습니다.</p>}
      {modelId ? (
        <div className="rounded-[10px] border-[0.5px] border-tint/10 bg-band transition-colors focus-within:border-tint/[0.18]">
          {unavailable && <p role="alert" className="px-3 pt-2 text-xs text-fg-soft">
            선택한 생성기를 사용할 수 없습니다. 다른 모델을 선택해 주세요.
          </p>}
          {canGenerate && candidates.length > 0 && (
            <p className="px-3 pt-2 text-xs text-fg-muted">
              레퍼런스 {refs.length}개
              {(!kinds.length || generator?.maxReferences === 0) ? " · 미지원"
                : generator?.maxReferences != null && " · 최대 " + generator.maxReferences + "개"}
              {refs.length < candidates.length && " · " + (candidates.length - refs.length) + "개 제외"}
            </p>
          )}
          {refs.length > 0 && (
            <div className="scroll-thin flex gap-1.5 overflow-x-auto px-2 pt-2">
              {refs.map((a, i) => (
                <div key={a.id} className="flex shrink-0 items-center rounded-[8px] border-[0.5px] border-tint/10 bg-base p-1">
                  <button className="flex items-center gap-1.5 text-[12px] text-fg-soft hover:text-fg" title={`@${i + 1} 삽입`}
                    onMouseDown={(e) => e.preventDefault()} onClick={() => insertRef(i)}>
                    <RefThumb a={a} spaceDir={spaceDir} />
                    @{i + 1}
                  </button>
                  <button className="icon-btn size-5!" title={`@${i + 1} 제외`} onClick={() => setCandidates(candidates.filter(item => item.id !== a.id))}><X size={12} /></button>
                </div>
              ))}
            </div>
          )}
          <textarea
            ref={taRef}
            aria-label="이미지 생성 프롬프트"
            value={prompt}
            onChange={(e) => setPrompt(e.target.value)}
            onKeyDown={(e) => {
              if (e.nativeEvent.isComposing || e.keyCode === 229) return;
              if (e.key === "Enter" && !e.shiftKey) {
                e.preventDefault();
                submit();
              }
            }}
            rows={2}
            placeholder="무엇을 만들까요?"
            className="scroll-thin block max-h-[200px] w-full resize-none bg-transparent px-3 pt-2.5 pb-2 text-[13.5px] leading-[22px] text-fg outline-none focus:outline-none focus-visible:outline-none! placeholder:text-fg-faint"
          />
          {generator && expanded && <div className="scroll-thin mx-2 mb-2 max-h-60 overflow-y-auto border-y border-line py-1">
            {Object.keys(draft).length > 0 && (
              <button className="btn h-7 text-xs text-fg-muted" onClick={() => {
                setDrafts(old => ({ ...old, [storageKey]: {} }));
                try { localStorage.removeItem(storageKey); } catch { /* Keep the in-memory reset. */ }
              }}>초기화</button>
            )}
            <SchemaFields schema={schema} values={values} change={(key, value) =>
              setDrafts(old => ({ ...old, [storageKey]: { ...(old[storageKey] ?? saved), [key]: value } }))} />
          </div>}
          <div className="flex items-center gap-0.5 px-2 pb-2 [&>.agent-picker]:px-2! [&>.agent-picker:first-child]:min-w-0 [&>.agent-picker:not(:first-child)]:shrink-0">
            <Picker title="이미지 모델" value={modelId} change={(v) => setModelId(v as ImageModelId)}
              options={[...(unavailable ? [{ value: modelId, label: modelId + " (사용 불가)" }] : []),
                ...available.map(m => ({ value: m.id, label: m.label }))]} />
            {unavailable ? null : generator ? (generator.paramsSchema.length > 0 &&
              <button className="btn h-7 shrink-0 text-xs" aria-expanded={expanded} onClick={() => setExpanded(!expanded)}>옵션{!valid && " *"}</button>
            ) : <>
            <Picker title="화면 비율" value={ratio} change={setRatio}
              options={ASPECT_RATIOS.map((value) => ({ value, label: value === "auto" ? "Auto" : value }))} />
            <Picker title="이미지 크기" value={size} change={(v) => setSize(v as ImageSize)}
              options={["1K", "2K", "4K"].map((value) => ({ value, label: value }))} />
            </>}
            <button className="send-btn ml-auto rounded-full" disabled={!canGenerate || !prompt.trim()} onClick={submit} title="생성 (Enter)">
              <ArrowUp size={15} />
            </button>
          </div>
        </div>
      ) : null}
      {!generateOnly && (
        <div className={modelId ? "mt-1.5" : ""}>
          {!localOnly && <button autoFocus={!modelId} className="menu-item" onClick={onAskAgent}>
            <MessageSquare size={15} className="text-fg-muted" /> 에이전트에게 지시하기
          </button>}
          <button className="menu-item" onClick={onAddNote}>
            <StickyNote size={15} className="text-fg-muted" /> 메모 추가 <span className="kbd">T</span>
          </button>
          <button className="menu-item" onClick={onImport}>
            <FileUp size={15} className="text-fg-muted" /> 파일 가져오기
          </button>
        </div>
      )}
      {!modelId && <div className="px-2.5 pt-1.5 pb-1 text-[12px] leading-[18px] text-fg-muted">설정에서 이미지 API 키를 등록하거나 생성 플러그인을 활성화하면 여기서 바로 생성할 수 있어요.</div>}
    </div>
  );
}

function RefThumb({ a, spaceDir }: { a: CanvasArtifact; spaceDir?: string }) {
  const { src, onError } = useArtifactSrc(a, false, spaceDir);
  if (a.mediaKind === "video") return <video src={src} muted preload="metadata" className="size-7 rounded-[5px] object-cover" />;
  return <img src={src} onError={onError} alt="" draggable={false} className="size-7 rounded-[5px] object-cover" />;
}
