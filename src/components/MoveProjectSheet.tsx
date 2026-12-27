import { useEffect, useMemo, useRef, useState } from "react";
import { basename, dirname } from "../lib/format";

interface Props {
  /** The projects to move into, in the sidebar's order. */
  projects: { project: string; name: string | null; count: number }[];
  onMove: (target: string) => void;
  onClose: () => void;
}

/**
 * The picker "Move to project" opens from a project's menu: the project to
 * merge this one into. Sessions move there and stay there, so the choice is
 * confirmed with Move rather than made by clicking a row.
 */
export function MoveProjectSheet({ projects, onMove, onClose }: Props) {
  const [query, setQuery] = useState("");
  const [picked, setPicked] = useState(0);
  const input = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLUListElement>(null);
  const matches = useMemo(() => {
    const q = query.trim().toLowerCase();
    return q ? projects.filter((x) => (x.name ?? x.project).toLowerCase().includes(q)) : projects;
  }, [projects, query]);
  const choice = matches[Math.min(picked, matches.length - 1)];

  useEffect(() => {
    input.current?.focus();
  }, []);

  const step = (by: number) => {
    if (!matches.length) return;
    const next = (picked + by + matches.length) % matches.length;
    setPicked(next);
    list.current?.children[next]?.scrollIntoView({ block: "nearest" });
  };

  return (
    <div className="sheet-backdrop" onClick={onClose}>
      <div
        className="sheet move-project"
        role="dialog"
        aria-modal="true"
        aria-labelledby="move-project-title"
        onClick={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.stopPropagation();
            onClose();
          } else if (e.key === "ArrowDown") {
            e.preventDefault();
            step(1);
          } else if (e.key === "ArrowUp") {
            e.preventDefault();
            step(-1);
          } else if (e.key === "Enter" && choice && (e.target as HTMLElement).tagName !== "BUTTON") {
            e.preventDefault();
            onMove(choice.project);
          }
        }}
      >
        <div className="sheet-head">
          <h2 id="move-project-title">Move to project</h2>
        </div>
        <input
          ref={input}
          aria-label="Filter projects"
          placeholder="Filter projects"
          value={query}
          onChange={(e) => {
            setQuery(e.target.value);
            setPicked(0);
          }}
        />
        {matches.length > 0 ? (
          <ul className="roots pick-list" role="listbox" aria-label="Projects" ref={list}>
            {matches.map((x, i) => (
              <li
                key={x.project}
                role="option"
                aria-selected={x === choice}
                className={x === choice ? "chosen" : ""}
                onMouseDown={() => setPicked(i)}
                onDoubleClick={() => onMove(x.project)}
              >
                <div>
                  <div className="root-path">
                    {x.name ?? basename(x.project)}
                    {!x.name && <span className="proj-dir">{dirname(x.project)}</span>}
                  </div>
                  <div className="root-meta">
                    {x.count} {x.count === 1 ? "session" : "sessions"}
                  </div>
                </div>
              </li>
            ))}
          </ul>
        ) : (
          <p className="sheet-note none">No other project to move into.</p>
        )}
        <div className="notice-actions">
          <button type="button" className="ghost" onClick={onClose}>
            Cancel
          </button>
          <button type="button" className="primary" disabled={!choice} onClick={() => choice && onMove(choice.project)} title="↩">
            Move
          </button>
        </div>
      </div>
    </div>
  );
}
