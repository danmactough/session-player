import React, { useMemo, useState } from "react";
import { createRoot } from "react-dom/client";
import documentation from "../docs/session-log-fields.md?raw";
import "./style.css";

type Field = { path: string; count: number; example: unknown };
type Session = { path: string; source: "claude" | "codex" | "pi"; row: Record<string, unknown> | null; events: Record<string, unknown>[]; fields: Field[] };
type Result = { sessions: Session[]; errors: string[] };
type Mapping = { source: string; meaning: string; usage: string; section: string; paths: string[] };
type Proposal = { source: string; field: string; pane: "project" | "session" | "transcript"; target: string };

function mappings(): Mapping[] {
  let section = "";
  const result: Mapping[] = [];
  for (const line of documentation.split("\n")) {
    if (line.startsWith("## ")) section = line.slice(3);
    if (!line.startsWith("|")) continue;
    const cells = line.split("|").slice(1, -1).map(s => s.trim());
    if (cells.length !== 5 || !cells[4].includes("**")) continue;
    ["claude", "codex", "pi"].forEach((source, i) => {
      const paths = Array.from(cells[i].matchAll(/`([^`]+)`/g), m => m[1]);
      if (paths.length) result.push({ source, meaning: cells[3], usage: cells[4].replaceAll("**", ""), section, paths });
    });
  }
  return result;
}
const catalog = mappings();
// The reference uses shorthand, alternatives, and record names, rather than a formal path language.
// Candidate matches are deliberately labelled as such and should be checked against the parser.
function candidates(source: string, path: string): Mapping[] {
  const leaf = path.replaceAll("[]", "").split(".").at(-1)!;
  return catalog.filter(m => m.source === source && m.paths.some(p => {
    const words: string[] = Array.from(p.matchAll(/[A-Za-z_][A-Za-z_0-9]*/g), match => match[0]);
    return words.includes(leaf);
  }));
}
function show(value: unknown) { return JSON.stringify(value, null, 2) ?? "null"; }
function setPath(obj: Record<string, unknown>, path: string, value: unknown) {
  const parts = path.split(".").filter(Boolean);
  if (!parts.length || parts.some(p => ["__proto__", "prototype", "constructor"].includes(p))) return;
  let cursor = obj;
  for (const part of parts.slice(0, -1)) {
    const old = cursor[part];
    if (!old || typeof old !== "object" || Array.isArray(old)) cursor[part] = {};
    cursor = cursor[part] as Record<string, unknown>;
  }
  cursor[parts[parts.length - 1]] = value;
}
function App() {
  const [directory, setDirectory] = useState("");
  const [result, setResult] = useState<Result | null>(null);
  const [sessionIndex, setSessionIndex] = useState(0);
  const [eventIndex, setEventIndex] = useState(0);
  const [selected, setSelected] = useState("");
  const [filter, setFilter] = useState("");
  const [status, setStatus] = useState("");
  const [pane, setPane] = useState<Proposal["pane"]>("session");
  const [target, setTarget] = useState("");
  const [proposals, setProposals] = useState<Proposal[]>([]);
  const session = result?.sessions[sessionIndex];
  const field = session?.fields.find(f => f.path === selected);
  const matches = field && session ? candidates(session.source, field.path) : [];
  const projects = useMemo(() => Array.from(new Set((result?.sessions ?? []).map(s => String(s.row?.project ?? "Unlisted")))).sort(), [result]);
  const [project, setProject] = useState("");
  const visible = (result?.sessions ?? []).map((s, i) => ({ s, i })).filter(({ s }) => !project || String(s.row?.project ?? "Unlisted") === project);
  const original: Record<string, Record<string, unknown>> = {
    project: { project: session?.row?.project ?? null },
    session: session?.row ?? {},
    transcript: session?.events[eventIndex] ?? {},
  };
  const preview = structuredClone(original);
  for (const proposal of proposals) {
    if (proposal.source !== session?.source) continue;
    const sample = session.fields.find(f => f.path === proposal.field);
    if (sample) setPath(preview[proposal.pane], proposal.target, sample.example);
  }
  async function scan(e: React.FormEvent) {
    e.preventDefault(); setStatus("Scanning and parsing sessions…"); setResult(null); setProject(""); setSelected("");
    try {
      const response = await fetch("/inspect", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ directory }) });
      if (!response.ok) throw new Error(await response.text());
      const data = await response.json() as Result; setResult(data); setSessionIndex(0); setEventIndex(0); setStatus(`Found ${data.sessions.length} sessions.`);
    } catch (error) { setStatus(String(error)); }
  }
  function addProposal() {
    if (!field || !session || !target.trim()) return;
    setProposals([...proposals, { source: session.source, field: field.path, pane, target: target.trim() }]);
  }
  function issue() {
    const title = "Improve session field mappings";
    const body = ["## Proposed mapping changes", "", ...proposals.map(p => `- ${p.source}: \`${p.field}\` → ${p.pane} \`${p.target}\``), "", "## Context", "", "Describe the expected behavior and add a minimal, sanitized example before submitting.", "", "Generated with the Session Player mapping inspector."].join("\n");
    window.open(`https://github.com/danmactough/private-issues/issues/new?${new URLSearchParams({ title, body, labels: "repo: danmactough/session-player" })}`, "_blank", "noopener,noreferrer");
  }
  return <><header><div><span className="eyebrow">SESSION PLAYER / DEVELOPMENT</span><h1>Mapping inspector</h1><p>Explore source fields, documented mappings and temporary proposals.</p></div><button onClick={issue} disabled={!proposals.length}>Draft GitHub issue ↗</button></header>
    <form className="scan" onSubmit={scan}><label htmlFor="directory">Session directory on this machine</label><div><input id="directory" value={directory} onChange={e => setDirectory(e.target.value)} placeholder="/Users/you/.codex/sessions" required /><button>Scan directory</button></div><small>{status || "Scans recursively without adding this folder to your library."}</small></form>
    {result && <><div className="notice">Mapping matches are suggestions from the field reference, based on field names. “No match” means no documentation match was found; it does not prove the parser ignores the field. Preview values use the first observed example and do not alter the parser.</div>
    {!!result.errors.length && <details className="errors"><summary>{result.errors.length} scan errors</summary><pre>{result.errors.join("\n")}</pre></details>}
    <main><aside><h2>Projects <span>{projects.length}</span></h2><button className={!project ? "active" : ""} onClick={() => setProject("")}>All projects</button>{projects.map(p => <button key={p} className={project === p ? "active" : ""} onClick={() => setProject(p)}>{p}</button>)}<h2>Sessions <span>{visible.length}</span></h2>{visible.map(({s,i}) => <button key={s.path} className={i === sessionIndex ? "active" : ""} onClick={() => { setSessionIndex(i); setEventIndex(0); setSelected(""); }}><b>{String(s.row?.title || s.path.split("/").at(-1))}</b><small>{s.source} · {s.fields.length} fields</small></button>)}</aside>
    {session && <><section className="fields"><h2>Source fields <span>{session.fields.length}</span></h2><p className="path">{session.path}</p><input placeholder="Filter fields" value={filter} onChange={e => setFilter(e.target.value)} />{session.fields.filter(f => f.path.toLowerCase().includes(filter.toLowerCase())).map(f => <button key={f.path} className={selected === f.path ? "field active" : "field"} onClick={() => setSelected(f.path)}><code>{f.path}</code><small>{f.count} · {candidates(session.source,f.path).length ? "reference match" : "no match"}</small></button>)}</section>
    <section className="detail"><h2>Field details</h2>{field ? <><code>{field.path}</code><h3>First observed value</h3><pre>{show(field.example)}</pre><h3>Reference candidates</h3>{matches.length ? matches.map((m,i) => <article key={i}><b>{m.section}</b><p>{m.meaning}</p><small>{m.usage}</small><p><code>{m.paths.join(" · ")}</code></p></article>) : <p>No matching field name in the reference. Check the parser and documentation.</p>}<h3>Propose a mapping</h3><div className="proposal"><select value={pane} onChange={e => setPane(e.target.value as Proposal["pane"])}><option value="project">Project</option><option value="session">Session</option><option value="transcript">Transcript event</option></select><input value={target} onChange={e => setTarget(e.target.value)} placeholder="Target field, e.g. title"/><button onClick={addProposal} disabled={!target.trim()}>Add</button></div></> : <p>Select a source field to inspect it.</p>}
    <h3>Proposals <span>{proposals.length}</span></h3>{proposals.map((p,i) => <div className="proposal-row" key={i}><code>{p.source}: {p.field} → {p.pane}.{p.target}</code><button onClick={() => setProposals(proposals.filter((_,n) => n !== i))}>Remove</button></div>)}
    <h2>Live preview</h2><p>Current parser output with proposal examples overlaid. Transcript proposals apply to the selected event only.</p><label>Transcript event <select value={eventIndex} onChange={e => setEventIndex(Number(e.target.value))}>{session.events.map((event,i) => <option value={i} key={i}>{i + 1}: {String(event.kind)}</option>)}</select></label>{(["project","session","transcript"] as const).map(key => <details key={key} open><summary>{key}</summary><div className="compare"><div><small>Current</small><pre>{show(original[key])}</pre></div><div><small>Preview</small><pre>{show(preview[key])}</pre></div></div></details>)}
    </section></>}</main></>}
  </>;
}

createRoot(document.getElementById("root")!).render(<App />);
