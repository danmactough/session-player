import assert from "node:assert/strict";
import test from "node:test";
import { buildTree, findRoutines, hiddenRows } from "../src/lib/tree.ts";

function session(path, started_at, fields = {}) {
  return {
    path, native_id: path, started_at, updated_at: started_at, tool_calls: 0, input_tokens: 0, output_tokens: 0, source: "claude", project: "/app",
    entrypoint: "cli", first_prompt: "Check for dependency updates", user_turns: 1,
    ...fields,
  };
}

test("a routine has a stable sidebar entry and one independent session per run", () => {
  const runs = Array.from({ length: 6 }, (_, i) => session(String(i), i));
  const other = session("other", 7, { first_prompt: "Review the checkout" });
  const { byId, byPath } = findRoutines([other, ...runs]);
  assert.equal(byId.size, 1);
  const routine = byPath.get("0");
  assert.equal(routine.name, runs[0].first_prompt);
  assert.equal(routine.project, "/app");
  assert.equal(routine.id, findRoutines([runs[1], runs[0]]).byPath.get("1").id);
  assert.equal(byPath.has(other.path), false);
  for (const run of runs) assert.equal(byPath.get(run.path), routine);
  assert.ok(buildTree(runs, new Set()).every(row => !row.depth && !row.childCount));
});

test("a routine keeps each run's descendants without creating parent links between runs", () => {
  const sessions = [
    session("latest", 3), session("fork", 4, { parent_id: "latest" }),
    session("old", 1), session("worker", 2, { parent_id: "fork", is_subagent: true }),
  ];
  const { byPath } = findRoutines(sessions);
  assert.equal(byPath.size, 4);
  assert.equal(byPath.get("worker"), byPath.get("old"));
  const rows = buildTree(sessions, new Set(["latest", "fork"]));
  assert.deepEqual(rows.map(r => [r.s.path, r.depth]), [["latest", 0], ["fork", 1], ["worker", 2], ["old", 0]]);
  assert.deepEqual(hiddenRows(new Set(["latest"]), sessions), new Set(["latest", "fork", "worker"]));
});

test("unrelated or ambiguous sessions stay separate", () => {
  for (const fields of [
    { project: "/other" }, { source: "codex" }, { from_bundle: true }, { entrypoint: "sdk-cli" },
    { user_turns: 2 }, { parent_id: "absent" }, { is_subagent: true }, { first_prompt: "Different" },
  ]) {
    assert.equal(findRoutines([session("a", 1), session("b", 2, fields)]).byId.size, 0);
  }
  for (const first_prompt of [null, " ", "x".repeat(2000)]) {
    const sessions = ["a", "b"].map(path => session(path, 1, { first_prompt }));
    assert.equal(findRoutines(sessions).byId.size, 0);
  }
});
