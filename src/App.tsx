import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api, onServerEvent, pullToLocal } from "./api";
import { chooseFolder, isApp, localServerConnection, message, onMenuEvent } from "./lib/native";
import { FetchTransport } from "./lib/transport";
import { useServer } from "./lib/useServer";
import type { AnnotationKind, IndexStats, ModelBackend, ModelPicks, NoteSummary, OnConflict, Outcome, SearchHit, SessionRow, SortKey, Source } from "./types";
import { KINDS, KIND_LABEL, OUTCOME_LABEL, sessionKey } from "./lib/notes";
import { FilterMenu } from "./components/FilterMenu";

const OUTCOMES = Object.keys(OUTCOME_LABEL) as Outcome[];
type AnalyzedState = "analyzed" | "not_analyzed";
const ANALYZED_OPTIONS: { key: AnalyzedState; label: string }[] = [
  { key: "analyzed", label: "Analyzed" },
  { key: "not_analyzed", label: "Not analyzed" },
];
import { basename, relTime, SOURCE_LABEL, tildify } from "./lib/format";
import { SessionList, type ClickHow, type ListMemo } from "./components/SessionList";
import { QueueStatus } from "./components/QueueStatus";
import { AnalyzeNotice } from "./components/AnalyzeNotice";
import { PromptSheet } from "./components/PromptSheet";
import { SplitButton } from "./components/SplitButton";
import { ReportList } from "./components/ReportList";
import { ReportView } from "./components/ReportView";
import { useReports } from "./lib/useReports";
import { useAnalyzeQueue } from "./lib/useAnalyzeQueue";
import { AnalysisView } from "./components/AnalysisView";
import { Transcript } from "./components/Transcript";
import { ServerPicker } from "./components/ServerPicker";
import { SettingsSheet } from "./components/SettingsSheet";
import { ShortcutsSheet } from "./components/ShortcutsSheet";
import { ExportSheet } from "./components/ExportSheet";
import { ImportSheet, type ImportState } from "./components/ImportSheet";
import { Menu } from "./components/Menu";
import { MoveProjectSheet } from "./components/MoveProjectSheet";
import { applyTheme, storedTheme, type Theme } from "./lib/theme";
import { ProjectNav, type ProjectSummary } from "./components/ProjectNav";
import { UpdateBanner } from "./components/UpdateBanner";
import { useUpdater } from "./lib/useUpdater";
import { ancestors, branchChildren, branchRows, branchSourcePath, buildTree, hiddenRows, type ListRow } from "./lib/tree";

const ALL_SOURCES: Source[] = ["claude", "codex", "pi"];
const NO_PICKS = new Set<string>();
// "none" is never an option: the Actions menu has no current choice to tick.
/** How long a message stays in the notice tray: "Indexed", or the Analyze queue's "Done". */
const NOTICE_MS = 2500;

type ListAction = "analyze" | "import" | "none";
const NAV: { view: "transcripts" | "statistics" | "insights"; label: string; icon: React.ReactNode }[] = [
  {
    view: "transcripts",
    label: "Transcripts",
    icon: (
      <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
        <path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z" />
        <path d="M8 9h8M8 13h5" />
      </svg>
    ),
  },
  {
    view: "statistics",
    label: "Statistics",
    icon: (
      <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" aria-hidden="true">
        <path d="M4 20V10M10 20V4M16 20v-7M22 20H2" />
      </svg>
    ),
  },
  {
    view: "insights",
    label: "Insights",
    icon: (
      <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
        <path d="M9 18h6M10 22h4" />
        <path d="M12 2a7 7 0 0 0-4 12.7c.6.5 1 1.3 1 2.1V17h6v-.2c0-.8.4-1.6 1-2.1A7 7 0 0 0 12 2z" />
      </svg>
    ),
  },
];
const REPORT_SORTS: { key: "recent" | "oldest"; label: string }[] = [
  { key: "recent", label: "Recent" },
  { key: "oldest", label: "Oldest" },
];
const SORTS: { key: SortKey; label: string }[] = [
  { key: "recent", label: "Recent" },
  { key: "oldest", label: "Oldest" },
  { key: "longest", label: "Most prompts" },
  { key: "tokens", label: "Most tokens" },
];

type ProjectSort = "recent" | "stale" | "az" | "za" | "manual";
const PROJECT_SORTS: { key: ProjectSort; label: string }[] = [
  { key: "recent", label: "Recent" },
  { key: "stale", label: "Oldest" },
  { key: "az", label: "A–Z" },
  { key: "za", label: "Z–A" },
  { key: "manual", label: "Manual" },
];
const byName = (a: string, b: string) =>
  basename(a).localeCompare(basename(b), undefined, { sensitivity: "base", numeric: true }) || a.localeCompare(b);

interface Prefs {
  /** Selected projects; empty means all of them. */
  projects: string[];
  sort: SortKey;
  sources: Source[];
  showSub: boolean;
  /** Show sessions run by a script or app through `claude -p` or the Agent SDK, which `claude --resume` doesn't list. */
  showScripted: boolean;
  showAutomations: boolean;
  showChats: boolean;
  /** Show sessions hidden with Hide in their menu. */
  showHidden: boolean;
  errorsOnly: boolean;
  selected: string | null;
  projectSort: ProjectSort;
  projectOrder: string[];
  hiddenProjects: string[];
  /** Sessions hidden with Hide in their row's menu, by path. A session's subagents, forks and branches are hidden with it. */
  hiddenSessions: string[];
  /** Count shell commands that exited with a failing status as errors. */
  countExits: boolean;
  theme: Theme;
  /** What the transcript's resume button does for each agent's sessions:
   * "copy" (the default), or an app such as "claude". Kept per agent, so
   * choosing ChatGPT for a Codex session doesn't change Claude Code sessions. */
  openWith: Partial<Record<Source, string>>;
  /** Keeps only sessions with one of these outcomes; empty keeps all. */
  outcomeFilter: Outcome[];
  /** Keeps only sessions with an annotation of one of these kinds; empty keeps all. */
  kindFilter: AnnotationKind[];
  /** Keeps only sessions Analyze has (or hasn't) run on; empty or both keeps all. */
  analyzedFilter: AnalyzedState[];
  /** Shown as the author of annotations. */
  authorName: string;
  /** The user ticked "Don't show this again" on the notice Analyze shows before sending transcripts. */
  hideAnalyzeNotice: boolean;
  /** The user's own text for what Analyze focuses on; null uses the built-in text. */
  analyzePrompt: string | null;
  /** The user's own text for what a report focuses on; null uses the built-in text. */
  reportPrompt: string | null;
  /** The CLI Analyze and reports run. The server reads this from the saved prefs; null uses the
   * first installed of Claude Code, Codex and pi. */
  modelBackend: ModelBackend | null;
  /** The model and context window picked for each backend and task. The server reads this too. */
  models: ModelPicks;
  /** Getting insights re-analyzes chosen sessions that were analyzed before, not only the unanalyzed ones. */
  reanalyzeForInsights: boolean;
  /** The summary under a transcript's title is hidden. */
  summaryCollapsed: boolean;
  /** Ask GitHub for a newer release when the app opens and periodically after that. */
  autoCheckUpdates: boolean;
  /** Which of the sidebar's views is showing. */
  view: View;
  /** Each view's own sidebar and list choices (the keys in LIST_KEYS), so
   * switching views and back finds everything as it was. */
  lists: Record<View, ListPrefs>;
  /** The report open in Insights. */
  openReport: string | null;
  reportSort: "recent" | "oldest";
}

type View = "transcripts" | "statistics" | "insights";
// Read and written through `p` and `update` as if they were top-level
// prefs; they belong to the view showing.
const LIST_KEYS = ["projects", "sort", "sources", "errorsOnly", "selected", "outcomeFilter", "kindFilter", "analyzedFilter"] as const;
type ListPrefs = Pick<Prefs, (typeof LIST_KEYS)[number]>;
const pickList = (from: Prefs): ListPrefs => ({
  projects: from.projects,
  sort: from.sort,
  sources: from.sources,
  errorsOnly: from.errorsOnly,
  selected: from.selected,
  outcomeFilter: from.outcomeFilter,
  kindFilter: from.kindFilter,
  analyzedFilter: from.analyzedFilter ?? [],
});

// Sessions the agent's own resume list leaves out. Claude Code: `claude -p` and the Agent SDK ("sdk-cli",
// "sdk-ts", "sdk-py"). Codex lists only its terminal, editor and ChatGPT and Atlas apps' sessions
// (INTERACTIVE_SESSION_SOURCES in openai/codex), so `codex exec`, the Codex SDK, MCP server mode, other apps and
// Codex's internal runs are scripted. Subagents have their own filter.
const CODEX_INTERACTIVE = ["cli", "vscode", "custom:atlas", "custom:chatgpt"];
const isChat = (s: SessionRow) => !s.is_automation && s.project_name === "Chats";
const isScripted = (s: SessionRow) => {
  if (s.is_automation) return false;
  const e = s.entrypoint;
  if (!e) return false;
  if (s.source === "claude") return e.startsWith("sdk-");
  if (s.source === "codex") return !CODEX_INTERACTIVE.includes(e) && !e.startsWith("subagent");
  return false;
};

/** State that lasts only while the app runs, kept apart for each view. */
function usePerView<T>(view: View, init: () => T): [T, (next: T | ((prev: T) => T)) => void] {
  const [all, setAll] = useState<Record<View, T>>(() => ({ transcripts: init(), statistics: init(), insights: init() }));
  const set = useCallback(
    (next: T | ((prev: T) => T)) =>
      setAll((a) => ({ ...a, [view]: typeof next === "function" ? (next as (prev: T) => T)(a[view]) : next })),
    [view],
  );
  return [all[view], set];
}
const DEFAULT_PREFS: Prefs = {
  projects: [],
  sort: "recent",
  sources: ALL_SOURCES,
  showSub: false,
  showScripted: false,
  showAutomations: false,
  showChats: false,
  showHidden: false,
  errorsOnly: false,
  selected: null,
  projectSort: "recent",
  projectOrder: [],
  hiddenProjects: [],
  hiddenSessions: [],
  countExits: false,
  theme: storedTheme(),
  openWith: {},
  outcomeFilter: [],
  analyzedFilter: [],
  kindFilter: [],
  authorName: "",
  hideAnalyzeNotice: false,
  analyzePrompt: null,
  reportPrompt: null,
  modelBackend: null,
  models: {},
  reanalyzeForInsights: false,
  summaryCollapsed: false,
  autoCheckUpdates: true,
  view: "transcripts",
  lists: { transcripts: {} as ListPrefs, statistics: {} as ListPrefs, insights: {} as ListPrefs },
  openReport: null,
  reportSort: "recent",
};
DEFAULT_PREFS.lists = { transcripts: pickList(DEFAULT_PREFS), statistics: pickList(DEFAULT_PREFS), insights: pickList(DEFAULT_PREFS) };

export default function App() {
  const [rawSessions, setSessions] = useState<SessionRow[] | null>(null);
  const [sessionNames, setSessionNames] = useState<Record<string, string>>({});
  const [renaming, setRenaming] = useState<SessionRow | null>(null);
  const [nameDraft, setNameDraft] = useState("");
  /** The project whose "Move to project" picker is open. */
  const [moving, setMoving] = useState<string | null>(null);
  const [prefs, setPrefs] = useState<Prefs | null>(null);
  const view: View = prefs?.view ?? "transcripts";
  const [query, setQuery] = usePerView(view, () => "");
  // Like Slack: a search started inside a project is scoped to it until the
  // user widens it to all projects.
  const [searchAll, setSearchAll] = usePerView(view, () => false);
  const [hits, setHits] = useState<Map<string, SearchHit> | null>(null);
  const [progress, setProgress] = useState<{ done: number; total: number } | null>(null);
  const [stats, setStats] = useState<IndexStats | null>(null);
  // A short-lived line over the bottom of the project list, like a browser's link preview.
  const [notice, setNotice] = useState<{ text: string; shown: boolean }>({ text: "", shown: false });
  const noticeTimer = useRef<number | undefined>(undefined);
  const showNotice = useCallback((text: string, ms: number) => {
    window.clearTimeout(noticeTimer.current);
    setNotice({ text, shown: true });
    // Keep the text while it fades out.
    noticeTimer.current = window.setTimeout(() => setNotice((n) => ({ ...n, shown: false })), ms);
  }, []);
  useEffect(() => {
    api.getSetting("session_names").then((raw) => {
      if (raw) setSessionNames(JSON.parse(raw));
    }).catch((e) => showNotice(`Couldn't load session names: ${e}`, 8000));
  }, [showNotice]);
  const { server } = useServer();
  // Copies the remote project's sessions into this computer's library, under a checkout the user
  // picks here, through the local server's `pull`.
  const pullProject = async (remoteProject: string) => {
    const project = await chooseFolder({ title: `Choose this computer's checkout of ${remoteProject}` });
    if (!project) return;
    // Stays up until the result replaces it.
    showNotice("Pulling…", 10 * 60_000);
    try {
      const c = await localServerConnection();
      const local = new FetchTransport({ baseUrl: c.url, token: c.token });
      const pulled = await pullToLocal({ server: server.name, project, local });
      const n = pulled.sessions.added + pulled.sessions.replaced;
      showNotice(n ? `Pulled ${n} ${n === 1 ? "session" : "sessions"}` : "Nothing new to pull", NOTICE_MS);
    } catch (e) {
      showNotice(`Couldn't pull: ${e}`, 8000);
      api.log("error", `pull from ${server.name} into ${project}: ${e}`);
    }
  };
  const [sheet, setSheet] = useState(false);
  const [help, setHelp] = useState(false);
  const [exporting, setExporting] = useState<SessionRow | null>(null);
  const [importing, setImporting] = useState<{ file: File; state: ImportState } | null>(null);
  // The bundle picker. A file input works in the app and in a browser, and the page reads the file itself.
  const bundleInput = useRef<HTMLInputElement>(null);
  // Resolves the promise of an Analyze notice waiting for OK or Cancel.
  const [noticeAsk, setNoticeAsk] = useState<{ count: number; resolve: (ok: boolean) => void } | null>(null);
  // The prompt editor, open for Analyze or for a report.
  const [promptFor, setPromptFor] = useState<"analyze" | "report" | null>(null);
  const [builtInPrompts, setBuiltInPrompts] = useState<{ analyze: string; report: string } | null>(null);
  useEffect(() => {
    api.defaultPrompts().then(setBuiltInPrompts, () => {});
  }, []);
  const overlay = sheet || help || !!exporting || !!importing || !!noticeAsk || !!promptFor || !!renaming || !!moving;
  const [version, setVersion] = useState(0);
  const [projectFilter, setProjectFilter] = usePerView(view, () => "");
  const projectFilterRef = useRef<HTMLInputElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  // Sessions whose subagents, forks and branches are shown in the list.
  const [expanded, setExpanded] = usePerView<Set<string>>(view, () => new Set());
  // Where each view's session list and project list were scrolled to, restored on switching back.
  const scrollMemo = useRef<Record<View, { list: ListMemo; projects?: number }>>({
    transcripts: { list: {} },
    statistics: { list: {} },
    insights: { list: {} },
  });

  const importBundle = useCallback(async (file: File, onConflict?: OnConflict) => {
    setImporting({ file, state: { status: "working" } });
    try {
      setImporting({ file, state: { status: "done", file: file.name, report: await api.importBundle(file, onConflict) } });
    } catch (e) {
      setImporting({ file, state: { status: "failed", file: file.name, error: String(e) } });
    }
  }, []);

  const chooseBundle = useCallback(() => bundleInput.current?.click(), []);

  // Titles, outcomes, tags and annotation kinds people have added, by session key.
  const [notes, setNotes] = useState<Map<string, NoteSummary>>(() => new Map());
  const reloadNotes = useCallback(() => {
    api
      .noteSummaries()
      .then((list) => setNotes(new Map(list.map((n) => [n.key, n]))))
      .catch((e) => api.log("error", `note_summaries failed: ${e}`));
  }, []);

  const reload = useCallback(() => {
    reloadNotes();
    api
      .listSessions()
      .then((rows) => {
        setSessions(rows);
      })
      .catch((e) => {
        showNotice(`Index error: ${e}`, 8000);
        api.log("error", `list_sessions failed: ${e}`);
      });
    setVersion((v) => v + 1);
  }, [reloadNotes, showNotice]);

  useEffect(() => {
    api
      .getSetting("prefs")
      .then((raw) => {
        const saved = raw ? JSON.parse(raw) : {};
        // openWith used to be one choice for every agent.
        if (typeof saved.openWith !== "object") delete saved.openWith;
        // A single selected project used to be stored as `project`.
        if (!Array.isArray(saved.projects)) saved.projects = saved.project ? [saved.project] : [];
        delete saved.project;
        // The Analyze notice used to be agreed to once, with no way to see it again.
        delete saved.generateConsent;
        // Before the sidebar, Sessions and Analysis were the views, and Analysis had a Statistics / Reports switch.
        if (saved.view === "session") saved.view = "transcripts";
        if (saved.view === "analysis") saved.view = saved.analysisTab === "reports" ? "insights" : "statistics";
        delete saved.analysisTab;
        if (saved.lists?.session) {
          saved.lists = { transcripts: saved.lists.session, statistics: saved.lists.analysis, insights: { ...saved.lists.analysis, selected: null } };
        }
        const merged: Prefs = { ...DEFAULT_PREFS, ...saved };
        // Lists were shared by every view before each view kept its own.
        if (!saved.lists) {
          const shared = pickList(merged);
          merged.lists = { transcripts: shared, statistics: { ...shared, selected: null }, insights: { ...shared, selected: null } };
        }
        setPrefs(merged);
      })
      .catch(() => setPrefs(DEFAULT_PREFS));
    reload();
    const un = [
      onServerEvent("index-progress", (p) => setProgress(p)),
      onServerEvent("index-done", (s) => {
        setProgress(null);
        setStats(s);
        // scanned === 0 is the synthetic event sent after a folder is removed or a project moved, not a pass.
        if (s.scanned > 0) showNotice(`Indexed · ${s.elapsed_ms} ms`, NOTICE_MS);
        if (s.updated || s.removed || s.scanned === 0) reload();
      }),
      onMenuEvent("import-session", chooseBundle),
      // Generated notes change titles, outcomes and search hits, even for a session no longer open.
      onServerEvent("generate-done", () => {
        reloadNotes();
        setVersion((v) => v + 1);
      }),
      // Settings… in the app menu (⌘,).
      onMenuEvent("open-settings", () => {
        setHelp(false);
        setSheet(true);
      }),
      onServerEvent("index-error", (error) => {
        setProgress(null);
        showNotice(`Index error: ${error}`, 8000);
      }),
      // Events were missed (the server restarted, or this page fell behind): an index pass may
      // have ended unseen, and anything may have changed.
      onServerEvent("snapshot", ({ running }) => {
        if (!running.some((j) => j.kind === "index")) setProgress(null);
        reload();
      }),
    ];
    return () => un.forEach((f) => f());
  }, [reload, chooseBundle, reloadNotes, showNotice]);

  const update = useCallback((patch: Partial<Prefs>) => {
    setPrefs((prev) => {
      const cur = prev ?? DEFAULT_PREFS;
      const listPatch: Partial<ListPrefs> = {};
      const rest: Partial<Prefs> = {};
      for (const [k, v] of Object.entries(patch)) {
        if ((LIST_KEYS as readonly string[]).includes(k)) (listPatch as Record<string, unknown>)[k] = v;
        else (rest as Record<string, unknown>)[k] = v;
      }
      const next: Prefs = { ...cur, ...rest, lists: { ...cur.lists, [cur.view]: { ...cur.lists[cur.view], ...listPatch } } };
      void api.setSetting("prefs", JSON.stringify(next));
      return next;
    });
  }, []);

  // Full-text search runs in SQLite; title/path matching runs here so typing
  // feels instant even before the FTS results return.
  useEffect(() => {
    const q = query.trim();
    if (!q) {
      setHits(null);
      return;
    }
    const t = setTimeout(() => {
      api
        .search(q)
        .then((r) => setHits(new Map(r.map((h) => [h.path, h]))))
        .catch(() => setHits(new Map()));
    }, 140);
    return () => clearTimeout(t);
  }, [query, version]);

  const stored = prefs ?? DEFAULT_PREFS;
  const p: Prefs = { ...stored, ...stored.lists[stored.view] };
  const updater = useUpdater({ autoCheck: prefs !== null && p.autoCheckUpdates, onNotice: showNotice });
  const { checkNow } = updater;
  useEffect(() => {
    return onMenuEvent("check-for-updates", () => void checkNow());
  }, [checkNow]);

  useEffect(() => applyTheme(p.theme), [p.theme]);

  // Folding the error setting in here keeps every count, badge and filter consistent.
  const sessions = useMemo(
    () => rawSessions?.map((s) => ({
      ...s,
      title: sessionNames[sessionKey(s)] || s.title,
      error_count: s.error_count + (p.countExits ? s.exit_count : 0),
    })) ?? null,
    [rawSessions, p.countExits, sessionNames],
  );

  const saveSessionName = async (s: SessionRow, name: string | null) => {
    const next = { ...sessionNames };
    if (name) next[sessionKey(s)] = name;
    else delete next[sessionKey(s)];
    try {
      await api.setSetting("session_names", JSON.stringify(next));
      setSessionNames(next);
      setRenaming(null);
    } catch (e) {
      showNotice(`Couldn't save session name: ${e}`, 8000);
    }
  };

  const hiddenSet = useMemo(() => new Set(p.hiddenProjects), [p.hiddenProjects]);
  // Every openable row: real sessions plus one per pi branch.
  const allRows = useMemo(() => (sessions ?? []).flatMap((s) => [s, ...branchRows(s)]), [sessions]);
  const byPath = useMemo(() => new Map(allRows.map((s) => [s.path, s])), [allRows]);
  // A session hidden with Hide, or with a session above it in the tree that was hidden.
  const isHidden = useMemo(() => {
    const hidden = hiddenRows(new Set(p.hiddenSessions), sessions ?? []);
    return (s: SessionRow) => hidden.has(s.path);
  }, [p.hiddenSessions, sessions]);

  // Choices within a filter are alternatives; the filters all apply.
  const passesNoteFilter = useCallback(
    (s: SessionRow) => {
      const n = notes.get(sessionKey(s));
      if (p.outcomeFilter.length && !p.outcomeFilter.includes(n?.outcome ?? "unknown")) return false;
      if (p.kindFilter.length && !p.kindFilter.some((k) => n?.kinds.includes(k))) return false;
      if (p.analyzedFilter.length && !p.analyzedFilter.includes(n?.analyzed ? "analyzed" : "not_analyzed")) return false;
      return true;
    },
    [p.outcomeFilter, p.kindFilter, p.analyzedFilter, notes],
  );

  const isShown = useCallback(
    (s: SessionRow) => (!isHidden(s) || p.showHidden) && (p.showSub || !s.is_subagent) && (p.showScripted || !isScripted(s)) && (p.showAutomations || !s.is_automation) && (p.showChats || !isChat(s)),
    [isHidden, p.showHidden, p.showSub, p.showScripted, p.showAutomations, p.showChats],
  );

  useEffect(() => {
    if (!sessions || !p.projects.length) return;
    const selected = p.projects.filter((project) => {
      const rows = sessions.filter((s) => s.project === project);
      return !rows.length || rows.some((s) => (p.showAutomations || !s.is_automation) && (p.showChats || !isChat(s)));
    });
    if (selected.length !== p.projects.length) update({ projects: selected });
  }, [sessions, p.projects, p.showAutomations, p.showChats, update]);

  const base = useMemo(
    () =>
      (sessions ?? []).filter(
        (s) =>
          !hiddenSet.has(s.project) &&
          p.sources.includes(s.source) &&
          isShown(s) &&
          (!p.errorsOnly || s.error_count > 0) &&
          passesNoteFilter(s),
      ),
    [sessions, hiddenSet, p.sources, isShown, p.errorsOnly, passesNoteFilter],
  );

  const projects = useMemo(() => {
    const m = new Map<string, ProjectSummary>();
    for (const s of base) {
      const e = m.get(s.project) ?? { project: s.project, name: s.project_name, kind: s.project.startsWith("codex-automation:") ? "automations" as const : s.project_name === "Chats" ? "chats" as const : "projects" as const, count: 0, latest: 0, sources: new Set<Source>() };
      e.count++;
      e.latest = Math.max(e.latest, s.updated_at ?? 0);
      e.sources.add(s.source);
      m.set(s.project, e);
    }
    const out = [...m.values()].sort((a, b) => b.latest - a.latest);
    switch (p.projectSort) {
      case "stale":
        return out.reverse();
      case "az":
        return out.sort((a, b) => byName(a.name ?? a.project, b.name ?? b.project));
      case "za":
        return out.sort((a, b) => byName(b.name ?? b.project, a.name ?? a.project));
      case "manual": {
        // Projects not yet placed by hand go first, newest first, so new work is easy to find.
        const pos = new Map(p.projectOrder.map((x, i) => [x, i]));
        return out.sort((a, b) => (pos.get(a.project) ?? -1) - (pos.get(b.project) ?? -1));
      }
    }
    return out;
  }, [base, p.projectSort, p.projectOrder]);

  const hiddenProjects = useMemo(() => {
    const counts = new Map<string, number>();
    const names = new Map<string, string>();
    for (const s of sessions ?? []) if (hiddenSet.has(s.project)) {
      counts.set(s.project, (counts.get(s.project) ?? 0) + 1);
      if (s.project_name && !names.has(s.project)) names.set(s.project, s.project_name);
    }
    return [...p.hiddenProjects].sort(byName).map((project) => ({ project, name: names.get(project), count: counts.get(project) ?? 0 }));
  }, [sessions, hiddenSet, p.hiddenProjects]);

  const hideProject = useCallback(
    (project: string) =>
      update({
        hiddenProjects: [...p.hiddenProjects.filter((x) => x !== project), project],
        projects: p.projects.filter((x) => x !== project),
      }),
    [update, p.hiddenProjects, p.projects],
  );
  const unhideProject = useCallback(
    (project: string) => update({ hiddenProjects: p.hiddenProjects.filter((x) => x !== project) }),
    [update, p.hiddenProjects],
  );
  const moveProject = useCallback(
    async (source: string, target: string) => {
      try {
        await api.moveProject(source, target);
      } catch (e) {
        showNotice(`Couldn't move ${basename(source)} into ${basename(target)}: ${e}`, 8000);
        return;
      }
      // The source is no longer a project, so its saved place, hidden state and selection move to the target.
      update({
        hiddenProjects: p.hiddenProjects.filter((x) => x !== source),
        projectOrder: p.projectOrder.filter((x) => x !== source),
        projects: p.projects.includes(source) ? [...new Set(p.projects.map((x) => (x === source ? target : x)))] : p.projects,
      });
      setMoving(null);
    },
    [update, p.hiddenProjects, p.projectOrder, p.projects, showNotice],
  );
  const hideSession = useCallback(
    (path: string) => update({ hiddenSessions: [...p.hiddenSessions.filter((x) => x !== path), path] }),
    [update, p.hiddenSessions],
  );
  // A row can be hidden with a session above it, so unhiding it unhides those too.
  const unhideSession = useCallback(
    (path: string) => {
      const gone = new Set([path, ...ancestors(path, allRows)]);
      update({ hiddenSessions: p.hiddenSessions.filter((x) => !gone.has(x)) });
    },
    [update, p.hiddenSessions, allRows],
  );
  const reorderProjects = useCallback(
    (order: string[]) => {
      // Keep the saved positions of projects not shown right now (hidden or filtered out by source).
      const shown = new Set(order);
      update({ projectSort: "manual", projectOrder: [...order, ...p.projectOrder.filter((x) => !shown.has(x))] });
    },
    [update, p.projectOrder],
  );

  const filterText = projectFilter.trim().toLowerCase();
  const visibleProjects = useMemo(
    () => (filterText ? projects.filter((x) => (x.name ?? x.project).toLowerCase().includes(filterText)) : projects),
    [projects, filterText],
  );
  // "All projects" means the projects the filter box lets through.
  const filtered = useMemo(
    () => {
      if (!filterText) return base;
      const matches = new Set(visibleProjects.map((x) => x.project));
      return base.filter((s) => matches.has(s.project));
    },
    [base, filterText, visibleProjects],
  );

  const searching = query.trim() !== "";
  const selectedSet = useMemo(() => new Set(p.projects), [p.projects]);
  const inSelection = useCallback((s: SessionRow) => selectedSet.has(s.project), [selectedSet]);
  // The sessions the list draws from: the selected projects, or everything the
  // project filter lets through (also while searching all projects).
  const scoped = p.projects.length > 0 && !(searching && searchAll);
  // Names the selection in headers and labels: one project's name, or a count.
  const projectLabel = (project: string) => projects.find((x) => x.project === project)?.name ?? basename(project);
  const selectionName =
    p.projects.length === 1 ? projectLabel(p.projects[0]) : `${p.projects.length} projects`;

  useEffect(() => {
    if (!searching) setSearchAll(false);
  }, [searching, setSearchAll]);
  const lastView = useRef(view);
  useEffect(() => {
    // Switching views brings back that view's projects; only a new choice of projects resets the scope.
    if (lastView.current !== view) {
      lastView.current = view;
      return;
    }
    setSearchAll(false);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [p.projects]);

  const matchesQuery = useMemo(() => {
    const terms = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
    return (s: SessionRow) => {
      if (hits?.has(s.path)) return true;
      const n = notes.get(sessionKey(s));
      const hay = `${s.title} ${n?.components.join(" ") ?? ""} ${s.first_prompt ?? ""} ${s.cwd ?? ""} ${s.git_branch ?? ""} ${s.native_id}`.toLowerCase();
      return terms.every((t) => hay.includes(t));
    };
  }, [query, hits, notes]);

  const matchCounts = useMemo(() => {
    if (!searching) return { project: 0, all: 0 };
    const all = filtered.filter(matchesQuery);
    const inProject = p.projects.length ? base.filter((s) => inSelection(s) && matchesQuery(s)).length : all.length;
    return { all: all.length, project: inProject };
  }, [base, filtered, matchesQuery, searching, p.projects, inSelection]);

  const clearSearch = useCallback(() => {
    setQuery("");
    searchRef.current?.focus();
  }, [setQuery]);

  const list = useMemo(() => {
    let out = scoped ? base.filter(inSelection) : filtered;
    const q = query.trim().toLowerCase();
    if (q) {
      const terms = q.split(/\s+/);
      out = out.filter(matchesQuery);
      const rank = (s: SessionRow) => {
        const title = s.title.toLowerCase();
        const inTitle = terms.every((t) => title.includes(t)) ? -1000 : 0;
        return inTitle + (hits?.get(s.path)?.rank ?? 0);
      };
      return [...out].sort((a, b) => rank(a) - rank(b) || (b.updated_at ?? 0) - (a.updated_at ?? 0));
    }
    const sorted = [...out];
    switch (p.sort) {
      case "recent":
        sorted.sort((a, b) => (b.updated_at ?? 0) - (a.updated_at ?? 0));
        break;
      case "oldest":
        sorted.sort((a, b) => (a.started_at ?? 0) - (b.started_at ?? 0));
        break;
      case "longest":
        sorted.sort((a, b) => b.user_turns - a.user_turns || b.tool_calls - a.tool_calls);
        break;
      case "tokens":
        sorted.sort((a, b) => b.output_tokens + b.input_tokens - (a.output_tokens + a.input_tokens));
        break;
    }
    return sorted;
  }, [base, filtered, scoped, inSelection, p.sort, query, hits, matchesQuery]);
  const listProjectCount = useMemo(() => new Set(list.map((s) => s.project)).size, [list]);

  // Search results stay flat; browsing nests children under their session.
  const rows = useMemo<ListRow[]>(
    () =>
      searching
        ? list.map((s) => ({ s, depth: 0, childCount: 0, childSummary: "", expanded: false }))
        : buildTree(list, expanded),
    [list, searching, expanded],
  );

  // The transcript always shows the Transcripts view's session, even while another view covers it.
  const sessionSelected = stored.lists.transcripts.selected;
  const selected = sessionSelected ? byPath.get(sessionSelected) : undefined;

  // Opening a nested session (from a link or a saved selection) expands its parents.
  useEffect(() => {
    if (!p.selected) return;
    const up = ancestors(p.selected, allRows);
    if (up.some((a) => !expanded.has(a))) setExpanded((e) => new Set([...e, ...up]));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [p.selected, allRows]);

  const toggleExpanded = useCallback((path: string) => {
    setExpanded((e) => {
      const next = new Set(e);
      if (next.has(path)) next.delete(path);
      else next.add(path);
      return next;
    });
  }, [setExpanded]);

  const family = useMemo(() => {
    if (!selected || !sessions) return { parent: undefined, children: [] as SessionRow[] };
    if (selected.branch_of) {
      return {
        parent: byPath.get(branchSourcePath(selected)!),
        children: branchChildren(selected, byPath.get(selected.branch_of)),
      };
    }
    // An imported copy is related only to sessions imported with it, not to the local original.
    const kin = (s: SessionRow) => s.source === selected.source && s.from_bundle === selected.from_bundle && s.path !== selected.path;
    const parent = selected.parent_id ? sessions.find((s) => kin(s) && s.native_id === selected.parent_id) : undefined;
    const children = [...branchChildren(selected, undefined), ...sessions.filter((s) => kin(s) && s.parent_id === selected.native_id)];
    return { parent, children };
  }, [selected, sessions, byPath]);

  // A child whose split point the transcript should scroll to, set when
  // following a "branched from" link back to the source.
  const [focus, setFocus] = useState<string | null>(null);
  const select = useCallback(
    (path: string) => {
      setFocus(null);
      update({ selected: path });
    },
    [update],
  );
  const open = useCallback(
    (path: string, focusChild?: string) => {
      setFocus(focusChild ?? null);
      update({ selected: path });
    },
    [update],
  );

  // Transcripts always has a session open: the first in the list when none
  // is chosen yet, or the chosen one is gone.
  useEffect(() => {
    if (view !== "transcripts" || selected || !rows.length) return;
    select(rows[0].s.path);
  }, [view, selected, rows, select]);

  // Insights is either building a report (choosing sessions in the middle
  // column) or reading one (the report spans both right-hand columns).
  const [building, setBuilding] = useState(false);
  // Sessions picked in Statistics, or for the report being built in Insights,
  // by path. Transcripts has only its one open session.
  const [picked, setPicked] = usePerView<Set<string>>(view, () => new Set());
  // Choosing sessions to analyze (see startChoosing).
  const [choosing, setChoosing] = usePerView(view, () => false);
  const picking = view === "statistics" || (view === "insights" && building) || choosing;
  const pickAnchor = useRef<string | null>(null);
  const clickRow = useCallback(
    (path: string, how: ClickHow) => {
      if (!picking) {
        select(path);
        return;
      }
      // Like Finder: a click selects one session, ⌘-click adds or removes one,
      // and ⇧-click selects the run from the last session clicked.
      const paths = rows.map((r) => r.s.path);
      const from = paths.indexOf(pickAnchor.current ?? "");
      if (how.range && from >= 0) {
        const to = paths.indexOf(path);
        setPicked(new Set(paths.slice(Math.min(from, to), Math.max(from, to) + 1)));
        return;
      }
      pickAnchor.current = path;
      if (how.toggle) {
        setPicked((prev) => {
          const next = new Set(prev);
          if (next.has(path)) next.delete(path);
          else next.add(path);
          return next;
        });
        return;
      }
      setPicked(new Set([path]));
    },
    [picking, rows, select, setPicked],
  );
  const clearPicked = useCallback(() => {
    pickAnchor.current = null;
    setPicked(new Set());
  }, [setPicked]);
  // A picked session hidden since is left out, as a deleted one is.
  const pickedRows = useMemo(
    () =>
      [...picked]
        .map((path) => byPath.get(path))
        .filter((s): s is SessionRow => !!s && (!isHidden(s) || p.showHidden)),
    [picked, byPath, isHidden, p.showHidden],
  );
  const queue = useAnalyzeQueue();
  // A finished queue stays in the notice tray, saying how it went, until it's
  // cleared, so each session's result can still be read.

  // Choosing sessions to analyze: Analyze in the Actions menu (⌘Y) turns the
  // session list into the same multi-select Statistics and Insights use, with
  // a bar under it to run Analyze. Insights' list is for building a report, so
  // it has no Analyze.
  const canAnalyze = view !== "insights";
  // Starts with the open session selected in Transcripts, and with the sessions
  // already selected in Statistics, so ⌘Y then Analyze works on what's in view.
  const startChoosing = useCallback(
    (paths?: string[]) => {
      const start = paths ?? (view === "transcripts" ? (p.selected && rows.some((r) => r.s.path === p.selected) ? [p.selected] : []) : [...picked]);
      pickAnchor.current = start.at(-1) ?? null;
      setPicked(new Set(start));
      setChoosing(true);
    },
    [view, p.selected, rows, picked, setPicked, setChoosing],
  );
  const stopChoosing = useCallback(() => {
    setChoosing(false);
    clearPicked();
  }, [setChoosing, clearPicked]);
  // A report that finishes opens in Insights.
  // With no backend picked, the server uses the first installed; ask which, for the notice and Settings.
  const [autoBackend, setAutoBackend] = useState<ModelBackend | null>(null);
  useEffect(() => {
    if (p.modelBackend) return;
    let live = true;
    api
      .listModels()
      .then((l) => live && setAutoBackend(l.backend))
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [p.modelBackend]);
  const modelBackend: ModelBackend = p.modelBackend ?? autoBackend ?? "claude";
  const reports = useReports((id) => update({ openReport: id }));
  const reading = view === "insights" && !building;
  // The backend lists reports newest first.
  const reportList = useMemo(() => (p.reportSort === "oldest" ? [...reports.list].reverse() : reports.list), [reports.list, p.reportSort]);
  // A report cites sessions by key; Transcripts opens the session's own row, not a pi branch.
  const rowByKey = useMemo(() => {
    const m = new Map<string, SessionRow>();
    for (const s of sessions ?? []) if (!m.has(sessionKey(s))) m.set(sessionKey(s), s);
    return m;
  }, [sessions]);
  const openSessionByKey = useCallback(
    (key: string) => {
      const row = rowByKey.get(key);
      if (!row) return;
      update({ view: "transcripts" });
      update({ selected: row.path });
    },
    [rowByKey, update],
  );

  // Keyboard: j/k or arrows move through the list, / or ⌘K focuses search,
  // ? lists the shortcuts. Keep ShortcutsSheet in step with this.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      // Also in the app menu; this covers the browser preview.
      if ((e.metaKey || e.ctrlKey) && e.key === ",") {
        e.preventDefault();
        setHelp(false);
        setSheet(true);
        return;
      }
      // The open sheet handles its own keys; nothing behind it should react.
      if (overlay) return;
      const target = e.target as HTMLElement | null;
      const typing = !!target && (target.tagName === "INPUT" || target.tagName === "TEXTAREA" || target.tagName === "SELECT" || target.isContentEditable);
      if (e.key === "?" && !typing) {
        e.preventDefault();
        setHelp(true);
        return;
      }
      if ((e.key === "/" && !typing) || ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k")) {
        e.preventDefault();
        searchRef.current?.focus();
        searchRef.current?.select();
        return;
      }
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "y" && canAnalyze && !reading) {
        e.preventDefault();
        if (choosing) stopChoosing();
        else startChoosing();
        return;
      }
      if (e.key === "Escape" && !typing && choosing) {
        stopChoosing();
        return;
      }
      if (reading) {
        const dir = typing || e.metaKey || e.ctrlKey || e.altKey ? 0 : e.key === "j" || e.key === "ArrowDown" ? 1 : e.key === "k" || e.key === "ArrowUp" ? -1 : 0;
        const list = reportList;
        if (!dir || !list.length) return;
        e.preventDefault();
        const i = list.findIndex((r) => r.id === p.openReport);
        update({ openReport: list[i < 0 ? 0 : (i + dir + list.length) % list.length].id });
        return;
      }
      if (picking && !typing && (e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "a") {
        e.preventDefault();
        // The same sessions as "Select all" in the bar, including subagents folded under their session.
        setPicked(new Set(list.map((s) => s.path)));
        return;
      }
      if (e.key === "Escape" && !typing && picking && picked.size > 0) {
        clearPicked();
        return;
      }
      if (typing && e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
      // ⌘↑ / ⌘↓ and ⌥↑ / ⌥↓ scroll the transcript instead.
      if (e.metaKey || e.ctrlKey || e.altKey) return;
      const dir = e.key === "j" || e.key === "ArrowDown" ? 1 : e.key === "k" || e.key === "ArrowUp" ? -1 : 0;
      if (!dir || !rows.length) return;
      if (typing && (e.target as HTMLElement) !== searchRef.current) return;
      e.preventDefault();
      // Where sessions are picked, j/k move a single selection from the last session clicked.
      const current = picking ? pickAnchor.current : p.selected;
      const i = rows.findIndex((r) => r.s.path === current);
      // Wraps from the last session to the first and back.
      const next = rows[i < 0 ? 0 : (i + dir + rows.length) % rows.length];
      if (!next) return;
      if (picking) clickRow(next.s.path, { toggle: false, range: false });
      else select(next.s.path);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [rows, list, p.selected, select, overlay, picked.size, picking, clickRow, clearPicked, setPicked, reading, reportList, p.openReport, update, canAnalyze, choosing, startChoosing, stopChoosing]);

  const counts = useMemo(() => {
    const c: Record<Source, number> = { claude: 0, codex: 0, pi: 0 };
    for (const s of sessions ?? []) if (isShown(s)) c[s.source]++;
    return c;
  }, [sessions, isShown]);

  const hiddenKinds = useMemo(() => {
    const c = { subagents: 0, scripted: 0, automations: 0, chats: 0 };
    for (const s of sessions ?? []) {
      if (hiddenSet.has(s.project) || !p.sources.includes(s.source) || isHidden(s)) continue;
      if (s.is_subagent) c.subagents++;
      if (isScripted(s)) c.scripted++;
      if (s.is_automation) c.automations++;
      if (isChat(s)) c.chats++;
    }
    return c;
  }, [sessions, hiddenSet, p.sources, isHidden]);

  // Hidden sessions the other list filters would keep, for the count beside "Hidden".
  const hiddenCount = useMemo(
    () =>
      (sessions ?? []).filter(
        (s) => isHidden(s) && !hiddenSet.has(s.project) && p.sources.includes(s.source) && (p.showSub || !s.is_subagent) && (p.showScripted || !isScripted(s)) && (p.showAutomations || !s.is_automation) && (p.showChats || !isChat(s)),
      ).length,
    [sessions, isHidden, hiddenSet, p.sources, p.showSub, p.showScripted, p.showAutomations, p.showChats],
  );

  // Sessions the errors filter would keep, under every other filter.
  const errorSessions = useMemo(
    () =>
      (sessions ?? []).filter(
        (s) => s.error_count > 0 && !hiddenSet.has(s.project) && p.sources.includes(s.source) && !isHidden(s) && isShown(s),
      ).length,
    [sessions, hiddenSet, p.sources, isHidden, isShown],
  );

  // Only kinds some session has are offered (and any still chosen, so they can be cleared).
  const kindOptions = useMemo(
    () =>
      KINDS.filter((k) => p.kindFilter.includes(k) || [...notes.values()].some((n) => n.kinds.includes(k))).map((k) => ({
        key: k,
        label: KIND_LABEL[k],
      })),
    [notes, p.kindFilter],
  );

  // Changing what a list shows starts it at the top; changes that happen
  // under the user (expanding a row, new sessions arriving, hiding or dragging
  // a project) keep the scroll position. A new object marks a reset.
  const projectListKey = useMemo(
    () => ({}),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [filterText, p.sources, p.errorsOnly, p.showSub, p.showScripted, p.showAutomations, p.showChats, p.showHidden, p.countExits, p.projectSort, p.outcomeFilter, p.kindFilter, p.analyzedFilter],
  );
  // Search results are ranked, so new full-text hits re-rank them from the top too.
  const sessionListKey = useMemo(
    () => ({}),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [p.projects, filterText, p.sources, p.errorsOnly, p.showSub, p.showScripted, p.showAutomations, p.showChats, p.showHidden, p.countExits, p.sort, query, searchAll, hits, p.outcomeFilter, p.kindFilter, p.analyzedFilter],
  );

  const empty = sessions !== null && sessions.length === 0;

  const confirmGenerate = useCallback(
    (count = 1) => (p.hideAnalyzeNotice ? Promise.resolve(true) : new Promise<boolean>((resolve) => setNoticeAsk({ count, resolve }))),
    [p.hideAnalyzeNotice],
  );
  // `focus` is an edited prompt for this run; without one, the saved prompt is used.
  // Resolves true once the sessions are queued; false when the user declined.
  const analyzeSessions = useCallback(
    async (rows: SessionRow[], { focus }: { focus?: string } = {}) => {
      if (!rows.length || !(await confirmGenerate(rows.length))) return false;
      let reanalyze = false;
      const analyzed = rows.filter((s) => notes.get(sessionKey(s))?.analyzed).length;
      if (analyzed > 0) {
        const again = "Analyze Again";
        const changed = "Only If Changed";
        const choice = await message(
          `Analyze has already run on ${analyzed === rows.length ? (analyzed === 1 ? "this session" : analyzed === 2 ? "both of these sessions" : `all ${analyzed} of these sessions`) : `${analyzed} of these ${rows.length} sessions`}. Analyze ${analyzed === 1 ? "it" : "them"} again, or only if ${analyzed === 1 ? "its transcript has" : "a transcript has"} changed since? Analyze replaces the outcome and components, even ones you wrote; annotations people wrote or edited are kept.`,
          { title: "Analyze sessions again?", kind: "info", buttons: { yes: again, no: changed, cancel: "Cancel" } },
        );
        if (choice !== again && choice !== changed) return false;
        reanalyze = choice === again;
      }
      queue.enqueue(rows, reanalyze, focus ?? p.analyzePrompt ?? undefined);
      return true;
    },
    [confirmGenerate, queue, notes, p.analyzePrompt],
  );
  const analyzePicked = useCallback(
    async (focus?: string) => {
      if (await analyzeSessions(pickedRows, { focus })) stopChoosing();
    },
    [analyzeSessions, pickedRows, stopChoosing],
  );
  // Analyze in a session's context menu runs on that session alone, whatever is picked.
  const analyzeOne = useCallback((s: SessionRow) => void analyzeSessions([s]), [analyzeSessions]);

  // Getting insights analyzes the chosen sessions that need it first (all of
  // them when re-analyzing is ticked), waits for that to finish, then writes
  // the report on every chosen session.
  const [pendingReport, setPendingReport] = useState<{ picks: string[]; waiting: string[]; focus?: string } | null>(null);
  // Whether the waited-for sessions have reached the queue yet; until then, absent doesn't mean finished.
  const pendingSeen = useRef(false);
  const getInsights = useCallback(async (edited?: string) => {
    const rows = pickedRows;
    const focus = edited ?? p.reportPrompt ?? undefined;
    if (!rows.length) return;
    const toAnalyze = p.reanalyzeForInsights ? rows : rows.filter((s) => !notes.get(sessionKey(s))?.analyzed);
    if (toAnalyze.length && !(await confirmGenerate(toAnalyze.length))) return;
    const picks = rows.map((s) => s.path);
    clearPicked();
    setBuilding(false);
    // The list shows the report on its way; it opens when it's saved.
    update({ openReport: null });
    if (!toAnalyze.length) {
      await reports.start(picks, undefined, focus);
      return;
    }
    pendingSeen.current = false;
    queue.enqueue(toAnalyze, p.reanalyzeForInsights, p.analyzePrompt ?? undefined);
    setPendingReport({ picks, waiting: toAnalyze.map((s) => s.path), focus });
  }, [pickedRows, p.reanalyzeForInsights, p.reportPrompt, p.analyzePrompt, notes, confirmGenerate, clearPicked, update, reports, queue]);
  useEffect(() => {
    if (!pendingReport) return;
    const items = queue.items.filter((i) => pendingReport.waiting.includes(i.id));
    if (items.length) pendingSeen.current = true;
    if (!pendingSeen.current) return;
    // A finished queue clears itself, so a waited-for session gone from it is done too.
    if (items.some((i) => i.status === "waiting" || i.status === "checking" || i.status === "running")) return;
    const { picks, focus } = pendingReport;
    setPendingReport(null);
    void reports.start(picks, undefined, focus);
  }, [pendingReport, queue.items, reports]);
  const cancelPendingReport = useCallback(() => {
    for (const path of pendingReport?.waiting ?? []) queue.cancel(path);
    setPendingReport(null);
  }, [pendingReport, queue]);
  const unanalyzed = useMemo(() => list.filter((s) => !notes.get(sessionKey(s))?.analyzed), [list, notes]);
  const listActions: { key: ListAction; label: string; hint?: string }[] = [
    ...(canAnalyze ? [{ key: "analyze" as const, label: choosing ? "Stop choosing" : "Analyze…", hint: "⌘Y" }] : []),
    { key: "import", label: "Import…", hint: "⌘⇧I" },
  ];

  // The Update banner, and the tray of short notices and Analyze progress that floats over the bottom of every left column.
  const railBottom = (
    <>
      {!updater.bannerHidden && (
        <UpdateBanner
          status={updater.status}
          onInstall={() => void updater.install()}
          onRestart={() => void updater.restart()}
          onLater={updater.later}
        />
      )}
      {/* The Analyze queue's progress takes the tray while there's a queue; other notices wait. */}
      {queue.items.length > 0 ? (
        <div className="rail-status on with-queue" role="status">
          <QueueStatus
            items={queue.items}
            onOpen={(path) => (view === "transcripts" ? select(path) : clickRow(path, { toggle: false, range: false }))}
            onCancel={queue.cancel}
            onCancelAll={queue.cancelAll}
            onClear={queue.clearFinished}
          />
        </div>
      ) : (
        <div className={`rail-status ${notice.shown ? "on" : ""}`} role="status" title={notice.text}>
          {notice.text}
        </div>
      )}
    </>
  );

  return (
    <div className={`app ${reading ? "reading" : ""} ${view === "insights" && building ? "choosing-report" : ""}`}>
      <header className={`topbar ${isApp ? "in-app" : ""}`} data-tauri-drag-region>
        <span className="brand" data-tauri-drag-region>
          session<span className="brand-dot">·</span>player
        </span>
        {/* A report being read has no session list for a search to narrow. */}
        {!reading && (
          <div className="search" onClick={() => searchRef.current?.focus()}>
            <input
              ref={searchRef}
              placeholder={p.projects.length ? `Search ${selectionName}` : "Search all projects"}
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Escape") {
                  if (query) setQuery("");
                  else (e.target as HTMLInputElement).blur();
                }
              }}
            />
            {query ? (
              <button className="search-clear" aria-label="Clear search" title="Clear search (Esc)" onClick={clearSearch}>
                ×
              </button>
            ) : (
              <kbd>⌘K</kbd>
            )}
          </div>
        )}
      </header>
      <nav className="nav" aria-label="Views">
        {NAV.map((n) => (
          <button
            key={n.view}
            className={`nav-button ${view === n.view ? "on" : ""}`}
            onClick={() => update({ view: n.view })}
            aria-label={n.label}
            aria-current={view === n.view ? "page" : undefined}
            title={n.label}
          >
            {n.icon}
          </button>
        ))}
        {/* Pushes Settings and shortcuts to the bottom. */}
        <span className="nav-gap" />
        <button className="nav-button" title="Settings (⌘,)" aria-label="Settings" onClick={() => setSheet(true)}>
          <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
            <path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z" />
            <circle cx="12" cy="12" r="3" />
          </svg>
        </button>
        <ServerPicker onError={(message) => showNotice(message, 8000)} />
        <button className="nav-button" title="Keyboard shortcuts (?)" aria-label="Keyboard shortcuts" onClick={() => setHelp(true)}>
          <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
            <circle cx="12" cy="12" r="10" />
            <path d="M9.1 9a3 3 0 0 1 5.8 1c0 2-3 3-3 3" />
            <path d="M12 17h.01" />
          </svg>
        </button>
      </nav>
      {view === "insights" && (
        <aside className="rail insights-rail">
          <div className="build-area">
            <h2 className="column-title">New Insight Report</h2>
            <p className="build-note">
              A model reads the analyses of the sessions you choose and reports the patterns it finds, with recommended changes. Sessions that
              haven&rsquo;t been analyzed yet are analyzed first.
            </p>
            <label className="setting-toggle build-check">
              <input type="checkbox" checked={p.reanalyzeForInsights} onChange={(e) => update({ reanalyzeForInsights: e.target.checked })} />
              <span>Also re-analyze sessions that already have an analysis</span>
            </label>
            <div className="build-actions">
              {/* One button, named for the next step: start, choose sessions, then get insights. */}
              {building ? (
                <SplitButton
                  className="build-start"
                  disabled={!pickedRows.length}
                  onClick={() => void getInsights()}
                  onCustomize={() => setPromptFor("report")}
                >
                  {pickedRows.length ? "Get insights" : "Select"}
                </SplitButton>
              ) : (
                <button className="primary build-start" onClick={() => setBuilding(true)}>
                  Create
                </button>
              )}
              {building && (
                <button
                  className="ghost"
                  onClick={() => {
                    clearPicked();
                    setBuilding(false);
                  }}
                >
                  Cancel
                </button>
              )}
            </div>
            {building && pickedRows.length > 0 && <div className="build-count">{pickedRows.length} selected</div>}
            </div>
            <div className="rail-section">
              <span>Reports</span>
              <Menu className="proj-sort" label="Sort reports" value={p.reportSort} options={REPORT_SORTS} onChange={(reportSort) => update({ reportSort })} />
            </div>
            <ReportList
              reports={reportList}
              jobs={reports.jobs}
              preparing={pendingReport && { sessions: pendingReport.picks.length, analyzing: pendingReport.waiting.length }}
              onCancelPreparing={cancelPendingReport}
              selected={reading ? p.openReport : null}
              onSelect={(openReport) => {
                clearPicked();
                setBuilding(false);
                update({ openReport });
              }}
              onCancel={reports.cancel}
              onDismiss={reports.dismiss}
            />
            {railBottom}
          </aside>
      )}
      {/* Choosing sessions for a report narrows them by project and source, as the other views do. */}
      {(view !== "insights" || building) && (
        <aside className="rail project-rail">
          <div className="mid-head">
            {server.kind === "remote" && p.projects.length === 1 && (
              <Menu
                className="actions-menu column-menu"
                label="Project actions"
                title="Project actions"
                value={"none" as "pull" | "none"}
                options={[{ key: "pull", label: "Pull project here…" }]}
                onChange={() => void pullProject(p.projects[0])}
                trigger={
                  <svg width="16" height="16" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
                    <circle cx="5" cy="12" r="1.8" />
                    <circle cx="12" cy="12" r="1.8" />
                    <circle cx="19" cy="12" r="1.8" />
                  </svg>
                }
              />
            )}
            <h2 className="column-title">Projects</h2>
            <div className="mid-subrow">
              <span className="mid-sub">
                {visibleProjects.length} {visibleProjects.length === 1 ? "project" : "projects"}
              </span>
            </div>
            <div className="mid-filters">
              <div className="mid-filter-menus">
                <FilterMenu
                  groups={[
                    {
                      key: "agent",
                      label: "Agent",
                      options: ALL_SOURCES.map((s) => ({ key: s, label: SOURCE_LABEL[s], hint: counts[s] })),
                      // Every agent shown is the same as no agent filter.
                      value: p.sources.length === ALL_SOURCES.length ? [] : p.sources,
                      onChange: (v) => update({ sources: v.length ? (v as Source[]) : ALL_SOURCES }),
                    },
                    {
                      key: "automations",
                      label: "Automations",
                      inline: true,
                      options: [{ key: "on", label: "Automations", hint: hiddenKinds.automations }],
                      value: p.showAutomations ? ["on"] : [],
                      onChange: (v) => update({ showAutomations: v.length > 0 }),
                    },
                    {
                      key: "chats",
                      label: "Chats",
                      inline: true,
                      options: [{ key: "on", label: "Chats", hint: hiddenKinds.chats }],
                      value: p.showChats ? ["on"] : [],
                      onChange: (v) => update({ showChats: v.length > 0 }),
                    },
                    {
                      key: "errors",
                      label: "Errors",
                      options: [{ key: "only", label: "Only with errors", hint: errorSessions }],
                      value: p.errorsOnly ? ["only"] : [],
                      onChange: (v) => update({ errorsOnly: v.length > 0 }),
                    },
                  ]}
                  onClearAll={() => update({ sources: ALL_SOURCES, errorsOnly: false, showAutomations: false, showChats: false })}
                />
              </div>
              <div className="mid-list-tools">
                <Menu
                  className="caps-sort"
                  label="Sort projects"
                  title="Sort projects (drag a project to arrange by hand)"
                  value={p.projectSort}
                  options={PROJECT_SORTS}
                  onChange={(projectSort) => update({ projectSort })}
                />
              </div>
            </div>
          </div>
          {projects.length > 8 && (
            <div className="proj-filter" onClick={() => projectFilterRef.current?.focus()}>
              <input
                ref={projectFilterRef}
                placeholder="Filter projects"
                value={projectFilter}
                onChange={(e) => setProjectFilter(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Escape") setProjectFilter("");
                }}
              />
              {projectFilter && (
                <button
                  className="search-clear"
                  aria-label="Clear project filter"
                  title="Clear filter (Esc)"
                  onClick={() => {
                    setProjectFilter("");
                    projectFilterRef.current?.focus();
                  }}
                >
                  ×
                </button>
              )}
            </div>
          )}
          <ProjectNav
            // One per view, so each comes back scrolled where it was left.
            key={view}
            initialScroll={scrollMemo.current[view].projects}
            onScrollTop={(top) => (scrollMemo.current[view].projects = top)}
            projects={visibleProjects}
            total={filtered.length}
            selected={p.projects}
            onSelect={(projects) => update({ projects })}
            onHide={hideProject}
            onMove={setMoving}
            // Dragging a filtered subset would leave the other projects' places ambiguous.
            onReorder={projectFilter.trim() ? undefined : reorderProjects}
            resetKey={projectListKey}
          />

          {view !== "insights" && railBottom}
        </aside>
      )}

      {!reading && (
        <section className="middle">
            <div className="mid-head">
              <Menu
                className="actions-menu column-menu"
                label="Actions"
                title="Actions"
                value={"none" as ListAction}
                options={listActions}
                onChange={(a) => {
                  if (a === "analyze") {
                    if (choosing) stopChoosing();
                    else startChoosing();
                  } else if (a === "import") chooseBundle();
                }}
                trigger={
                  <svg width="16" height="16" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
                    <circle cx="5" cy="12" r="1.8" />
                    <circle cx="12" cy="12" r="1.8" />
                    <circle cx="19" cy="12" r="1.8" />
                  </svg>
                }
              />
              <div className="mid-title">
                <h2>
                  {view === "insights" ? "Choose sessions" : searching ? "Results" : p.projects.length ? selectionName : "All sessions"}
                </h2>

                <div className="mid-subrow">
                  <span className="mid-sub">
                    {searching
                      ? `${list.length} ${list.length === 1 ? "session matches" : "sessions match"} “${query.trim()}”`
                      : p.projects.length === 1
                        ? (projects.find((x) => x.project === p.projects[0])?.name ?? tildify(p.projects[0]))
                        : p.projects.length > 1
                          ? p.projects.map(projectLabel).join(", ")
                          : `${list.length} ${list.length === 1 ? "session" : "sessions"} across ${listProjectCount} ${listProjectCount === 1 ? "project" : "projects"}`}
                  </span>
                </div>
                <div className="mid-filters">
                  <div className="mid-filter-menus">
                    <FilterMenu
                      groups={[
                        {
                          key: "analyzed",
                          label: "Analyzed",
                          options: ANALYZED_OPTIONS,
                          value: p.analyzedFilter,
                          onChange: (v) => update({ analyzedFilter: v as AnalyzedState[] }),
                        },
                        {
                          key: "outcome",
                          label: "Outcome",
                          options: OUTCOMES.map((o) => ({ key: o, label: OUTCOME_LABEL[o] })),
                          value: p.outcomeFilter,
                          onChange: (v) => update({ outcomeFilter: v as Outcome[] }),
                        },
                        // Only the annotation types some session has (and any still chosen).
                        ...(kindOptions.length
                          ? [
                              {
                                key: "kind",
                                label: "Annotation type",
                                options: kindOptions,
                                value: p.kindFilter,
                                onChange: (v: string[]) => update({ kindFilter: v as AnnotationKind[] }),
                              },
                            ]
                          : []),
                        {
                          key: "subagents",
                          label: "Subagents",
                          inline: true,
                          options: [{ key: "on", label: "Subagents", hint: hiddenKinds.subagents }],
                          value: p.showSub ? ["on"] : [],
                          onChange: (v: string[]) => update({ showSub: v.length > 0 }),
                        },
                        {
                          key: "scripted",
                          label: "Non-interactive",
                          inline: true,
                          options: [{ key: "on", label: "Non-interactive", hint: hiddenKinds.scripted }],
                          value: p.showScripted ? ["on"] : [],
                          onChange: (v: string[]) => update({ showScripted: v.length > 0 }),
                        },
                        {
                          key: "hidden",
                          label: "Hidden",
                          inline: true,
                          options: [{ key: "on", label: "Hidden", hint: hiddenCount }],
                          value: p.showHidden ? ["on"] : [],
                          onChange: (v: string[]) => update({ showHidden: v.length > 0 }),
                        },
                      ]}
                      onClearAll={() => update({ analyzedFilter: [], outcomeFilter: [], kindFilter: [], showSub: false, showScripted: false, showHidden: false })}
                    />
                  </div>
                  <div className="mid-list-tools">
                    {/* Search results are ranked by relevance, so sorting only applies while browsing. */}
                    {!searching && (
                      <Menu
                        className="caps-sort"
                        label="Sort sessions"
                        value={p.sort}
                        // Choosing sessions for a report only needs newest or oldest first.
                        options={view === "insights" ? SORTS.filter((o) => o.key === "recent" || o.key === "oldest") : SORTS}
                        onChange={(sort) => update({ sort })}
                      />
                    )}
                  </div>
                </div>
              </div>
              {searching && p.projects.length > 0 && (
                <div className="mid-controls">
                  <div className="segmented" role="radiogroup" aria-label="Search scope">
                    <button role="radio" aria-checked={!searchAll} className={!searchAll ? "on" : ""} onClick={() => setSearchAll(false)}>
                      {selectionName} <span className="n">{matchCounts.project}</span>
                    </button>
                    <button role="radio" aria-checked={searchAll} className={searchAll ? "on" : ""} onClick={() => setSearchAll(true)}>
                      All projects <span className="n">{matchCounts.all}</span>
                    </button>
                  </div>
                </div>
              )}
            </div>
            {sessions === null ? (
              <div className="empty pulse">Loading index…</div>
            ) : list.length === 0 ? (
              <div className="empty">
                {empty ? (
                  <>
                    <p>No sessions indexed yet.</p>
                    <button className="primary" onClick={() => setSheet(true)}>
                      Add a session folder
                    </button>
                  </>
                ) : searching ? (
                  <>
                    <p>
                      Nothing {scoped ? `in ${selectionName} ` : ""}matches “{query.trim()}”.
                    </p>
                    {scoped && matchCounts.all > 0 ? (
                      <button className="ghost" onClick={() => setSearchAll(true)}>
                        Show {matchCounts.all} {matchCounts.all === 1 ? "match" : "matches"} in all projects
                      </button>
                    ) : (
                      <button className="ghost" onClick={clearSearch}>
                        Clear search
                      </button>
                    )}
                  </>
                ) : (
                  "No sessions in this view."
                )}
              </div>
            ) : (
              <SessionList
                key={view}
                memo={scrollMemo.current[view].list}
                rows={rows}
                selected={view === "transcripts" ? p.selected : null}
                picked={picking ? picked : NO_PICKS}
                onBlankClick={picking ? clearPicked : undefined}
                onSelect={clickRow}
                onToggle={toggleExpanded}
                hasCustomName={(s) => !!sessionNames[sessionKey(s)]}
                onRename={(s) => { setNameDraft(s.title); setRenaming(s); }}
                onRestore={(s) => void saveSessionName(s, null)}
                onAnalyze={canAnalyze ? analyzeOne : undefined}
                hits={hits}
                showProject={!(scoped && p.projects.length === 1)}
                notes={notes}
                isHidden={isHidden}
                onHide={hideSession}
                onUnhide={unhideSession}
                groupByDay={!query && (p.sort === "recent" || p.sort === "oldest")}
                resetKey={sessionListKey}
              />
            )}
            {/* At the bottom, so showing it doesn't move the rows being clicked. */}
            {choosing && (
              <div className="pick-bar" role="toolbar" aria-label="Sessions to analyze">
                <div className="pick-row">
                  <span className="pick-count">
                    {pickedRows.length ? "⌘-click or ⇧-click to add sessions" : "Click sessions to select them"}
                  </span>
                  <SplitButton
                    className="pick-analyze"
                    onClick={() => void analyzePicked()}
                    onCustomize={() => setPromptFor("analyze")}
                    disabled={!pickedRows.length}
                  >
                    Analyze{pickedRows.length ? ` • (${pickedRows.length})` : ""}
                  </SplitButton>
                  <button className="clear-link" onClick={stopChoosing} title="Stop choosing sessions (Esc)">
                    Cancel
                  </button>
                </div>
              </div>
            )}
        </section>
      )}

      <main className="detail">
        {reading &&
          (p.openReport ? (
            <ReportView
              key={p.openReport}
              id={p.openReport}
              onOpenReport={(id) => update({ openReport: id })}
              onOpenSession={openSessionByKey}
              canOpenSession={(key) => rowByKey.has(key)}
              onDeleted={() => {
                update({ openReport: null });
                reports.reload();
              }}
            />
          ) : (
            <div className="placeholder">
              <div className="ph-mark">¶</div>
              <p>{reports.list.length ? "Pick a report to read it, or click Create for a new one." : "No reports yet. Click Create to start one."}</p>
            </div>
          ))}
        {/* While a report is being built, this pane stays empty for now. */}
        {view === "insights" && building && <div className="placeholder" />}
        {view === "statistics" && (
          <AnalysisView
            // Picked sessions narrow the counts the way picking projects narrows the list.
            sessions={pickedRows.length ? pickedRows : list}
            scope={pickedRows.length ? "selection" : "list"}
            notes={notes}
            outcomeFilter={p.outcomeFilter}
            kindFilter={p.kindFilter}
            // Clicking the only value chosen clears it; anything else narrows the list to that value.
            onOutcome={(o) => update({ outcomeFilter: p.outcomeFilter.length === 1 && p.outcomeFilter[0] === o ? [] : [o] })}
            onKind={(k) => update({ kindFilter: p.kindFilter.length === 1 && p.kindFilter[0] === k ? [] : [k] })}
            onPickUnanalyzed={() => startChoosing(unanalyzed.map((s) => s.path))}
          />
        )}
        {/* Stays mounted under the other views, so switching back finds the transcript exactly as it was left. */}
        <div className={`detail-session ${view !== "transcripts" ? "offstage" : ""}`} inert={view !== "transcripts"}>
          {selected ? (
            <Transcript
              key={selected.path}
              session={selected}
              parent={family.parent}
              children={family.children}
              highlight={query.trim()}
              onOpen={open}
              focus={focus}
              keyboard={!overlay && view === "transcripts"}
              countExits={p.countExits}
              openWith={p.openWith[selected.source]}
              onOpenWith={(choice) => update({ openWith: { ...p.openWith, [selected.source]: choice } })}
              authorName={p.authorName.trim() || null}
              collapsed={p.summaryCollapsed}
              onCollapse={(summaryCollapsed) => update({ summaryCollapsed })}
              onExport={() => setExporting(selected)}
              onNotesChanged={() => {
                reloadNotes();
                // Re-runs the full-text search, which covers notes.
                setVersion((v) => v + 1);
              }}
            />
          ) : (
            <div className="placeholder">
              <div className="ph-mark">¶</div>
              <p>Pick a session to read it.</p>
              {sessions && sessions.length > 0 && (
                <p className="dim">
                  Last activity {relTime(Math.max(...sessions.map((s) => s.updated_at ?? 0)))} · j / k to move · / to search · ? for shortcuts
                </p>
              )}
            </div>
          )}
        </div>
      </main>

      {help && <ShortcutsSheet onClose={() => setHelp(false)} />}
      {moving && (
        <MoveProjectSheet
          projects={projects.filter((x) => x.project !== moving)}
          onMove={(target) => void moveProject(moving, target)}
          onClose={() => setMoving(null)}
        />
      )}
      {renaming && (
        <div className="sheet-backdrop" onClick={() => setRenaming(null)}>
          <form className="sheet rename-sheet" role="dialog" aria-modal="true" aria-labelledby="rename-title" onClick={(e) => e.stopPropagation()} onSubmit={(e) => { e.preventDefault(); if (nameDraft.trim()) void saveSessionName(renaming, nameDraft.trim()); }} onKeyDown={(e) => { if (e.key === "Escape") { e.stopPropagation(); setRenaming(null); } }}>
            <h2 id="rename-title">Rename session</h2>
            <input autoFocus aria-label="Session name" value={nameDraft} onChange={(e) => setNameDraft(e.target.value)} />
            <div className="notice-actions">
              <button type="button" className="ghost" onClick={() => setRenaming(null)}>Cancel</button>
              <button className="primary" disabled={!nameDraft.trim()}>Save</button>
            </div>
          </form>
        </div>
      )}
      {promptFor && builtInPrompts && (
        <PromptSheet
          title={promptFor === "analyze" ? "What should Analyze look for?" : "What should the report look for?"}
          runLabel={promptFor === "analyze" ? "Analyze" : "Get insights"}
          builtIn={builtInPrompts[promptFor]}
          saved={promptFor === "analyze" ? p.analyzePrompt : p.reportPrompt}
          onCancel={() => setPromptFor(null)}
          onRun={(text, setDefault) => {
            const kind = promptFor;
            setPromptFor(null);
            if (setDefault) {
              // The built-in text saved as "your own" would stop following app updates to it.
              const saved = text.trim() === builtInPrompts[kind].trim() ? null : text;
              update(kind === "analyze" ? { analyzePrompt: saved } : { reportPrompt: saved });
            }
            if (kind === "analyze") void analyzePicked(text);
            else void getInsights(text);
          }}
        />
      )}
      {noticeAsk && (
        <AnalyzeNotice
          count={noticeAsk.count}
          backend={modelBackend}
          onOk={(dontShowAgain) => {
            if (dontShowAgain) update({ hideAnalyzeNotice: true });
            noticeAsk.resolve(true);
            setNoticeAsk(null);
          }}
          onCancel={() => {
            noticeAsk.resolve(false);
            setNoticeAsk(null);
          }}
        />
      )}
      {exporting && (
        <ExportSheet
          session={exporting}
          authorName={p.authorName}
          onAuthorName={(authorName) => update({ authorName })}
          onClose={() => setExporting(null)}
        />
      )}
      <input
        ref={bundleInput}
        type="file"
        accept=".spsession"
        hidden
        onChange={(e) => {
          const file = e.target.files?.[0];
          // Cleared so choosing the same file again still fires a change.
          e.target.value = "";
          if (file) void importBundle(file);
        }}
      />
      {importing && (
        <ImportSheet
          state={importing.state}
          onResolve={(choice) => void importBundle(importing.file, choice)}
          onClose={() => setImporting(null)}
        />
      )}
      {sheet && (
        <SettingsSheet
          onClose={() => setSheet(false)}
          stats={stats}
          indexing={!!progress}
          version={version}
          hidden={hiddenProjects}
          onUnhide={unhideProject}
          countExits={p.countExits}
          onCountExits={(countExits) => update({ countExits })}
          theme={p.theme}
          onTheme={(theme) => update({ theme })}
          authorName={p.authorName}
          onAuthorName={(authorName) => update({ authorName })}
          modelBackend={modelBackend}
          modelBackendPicked={!!p.modelBackend}
          // Agreeing to send transcripts to one provider isn't agreeing for another, so the notice comes back.
          onModelBackend={(picked) => update(picked === modelBackend ? { modelBackend: picked } : { modelBackend: picked, hideAnalyzeNotice: false })}
          models={p.models}
          onModels={(models) => update({ models })}
          showAnalyzeNotice={!p.hideAnalyzeNotice}
          onShowAnalyzeNotice={(show) => update({ hideAnalyzeNotice: !show })}
          autoCheckUpdates={p.autoCheckUpdates}
          onAutoCheckUpdates={(autoCheckUpdates) => update({ autoCheckUpdates })}
          checkingForUpdates={updater.checking}
          updateCheckResult={updater.checkResult}
          onCheckForUpdates={() => void updater.checkNow()}
        />
      )}
    </div>
  );
}
