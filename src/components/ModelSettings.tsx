import { useEffect, useState } from "react";
import { api } from "../api";
import type { DefaultModel, ModelBackend, ModelList, ModelPick, ModelPicks } from "../types";

const BACKENDS: { key: ModelBackend; label: string; cli: string }[] = [
  { key: "claude", label: "Claude Code", cli: "claude" },
  { key: "codex", label: "Codex", cli: "codex" },
  { key: "pi", label: "pi", cli: "pi" },
];

// The window the server assumes when neither the user nor the backend gives one (llm::DEFAULT_CONTEXT_WINDOW).
const ASSUMED_WINDOW = 200_000;

const TASKS: { key: "analyze" | "report"; label: string; note: string }[] = [
  { key: "analyze", label: "Analyze", note: "Runs once per session, so a small, fast model suits it." },
  { key: "report", label: "Reports", note: "Reads many analyses at once and writes longer replies, so a stronger model suits it." },
];

interface Props {
  backend: ModelBackend;
  /** False while the server uses the first installed backend because none was picked. */
  picked: boolean;
  onBackend: (backend: ModelBackend) => void;
  picks: ModelPicks;
  onPicks: (picks: ModelPicks) => void;
}

/** Which CLI Analyze and reports run, and the model and context window for each. */
export function ModelSettings({ backend, picked, onBackend, picks, onPicks }: Props) {
  const [loaded, setLoaded] = useState<Partial<Record<ModelBackend, { list: ModelList | null; err: string | null }>>>({});
  useEffect(() => {
    let live = true;
    for (const { key } of BACKENDS) {
      api.listModels(key).then(
        (list) => live && setLoaded((previous) => ({ ...previous, [key]: { list, err: null } })),
        (e) => live && setLoaded((previous) => ({ ...previous, [key]: { list: null, err: String(e) } })),
      );
    }
    return () => {
      live = false;
    };
  }, []);
  const current = loaded[backend];
  const list = current?.list ?? null;
  const err = current?.err ?? null;

  const cli = BACKENDS.find((b) => b.key === backend)?.cli ?? backend;
  const setPick = (task: "analyze" | "report", pick: ModelPick) => {
    const clean: ModelPick = {};
    if (pick.model?.trim()) clean.model = pick.model;
    if (pick.contextWindow && pick.contextWindow > 0) clean.contextWindow = pick.contextWindow;
    onPicks({ ...picks, [backend]: { ...picks[backend], [task]: clean } });
  };

  return (
    <>
      <div className="segmented" role="radiogroup" aria-label="Model backend">
        {BACKENDS.map((b) => (
          <button key={b.key} role="radio" aria-checked={backend === b.key} className={backend === b.key ? "on" : ""}
            disabled={!loaded[b.key]?.list || !!loaded[b.key]?.list?.unavailable} title={loaded[b.key]?.err ?? loaded[b.key]?.list?.unavailable ?? undefined} onClick={() => onBackend(b.key)}>
            {b.label}
          </button>
        ))}
      </div>
      <p className="sheet-note">
        {!picked && <>Not picked yet, so the first installed of these is used. </>}
        Analyze and reports run the <code>{cli}</code> command on the server&rsquo;s machine, with its own sign-in and with its tools turned off.
      </p>
      {BACKENDS.map((b) => {
        const problem = loaded[b.key]?.err ?? loaded[b.key]?.list?.unavailable;
        return problem && b.key !== backend ? <p className="sheet-note" key={b.key}>{b.label}: {problem}</p> : null;
      })}
      {!current && <p className="sheet-note">Checking {cli}&hellip;</p>}
      {err && <div className="sheet-err">{err}</div>}
      {list?.unavailable && <div className="sheet-err">{list.unavailable}</div>}
      {list && !list.unavailable && (
        <>
          {list.models_error && <p className="sheet-note">Couldn&rsquo;t list {cli}&rsquo;s models: {list.models_error}</p>}
          <datalist id="model-options">
            {list.models.map((m) => (
              <option key={m.id} value={m.id}>
                {m.label !== m.id ? m.label : undefined}
              </option>
            ))}
          </datalist>
          {TASKS.map((t) => {
            const pick = picks[backend]?.[t.key] ?? {};
            const fallback = t.key === "analyze" ? list.analyze_default : list.report_default;
            return (
              <TaskModel
                key={`${backend}-${t.key}`}
                label={t.label}
                note={t.note}
                pick={pick}
                fallback={fallback}
                list={list}
                onPick={(p) => setPick(t.key, p)}
              />
            );
          })}
          <p className="sheet-note">
            Transcripts longer than about half the context window are sent in parts, each about two characters per token of the window. Set a
            smaller window if a model rejects long transcripts or answers worse at length.
          </p>
        </>
      )}
    </>
  );
}

function TaskModel({
  label,
  note,
  pick,
  fallback,
  list,
  onPick,
}: {
  label: string;
  note: string;
  pick: ModelPick;
  fallback: DefaultModel;
  list: ModelList;
  onPick: (pick: ModelPick) => void;
}) {
  const defaultName = fallback.id || (fallback.resolved ? `${fallback.resolved} (the CLI's default)` : "the CLI's default");
  const model = pick.model?.trim() ?? "";
  const known = model ? (list.models.find((m) => m.id === model || m.id.endsWith(`/${model}`))?.context_window ?? null) : fallback.context_window;
  const windowHint = known ? `${known.toLocaleString()} (the model's)` : `${ASSUMED_WINDOW.toLocaleString()} (assumed)`;
  return (
    <div className="model-task">
      <div className="model-task-head">
        <span>{label}</span>
        <span className="setting-note">{note}</span>
      </div>
      <label className="setting-field">
        <span>Model</span>
        <input
          list="model-options"
          value={pick.model ?? ""}
          placeholder={defaultName}
          spellCheck={false}
          onChange={(e) => onPick({ ...pick, model: e.target.value })}
        />
      </label>
      <label className="setting-field">
        <span>Context window (tokens)</span>
        <input
          type="number"
          min={1000}
          step={1000}
          value={pick.contextWindow ?? ""}
          placeholder={windowHint}
          onChange={(e) => onPick({ ...pick, contextWindow: e.target.value ? Number(e.target.value) : undefined })}
        />
      </label>
    </div>
  );
}
