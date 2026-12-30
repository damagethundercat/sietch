import { AgentPlanPill } from "./AgentPlanPill";
import { MarkdownView } from "./MarkdownView";
import { MediaThumb } from "./MediaThumb";
import { AgentControls, agentOptions, Menu, profileSettings, profileUpdate, providerKey } from "./AgentControls";
import { Minimize2, ArrowUp, Ban, Check, ChevronDown, ChevronRight, Film, GitBranch, Image as ImageIcon, ImageUp, Loader2, Music, Pencil, Play, Plus, Square, SquareArrowOutUpRight, StickyNote, TriangleAlert, X } from "lucide-react";
import { Fragment, useEffect, useId, useImperativeHandle, useLayoutEffect, useMemo, useRef, useState, type ClipboardEvent, type MouseEvent, type ReactNode, type Ref } from "react";
import { api, blobToBase64, errorText, getActiveHostId, mediaSrc } from "../api";
import { spaceKey } from "../lib/hosts";
import { artifactCaption, audioFormat, formatDuration, useArtifactPreview } from "../lib/artifact";
import { isArtifactDeleted } from "../lib/artifactSource";
import { classifyStep, liveStep, summarizeSteps } from "../lib/commandLabel";
import {
  canSteer, draftAnswer, EMPTY_QUESTION_DRAFT, formatAnswers, toggleCustom, toggleOption, type QuestionDraft, type QuestionsItem,
} from "../lib/agentQuestions";
import { compactTokens, contextUsage, pct } from "../lib/usage";
import { HoverCard, SlimBar, useHoverCard } from "./HoverCard";
import { ProviderLogo, providerNames } from "./ProviderLogo";
import { defaultAcpProviderId, findAcpProvider, providerLabel, withAcpProvider } from "../lib/acp";
import { Ring } from "./Ring";
import {
  activeReferences, aliasQuery, canvasReferences, matchReferences, mentionedAliases, removeMention, splitMentions, toRunReference,
  type AliasPins, type CanvasReference,
} from "../lib/references";
import { matchSkills, skillQuery, useSkillsVersion } from "../lib/skills";
import {
  buildComposerPrefixes, collectComposerControls, collectSlashCommands, expandSlashPrompt, filterSlashCommands, parseSlashInput, pluginPanelId,
} from "../lib/pluginComposer";
import { setComposerControl, useComposerControls } from "../lib/prefs";
import { ComposerControlMenu, ComposerControlRow } from "./ComposerControls";
import { refLabel, type AgentSession, type AssistantItem, type SubagentRun, type Turn, type TurnRef } from "../agentSession";
import type { AgentOptions, AgentProvider, AppSettings, CanvasArtifact, PluginComposerControlSpec, PluginInfo, PluginSlashCommandSpec, SelectionSnapshot, SkillEntry, SpaceBoard } from "../types";

export interface AgentPanelHandle {
  focus(insert?: string): void;
  /** Puts a message in the composer without sending it, with canvas items attached. An unsent message stays above it. */
  prefill(text: string, itemIds?: string[]): void;
}

export interface PreviewMediaFile {
  filePath: string;
  name: string;
  mediaKind: "image" | "video" | "audio";
  durationSecs?: number;
}

interface Props {
  panelButtons?: import("react").ReactNode;
  /** Unlocks a Space an older version saved as local-only. */
  onClearLocalOnly?: () => void;
  ref?: Ref<AgentPanelHandle>;
  session: AgentSession;
  sessionId?: string;
  settings: AppSettings | null;
  board: SpaceBoard | null;
  selection: SelectionSnapshot;
  plugins: PluginInfo[];
  toast: (message: string, kind?: "info" | "error") => void;
  /** Takes the full dock id. The label names who asked when the panel is missing. */
  onOpenPluginPanel: (panelId: string, label: string) => void;
  onOpenSettings: () => void;
  onFocusArtifact: (id: string) => void;
  /** Opens a local scratch/CoT media file in the lightbox. */
  onPreviewFile?: (file: PreviewMediaFile) => void;
  /** Opens a subagent run in its own dedicated tile/tab. */
  onOpenSubagent?: (workerRunId: string) => void;
  /** Shows the conversation just forked from this one, already created and selected. */
  onForked?: (sessionId: string) => void;
  /** Opens the file picker. Imported files land on the canvas, selected. */
  onAttach: () => void;
  update: (u: import("../types").SettingsUpdate) => void;
}

const QUEUE_BTN = "flex size-[20px] shrink-0 items-center justify-center rounded-[5px] text-fg-muted hover:bg-hover hover:text-fg";
const missingCli: Record<AgentProvider, string> = {
  codex: "Codex를 찾지 못했습니다",
  antigravity: "Antigravity (agy)를 찾지 못했습니다",
  claude: "Claude Code (claude)를 찾지 못했습니다",
  acp: "ACP 에이전트를 찾지 못했습니다",
};

/** Below this composer width the toolbar collapses into one button. */
const COMPACT_W = 510;

/** An unsent message with the references it uses. */
interface Draft {
  text: string;
  /** Ids attached from the `+` menu without a mention. */
  attached: string[];
  pins: AliasPins;
  /** Clipboard images, already saved in `scratch/`. */
  pasted: PastedImage[];
}
interface PastedImage {
  filePath: string;
  name: string;
}
const EMPTY_DRAFT: Draft = { text: "", attached: [], pins: {}, pasted: [] };
const PASTE_TYPES = /^image\/(png|jpeg|webp|gif)$/;
/** Unsent messages by Space and session. They outlive the tile, which remounts when it switches sessions. */
const savedDrafts = new Map<string, Draft>();
const MAX_SUGGESTIONS = 40;
/** `/blind`, `/blind on`, `/blind off` or `/blind <message>`. The same for `/creator`. */
const MODE_COMMAND = /^\/(blind|creator)(?:\s+([\s\S]+))?$/i;
/** What a plugin action says about itself, if anything. */
const resultMessage = (result: unknown) => {
  const message = result && typeof result === "object" && "message" in result ? result.message : undefined;
  return typeof message === "string" && message.trim() ? message : undefined;
};

const SKILLS_STALE_MS = 15_000;
const NO_SKILLS: SkillEntry[] = [];
/** Skills by Space, shared by every chat tile. */
const skillCache = new Map<string, { at: number; version: number; skills: SkillEntry[]; loading?: Promise<SkillEntry[]> }>();

/** Asks the backend only when the last answer is stale or from before a change. A failure keeps what was known. */
function loadSkills(spaceDir: string, version: number): Promise<SkillEntry[]> {
  const known = skillCache.get(spaceDir);
  if (known?.version === version) {
    if (known.loading) return known.loading;
    if (Date.now() - known.at < SKILLS_STALE_MS) return Promise.resolve(known.skills);
  }
  const last = known?.skills ?? NO_SKILLS;
  const loading = api.listSkills(spaceDir).catch(() => last).then((skills) => {
    // An answer from before a change must not replace the newer one.
    if (skillCache.get(spaceDir)?.version === version) skillCache.set(spaceDir, { at: Date.now(), version, skills });
    return skills;
  });
  skillCache.set(spaceDir, { at: 0, version, skills: last, loading });
  return loading;
}

/** Skills of a Space, checked again each time a `/` query opens and whenever a skill changes. */
function useSkills(spaceDir: string | undefined, querying: boolean): SkillEntry[] {
  const version = useSkillsVersion();
  const [loaded, setLoaded] = useState<{ spaceDir: string; skills: SkillEntry[] } | null>(null);
  useEffect(() => {
    if (!spaceDir) return;
    let live = true;
    void loadSkills(spaceDir, version).then((skills) => live && setLoaded({ spaceDir, skills }));
    return () => { live = false; };
  }, [spaceDir, querying, version]);
  return loaded && loaded.spaceDir === spaceDir ? loaded.skills : NO_SKILLS;
}

export function AgentPanel({ panelButtons, onClearLocalOnly, ref, session, sessionId, settings, board, selection, plugins, toast, onOpenPluginPanel, onOpenSettings, onFocusArtifact, onPreviewFile, onOpenSubagent, onForked, onAttach, update }: Props) {
  const id = sessionId ?? session.id;
  // sessions.json still loading: block every mutation so nothing can be saved over it.
  const loading = !session.hydrated;
  const { turns = [], compacting, threadId, plan, running = false, provider = "codex", usage, accountId, acpProviderId: chatAcpId, slotOptions, profileId, fastMode, blindMode = false, creatorMode = false, queued = [] } = session.get(id) ?? {};
  // A profile deleted in Settings simply stops applying.
  const acpProviderId = provider === "acp" && settings ? chatAcpId ?? defaultAcpProviderId(settings) : undefined;
  const savedProfile = settings?.agentProfiles.find((p) => p.id === profileId && p.provider === provider
    && (!acpProviderId || !p.acpProviderId || p.acpProviderId === acpProviderId));
  // Fast Mode set by hand wins over the profile and leaves the rest of it alone.
  const profile = savedProfile && fastMode !== undefined ? { ...savedProfile, fastMode } : savedProfile;
  const baseSettings = settings && acpProviderId
    ? withAcpProvider(settings, acpProviderId, slotOptions?.acpProviderId === acpProviderId ? slotOptions.model : undefined) : settings;
  const chatSettings = baseSettings && profileSettings(baseSettings, profile);
  const draftKey = JSON.stringify([board && spaceKey(getActiveHostId(), board.spaceDir), id]);
  const [drafts, setDrafts] = useState<Record<string, Draft>>({});
  const draft = drafts[draftKey] ?? savedDrafts.get(draftKey) ?? EMPTY_DRAFT;
  const { text: input, attached, pins } = draft;
  const pasted = blindMode ? [] : draft.pasted;
  const refs = useMemo(() => (board ? canvasReferences(board, selection, pins) : []), [board, selection, pins]);
  const active = useMemo(() => activeReferences(refs, input, attached), [refs, input, attached]);
  const mentioned = useMemo(() => new Set(mentionedAliases(input)), [input]);
  const setDraft = (text: string, nextAttached = attached) => {
    // Aliases in use stay bound to their items, whatever is selected next, even if the item is deleted.
    const nextPins: AliasPins = {};
    for (const alias of mentionedAliases(text)) {
      const target = pins[alias] ?? refs.find((r) => r.alias === alias)?.id;
      if (target) nextPins[alias] = target;
    }
    for (const r of refs) if (nextAttached.includes(r.id)) nextPins[r.alias] = r.id;
    patchDraft(draftKey, { text, attached: nextAttached, pins: nextPins });
  };
  /** Builds on the latest draft, so an image that took a while to save never undoes what was typed since. */
  const patchDraft = (key: string, patch: Partial<Draft> | ((draft: Draft) => Partial<Draft>)) => {
    const last = savedDrafts.get(key) ?? EMPTY_DRAFT;
    const next = { ...last, ...(typeof patch === "function" ? patch(last) : patch) };
    savedDrafts.set(key, next);
    setDrafts((prev) => ({ ...prev, [key]: next }));
  };
  /** How many clipboard images are still being saved, by draft. */
  const [saving, setSaving] = useState<Record<string, number>>({});
  const [notice, setNotice] = useState<string | null>(null);
  const isSaving = !!saving[draftKey];
  const paste = (e: ClipboardEvent<HTMLTextAreaElement>) => {
    const files = [...e.clipboardData.items].flatMap((item) => (item.kind === "file" && PASTE_TYPES.test(item.type) ? item.getAsFile() ?? [] : []));
    if (!files.length || !board || loading) return;
    e.preventDefault();
    e.stopPropagation();
    if (blindMode) return setNotice("블라인드 모드에서는 이미지를 붙여넣을 수 없습니다.");
    setNotice(null);
    const { spaceDir } = board;
    const key = draftKey;
    const count = (n: number) => setSaving((prev) => ({ ...prev, [key]: (prev[key] ?? 0) + n }));
    count(1);
    void (async () => {
      try {
        // One by one, so the images keep the order of the clipboard.
        for (const file of files) {
          const { filePath, name } = await api.savePastedImage(spaceDir, file.type, await blobToBase64(file), file.name || undefined);
          patchDraft(key, ({ pasted }) => ({ pasted: [...pasted, { filePath, name }] }));
        }
      } catch (err) {
        setNotice(`이미지를 붙여넣지 못했습니다: ${errorText(err)}`);
      } finally {
        count(-1);
      }
    })();
  };
  const fork = async (turnId: string) => {
    const next = await session.forkAt(id, turnId);
    if (next) onForked?.(next);
  };
  useEffect(() => { stickRef.current = true; }, [id]);
  const taRef = useRef<HTMLTextAreaElement>(null);
  const scrollRef = useRef<HTMLDivElement>(null);
  const stickRef = useRef(true);

  // Suggestions keep the selection order. References from elsewhere on the canvas follow.
  const suggested = refs.filter((r) => r.selected && !(blindMode && r.artifact));
  const chips = [...suggested, ...active.filter((r) => !r.selected && !(blindMode && r.artifact))];

  /** Replaces a range of the message, the current selection by default, with one word. */
  const insertWord = (word: string, start = taRef.current?.selectionStart ?? input.length, end = taRef.current?.selectionEnd ?? input.length) => {
    const before = input.slice(0, start);
    const after = input.slice(end);
    const head = before + (before && !/\s$/.test(before) ? " " : "") + word;
    setDraft(head + (after.startsWith(" ") ? after : " " + after));
    const at = head.length + 1;
    setCaret(at);
    restoreCaret.current = at;
  };
  // In the same commit as the text: a frame later, a fast next key would land at the wrong place.
  const restoreCaret = useRef<number | null>(null);
  useLayoutEffect(() => {
    const at = restoreCaret.current;
    if (at === null) return;
    restoreCaret.current = null;
    taRef.current?.focus();
    taRef.current?.setSelectionRange(at, at);
  }, [draft]);
  const detach = (r: CanvasReference) => {
    setDraft(removeMention(input, r.alias), attached.filter((x) => x !== r.id));
    setCaret(null);
    taRef.current?.focus();
  };

  // `@` suggestions for the token at the caret. `caret` is null while the message is not being edited.
  const [caret, setCaret] = useState<number | null>(null);
  const [dismissed, setDismissed] = useState<number | null>(null);
  const [cursor, setCursor] = useState(0);
  const token = caret === null ? null : aliasQuery(input, caret);
  const query = token?.text;
  const suggestions = useMemo(() => (query === undefined ? [] : matchReferences(refs, query).slice(0, MAX_SUGGESTIONS)), [refs, query]);
  const suggestingRefs = !!token && token.start !== dismissed && suggestions.length > 0;
  // `/` suggestions work the same way and give way to `@`.
  const skillToken = caret === null || suggestingRefs ? null : skillQuery(input, caret);
  const skillText = skillToken?.text;
  const skills = useSkills(board?.spaceDir, !!skillToken);
  const foundSkills = useMemo(() => (skillText === undefined ? [] : matchSkills(skills, skillText).slice(0, MAX_SUGGESTIONS)), [skills, skillText]);
  const slashCommands = useMemo(() => collectSlashCommands(plugins), [plugins]);
  // Commands only work at the start of a message. There they win over a skill of the same name.
  const commandText = skillToken ? parseSlashInput(input.slice(0, caret!))?.query : null;
  const atStart = typeof commandText === "string";
  const skillMatches = atStart ? foundSkills.filter((s) => !slashCommands.some((c) => c.name === s.slug.toLowerCase())) : foundSkills;
  const foundCommands = atStart ? filterSlashCommands(slashCommands, commandText) : [];
  const exactCommand = foundCommands.some((c) => c.name === commandText);
  // A finished skill name is not pushed down by commands that merely contain it.
  const commands = !exactCommand && skillMatches.some((s) => s.slug.toLowerCase() === commandText) ? [] : foundCommands;
  const commandCount = commands.length;
  const commandOn = (name: string) => (name === "blind" && blindMode) || (name === "creator" && creatorMode);
  // A finished `/slug` needs no more suggestions, so Enter sends it.
  const skillDone = commandCount ? exactCommand
    : skillMatches.length === 1 && skillMatches[0].slug.toLowerCase() === skillText?.toLowerCase();
  const suggestingSkills = !!skillToken && skillToken.start !== dismissed && commandCount + skillMatches.length > 0 && !skillDone;
  const suggesting = suggestingRefs || suggestingSkills;
  const openToken = suggestingRefs ? token : skillToken;
  const tokenStart = (token ?? skillToken)?.start;
  useEffect(() => setCursor(0), [tokenStart, query, skillText]);
  useEffect(() => setDismissed(null), [tokenStart]);
  const optionCount = suggestingRefs ? suggestions.length : commandCount + skillMatches.length;
  const choice = Math.min(cursor, optionCount - 1);
  /** `complete`: only writes the name, as Tab does. */
  const pick = (i: number, complete = false) => {
    if (!openToken) return;
    const command = suggestingRefs ? undefined : commands[i];
    // Nothing left to type, so a plugin command without arguments runs right away.
    if (command?.spec && !command.argumentHint && !complete && !input.slice(caret!).trim()) return runSlashCommand(command.spec, "");
    insertWord(suggestingRefs ? suggestions[i].alias : command ? "/" + command.name : `/${skillMatches[i - commandCount].slug}`, openToken.start, caret!);
  };
  const listId = useId();
  const optionProps = (i: number) => ({
    id: `${listId}-${i}`,
    role: "option",
    "aria-selected": i === choice,
    ref: i === choice ? (el: HTMLDivElement | null) => el?.scrollIntoView({ block: "nearest" }) : undefined,
    className: `flex h-[36px] items-center gap-2 rounded-[6px] px-1 text-[12.5px] ${i === choice ? "bg-hover" : ""}`,
    onPointerMove: () => i !== choice && setCursor(i),
    onMouseDown: (e: MouseEvent) => {
      e.preventDefault(); // Keeps the caret in the message.
      if (e.button === 0) pick(i);
    },
  });

  function writeDraft(text: string, nextAttached = attached) {
    setDraft(text, nextAttached);
    setCaret(null);
    restoreCaret.current = text.length;
  }
  function prefill(text: string, itemIds: string[] = []) {
    const usable = refs.filter((r) => itemIds.includes(r.id) && !(blindMode && r.artifact)).map((r) => r.id);
    writeDraft(input.trim() ? `${input.trimEnd()}\n\n${text}` : text, [...new Set([...attached, ...usable])]);
  }

  useImperativeHandle(ref, () => ({
    focus(insert?: string) {
      if (insert) insertWord(insert);
      else requestAnimationFrame(() => taRef.current?.focus());
    },
    prefill,
  }));

  // Auto-grow composer.
  useLayoutEffect(() => {
    const ta = taRef.current;
    if (!ta) return;
    const resize = () => {
      ta.style.height = "0px";
      ta.style.height = `${Math.min(ta.scrollHeight, 220)}px`;
    };
    resize();
    let width = ta.offsetWidth;
    const observer = new ResizeObserver(() => {
      if (width === ta.offsetWidth) return;
      width = ta.offsetWidth;
      resize();
    });
    observer.observe(ta);
    return () => observer.disconnect();
  }, [input, chips.length, pasted.length]);

  // Stick to bottom while streaming unless the user scrolled up.
  useEffect(() => {
    const el = scrollRef.current;
    if (el && stickRef.current) el.scrollTop = el.scrollHeight;
  }, [turns]);

  // A narrower tile wraps text taller. Keep the latest reply, or the line being read, in place.
  const seenRef = useRef({ w: 0, h: 0, top: 0 });
  const readingRef = useRef<{ el: Element; ratio: number } | null>(null);
  useLayoutEffect(() => {
    const el = scrollRef.current!;
    const observer = new ResizeObserver(() => {
      const reading = readingRef.current;
      if (stickRef.current) el.scrollTop = el.scrollHeight;
      else if (reading?.el.isConnected && el.clientWidth !== seenRef.current.w) {
        const r = reading.el.getBoundingClientRect();
        el.scrollTop += r.top + r.height * reading.ratio - el.getBoundingClientRect().top;
      }
      seenRef.current = { w: el.clientWidth, h: el.clientHeight, top: el.scrollTop };
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, []);
  const onScroll = () => {
    const el = scrollRef.current!;
    const seen = seenRef.current;
    // Mid-resize the content has already reflowed: the observer above settles it.
    if (el.clientWidth !== seen.w || el.clientHeight !== seen.h) return;
    if (el.scrollHeight - el.scrollTop - el.clientHeight < 40) stickRef.current = true;
    // Only the user moves up. Growing content alone never lets go of the bottom.
    else if (el.scrollTop < seen.top) stickRef.current = false;
    seen.top = el.scrollTop;
    readingRef.current = stickRef.current ? null : readingAnchor(el);
  };

  /** What every message of this conversation runs with. */
  const runOptions = (): AgentOptions => ({
    ...(chatSettings ? agentOptions(chatSettings, provider) : { provider }),
    blindMode: blindMode || undefined,
    profileId: profile?.id,
    // A profile bound to one account stays on it.
    autoFailover: profile?.accountId && profile.accountId === accountId ? false : settings?.autoFailover,
  });
  /** An account removed in Settings takes its thread with it. */
  const dropMissingAccount = () => {
    if (accountId && settings && !settings.accounts.some((a) => a.id === accountId)) void session.setAccount(id);
  };
  const canAnswer = !!board && !board.localOnly && !loading;
  const answer: AnswerQuestions = (questionId, answers) => {
    if (!canAnswer) return;
    stickRef.current = true;
    dropMissingAccount();
    void session.answerQuestions(id, questionId, answers, formatAnswers(answers), runOptions());
  };

  const send = () => {
    if (!canSend || !board) return;
    if (input.trim().toLowerCase() === "/compact") {
      if (!threadId) return setNotice("먼저 대화를 시작하세요.");
      if (running || compacting || queued.length) return setNotice("진행 중인 작업이 끝난 뒤 다시 시도하세요.");
      setNotice(null);
      setDraft("");
      setCaret(null);
      void session.compactFor(id);
      return;
    }
    const [, command, argument] = MODE_COMMAND.exec(input.trim()) ?? [];
    const creatorCommand = command?.toLowerCase() === "creator";
    if (command && (!argument || /^(on|off)$/i.test(argument))) {
      const mode = creatorCommand ? creatorMode : blindMode;
      const on = argument ? argument.toLowerCase() === "on" : !mode;
      // A running agent keeps the access it started with.
      if (running && on !== mode) return setNotice(`실행 중에는 ${creatorCommand ? "Creator Mode를" : "블라인드 모드를"} 바꿀 수 없습니다. 끝난 뒤 다시 시도하세요.`);
      if (on !== mode) void (creatorCommand ? session.setCreatorMode : session.setBlindMode)(id, on);
      setNotice(null);
      setDraft("");
      setCaret(null);
      return;
    }
    // Any other `/name` goes out as written, which is how skills are called.
    const slash = parseSlashInput(input);
    const spec = slash && slashCommands.find((c) => c.name === slash.name)?.spec;
    if (spec && !command) return runSlashCommand(spec, slash.args);
    sendMessage(argument ?? input.trim(), blindMode || (!!command && !creatorCommand), creatorCommand);
  };

  /** Runs an action of a plugin and says how it went. `quiet`: only when it failed. */
  const runAction = async ({ pluginId, backendAction, label, params }: PluginSlashCommandSpec | PluginComposerControlSpec, extra: Record<string, unknown>, quiet = false) => {
    if (!board || !backendAction) return;
    const { spaceDir } = board;
    try {
      const result = await api.runPluginAction(pluginId, backendAction, { ...params, ...extra, spaceDir, selection }, spaceDir);
      if (!quiet) toast(resultMessage(result) ?? `${label} 완료`);
    } catch (err) {
      toast(`${label} 실패: ${errorText(err)}`, "error");
    }
  };
  function runSlashCommand(spec: PluginSlashCommandSpec, args: string) {
    if (!board) return;
    if (spec.mode === "prompt") {
      const text = expandSlashPrompt(spec.promptTemplate ?? "", args, suggested.map((r) => r.alias));
      if (spec.autoSend === false) {
        setNotice(null);
        return writeDraft(text);
      }
      if (!canSendNow) return;
      return text.trim() ? sendMessage(text.trim()) : setNotice(`/${spec.name} 명령에 보낼 내용이 없습니다.`);
    }
    setNotice(null);
    setDraft("");
    setCaret(null);
    if (spec.mode === "action") void runAction(spec, { args });
    else if (spec.panelId) onOpenPluginPanel(pluginPanelId(spec.pluginId, spec.panelId), spec.label);
  }

  const controls = useMemo(() => collectComposerControls(plugins), [plugins]);
  const controlState = useComposerControls(board?.spaceDir);
  const controlProps = {
    controls,
    state: controlState,
    onChange: (control: PluginComposerControlSpec, value: string | boolean) => {
      setComposerControl(board?.spaceDir, control.id, value);
      void runAction(control, { value }, true);
    },
    onAction: (control: PluginComposerControlSpec) => {
      if (control.backendAction) void runAction(control, {});
      else if (control.panelId) onOpenPluginPanel(pluginPanelId(control.pluginId, control.panelId), control.label);
      else if (control.promptPrefix) prefill(control.promptPrefix);
    },
  };

  function sendMessage(text: string, blind = blindMode, creatorCommand = false) {
    const images = blind ? [] : pasted;
    // Only references in use are sent. The rest of the canvas selection stays a suggestion.
    const references = activeReferences(refs, text, attached).map(toRunReference);
    const sent: SelectionSnapshot = {
      artifactIds: references.flatMap((r) => r.artifactId ?? []),
      noteIds: references.flatMap((r) => r.noteId ?? []),
    };
    const turnRefs: TurnRef[] = [
      ...references.map(({ alias, kind, artifactId, noteId }, i) => ({ index: i + 1, alias, kind, artifactId, noteId })),
      ...images.map(({ filePath }, i) => ({ index: references.length + i + 1, kind: "image" as const, filePath })),
    ];
    patchDraft(draftKey, EMPTY_DRAFT);
    setNotice(images.length < pasted.length ? "블라인드 모드에서는 붙여넣은 이미지를 전송하지 않습니다." : null);
    setCaret(null);
    stickRef.current = true;
    dropMissingAccount();
    const promptPrefixes = buildComposerPrefixes(controls, controlState);
    void (running ? session.enqueueFor : session.sendFor)(id, text, sent, turnRefs, {
      ...runOptions(),
      promptPrefixes: promptPrefixes.length ? promptPrefixes : undefined,
      references,
      blindMode: blind || undefined,
      // Only the command itself turns the mode on. Other messages follow the conversation.
      creatorMode: creatorCommand || undefined,
      extraImages: images.length ? images.map((p) => p.filePath) : undefined,
    });
  }
  /** Changing the model by hand leaves the profile, but keeps the rest of what it had set. */
  const change: Props["update"] = (patch) => {
    const own = profile && Object.keys(patch).some((k) => k.startsWith(providerKey(provider)));
    if (own) void session.applyProfile(id, null);
    // The saved ACP model goes with the saved ACP provider, so both follow this chat.
    const acp = acpProviderId && Object.keys(patch).some((k) => k.startsWith("acp")) && { acpProviderId, acpModel: chatSettings?.acpModel ?? "" };
    update({ ...(own && profileUpdate(baseSettings!, profile)), ...acp, ...patch });
  };

  const setFastMode = (on: boolean) => {
    if (profile) void session.setFastMode(id, on);
    else update({ [`${providerKey(provider)}FastMode`]: on });
  };

  const acpStatus = settings && acpProviderId ? findAcpProvider(settings, acpProviderId) : undefined;
  const available = acpProviderId && settings?.acpProviders ? acpStatus?.available : settings?.[`${providerKey(provider)}Available`];
  const missing = acpProviderId
    ? `${providerLabel(provider, acpProviderId, settings?.acpProviders)}${acpStatus ? ` (${acpStatus.spec.command})` : ""} CLI를 찾지 못했습니다` : missingCli[provider];

  const context = contextUsage(usage, {
    provider, profile, model: chatSettings ? agentOptions(chatSettings, provider).model : undefined, overrides: settings?.contextWindowOverrides,
  });
  /** Every provider takes mid-turn steering. */
  const steers = running && canSteer(provider);
  const composerRef = useRef<HTMLDivElement>(null);
  const [compact, setCompact] = useState(true);
  useLayoutEffect(() => {
    const el = composerRef.current!;
    const measure = () => setCompact(el.offsetWidth < COMPACT_W);
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, []);
  /** Questions before this turn were answered, on their card or in the composer. */
  const lastUserTurn = turns.map((t) => t.role).lastIndexOf("user");
  const canSendNow = !!board && !board.localOnly && !loading && !isSaving;
  const canSend = !!input.trim() && canSendNow;

  return (
    <div className="agent-panel flex h-full min-w-0 flex-col bg-sheet">
      {!available && (
        <div className="flex items-center gap-2 border-b border-line px-3 py-1 text-[12px] text-fg-muted">
          <TriangleAlert size={14} /> {missing}
          <button className="btn btn-ghost ml-auto" onClick={onOpenSettings}>
            설정 열기
          </button>
        </div>
      )}
      {/* Transcript */}
      <div
        ref={scrollRef}
        className="scroll-thin min-h-0 flex-1 overflow-y-auto px-[16px] py-[16px] [overflow-wrap:anywhere]"
        onScroll={onScroll}
      >
        <div className="mx-auto flex min-h-full w-full max-w-[760px] flex-col gap-[16px]">
          {loading && turns.length === 0 ? (
            <div role="status" className="flex flex-1 items-center justify-center gap-2 px-4 text-[13px] text-fg-muted">
              <Loader2 size={14} className="animate-spin" /> 대화 기록을 불러오는 중…
            </div>
          ) : turns.length === 0 ? (
            <div className="flex flex-1 items-center justify-center px-4 text-center text-balance break-keep text-[14px] text-fg-muted">
              캔버스에서 항목을 선택하고 지시하세요
            </div>
          ) : (
            turns.map((t, i) => <TurnView key={t.id} turn={t} answered={i < lastUserTurn} canAnswer={canAnswer} onAnswer={answer} board={board} onFocusArtifact={onFocusArtifact} onPreviewFile={onPreviewFile}
              onOpenSubagent={onOpenSubagent} onStopWorker={session.cancelSubagent} onFork={fork} />)
          )}
        </div>
      </div>
      {/* Floating composer */}
      <div className="relative shrink-0 px-[12px] pb-[12px]">
        {suggesting && (
          <div className="pointer-events-none absolute inset-x-[12px] bottom-full z-30 mb-1.5">
            <div id={listId} role="listbox" aria-label={suggestingRefs ? "캔버스 참조" : "명령 및 스킬"} className="menu pop-in scroll-thin pointer-events-auto mx-auto max-h-[min(264px,40vh)] w-full max-w-[760px] overflow-y-auto">
              {suggestingRefs ? suggestions.map((r, i) => (
                <div key={r.id} {...optionProps(i)}>
                  {!blindMode && <RefThumb r={r} size={28} spaceDir={board?.spaceDir} />}
                  <span className="shrink-0 rounded-[4px] bg-tint/[0.08] px-1.5 text-[12px] leading-[18px] font-medium text-fg tabular-nums">{r.alias}</span>
                  <span className="min-w-0 flex-1 truncate text-fg-muted">{r.label}</span>
                  {r.selected && <span className="shrink-0 pr-1 text-[11px] text-fg-faint">선택됨</span>}
                </div>
              )) : <>{commands.map(({ name, label, description, argumentHint, plugin }, i) => (
                <div key={name} {...optionProps(i)} title={description}>
                  <span className="max-w-[50%] shrink-0 truncate pl-1.5 font-mono text-[12px] text-fg">/{name}{argumentHint && <span className="text-fg-faint"> {argumentHint}</span>}</span>
                  <span className="min-w-0 flex-1 truncate text-fg-muted">{description ? <><span className="text-fg-soft">{label}</span> · {description}</> : label}</span>
                  {plugin && <span className="max-w-[30%] shrink-0 truncate rounded-[4px] border-[0.5px] border-line px-1.5 text-[11px] leading-[16px] text-fg-muted">{plugin.name}</span>}
                  {commandOn(name) && <span className="shrink-0 pr-1 text-[11px] text-fg-faint">켜짐</span>}
                </div>
              ))}{skillMatches.map((s, i) => (
                <div key={`${s.scope}:${s.slug}`} {...optionProps(i + commandCount)}>
                  <span className="max-w-[50%] shrink-0 truncate pl-1.5 font-mono text-[12px] text-fg">/{s.slug}</span>
                  <span className="shrink-0 rounded-[4px] border-[0.5px] border-line px-1.5 text-[11px] leading-[16px] text-fg-muted">{s.scope === "global" ? "전역" : "Space"}</span>
                  <span className="min-w-0 flex-1 truncate pr-1 text-fg-muted">{s.description || s.name}</span>
                </div>
              ))}</>}
            </div>
          </div>
        )}
        {!!plan?.length && <AgentPlanPill key={id} steps={plan} />}
        <div
          ref={composerRef}
          title={creatorMode ? "Creator Mode 활성 · /creator로 해제" : undefined}
          className={`composer mx-auto w-full max-w-[760px] p-[10px] ${creatorMode ? "outline outline-1 -outline-offset-1 outline-accent/60" : ""}`}
        >
          {blindMode && (
            <div className="mb-1 flex items-center gap-2 rounded-[7px] border-[0.5px] border-line bg-[#18181b] px-2 py-1 text-[11px] leading-4 text-fg-muted">
              <span className="flex-1">블라인드 모드 · 캔버스 이미지·프롬프트 숨김</span>
              <button disabled={loading || running} onClick={() => void session.setBlindMode(id, false)} className={`shrink-0 rounded px-1 py-0.5 text-fg-soft hover:bg-pressed disabled:opacity-50 ${QUIET_FOCUS}`}>해제</button>
            </div>
          )}
          {compacting && <div role="status" className="px-3 py-1 text-[11px] text-fg-muted">컨텍스트 압축 중…</div>}
          {notice && (
            <p role="alert" className="flex items-center gap-2 px-2 pb-1.5 text-[12px] text-fg-soft">
              <span className="min-w-0 flex-1 truncate" title={notice}>{notice}</span>
              <button className={`${QUEUE_BTN} ${QUIET_FOCUS}`} title="닫기" aria-label="닫기" onClick={() => setNotice(null)}><X size={12} /></button>
            </p>
          )}
          {(chips.length > 0 || pasted.length > 0 || isSaving) && (
            <div className="scroll-thin flex gap-1.5 overflow-x-auto px-2 pb-1">
              {chips.map((r) => (
                <RefChip key={r.id} r={r} active={active.includes(r)} spaceDir={board?.spaceDir}
                  onClick={() => {
                    if (!active.includes(r)) insertWord(r.alias);
                    else if (mentioned.has(r.alias)) taRef.current?.focus();
                    else detach(r);
                  }}
                  onRemove={() => detach(r)} />
              ))}
              {pasted.map((p) => (
                <span key={p.filePath} data-pasted className="flex h-[24px] shrink-0 items-center rounded-[6px] border border-line-3 bg-pressed text-[12px] text-fg"
                  onMouseDown={(e) => e.preventDefault()}>
                  <button className={`flex h-full items-center gap-1.5 rounded-[5px] pr-1 pl-[3px] ${QUIET_FOCUS}`} title={`${p.name} · 전송에 포함됨`}
                    onClick={() => onPreviewFile?.({ ...p, mediaKind: "image" })}>
                    <FileThumb filePath={p.filePath} size={18} />
                    <span className="max-w-[120px] truncate">{p.name}</span>
                  </button>
                  <button className={`mr-0.5 flex size-[18px] items-center justify-center rounded-[4px] text-fg-muted hover:bg-hover hover:text-fg ${QUIET_FOCUS}`}
                    title="붙여넣은 이미지 제거" aria-label={`${p.name} 제거`}
                    onClick={() => patchDraft(draftKey, (d) => ({ pasted: d.pasted.filter((x) => x !== p) }))}>
                    <X size={11} />
                  </button>
                </span>
              ))}
              {isSaving && (
                <span role="status" className="flex h-[24px] shrink-0 items-center gap-1.5 px-1 text-[12px] text-fg-muted">
                  <Loader2 size={12} className="animate-spin" />이미지 저장 중…
                </span>
              )}
            </div>
          )}
          {queued.length > 0 && (
            <ul aria-label="대기 중인 메시지" className="scroll-thin mx-1 mb-1.5 max-h-[84px] divide-y-[0.5px] divide-line overflow-y-auto rounded-[8px] border-[0.5px] border-line bg-tint/[0.03]">
              {queued.map((q, i) => (
                <li key={q.id} className="flex h-[27px] items-center gap-1 pr-1 pl-2.5 text-[12px] text-fg-soft">
                  <span className="min-w-0 flex-1 truncate" title={q.prompt}><span className="text-fg-muted">대기 중 · </span>{q.prompt}</span>
                  {(running || i === 0) && (
                    <button className={`${QUEUE_BTN} ${QUIET_FOCUS}`} title={running ? "현재 작업 중단하고 지금 전송" : "지금 전송"} aria-label="지금 바로 보내기"
                      onClick={() => void (running ? session.interruptAndSendQueued(id, q.id) : session.sendQueued(id))}>
                      <ArrowUp size={12} />
                    </button>
                  )}
                  <button className={`${QUEUE_BTN} ${QUIET_FOCUS}`} title="대기 취소" aria-label="대기 취소" onClick={() => void session.removeQueued(id, q.id)}>
                    <X size={12} />
                  </button>
                </li>
              ))}
            </ul>
          )}
          {board?.localOnly && (
            <p className="px-3 py-2 text-xs leading-relaxed text-fg-soft" role="status">
              로컬 전용 모드 — 외부 프론티어 모델 전송이 차단되었습니다. 캔버스에서 로컬 엔진과 프로파일로 직접 생성하세요.
              {panelButtons}
              {onClearLocalOnly && <button className="pill-btn mt-1" onClick={onClearLocalOnly}>해제</button>}
            </p>
          )}
          <textarea
            disabled={!!board?.localOnly}
            ref={taRef}
            aria-label="에이전트 메시지"
            value={input}
            role="combobox"
            aria-expanded={suggesting}
            aria-controls={suggesting ? listId : undefined}
            aria-activedescendant={suggesting ? `${listId}-${choice}` : undefined}
            aria-autocomplete="list"
            onChange={(e) => {
              setDraft(e.target.value);
              setCaret(e.target.selectionStart);
            }}
            onSelect={(e) => setCaret(e.currentTarget.selectionStart === e.currentTarget.selectionEnd ? e.currentTarget.selectionStart : null)}
            onBlur={() => setCaret(null)}
            onPaste={paste}
            onKeyDown={(e) => {
              if (e.nativeEvent.isComposing || e.keyCode === 229) return;
              if (suggesting && !e.shiftKey && !e.altKey && !e.ctrlKey && !e.metaKey) {
                const step = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : 0;
                const insert = e.key === "Enter" || e.key === "Tab";
                if (step || insert || e.key === "Escape") {
                  e.preventDefault();
                  e.stopPropagation();
                  if (step) setCursor((choice + step + optionCount) % optionCount);
                  else if (insert) pick(choice, e.key === "Tab");
                  else setDismissed(openToken!.start);
                  return;
                }
              }
              if (e.key === "Enter" && !e.shiftKey) {
                e.preventDefault();
                send();
              }
            }}
            rows={1}
            placeholder={loading ? "대화 기록을 불러오는 중…" : steers ? "실행 중 바로 전달 (Enter)" : running ? "다음 지시를 미리 남겨 두세요" : suggested.length ? `선택 ${suggested.length}개 · ${suggested[0].alias} 등으로 참조` : "무엇을 할까요?"}
            className="scroll-thin block max-h-[220px] min-h-[44px] w-full resize-none bg-transparent px-[8px] pt-[4px] pb-[6px] text-[14px] leading-[22px] text-fg outline-none placeholder:text-fg-faint"
          />
          {controls.length > 0 && !compact && <ComposerControlRow {...controlProps} />}
          <div className="composer-footer flex min-w-0 items-center gap-[2px] pt-[6px]">
            {!blindMode && <AttachMenu board={board} active={active} onAttach={onAttach} onToggle={(artifactId) => {
              const used = active.find((r) => r.id === artifactId);
              if (used) detach(used);
              else setDraft(input, [...attached, artifactId]);
            }} />}
            {chatSettings && <AgentControls compact={compact} settings={chatSettings} update={change} provider={provider} locked={loading || running}
              onProviderChange={(p, acpId) => void session.setProvider(id, p, acpId)}
              profileId={profile?.id} onProfile={(p) => void session.applyProfile(id, p)}
              accountId={accountId} onAccount={(a) => void session.setAccount(id, a)}
              onFastMode={setFastMode} />}
            {controls.length > 0 && compact && <ComposerControlMenu {...controlProps} />}
            <div className="ml-auto flex shrink-0 items-center gap-2 pl-1">
              <ContextRing context={context} />
              {running && (
                <button className="send-btn" onClick={() => void session.cancelFor(id)} title="중단" aria-label="중단">
                  <Square size={12} fill="currentColor" />
                </button>
              )}
              {(!running || canSend) && (
                <button className="send-btn" disabled={!canSend} onClick={send}
                  title={loading ? "대화 기록을 불러오는 중…" : steers ? "실행 중 바로 전달 (Enter)" : running ? "끝나면 이어서 전송 (Enter)" : "전송 (Enter)"}>
                  <ArrowUp size={16} />
                </button>
              )}
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}

/** The innermost element crossing the top edge of the transcript, and how far down it the edge is. */
function readingAnchor(scroller: Element): { el: Element; ratio: number } | null {
  const top = scroller.getBoundingClientRect().top;
  let found: { el: Element; ratio: number } | null = null;
  for (let el: Element | undefined = scroller; el; ) {
    el = [...el.children].find((child) => child.getBoundingClientRect().bottom > top + 1);
    if (!el) break;
    const r = el.getBoundingClientRect();
    found = { el, ratio: r.height ? (top - r.top) / r.height : 0 };
    if (r.top >= top) break;
  }
  return found;
}

/** `+` menu: attach a local file, or pick recent canvas items without leaving the composer. */
function AttachMenu({ board, active, onAttach, onToggle }: Pick<Props, "board" | "onAttach"> & {
  active: CanvasReference[]; onToggle: (artifactId: string) => void;
}) {
  // Thumbnails load only while the menu is open.
  const [open, setOpen] = useState(false);
  const recent = open && board ? board.artifacts.slice(-12).reverse() : [];
  return (
    <Menu title="첨부" trigger={<Plus size={17} />} chevron={false} className="icon-btn rounded-full!" onOpen={() => setOpen(true)} onClose={() => setOpen(false)}>
      <button className="menu-item" disabled={!board} onClick={onAttach}>
        <ImageUp size={14} />이미지·영상·오디오 첨부
      </button>
      {recent.length > 0 && (
        <div role="group" aria-label="캔버스에서 첨부" onClick={(e) => e.stopPropagation()}>
          <div className="menu-sep" />
          <div className="px-2.5 pt-1 pb-1.5 text-[11.5px] text-fg-muted">캔버스에서 첨부</div>
          <div className="grid grid-cols-4 gap-1.5 px-2 pb-2">
            {recent.map((a) => {
              const on = active.some((r) => r.id === a.id);
              return (
                <button key={a.id} title={artifactCaption(a)} aria-label={artifactCaption(a)} aria-pressed={on} className="attach-thumb"
                  onClick={() => onToggle(a.id)}>
                  <Thumb a={a} size={50} spaceDir={board?.spaceDir} />
                  {on && <Check size={14} className="absolute top-0.5 right-0.5 rounded-[4px] bg-black/60 p-0.5 text-white" />}
                </button>
              );
            })}
          </div>
        </div>
      )}
    </Menu>
  );
}

/** Dashed while only suggested by the canvas selection. Solid with a check once it will be sent. */
function RefChip({ r, active, spaceDir, onClick, onRemove }: {
  r: CanvasReference; active: boolean; spaceDir?: string; onClick: () => void; onRemove: () => void;
}) {
  return (
    <span
      data-ref={r.alias}
      data-active={active}
      className={`flex h-[24px] shrink-0 items-center rounded-[6px] border text-[12px] transition-colors ${
        active ? "border-line-3 bg-pressed text-fg" : "border-dashed border-line-2 text-fg-muted hover:bg-hover hover:text-fg-soft"
      }`}
      // Keeps the caret, so the alias lands where the user was typing.
      onMouseDown={(e) => e.preventDefault()}
    >
      <button className={`flex h-full items-center gap-1.5 pl-[3px] ${active ? "pr-1" : "pr-2"}`} aria-pressed={active}
        title={active ? `${r.alias} · 전송에 포함됨` : `${r.alias} 참조하기 · ${r.label}`} onClick={onClick}>
        <span className={active ? "" : "opacity-60"}><RefThumb r={r} size={18} spaceDir={spaceDir} /></span>
        <span className="font-medium tabular-nums">{r.alias}</span>
        {active && <Check size={11} className="shrink-0" />}
      </button>
      {active && (
        <button className="mr-0.5 flex size-[18px] items-center justify-center rounded-[4px] text-fg-muted hover:bg-hover hover:text-fg"
          title="참조 해제" aria-label={`${r.alias} 참조 해제`} onClick={onRemove}>
          <X size={11} />
        </button>
      )}
    </span>
  );
}

/** Videos without a poster show an icon: a decoder per listed video would stall the webview. */
function RefThumb({ r, size, spaceDir }: { r: CanvasReference; size: number; spaceDir?: string }) {
  if (r.artifact) return <Thumb a={r.artifact} size={size} spaceDir={spaceDir} still />;
  const Icon = r.kind === "note" ? StickyNote : r.kind === "audio" ? Music : Film;
  return (
    <span className="flex shrink-0 items-center justify-center rounded-[4px] bg-tint/[0.08] text-fg-muted" style={{ width: size, height: size }}>
      <Icon size={Math.round(size * 0.55)} />
    </span>
  );
}

function Thumb({ a, size, spaceDir, still }: { a: CanvasArtifact; size: number; spaceDir?: string; still?: boolean }) {
  return (
    <span
      className={`relative block shrink-0 overflow-hidden rounded-[4px] ${a.mediaKind === "mask" ? "checker" : "bg-layer-1"}`}
      style={{ width: size, height: size }}
    >
      <MediaThumb a={a} spaceDir={spaceDir} still={still} iconSize={Math.round(size * (size > 30 ? 0.4 : 0.6))}
        className={`h-full w-full ${a.mediaKind === "mask" ? "opacity-80" : ""}`} />
      {a.mediaKind === "mask" && <span className="absolute inset-0 bg-danger/25 mix-blend-multiply" />}
    </span>
  );
}

/** An image file that is not on the canvas. An icon stands in once the file is gone. */
function FileThumb({ filePath, size }: { filePath: string; size: number }) {
  const [failed, setFailed] = useState(false);
  return (
    <span className="flex shrink-0 items-center justify-center overflow-hidden rounded-[4px] bg-tint/[0.08] text-fg-muted" style={{ width: size, height: size }}>
      {failed ? <ImageIcon size={Math.round(size * 0.6)} />
        : <img src={mediaSrc(filePath)} alt="" draggable={false} className="h-full w-full object-cover" onError={() => setFailed(true)} />}
    </span>
  );
}

type StopWorker = AgentSession["cancelSubagent"];

/** A reference in a sent message. Shows its item on the canvas, or previews a pasted file. */
function SentRef({ r, className = "", board, onFocusArtifact, onPreviewFile }: ItemProps & { r: TurnRef; className?: string }) {
  const a = r.artifactId ? board?.artifacts.find((x) => x.id === r.artifactId) : undefined;
  const deleted = !r.filePath && !!r.artifactId && isArtifactDeleted(r.artifactId, board);
  return (
    <button
      disabled={deleted}
      title={deleted ? DELETED_TITLE : undefined}
      className={`inline-flex h-[20px] items-center gap-1 rounded-[4px] bg-tint/[0.08] pr-1.5 pl-0.5 text-[12px] leading-none text-fg-soft enabled:hover:bg-tint/[0.14] disabled:text-fg-muted ${QUIET_FOCUS} ${className}`}
      onClick={() => {
        if (r.filePath) onPreviewFile?.({ filePath: r.filePath, name: r.filePath.split(/[\\/]/).pop()!, mediaKind: "image" });
        else if (r.artifactId) onFocusArtifact(r.artifactId);
      }}
    >
      {r.filePath ? <FileThumb filePath={r.filePath} size={16} /> : a ? <Thumb a={a} size={16} spaceDir={board?.spaceDir} /> : r.kind === "note" ? <StickyNote size={12} className="ml-0.5" /> : r.kind === "audio" ? <Music size={12} className="ml-0.5" /> : null}
      {refLabel(r)}
      {r.kind === "mask" && !r.alias && <span className="text-fg-muted">마스크</span>}
    </button>
  );
}

/** What the user wrote, as a prompt or into a run that was already working. */
function UserBubble({ text, refs, ...view }: ItemProps & { text: string; refs: TurnRef[] }) {
  // A mentioned reference sits where it was typed. The rest lead the message.
  const parts = splitMentions(text).map((p) => ({ ...p, ref: p.alias ? refs.find((r) => r.alias?.toLowerCase() === p.alias) : undefined }));
  const inline = new Set(parts.map((p) => p.ref));
  const leading = refs.filter((r) => !inline.has(r));
  return (
    <div className="flex flex-col items-end gap-1">
      <div className="user-bubble whitespace-pre-wrap select-text">
        {leading.length > 0 && (
          <span className="mr-1.5 inline-flex flex-wrap gap-1 align-[-2px]">
            {leading.map((r, i) => <SentRef key={i} r={r} {...view} />)}
          </span>
        )}
        {parts.map((p, i) => p.ref ? <SentRef key={i} r={p.ref} className="relative -top-[2px] -my-px align-middle" {...view} /> : p.text)}
      </div>
    </div>
  );
}

function TurnView({ turn, answered, canAnswer, onAnswer, onStopWorker, onOpenSubagent, onFork, ...view }: ItemProps & Pick<Props, "onOpenSubagent"> & {
  turn: Turn; answered: boolean; canAnswer: boolean; onAnswer: AnswerQuestions; onStopWorker: StopWorker; onFork: (turnId: string) => void;
}) {
  if (turn.role === "compact") return (
    <div className="my-3 flex items-center gap-2 text-[11px] text-fg-muted">
      <span className="h-[0.5px] flex-1 bg-current opacity-25" />
      <span className="flex items-center gap-1.5 rounded-full border-[0.5px] border-current/20 px-2 py-0.5">
        <Minimize2 size={11} />{turn.text}
      </span>
      <span className="h-[0.5px] flex-1 bg-current opacity-25" />
    </div>
  );
  if (turn.role === "user") return <UserBubble text={turn.text} refs={turn.refs} {...view} />;
  // A message sent into the run answers what was asked before it.
  const lastSteered = turn.items.map((it) => it.type).lastIndexOf("steered");
  return (
    <RunItems
      renderQuestions={(item) => (
        <QuestionCard item={item} closed={answered || turn.items.indexOf(item) < lastSteered} canAnswer={canAnswer} onAnswer={onAnswer} />
      )}
      items={turn.items}
      status={turn.status}
      footer={hasTime(turn) || turn.status !== "running" ? (idle) => <TurnFooter turn={turn} idle={idle} onFork={() => onFork(turn.id)} /> : undefined}
      {...view}
    >
      {!!turn.subagents?.length && <SubagentTree workers={turn.subagents} onStop={onStopWorker} onOpenSubagent={onOpenSubagent} {...view} />}
    </RunItems>
  );
}

type Timed = Pick<SubagentRun, "status" | "finishedAt"> & { startedAt?: string };
/** Whether a run can tell how long it took, or has been working. */
export const hasTime = (run: Timed) =>
  Number.isFinite(Date.parse(run.startedAt ?? "")) && (run.status === "running" || Number.isFinite(Date.parse(run.finishedAt ?? "")));

function durationText(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  const [h, m, s] = [Math.floor(total / 3600), Math.floor(total / 60) % 60, total % 60];
  if (h) return m ? `${h}시간 ${m}분` : `${h}시간`;
  if (m) return s ? `${m}분 ${s}초` : `${m}분`;
  return `${s}초`;
}

const CLOCK = new Intl.DateTimeFormat("ko-KR", { hour: "numeric", minute: "2-digit", hour12: true });
/** `오후 10:34`, with the date when that was not today. */
function clockText(iso: string): string {
  const at = new Date(iso);
  const now = new Date();
  if (at.toDateString() === now.toDateString()) return CLOCK.format(at);
  const year = at.getFullYear() === now.getFullYear() ? "" : `${at.getFullYear()}년 `;
  return `${year}${at.getMonth() + 1}월 ${at.getDate()}일 ${CLOCK.format(at)}`;
}

/** Ticks on its own, so the reply around it never renders again for a second passing. */
function LiveElapsed({ since }: { since: string }) {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, []);
  return durationText(now - Date.parse(since));
}

/** How long a run took, or has been working. Hovering swaps in when it ended, or started. Needs `hasTime`. */
export function RunTime({ run, className = "" }: { run: Timed; className?: string }) {
  const start = run.startedAt!;
  const running = run.status === "running";
  const ms = running ? 0 : Date.parse(run.finishedAt!) - Date.parse(start);
  return (
    <span data-run-time className={`run-time ${className}`}>
      <span>{running ? <LiveElapsed since={start} /> : ms < 1000 ? "1초 미만" : durationText(ms)}</span>
      <span>{running ? `${clockText(start)} 시작` : clockText(run.finishedAt!)}</span>
    </span>
  );
}

/** The last line of a reply. `idle`: nothing has arrived yet. */
function TurnFooter({ turn, idle, onFork }: { turn: Timed; idle: boolean; onFork: () => void }) {
  const running = turn.status === "running";
  return (
    <div data-turn-footer className="flex items-center gap-1.5 text-[11.5px] text-fg-muted">
      {running ? <Loader2 size={11} className="shrink-0 animate-spin" /> : (
        <button className={`-ml-1 flex size-[20px] shrink-0 items-center justify-center rounded-[5px] text-fg-faint hover:bg-hover hover:text-fg ${QUIET_FOCUS}`}
          title="여기서 채팅 분기" aria-label="여기서 채팅 분기" onClick={onFork}>
          <GitBranch size={12} />
        </button>
      )}
      {running && idle && <span>생각 중… ·</span>}
      {hasTime(turn) && <RunTime run={turn} />}
    </div>
  );
}

/** What a run did and said, in order. `children` sit below its opening steps. A `footer` carries the spinner of the whole run. */
export function RunItems({ items: all, status, children, footer, renderQuestions, ...view }: ItemProps & {
  items: AssistantItem[];
  status: SubagentRun["status"];
  children?: ReactNode;
  footer?: (idle: boolean) => ReactNode;
  /** Without it, questions can only be read. */
  renderQuestions?: (item: QuestionsItem) => ReactNode;
}) {
  // Some models send thinking blocks without any text.
  const items = all.filter((item) => item.type !== "thinking" || item.text.trim());
  const groups = groupItems(items);
  const views = groups.map((group, i) => {
    switch (group.type) {
      case "steps":
        return <Steps key={i + status} items={group.steps} running={status === "running" && i === groups.length - 1} spinner={!footer} {...view} />;
      case "artifacts":
        return (
          <div key={i} className="flex flex-wrap gap-2">
            {group.artifacts.map((a, n) => <ArtifactChip key={n} a={a} {...view} />)}
          </div>
        );
      case "questions":
        return <Fragment key={"q:" + group.id}>{renderQuestions?.(group) ?? <QuestionCard item={group} />}</Fragment>;
      default:
        return <AssistantItemView key={i} item={group} {...view} />;
    }
  });
  const opening = groups[0]?.type === "steps" ? 1 : 0;
  return (
    <div className="space-y-[10px]">
      {views.slice(0, opening)}
      {children}
      {views.slice(opening)}
      {!footer && status === "running" && !items.length && (
        <div className="flex items-center gap-2 text-[13px] text-fg-muted">
          <Loader2 size={13} className="animate-spin" /> 생각 중…
        </div>
      )}
      {footer?.(!items.length)}
    </div>
  );
}

const WORKER_STATUS: Record<SubagentRun["status"], string> = { running: "실행 중", done: "완료", error: "실패", cancelled: "중단됨" };
export function SubagentStatus({ status }: { status: SubagentRun["status"] }) {
  const label = WORKER_STATUS[status];
  if (status === "running") return <Loader2 size={12} role="img" aria-label={label} className="shrink-0 animate-spin text-fg-muted" />;
  const color = status === "done" ? "bg-emerald-500/80" : status === "error" ? "bg-danger/80" : "bg-fg-faint";
  return <span role="img" aria-label={label} title={label} className={`mx-[3px] size-[6px] shrink-0 rounded-full ${color}`} />;
}

function workersSummary(workers: SubagentRun[]): string {
  const count = (status: SubagentRun["status"]) => workers.filter((w) => w.status === status).length;
  if (count("running")) return `${count("running")}개 실행 중`;
  if (count("error")) return count("error") === workers.length ? "실패" : "일부 실패";
  if (count("cancelled")) return count("cancelled") === workers.length ? "중단됨" : "일부 중단";
  return "완료";
}

/** The subagents of one reply. Open while any of them works, until the user decides otherwise. */
function SubagentTree({ workers, onStop, ...view }: ItemProps & Pick<Props, "onOpenSubagent"> & { workers: SubagentRun[]; onStop: StopWorker }) {
  const [choice, setChoice] = useState<boolean | null>(null);
  const running = workers.some((w) => w.status === "running");
  const open = choice ?? running;
  return (
    <div data-subagents>
      <button
        className={`group flex w-full items-center gap-1.5 rounded-[4px] py-0.5 text-left text-[13px] text-fg-muted hover:text-fg ${QUIET_FOCUS}`}
        aria-expanded={open}
        onClick={() => setChoice(!open)}
      >
        <span className="shrink-0 font-medium text-fg-soft">서브에이전트 {workers.length}</span>
        {running && <Loader2 size={12} className="shrink-0 animate-spin" />}
        <span className="min-w-0 truncate text-[12.5px]">{workersSummary(workers)}</span>
        <span className={`${WORKER_PILL} ml-auto group-hover:bg-hover`}>
          {workers.length}
          <ChevronDown size={11} className={`transition-transform ${open ? "" : "-rotate-90"}`} />
        </span>
      </button>
      {open && (
        <div className="mt-1 ml-[6px] border-l-[0.5px] border-line-2 pl-[8px]">
          {/* Whoever reads a worker keeps the tree open after the last one finishes. */}
          {workers.map((w) => <WorkerRow key={w.runId} worker={w} onStop={onStop} onOpen={() => setChoice(true)} {...view} />)}
        </div>
      )}
    </div>
  );
}

function WorkerRow({ worker: w, onStop, onOpen, onOpenSubagent, ...view }: ItemProps & Pick<Props, "onOpenSubagent"> & { worker: SubagentRun; onStop: StopWorker; onOpen: () => void }) {
  const [open, setOpen] = useState(false);
  const [stopping, setStopping] = useState(false);
  const [stopError, setStopError] = useState<string>();
  const running = w.status === "running";
  const stop = () => {
    setStopping(true);
    setStopError(undefined);
    onStop(w.runId).catch((err) => setStopError(errorText(err))).finally(() => setStopping(false));
  };
  return (
    <div data-worker={w.runId}>
      <div className="group/worker relative">
        <button
          className={`flex h-[28px] w-full items-center gap-2 rounded-[6px] px-1.5 text-left text-[12.5px] text-fg-soft hover:bg-tint/[0.04] hover:text-fg focus-visible:ring-inset ${QUIET_FOCUS}`}
          aria-expanded={open}
          title={[w.title, providerNames[w.provider], w.model].filter(Boolean).join(" · ")}
          onClick={() => {
            if (!open) onOpen();
            setOpen(!open);
          }}
          onDoubleClick={onOpenSubagent && ((e) => {
            e.stopPropagation();
            onOpenSubagent(w.runId);
          })}
        >
          <ProviderLogo provider={w.provider} size={13} />
          <span className="min-w-0 truncate">{w.title}</span>
          {w.role && <span className="max-w-[96px] shrink-0 truncate rounded-[4px] bg-tint/[0.06] px-1.5 text-[11px] leading-[17px] text-fg-muted">{w.role}</span>}
          <span className="ml-auto flex shrink-0 items-center gap-2">
            {hasTime(w) && <RunTime run={w} className="justify-items-end text-[11px] text-fg-muted" />}
            <SubagentStatus status={w.status} />
            {/* Room for the open and stop buttons, which cannot live inside another button. */}
            {onOpenSubagent && <span className="w-[20px]" />}
            {running && <span className="w-[20px]" />}
            <ChevronRight size={14} className={`text-fg-faint transition-transform ${open ? "rotate-90" : ""}`} />
          </span>
        </button>
        {onOpenSubagent && (
          <button
            className={`absolute top-[4px] ${running ? "right-[56px]" : "right-[28px]"} flex size-[20px] items-center justify-center rounded-[5px] text-fg-muted opacity-0 group-hover/worker:opacity-100 hover:bg-hover hover:text-fg focus-visible:opacity-100 ${QUIET_FOCUS}`}
            title="별도 탭에서 열기"
            aria-label={`${w.title} 별도 탭에서 열기`}
            onClick={() => onOpenSubagent(w.runId)}
          >
            <SquareArrowOutUpRight size={11} />
          </button>
        )}
        {running && (
          <button
            className={`absolute top-[4px] right-[28px] flex size-[20px] items-center justify-center rounded-[5px] text-fg-muted hover:bg-hover hover:text-fg disabled:opacity-40 ${QUIET_FOCUS}`}
            title="서브에이전트 중단"
            aria-label={`${w.title} 중단`}
            disabled={stopping}
            onClick={(e) => {
              e.stopPropagation();
              stop();
            }}
          >
            <Square size={9} fill="currentColor" />
          </button>
        )}
      </div>
      {running && stopError && <div className="px-1.5 pb-1 text-[12px] text-danger select-text">중단하지 못했습니다: {stopError}</div>}
      {open && (
        <div className="space-y-[10px] pt-1 pr-1.5 pb-2.5 pl-[27px]">
          <RunItems items={w.items} status={w.status} {...view} />
          {w.error && <AssistantItemView item={{ type: "error", message: w.error }} {...view} />}
          {!running && !w.error && !w.items.length && <div className="text-[12.5px] text-fg-muted">응답이 없습니다</div>}
        </div>
      )}
    </div>
  );
}

/** How full the context is. Its numbers are in the hover card. */
function ContextRing({ context }: { context: ReturnType<typeof contextUsage> }) {
  const { card, trigger } = useHoverCard();
  const { value, used, size, notes } = context;
  return (
    <>
      <span {...trigger} tabIndex={0} role="meter" aria-label={context.label} aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(value * 100)}
        className="context-ring rounded-full">
        <Ring value={value} size={18} />
      </span>
      <HoverCard {...card} side="top" className="w-[208px]">
        <div className="mb-1.5 flex items-baseline justify-between gap-2">
          <span className="text-fg-soft">컨텍스트</span>
          <span className="font-medium text-fg">{pct(value * 100)} 사용</span>
        </div>
        <SlimBar value={value * 100} />
        <div className="mt-1.5">{size ? `${compactTokens(used)} / ${compactTokens(size)} 토큰` : "아직 사용 기록이 없습니다"}</div>
        {notes.length > 0 && <div className="mt-0.5 text-[11px] text-fg-faint">{notes.join(" · ")}</div>}
      </HoverCard>
    </>
  );
}

type ItemProps = Pick<Props, "board" | "onFocusArtifact" | "onPreviewFile">;
type Step = Extract<AssistantItem, { type: "thinking" | "command" | "plan" }>;

type PlainItem = Exclude<AssistantItem, Step | { type: "artifact" }>;

/** Consecutive steps share one summary, and consecutive artifacts one strip. */
function groupItems(items: AssistantItem[]) {
  const groups: (PlainItem | { type: "steps"; steps: Step[] } | { type: "artifacts"; artifacts: CanvasArtifact[] })[] = [];
  for (const item of items) {
    const last = groups.at(-1);
    if (item.type === "command" || item.type === "thinking" || item.type === "plan") {
      if (last?.type === "steps") last.steps.push(item);
      else groups.push({ type: "steps", steps: [item] });
    } else if (item.type === "artifact") {
      if (last?.type === "artifacts") last.artifacts.push(item.artifact);
      else groups.push({ type: "artifacts", artifacts: [item.artifact] });
    } else groups.push(item);
  }
  return groups;
}

const IMAGE = "\\.(?:png|jpe?g|webp|gif)(?![\\w.-])";
const MAX_STEP_IMAGES = 4;
/** Image files of this Space a step mentions, as absolute paths. Whether they still exist shows when they load. */
function stepImages(text: string, spaceDir: string): string[] {
  // One kind of slash, also where JSON has doubled them.
  const slashes = (path: string) => path.replace(/\\+/g, "/");
  const source = slashes(text);
  const root = slashes(spaceDir).replace(/\/+$/, "");
  const windows = /^[a-z]:/i.test(root);
  const same = (path: string) => (windows ? path.toLowerCase() : path);
  const literal = root.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  // Paths known to be in the Space may contain spaces, up to where another file name ends. Any other path ends at one.
  const pattern = new RegExp(`(?:${literal}|(?:scratch|assets)(?=/))/(?:(?!\\.\\w+\\s)[^\\n"'\`<>|*?:])*?${IMAGE}|[^\\s"'\`<>|()\\[\\]{},;=*?]+${IMAGE}`, "gi");
  const found = new Map<string, string>();
  for (const [match] of source.matchAll(pattern)) {
    let path = match.replace(/^file:\/\/\/?(?=[a-z]:|\/)/i, "").replace(/^(?:\.\/)+/, "");
    if (windows) path = path.replace(/^\/([a-z])\//i, "$1:/");
    if (/^(?:[a-z]:)?\//i.test(path)) {
      if (!same(path).startsWith(same(root) + "/")) continue;
      path = path.slice(root.length + 1);
    }
    // A bare name could be anywhere, and a URL is not a file.
    else if (!path.includes("/") || path.includes(":")) continue;
    if (path.split("/").includes("..")) continue;
    const full = `${root}/${path}`;
    if (!found.has(same(full))) found.set(same(full), spaceDir.includes("\\") ? full.replaceAll("/", "\\") : full);
  }
  return [...found.values()];
}

/** Replaces the global focus outline, which is blue on the light theme. */
export const QUIET_FOCUS = "outline-none! focus-visible:ring-1 focus-visible:ring-line-3";
/** `N ⌄`: how many subagents there are, and whether their list is open. */
export const WORKER_PILL = "inline-flex h-[18px] shrink-0 items-center gap-0.5 rounded-full border-[0.5px] border-line-2 pr-1 pl-1.5 text-[11px] text-fg-muted tabular-nums";
const stepFailed = (item: Step) => item.type === "command" && !item.running && !!item.exitCode;

function Steps({ items, running, spinner, ...view }: ItemProps & { items: Step[]; running: boolean; spinner: boolean }) {
  const [open, setOpen] = useState(false);
  const last = items[items.length - 1];
  const commands = items.flatMap((item) => (item.type === "command" ? { command: item.command, failed: stepFailed(item) } : []));
  const thoughts = items.filter((item) => item.type === "thinking").length;
  const summary = running
    ? last.type === "plan" ? last.text
    : `작업 중 · ${last.type === "thinking" ? "생각 · " + last.text.trim().replace(/\s+/g, " ") : liveStep(last.command)}`
    : commands.length || thoughts ? summarizeSteps(commands, thoughts) : "작업 목록 업데이트";
  return (
    <div data-steps>
      <button
        className={`flex max-w-full items-center gap-1.5 rounded-[4px] py-0.5 text-left text-[13px] text-fg-muted hover:text-fg ${QUIET_FOCUS}`}
        aria-expanded={open}
        onClick={() => setOpen(!open)}
      >
        {running && spinner && <Loader2 size={12} className="shrink-0 animate-spin" />}
        <span className={running ? "truncate" : "min-w-0 break-keep"}>{summary}</span>
        <ChevronRight size={14} className={`shrink-0 transition-transform ${open ? "rotate-90" : ""}`} />
      </button>
      {open && (
        <div className="mt-1.5 divide-y-[0.5px] divide-line overflow-hidden rounded-[10px] border-[0.5px] border-line bg-band/55">
          {items.map((item, i) => item.type === "plan"
            ? <div key={i} title={item.text} className="truncate px-3 py-1 text-[12px] text-fg-muted">{item.text}</div>
            : <StepRow key={i} item={item} {...view} />)}
        </div>
      )}
    </div>
  );
}

function StepRow({ item, board, onPreviewFile }: ItemProps & { item: Exclude<Step, { type: "plan" }> }) {
  const spaceDir = board?.spaceDir;
  // A running step may name files it has yet to write.
  const source = item.type === "command" && !item.running ? `${item.command}\n${item.output ?? ""}` : "";
  const found = useMemo(() => (source && spaceDir ? stepImages(source, spaceDir) : []), [source, spaceDir]);
  const [missing, setMissing] = useState<string[]>([]);
  const images = found.filter((path) => !missing.includes(path)).slice(0, MAX_STEP_IMAGES);
  const [open, setOpen] = useState(false);
  const failed = stepFailed(item);
  const thinking = item.type === "thinking";
  const { kind, verb, detail } = thinking
    ? { kind: "thinking", verb: "생각", detail: item.text.trim().replace(/\s+/g, " ") }
    : classifyStep(item.command);
  return (
    <div>
      <button
        className={`flex w-full items-center gap-2 px-3 py-2 text-left text-[12.5px] hover:bg-tint/[0.03] focus-visible:ring-inset ${QUIET_FOCUS}`}
        aria-expanded={open}
        onClick={() => setOpen(!open)}
      >
        <span className={`shrink-0 font-medium ${failed ? "text-danger" : "text-fg-soft"}`}>{verb}</span>
        <span className={`min-w-0 flex-1 truncate text-fg-muted ${kind === "command" ? "font-mono text-[12px]" : ""}`}>{detail}</span>
        {!thinking && item.running && <Loader2 size={12} className="shrink-0 animate-spin text-fg-muted" />}
        {!thinking && failed && <span className="shrink-0 text-[12px] text-danger tabular-nums">종료 코드 {item.exitCode}</span>}
        <ChevronRight size={14} className={`shrink-0 text-fg-faint transition-transform ${open ? "rotate-90" : ""}`} />
      </button>
      {images.length > 0 && (
        <div className="flex flex-wrap gap-1.5 px-3 pb-2">
          {images.map((filePath) => {
            const name = filePath.split(/[\\/]/).pop()!;
            return (
              <button key={filePath} data-step-image title={name} aria-label={`${name} 크게 보기`}
                className={`h-[32px] w-[44px] overflow-hidden rounded-[5px] border-[0.5px] border-line-2 bg-layer-1 hover:border-line-3 ${QUIET_FOCUS}`}
                onClick={() => onPreviewFile?.({ filePath, name, mediaKind: "image" })}>
                <img src={mediaSrc(filePath)} alt="" loading="lazy" draggable={false} className="h-full w-full object-cover"
                  onError={() => setMissing((prev) => [...prev, filePath])} />
              </button>
            );
          })}
        </div>
      )}
      {open && (thinking ? (
        <div className="border-t-[0.5px] border-line/60 bg-sheet/60 px-3 py-2 text-[12.5px] leading-[20px] whitespace-pre-wrap text-fg-muted select-text">
          {item.text.trim()}
        </div>
      ) : (
        <pre className="scroll-thin max-h-60 overflow-auto border-t-[0.5px] border-line/60 bg-sheet/60 px-3 py-2 font-mono text-[12px] leading-[18px] break-all whitespace-pre-wrap text-fg-muted select-text">
          <span className="text-fg-soft">{item.command}</span>{"\n"}
          {item.output || (item.running ? "실행 중…" : "(출력 없음)")}
        </pre>
      ))}
    </div>
  );
}

const CARD_H = 116;
const DELETED_TITLE = "캔버스에서 삭제된 항목";

/** An item the run put on the canvas, as a preview card in its own proportions. */
function ArtifactChip({ a, board, onFocusArtifact }: ItemProps & { a: CanvasArtifact }) {
  const caption = artifactCaption(a);
  const deleted = isArtifactDeleted(a.id, board);
  const { kind } = useArtifactPreview(a, board?.spaceDir);
  // A file that does not load, such as a video this webview cannot decode, may still be on the canvas.
  if (deleted || kind === "missing") return (
    <button
      data-artifact-chip
      data-missing
      disabled={deleted}
      title={deleted ? DELETED_TITLE : undefined}
      className={`flex h-[52px] w-[240px] max-w-full shrink-0 items-center gap-2.5 rounded-[10px] border border-dashed border-line bg-band/50 px-2 text-left text-fg-muted transition-colors enabled:hover:border-line-3 ${QUIET_FOCUS}`}
      onClick={() => onFocusArtifact(a.id)}
      aria-label={`${deleted ? DELETED_TITLE : "캔버스에서 보기"} · ${caption}`}
    >
      <MediaThumb a={a} missing className="size-[36px] shrink-0 rounded-[7px]" iconSize={16} />
      <span className="min-w-0 flex-1">
        <span className="block truncate text-[12.5px] leading-[17px]">{caption}</span>
        <span className="block truncate text-[11px] leading-[15px] text-fg-faint">{deleted ? "캔버스에서 삭제됨" : "미리보기를 불러올 수 없음"}</span>
      </span>
    </button>
  );
  if (a.mediaKind === "audio") return (
    <button
      data-artifact-chip
      className={`flex h-[52px] w-[240px] max-w-full shrink-0 items-center gap-2.5 rounded-[10px] border-[0.5px] border-line-2 bg-layer-1 px-2 text-left transition-colors hover:border-line-3 ${QUIET_FOCUS}`}
      onClick={() => onFocusArtifact(a.id)}
      aria-label={`캔버스에서 보기 · ${caption}`}
    >
      <MediaThumb a={a} className="size-[36px] shrink-0 rounded-[7px]" iconSize={16} />
      <span className="min-w-0 flex-1">
        <span className="block truncate text-[12.5px] leading-[17px] text-fg">{caption}</span>
        <span className="block truncate text-[11px] leading-[15px] text-fg-muted tabular-nums">{[audioFormat(a.filename, a.mimeType), formatDuration(a.durationSecs)].filter(Boolean).join(" · ")}</span>
      </span>
    </button>
  );
  const mask = a.mediaKind === "mask";
  const width = Math.round(Math.max(96, Math.min(196, (CARD_H * a.width) / a.height || CARD_H)));
  return (
    <button
      data-artifact-chip
      className={`group relative max-w-full shrink-0 overflow-hidden rounded-[10px] border-[0.5px] border-line-2 transition-colors hover:border-line-3 ${mask ? "checker" : "bg-layer-1"} ${QUIET_FOCUS}`}
      style={{ width, height: CARD_H }}
      onClick={() => onFocusArtifact(a.id)}
      aria-label={`캔버스에서 보기 · ${caption}`}
    >
      <MediaThumb a={a} spaceDir={board?.spaceDir} lazy className={`h-full w-full ${mask ? "opacity-80" : ""}`} />
      {mask && <span className="absolute inset-0 bg-danger/25 mix-blend-multiply" />}
      {a.mediaKind === "video" && (
        <span className="absolute inset-0 m-auto flex size-[30px] items-center justify-center rounded-full bg-black/55 text-white">
          <Play size={13} className="ml-0.5" fill="currentColor" />
        </span>
      )}
      <span className="absolute inset-x-0 bottom-0 bg-linear-to-t from-black/75 to-transparent px-2 pt-5 pb-1.5 text-left text-[11.5px] leading-[15px] text-white/90 group-hover:text-white">
        <span className="block truncate">{caption}</span>
      </span>
    </button>
  );
}

type AnswerQuestions = (questionId: string, answers: string[]) => void;

const OPTION = `flex w-full items-start gap-2 rounded-[7px] border-[0.5px] px-2 py-1.5 text-left text-[13px] leading-[18px] transition-colors disabled:opacity-50 ${QUIET_FOCUS}`;
const optionTone = (on: boolean) => (on ? "border-line-3 bg-pressed text-fg" : "border-line text-fg-soft hover:bg-hover hover:text-fg");

/** Questions from the agent. `closed`: the conversation went on. Without `onAnswer` they can only be read. */
export function QuestionCard({ item, closed, canAnswer = false, onAnswer }: {
  item: QuestionsItem; closed?: boolean; canAnswer?: boolean; onAnswer?: AnswerQuestions;
}) {
  const { questions, answered } = item;
  const [drafts, setDrafts] = useState<Record<number, QuestionDraft>>({});
  const labelId = useId();
  if (answered || closed || !onAnswer) return (
    <div data-questions="closed" className="space-y-1.5 rounded-[10px] border-[0.5px] border-line bg-band/60 px-3 py-2 text-[12.5px] leading-[18px] select-text">
      <div className="flex items-center gap-1.5 text-[11.5px] text-fg-muted">
        {(answered || closed) && <Check size={12} className="shrink-0" />}{answered || closed ? "응답 완료" : "질문"}
      </div>
      {questions.map((q, i) => (
        <div key={i}>
          <div className="whitespace-pre-wrap text-fg-muted">{questions.length > 1 && `${i + 1}. `}{q.question}</div>
          {answered?.[i] && <div className="whitespace-pre-wrap text-fg">{answered[i]}</div>}
        </div>
      ))}
    </div>
  );
  // Nothing to pick from leaves only typing.
  const draftOf = (i: number): QuestionDraft => drafts[i] ?? (questions[i].options.length ? EMPTY_QUESTION_DRAFT : { picked: [], custom: "" });
  const change = (i: number, draft: QuestionDraft) => setDrafts((prev) => ({ ...prev, [i]: draft }));
  const answers = questions.map((q, i) => draftAnswer(q, draftOf(i)));
  const ready = canAnswer && answers.every(Boolean);
  const submit = () => { if (ready) onAnswer(item.id, answers); };
  return (
    <div data-questions="open" className="space-y-3 rounded-[10px] border-[0.5px] border-line bg-band/60 p-3">
      {questions.map((q, i) => {
        const draft = draftOf(i);
        const typing = draft.custom !== null;
        return (
          <div key={i} role="group" aria-labelledby={`${labelId}-${i}`}>
            <div className="mb-1.5 flex items-baseline gap-2">
              <div id={`${labelId}-${i}`} className="min-w-0 flex-1 text-[13.5px] leading-[20px] font-medium whitespace-pre-wrap text-fg select-text">
                {questions.length > 1 && `${i + 1}. `}{q.question}
              </div>
              {q.multiSelect && <span className="shrink-0 text-[11px] text-fg-muted">복수 선택</span>}
            </div>
            <div className="space-y-1">
              {q.options.map((option, n) => {
                const on = draft.picked.includes(n);
                return (
                  <button key={n} type="button" aria-pressed={on} disabled={!canAnswer} className={`${OPTION} ${optionTone(on)}`}
                    onClick={() => change(i, toggleOption(draft, n, q.multiSelect))}>
                    <span className="w-[14px] shrink-0 text-center text-[11.5px] text-fg-muted tabular-nums">{n + 1}</span>
                    <span className="min-w-0 flex-1">{option}</span>
                    <Check size={13} className={`mt-[2.5px] shrink-0 ${on ? "" : "invisible"}`} />
                  </button>
                );
              })}
              {q.options.length > 0 && (
                <button type="button" aria-pressed={typing} disabled={!canAnswer} className={`${OPTION} ${optionTone(typing)}`}
                  onClick={() => change(i, toggleCustom(draft, q.multiSelect))}>
                  <Pencil size={11} className="mx-[1.5px] mt-[3.5px] shrink-0 text-fg-muted" />
                  <span className="min-w-0 flex-1">직접 입력</span>
                  <Check size={13} className={`mt-[2.5px] shrink-0 ${typing ? "" : "invisible"}`} />
                </button>
              )}
              {typing && (
                <input autoFocus={q.options.length > 0} aria-label={`${q.question} 직접 입력`} placeholder="답변을 입력하세요" disabled={!canAnswer}
                  value={draft.custom!} onChange={(e) => change(i, { ...draft, custom: e.target.value })}
                  onKeyDown={(e) => {
                    // Enter that ends a Hangul composition is not a submit.
                    if (e.key !== "Enter" || e.nativeEvent.isComposing || e.keyCode === 229) return;
                    e.preventDefault();
                    submit();
                  }}
                  className={`block h-[30px] w-full rounded-[7px] border-[0.5px] border-line-2 bg-sheet px-2.5 text-[13px] text-fg placeholder:text-fg-faint hover:border-line-3 disabled:opacity-50 ${QUIET_FOCUS}`} />
              )}
            </div>
          </div>
        );
      })}
      <div className="flex justify-end">
        <button type="button" disabled={!ready} onClick={submit}
          className={`h-[28px] rounded-[7px] border-[0.5px] border-line-2 bg-layer-1 px-3 text-[12.5px] text-fg hover:border-line-3 hover:bg-layer-2 disabled:pointer-events-none disabled:opacity-45 ${QUIET_FOCUS}`}>
          선택 전송
        </button>
      </div>
    </div>
  );
}

export function AssistantItemView({ item, board, onFocusArtifact, onPreviewFile }: ItemProps & { item: Exclude<PlainItem, QuestionsItem> }) {
  switch (item.type) {
    case "text":
      return (
        <div className="text-[14px] leading-[23px] text-fg select-text">
          <MarkdownView text={item.text} board={board} onFocusArtifact={onFocusArtifact} />
        </div>
      );
    case "steered":
      return <UserBubble text={item.text} refs={item.refs} board={board} onFocusArtifact={onFocusArtifact} onPreviewFile={onPreviewFile} />;
    case "cancelled":
      return <div data-cancelled className="flex items-center gap-1.5 text-[12.5px] text-fg-muted"><Ban size={12} className="shrink-0" />중단됨</div>;
    case "error":
      return (
        <div className="flex items-start gap-2 rounded-[10px] border border-danger/25 bg-danger-bg/60 px-3 py-2 text-[13px] text-fg">
          <TriangleAlert size={15} className="mt-0.5 shrink-0 text-danger" /> <span className="select-text">{item.message}</span>
        </div>
      );
  }
}
