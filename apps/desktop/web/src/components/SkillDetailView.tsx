import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";
import { ArrowLeft, Ellipsis, FolderOpen } from "lucide-react";
import { api, errorText, isRemoteHost } from "../api";
import { notifySkillsChanged, skillBody, skillTemplate, useSkillsVersion } from "../lib/skills";
import type { SkillDetail, SkillEntry, SkillScope } from "../types";
import { Menu } from "./AgentControls";
import { MarkdownView } from "./MarkdownView";
import { alert, button, CopyButton, heading, iconButton, InfoRow, linkButton, list, pill, PluginAvatar, rows, Segmented, Switch, type Run, type Toast } from "./pluginUi";

export function SkillDetailView({ scope, slug, initialEditing = false, spaceDir, shadowed, busy, error, run, onToast, back, onBack, onCopied, toggle, draft, setDraft }: {
  scope: SkillScope;
  slug: string;
  initialEditing?: boolean;
  spaceDir?: string;
  /** This Space uses its own skill of the same name instead. */
  shadowed: boolean;
  busy: boolean;
  /** Failure of the last action. */
  error: string;
  run: Run;
  onToast: Toast;
  back: RefObject<(() => void) | null>;
  onBack: () => void;
  /** The skill was copied to this scope, replacing what was there. */
  onCopied: (to: SkillScope) => void;
  toggle: (skill: SkillEntry) => void;
  /** Unsaved SKILL.md, if any. */
  draft?: string;
  setDraft: (text?: string) => void;
}) {
  const version = useSkillsVersion();
  const [detail, setDetail] = useState<SkillDetail>();
  const [loadError, setLoadError] = useState("");
  const [editing, setEditing] = useState(initialEditing);
  const [confirming, setConfirming] = useState<"delete" | "copy">();
  const backButton = useRef<HTMLButtonElement>(null);
  const editor = useRef<HTMLTextAreaElement>(null);

  useEffect(() => { if (!editing) backButton.current?.focus({ preventScroll: true }); }, []);
  useEffect(() => {
    let live = true;
    api.readSkill(slug, { spaceDir, scope }).then(
      next => { if (live) { setDetail(next); setLoadError(""); } },
      err => { if (live) setLoadError(errorText(err)); },
    );
    return () => { live = false; };
  }, [slug, scope, spaceDir, version]);
  const loaded = !!detail;
  useEffect(() => { if (editing && loaded) editor.current?.focus({ preventScroll: true }); }, [editing, loaded]);
  // Escape leaves the innermost state first. An unsaved draft stays either way.
  useLayoutEffect(() => {
    back.current = () => {
      if (confirming) setConfirming(undefined);
      else if (editing) {
        setEditing(false);
        backButton.current?.focus({ preventScroll: true });
      }
      else onBack();
    };
    return () => { back.current = null; };
  }, [back, confirming, editing, onBack]);

  const backLink = <button ref={backButton} className={linkButton + " -ml-1 px-1"} onClick={onBack}><ArrowLeft size={13} />스킬로 돌아가기</button>;
  if (!detail) return <div className="min-w-0 space-y-3">
    {backLink}
    <p role={loadError ? "alert" : "status"} className={alert}>{loadError ? `스킬을 불러오지 못했습니다. ${loadError}` : "스킬을 불러오는 중…"}</p>
  </div>;

  const { entry: s, content, files } = detail;
  // Textareas only know \n, so anything else would look like a change.
  const saved = content.replace(/\r\n?/g, "\n");
  const text = draft ?? saved;
  const dirty = draft !== undefined;
  const other: SkillScope = scope === "global" ? "space" : "global";
  const otherName = other === "global" ? "전역" : "현재 Space";
  const replaces = scope === "global" ? shadowed : s.overridesGlobal;
  const openFolder = () => void run(() => api.openSkillsFolder(scope, { spaceDir, slug }));
  const copy = (overwrite: boolean) => void run(async () => {
    await api.copySkill(spaceDir!, scope, other, slug, overwrite);
    setConfirming(undefined);
    notifySkillsChanged();
    onToast(`${s.name} 스킬을 ${other === "global" ? "전역으로" : "현재 Space로"} 복사했습니다.`);
    onCopied(other);
  });
  const remove = () => void run(async () => {
    await api.deleteSkill(scope, slug, spaceDir);
    setDraft();
    onBack();
    notifySkillsChanged();
    onToast(`${s.name} 스킬을 삭제했습니다.`);
  });
  const save = () => void run(async () => {
    setDetail(await api.saveSkill(scope, slug, text, spaceDir));
    setDraft();
    setEditing(false);
    notifySkillsChanged();
    onToast("SKILL.md를 저장했습니다.");
  });
  const body = skillBody(text).trim();
  const savable = dirty && !!text.trim() && !busy;

  return <div className="min-w-0 space-y-6">
    <div className="space-y-3">
      {backLink}
      <div className="flex items-center gap-3">
        <PluginAvatar name={s.name} large />
        <div className="min-w-0 flex-1">
          <h3 className="truncate text-[15px] font-medium text-fg">{s.name}</h3>
          <p className="text-[12px] leading-[18px] text-fg-muted [overflow-wrap:anywhere]">
            {["/" + slug, scope === "global" ? "전역" : "Space", `파일 ${files.length}개`, s.overridesGlobal && "전역 스킬 오버라이드"].filter(Boolean).join(" · ")}
          </p>
        </div>
        {spaceDir && !shadowed && <Switch on={s.enabled} label={s.name + " 사용"} title={s.enabled ? "이 Space에서 끄기" : "이 Space에서 켜기"} disabled={busy} onClick={() => toggle(s)} />}
        <Menu below align="right" title={s.name + " 작업"} className={iconButton} trigger={<Ellipsis size={16} />}>
          {!isRemoteHost() && <button type="button" className="menu-item disabled:opacity-40" disabled={busy} onClick={openFolder}>폴더 열기</button>}
          {spaceDir && <button type="button" className="menu-item disabled:opacity-40" disabled={busy} onClick={() => replaces ? setConfirming("copy") : copy(false)}>
            {other === "global" ? "전역으로 복사" : "현재 Space로 복사"}
          </button>}
          <div className="menu-sep" />
          <button type="button" className="menu-item disabled:opacity-40" disabled={busy} onClick={() => setConfirming("delete")}>삭제</button>
        </Menu>
      </div>
      {confirming && <div key={confirming} role="group" aria-label={confirming === "delete" ? "삭제 확인" : "덮어쓰기 확인"} className={alert + " flex flex-wrap items-center justify-end gap-2"}>
        <span className="flex-[1_1_220px]">{confirming === "copy" ? `${otherName}에 같은 이름의 스킬이 있습니다. 덮어쓸까요?`
          : "스킬 폴더와 모든 파일을 삭제할까요?" + (s.overridesGlobal ? " 이후 이 Space는 전역 스킬을 사용합니다." : "")}</span>
        <button autoFocus className={button} disabled={busy} onClick={() => setConfirming(undefined)}>취소</button>
        <button className={button + " text-danger!"} disabled={busy} onClick={() => confirming === "delete" ? remove() : copy(true)}>{confirming === "delete" ? "삭제" : "덮어쓰기"}</button>
      </div>}
      {s.description && <p className="text-[12.5px] leading-[19px] text-fg-muted [overflow-wrap:anywhere]">{s.description}</p>}
      {shadowed && <p className={alert}>이 Space에서는 같은 이름의 Space 스킬이 대신 사용됩니다.</p>}
      {(error || loadError) && <p role="alert" className={alert}>{error || loadError}</p>}
    </div>

    <section>
      <div className="mb-2 flex items-center gap-2">
        <h4 className={heading}>SKILL.md</h4>
        {dirty && <span role="status" className={pill}>저장 안 됨</span>}
        {(s.hasSkillMd || dirty) && <div className="ml-auto"><Segmented label="SKILL.md 보기" value={editing ? "edit" : "preview"} change={mode => setEditing(mode === "edit")}
          options={[["preview", "미리보기"], ["edit", "편집"]]} /></div>}
      </div>
      {!s.hasSkillMd && !dirty ? <div className={list + " flex items-center justify-between gap-3 px-4 py-3"}>
        SKILL.md가 없어 에이전트가 이 스킬을 사용할 수 없습니다.
        <button className={button} onClick={() => { setDraft(skillTemplate(slug, "")); setEditing(true); }}>SKILL.md 작성</button>
      </div> : editing ? <div className="space-y-3">
        <textarea ref={editor} aria-label="SKILL.md 내용" spellCheck={false} disabled={busy} value={text}
          onChange={e => setDraft(e.target.value === saved && s.hasSkillMd ? undefined : e.target.value)}
          className="scroll-thin block h-[320px] min-h-[260px] w-full resize-y rounded-[12px] border-[0.5px] border-line-2 bg-band/65 px-4 py-3 font-mono text-[12px] leading-[19px] text-fg outline-none! hover:border-line-3 focus:border-line-3" />
        <div className="flex items-center justify-end gap-2">
          <button className={button} disabled={busy} onClick={() => { setDraft(); setEditing(false); }}>취소</button>
          <button className={button + (savable ? " btn-primary" : "")} disabled={!savable} onClick={save}>저장</button>
        </div>
      </div> : <div className={list + " space-y-3 px-4 py-3.5"}>
        {!!s.tags?.length && <div className="flex flex-wrap gap-1.5">{s.tags.map((tag, i) => <span key={i} className={pill}>{tag}</span>)}</div>}
        {body ? <div className="text-[13px] leading-[20px] text-fg-soft"><MarkdownView text={body} compact /></div>
          : <p className="text-fg-muted">본문이 없습니다.</p>}
      </div>}
    </section>

    {files.length > 0 && <section>
      <div className="mb-2 flex items-center gap-2">
        <h4 className={heading}>포함된 파일</h4>
        {!isRemoteHost() && <button className={linkButton + " ml-auto px-1 disabled:opacity-45"} disabled={busy} onClick={openFolder}><FolderOpen size={12} />폴더 열기</button>}
      </div>
      <ul className={rows + " scroll-thin max-h-64 overflow-y-auto"}>
        {files.map(path => <li key={path} className="px-4 py-2 font-mono text-[11.5px] leading-[18px] text-fg-soft select-text [overflow-wrap:anywhere]">{path}</li>)}
      </ul>
    </section>}

    <section>
      <h4 className={heading + " mb-2"}>정보</h4>
      <div className={rows}>
        <InfoRow label="경로">
          <span className="min-w-0 flex-1 font-mono text-[11.5px] leading-[18px] text-fg-muted select-text [overflow-wrap:anywhere]">{s.path}</span>
          <CopyButton label="경로 복사" value={s.path} onToast={onToast} />
        </InfoRow>
      </div>
    </section>
  </div>;
}
