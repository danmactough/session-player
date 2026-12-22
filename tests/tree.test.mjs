import assert from "node:assert/strict";
import test from "node:test";
import { buildTree, hiddenRows, sortSessions } from "../src/lib/tree.ts";

function session(path, started_at, fields = {}) {
  return {
    path, native_id: path, started_at, updated_at: started_at, tool_calls: 0, input_tokens: 0, output_tokens: 0, source: "claude", project: "/app",
    entrypoint: "cli", first_prompt: "Check for dependency updates", user_turns: 1,
    ...fields,
  };
}

test("all related runs follow the selected list order, including score tiebreakers", () => {
  const sessions = [
    session("a", 1, { tool_calls: 2 }),
    session("c", 3, { input_tokens: 9 }),
    session("b", 2, { output_tokens: 9 }),
    session("d", 4, { tool_calls: 2 }),
    session("f", 6),
    session("e", 5),
  ];
  for (const [sort, order] of Object.entries({
    recent: "fedcba", oldest: "abcdef", longest: "dafecb", tokens: "cbfeda",
  })) {
    const sorted = sortSessions(sessions, sort);
    const collapsed = buildTree(sorted, new Set());
    assert.equal(collapsed.length, 1);
    assert.equal(collapsed[0].childSummary, "5 related runs");
    const rows = buildTree(sorted, new Set([order[0]]));
    assert.deepEqual(rows.map(r => r.s.path), [...order], sort);
    assert.ok(rows.slice(1).every(r => r.kind === "related run"));
  }
});

test("run grouping preserves each run's children and independent hide behavior", () => {
  const sessions = [
    session("latest", 3), session("fork", 4, { parent_id: "latest" }),
    session("old", 1), session("worker", 2, { parent_id: "old", is_subagent: true }),
  ];
  const rows = buildTree(sessions, new Set(["latest", "old"]));
  assert.equal(rows[0].childSummary, "1 fork · 1 related run");
  assert.deepEqual(rows.map(r => [r.s.path, r.depth]), [["latest", 0], ["fork", 1], ["old", 1], ["worker", 2]]);
  assert.deepEqual(hiddenRows(new Set(["latest"]), sessions), new Set(["latest", "fork"]));
});

test("unrelated or ambiguous sessions stay separate", () => {
  for (const fields of [
    { project: "/other" }, { source: "codex" }, { from_bundle: true }, { entrypoint: "sdk-cli" },
    { user_turns: 2 }, { parent_id: "absent" }, { is_subagent: true }, { first_prompt: "Different" },
  ]) {
    assert.equal(buildTree([session("a", 1), session("b", 2, fields)], new Set()).length, 2);
  }
  for (const first_prompt of [null, " ", "x".repeat(2000)]) {
    const sessions = ["a", "b"].map(path => session(path, 1, { first_prompt }));
    assert.equal(buildTree(sessions, new Set()).length, 2);
  }
});
