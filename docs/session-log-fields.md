# Session log fields

What each agent writes to its session logs, matched across agents, and what Session Player does with each field. A row holds fields that mean the same or nearly the same thing. A dash means the agent has no equivalent.

"Session Player" names the field it fills in (`Event`, `Parsed` or `SessionRow` in `src-tauri/core/src/model.rs`). **Used** means the parser reads it, **Partly used** means it reads some of it or only in some cases, and **Not used** means it is ignored.

## Sources

| Agent | Based on |
|---|---|
| Claude Code | Local logs written by versions 2.1.317 to 2.1.340. Claude Code has no published schema, so rare fields can be missing. |
| Codex | The `rust-v0.174.0` source (`codex-rs/protocol`, `codex-rs/history`, `codex-rs/rollout`) and an example log from 0.143.0. |
| pi | The 1.8.0 type definitions (`session-manager.d.ts`, `messages.d.ts`, `pi-ai/dist/types.d.ts`) and an example log. |

Free-form contents, such as a tool's arguments or a per-tool result object, are listed as one field. Codex logs may be compressed (`.jsonl.zst`). Codex's `history_mode` is `legacy` or `paginated`; paginated logs also save `item_completed` events.

Update this file when an agent adds, renames or changes a field, and when the parser starts using one.


## Record envelope

| Claude Code | Codex | pi | What it is | Session Player |
|---|---|---|---|---|
| `type (record kind)` | `type` | `type` | Which kind of record the line is. | **Used**. Chooses the parser branch |
| `timestamp` | `timestamp (line)`<br>`ordinal` | `timestamp (entry)`<br>`message.timestamp (ms)` | When the line was written. Codex ordinal is its position in the thread. | **Used**. Event.ts |
| `uuid` | `response_item.payload.id` | `id` | Identifier of this entry or item. | **Partly used**. pi: Event.entry. Others unused; anchors are by position |
| `parentUuid`<br>`logicalParentUuid` | — | `parentId` | Previous entry. Makes the log a tree. | **Partly used**. pi: branches. Claude tree is ignored |
| `isSidechain` | — | — | Entry belongs to a subagent side conversation. | **Used**. Event.sidechain |

## Session identity and environment

| Claude Code | Codex | pi | What it is | Session Player |
|---|---|---|---|---|
| `sessionId`<br>`session_id`<br>`file name` | `session_meta.id`<br>`session_meta.session_id` | `session.id` | Session identifier. Codex id is the thread; session_id is shared by a thread tree. | **Used**. native_id (Claude: file name) |
| `cwd`<br>`wireIngestContext.*.cwd` | `session_meta.cwd`<br>`turn_context.cwd`<br>`thread_settings.cwd` | `session.cwd` | Working directory. | **Used**. cwd, then project; sessions in system temporary directories are not indexed |
| — | `.codex-global-state.json: projectless-thread-ids, projectless-workspace-root` | — | Codex app's projectless chat IDs and optional workspace root. The thread IDs were verified in the real Codex 0.179.0 archive; the root setting is based on source. | **Used**. Groups projectless chats under their shared workspace, labeled Chats |
| — | `.codex-global-state.json: thread-project-assignments (projectKind, projectId), thread-project-membership-host-ids, local-projects (id, name, rootPaths, createdAt, updatedAt)` | — | Codex app project assignments, their host IDs and local project definitions. Seen in a real archive alongside Codex 0.180.0 logs; absence of an assignment has not been verified to mean a thread is projectless. | **Not used**. — |
| — | `session_meta.runtime_workspace_roots`<br>`selected_capability_roots` | — | Extra workspace and capability folders. | **Not used**. — |
| `gitBranch` | `session_meta.git.branch` | — | Git branch. Claude records it per line, Codex once at start. | **Used**. git_branch (Claude: last non-HEAD) |
| `serverClassifierContext.context.git_state.*`<br>`.live_cwd`<br>`.platform` | `session_meta.git.commit_hash`<br>`.repository_url` | — | Repository state: commit, remote, default branch, status. | **Partly used**. Codex repository_url distinguishes repository-backed automation sessions; other fields ignored. |
| `version` | `session_meta.cli_version` | `session.version` | Claude and Codex: app version. pi: log format version, not app version. | **Partly used**. pi: used only to detect the format |
| `entrypoint` | `session_meta.source`<br>`originator`<br>`thread_source` | — | How the agent was started. | **Partly used**. entrypoint (originator unused; thread_source hides guardian reviews and sets is_automation) |
| `clientPlatform` | — | — | Client platform, such as `desktop_app` in real Claude Code 2.1.317 logs. | **Not used**. — |
| — | `response_item.name automation_run`, `namespace agent`, `output` | — | Automation name on the first `Automation: ` line and ID on an `Automation ID: ` line (verified in 74 real Codex 0.179.0 automation logs). | **Used**. Automation project name and ID |
| — | `response_item.name automation_run`, `namespace agent`, `output: <heartbeat><automation_id>, <current_time_iso>, <instructions>` | — | A scheduled heartbeat delivered to the original conversation, including its automation ID, scheduled time and instructions. Seen in a real Codex 0.179.0 user thread. | **Partly used**. Automation ID identifies and groups the conversation; current_time_iso appears on a run marker; original output remains in the event |
| `userType`<br>`sessionKind`<br>`madeBy` | `session_meta.history_mode` | — | Kind of user or session (such as background), who produced the line, how Codex stores history. | **Not used**. — |
| `session-owner.accountUuid, organizationUuid, via`<br>`attachment credential_org.organizationUuid` | `session_meta.creator_user_id`<br>`creator_account_id`<br>`account_scoped` | — | Account that owns the session. | **Not used**. — |
| `— (file path is the start)` | `session_meta.timestamp` | `session.timestamp` | Session start time. | **Used**. started_at (Claude: first message) |
| `slug` | — | — | Readable name Claude gives a session. | **Not used**. — |

## Titles

| Claude Code | Codex | pi | What it is | Session Player |
|---|---|---|---|---|
| `custom-title.customTitle` | `session_index.jsonl thread_name (separate file)` | `session_info.name` | Name set by the user (Codex and pi may also set it automatically). | **Used**. title |
| `ai-title.aiTitle`<br>`agent-name.agentName`<br>`summary.summary (older versions)` | — | — | Generated title, agent name, older summary title. | **Used**. title fallbacks |
| `last-prompt.lastPrompt, leafUuid, explicit` | `task_complete.last_agent_message` | `label.targetId, label` | Last prompt; last reply; user bookmark on an entry. | **Not used**. — |

## Lineage: subagents, forks, branches

| Claude Code | Codex | pi | What it is | Session Player |
|---|---|---|---|---|
| `forkedFrom.sessionId, messageUuid`<br>`derived-from.sessions` | `session_meta.forked_from_id`<br>`forked_from_ordinal_exclusive`<br>`history_base` | `session.parentSession`<br>`shared entry ids` | Session this one was copied from, and where. | **Used**. parent_id (Codex, pi); pi fork_entry, fork_turn. Claude now used |
| `continued-in.continuedInSessionId` | — | — | Session that carries on from this one. | **Not used**. — |
| `folder name <parent>/subagents/` | `session_meta.source.subagent.*.parent_thread_id`<br>`parent_thread_id` | `folder layout` | Parent of a subagent. | **Partly used**. parent_id, is_subagent. Codex top-level parent_thread_id unused |
| `agentId`<br>`meta.json agentType`<br>`attributionAgent` | `agent_role`<br>`agent_nickname`<br>`agent_path` | `name "subagent-<agent>-<run>-<n>"`<br>`<active_agent>` | Subagent identity and type. | **Used**. agent_type, run_id |
| `meta.json description, toolUseId, spawnDepth, model, finished, isBuiltIn, launchedWithDefaults, pickedEffortModel, requestNonInteractive, requestShape` | `collab item: prompt, model, reasoning_effort, sender_thread_id, receiver_thread_ids, receiver_agents, agents_states` | — | How a subagent was launched and its state. | **Partly used**. description used in title; rest ignored |
| `origin.kind, handback, handbackReportText, handbackToolUseId, name, from, body, senderTaskId, producer, runId` | `inter_agent_communication.author, recipient, other_recipients, content, encrypted_content, trigger_turn`<br>`response_item agent_message` | `custom_message "Workflow child …"` | Messages and reports between agents. | **Partly used**. Claude handback and pi notices shown. Codex reads only <subagent_notification> text |
| — | — | `branch_summary.fromId, summary`<br>`parentId tree` | Summary of an abandoned branch. | **Used**. branches; Compaction event |

## Messages and content

| Claude Code | Codex | pi | What it is | Session Player |
|---|---|---|---|---|
| `message.role` | `payload.role` | `message.role` | user, assistant, system. pi adds toolResult and bashExecution. Codex adds developer. | **Used**. EventKind |
| `message.content (string)`<br>`content[].text` | `content[].input_text / output_text .text` | `content`<br>`content[].text` | Message text. | **Used**. Event.text |
| `content[].source (image)` | `content[].input_image .image_url or file id, detail` | `content[].data, mimeType` | Image. | **Used**. Event.images |
| `imagePasteIds` | `user_message.images, local_images, file_ids, *_details, image_order, text_elements, client_id` | — | Pasted image ids; legacy copy of the user's input. | **Not used**. — (duplicates content) |
| — | `content[].input_audio`<br>`user_message.audio, audio_references, audio_order, local_audio` | — | Audio input. | **Not used**. — |
| — | `output_text.annotations, logprobs`<br>`message.phase, status`<br>`agent_message.moderation, memory_citation, delivery, questions` | `content[].textSignature` | Provider metadata on replies. phase marks commentary or final answer. | **Not used**. — |
| `content[].thinking` | `reasoning.summary`<br>`reasoning.content` | `content[].thinking` | Reasoning text. Codex has a summary and optional raw text. | **Used**. Thinking event (Codex: summary only) |
| `content[].signature`<br>`thinkingDisplay` | `reasoning.encrypted_content` | `content[].thinkingSignature, redacted, thoughtSignature` | Opaque or redacted reasoning data. | **Not used**. — |
| `isMeta` | `role developer`<br>`injected prefixes in user text` | `custom_message.display` | Hidden from the user. | **Used**. Hidden for all three |
| `isCompactSummary`<br>`system compact_boundary` | `compacted.message` | `compaction.summary` | History was summarized. | **Used**. Compaction event |
| — | `compacted.replacement_history, retained_context, guardian_history, mcp_resource_origins, window_number, first/previous/window ids, compaction_response_id, latest_token_usage_record, resume_metadata`<br>`compaction, context_compaction, compaction_trigger items` | `compaction.firstKeptEntryId, tokensBefore, details, fromHook, systemMessage, usage` | Details of what was kept after compaction. | **Not used**. — |
| — | — | `context_edit.targetId, replacement` | Later removes or replaces an entry in model context. | **Not used**. — (original is shown) |
| `queued_command.prompt, commandMode, delivery_id, source_uuid, reminderId, rowSource, isMeta, usage, toolsUsedDelta`<br>`queue-operation.operation, content, commandUuid, deliveryId, reason` | `thread_queue (not saved)` | — | Input that arrived while the agent was working. | **Partly used**. task-notification and handback only |
| `system local_command.content, commandRun`<br>`<command-name>, <bash-input> tags` | `<user_shell_command>, <user_action> text` | `bashExecution.command, output, exitCode, cancelled, truncated, fullOutputPath, fullOutputError, excludeFromContext` | Command the user ran directly. | **Used**. Command and System events |
| `promptSource`<br>`promptId`<br>`turnOrigin`<br>`turnPosition.*`<br>`turnPromptId`<br>`turnAttributionKey`<br>`turnCompanion`<br>`sentAtMs`<br>`queueSkip*`<br>`queueTranscriptOnly`<br>`rowSource` | `task_started.turn_id, root_turn_id, trace_id, started_at, turn_attribution, collaboration_mode_kind, model_context_window` | — | Where a prompt came from and which turn it belongs to. | **Not used**. — |
| `attachment file`<br>`edited_text_file.filename, displayPath, snippet`<br>`pdf_reference.filename, fileSize, pageCount` | `text inside the message` | `text inside the message` | Files mentioned or changed. | **Partly used**. Only file attachments are shown |

## Tool calls

| Claude Code | Codex | pi | What it is | Session Player |
|---|---|---|---|---|
| `content[].type tool_use / server_tool_use` | `function_call, custom_tool_call, local_shell_call, web_search_call, tool_search_call, image_generation_call` | `content[].type toolCall` | A tool call. | **Partly used**. ToolCall event (image generation ignored) |
| `content[].id` | `call_id` | `content[].id` | Links call to result. | **Used**. call_id |
| `content[].name` | `name`<br>`namespace` | `content[].name`<br>`namespace` | Tool name. namespace says which server or group. | **Partly used**. tool_name; namespace dropped |
| `content[].input` | `arguments (JSON string)`<br>`input`<br>`action`<br>`execution` | `content[].arguments` | Tool input. | **Used**. Event.text |
| `content[].caller`<br>`toolInputStreamMs`<br>`wireToolInputs` | `status`<br>`encrypted_function_args` | `argumentsError` | How the call was made, its state, and parse errors. | **Not used**. — |

## Tool results

| Claude Code | Codex | pi | What it is | Session Player |
|---|---|---|---|---|
| `content[].tool_use_id` | `function_call_output.call_id` | `toolResult.toolCallId` | Which call this answers. | **Used**. call_id |
| `— (take from the call)` | `output.name, namespace` | `toolResult.toolName` | Tool name on the result. | **Partly used**. pi only |
| `content[].content` | `output (string or content list)`<br>`tool_search_output.tools` | `toolResult.content` | Output given to the model. | **Used**. Event.text, images |
| `content[].is_error` | `none`<br>`inferred from output text`<br>`item status` | `toolResult.isError` | The call failed. | **Used**. is_error |
| `text "Exit code N"` | `output text or metadata.exit_code`<br>`CommandExecution.exit_code` | `text "Command exited with code N"`<br>`bashExecution.exitCode` | Shell exit status. | **Used**. exit_code, failed_exit |
| `toolUseResult.stdout, stderr, interrupted, isImage, noOutputExpected, returnCodeInterpretation, timedOutAfterMs, persistedOutputPath, persistedOutputSize` | `CommandExecution.aggregated_output, command, cwd, parsed_cmd, process_id, source, interaction_input, sandbox_type, script_path, plugin_id, model_context, duration` | `toolResult.details` | Structured shell result. | **Partly used**. Codex item: command, cwd, output, exit_code |
| `toolUseResult.filePath, oldString, newString, originalFile, structuredPatch, replaceAll, userModified, bashEditDiff, gitOperation, staleRecovered, staleReadFileStateHint, file, content, type` | `FileChange.changes, status, auto_approved, stdout, stderr`<br>`patch_apply_end (legacy)` | `toolResult.details` | Structured file edit or read result. | **Partly used**. Codex FileChange only |
| `toolUseResult for MCP and other tools` | `McpToolCall.server, tool, arguments, result, error, status, duration, environment_id, connector_id, app_name, action_name, link_id, plugin_id, read_only_hint, mcp_app_*`<br>`DynamicToolCall.*`<br>`mcp_tool_call_end` | `toolResult.details, nestedCalls` | MCP, dynamic and nested tool calls. | **Partly used**. Codex McpToolCall: name, arguments, result, status. DynamicToolCall and McpToolCall.error ignored |
| `toolUseResult.agentId, status, isAsync, outputFile, resolvedModel, canContinueAgent, canReadOutputFile, description, prompt, taskId, task_id, task_type, task, statusChange, updatedFields, backgroundTaskId, backgroundedByUser, backgroundCwdHint, persistent, eventCount, remainingWakeCount, subagentCapApplied, success, message, command, commandName, query, matches, total_deferred_tools, attachments, caption, display, contentNotInModelContext` | `SubAgentActivity.kind, agent_thread_id, agent_path`<br>`Plan.text`<br>`WebSearch.query, action, results`<br>`ImageView.path`<br>`ImageGeneration.*`<br>`Extension`<br>`HookPrompt.fragments`<br>`review mode items` | — | Agent, task, search, skill, plan and media results. | **Not used**. — |
| `— (durationMs on hooks only)` | `item_completed.started_at_ms, completed_at_ms, thread_id, turn_id, content_token_count` | `toolResult.durationMs` | Tool timing. | **Partly used**. Codex started_at_ms as call time |
| `sourceToolAssistantUUID`<br>`sourceToolUseID` | — | — | Entry that produced this result or message. | **Not used**. — |

## Errors and turn endings

| Claude Code | Codex | pi | What it is | Session Player |
|---|---|---|---|---|
| `system api_error.error, retryAttempt, maxRetries, retryInMs, source, level`<br>`isApiErrorMessage` | `task_complete.error.message, codex_error_info, misalignment` | `stopReason "error"`<br>`errorMessage`<br>`diagnostics[]` | Model or API failure. | **Used**. Shown for all three |
| `"[Request interrupted" text` | `turn_aborted.reason, turn_id, error, duration_ms` | `stopReason "aborted"` | Turn was stopped. | **Used**. Shown for all three |
| `message.stop_reason, stop_sequence, stop_details` | `task_complete` | `stopReason, rawStopReason, endTurn, deferred.*` | Why generation stopped. | **Partly used**. pi "error" only |
| `system turn_duration.durationMs, messageCount, pendingBackgroundAgentCount`<br>`thinkingDurationMs` | `task_complete.duration_ms, time_to_first_token_ms, started_at, completed_at` | `durationMs` | Timing. | **Not used**. — |
| `toolDenialKind`<br>`toolEndsTurn`<br>`toolResultRemedy`<br>`toolResultScreened`<br>`permissionDecision.*` | `item status "declined"` | — | Permission result for a tool call. | **Partly used**. Codex declined becomes is_error. Claude fields ignored |

## Model and settings

| Claude Code | Codex | pi | What it is | Session Player |
|---|---|---|---|---|
| `message.model`<br>`requestedModel`<br>`advisorModel` | `turn_context.model`<br>`thread_settings.model` | `message.model, responseModel`<br>`model_change.modelId` | Model used or requested. | **Used**. Event.model, models |
| `api-request-route.provider, credential` | `session_meta.model_provider`<br>`thread_settings.model_provider_id` | `provider`<br>`api`<br>`model_change.provider` | Provider and API. | **Not used**. — |
| `effort`<br>`perTurnEffort` | `turn_context.effort, summary`<br>`configuration_update.reasoning` | `thinking_level_change.thinkingLevel`<br>`thinkingLevel`<br>`providerThinkingLevel` | Reasoning effort. | **Not used**. — |
| `permissionMode`<br>`permission-mode`<br>`mode`<br>`auto_mode.*`<br>`command_permissions.allowedTools`<br>`sandboxed`<br>`plan_mode_exit.*` | `turn_context.approval_policy, approvals_reviewer, permission_profile, active_permission_profile, sandbox_policy (old), collaboration_mode` | — | Permissions, sandbox, plan mode. | **Not used**. — |
| `toolLimits.tools` | — | — | Tool limits recorded on user entries, seen in real Claude Code 2.1.337 logs. | **Not used**. — |
| `message.id`<br>`requestId`<br>`requestRef`<br>`requestSessionId`<br>`apiBlockIndex` | `token_usage_record.response_id` | `responseId` | API response and request ids. | **Partly used**. message.id removes duplicate usage |

## Tokens and cost

| Claude Code | Codex | pi | What it is | Session Player |
|---|---|---|---|---|
| `message.usage.input_tokens` | `info.total_token_usage.input_tokens (includes cached)` | `usage.input` | New input tokens. | **Used**. tokens.input (Codex subtracts cached) |
| `usage.cache_creation_input_tokens`<br>`cache_creation` | `cache_write_input_tokens` | `usage.cacheWrite, cacheWrite1h` | Tokens written to cache. | **Used**. Added into tokens.input |
| `usage.cache_read_input_tokens` | `cached_input_tokens` | `usage.cacheRead` | Tokens read from cache. | **Used**. tokens.cache_read |
| `usage.output_tokens` | `output_tokens` | `usage.output` | Output tokens. | **Used**. tokens.output |
| `usage.output_tokens_details` | `reasoning_output_tokens`<br>`total_tokens` | `usage.reasoning, imageOutput, totalTokens` | Breakdown and totals. | **Not used**. — |
| `cost-state.totalCostUSD, modelUsage, hasUnknownModelCost` | — | `usage.cost.*` | Money cost. | **Not used**. — |
| — | `token_count.info.last_token_usage, model_context_window, last_usage_includes_reasoning`<br>`token_usage_record.usage, turn_token_usage, thread_token_usage, model, ids` | `usage entry: kind, provider, model, usage, note` | Per-call usage. pi usage entries cover calls outside messages. | **Used**. pi entries and summaries now counted |
| `usage.service_tier, speed, inference_geo, server_tool_use, iterations, fallback_credit` | `token_count.rate_limits.*`<br>`codex_rollout_budget_units`<br>`thread_settings.service_tier` | — | Service tier, rate limits, budget. | **Not used**. — |
| `cost-state.totalDuration, totalAPIDuration, totalAPIDurationWithoutRetries, totalToolDuration, totalLinesAdded, totalLinesRemoved, startTime` | `thread_goal.objective, status, token_budget, tokens_used, time_used_seconds` | — | Session totals and goals. | **Not used**. — |

## Instructions and context given to the model

| Claude Code | Codex | pi | What it is | Session Player |
|---|---|---|---|---|
| `attachment instructions.files[].path, content, type`<br>`changed, reason` | `user text "# AGENTS.md…", <user_instructions>` | `system message sections.project_context` | Instruction files. | **Used**. Context: Instructions |
| `prompt_snapshot.systemPrompt, cliPrefix` | `session_meta.base_instructions` | `system message content, sections.preamble, addendum` | System prompt. | **Partly used**. Subagents only (Claude, pi) |
| `"Base directory for this skill:" message`<br>`skill_listing.*`<br>`attributionSkill, attributionPlugin` | `<skill> block` | `<skill name location> block` | Skills loaded or listed. | **Partly used**. Context: Skill (listings ignored) |
| `mcp_instructions_delta.addedNames, addedBlocks, removedNames` | — | — | MCP server instructions. | **Used**. Context: Mcp |
| `prompt_snapshot.tools, inlineTools`<br>`deferred_tools_delta.*`<br>`deferred_tools_record.*`<br>`tools-used.tools`<br>`agent_listing_delta.*` | `session_meta.dynamic_tools`<br>`dynamic_tools_updated`<br>`additional_tools` | `system message toolsAdded, toolsRemoved` | Tools and agents available. | **Not used**. — |
| `environment.snapshot, changes`<br>`date`<br>`model.identity, text`<br>`session_context`<br>`critical_system_reminder`<br>`silent_turn_reminder`<br>`task_reminder`<br>`thinking_drop.*` | `world_state.full, state`<br>`<environment_context> text`<br>`retained_context` | `custom_message.content, customType, details` | Other context the app added. | **Partly used**. pi shown as System; others ignored |

## Hooks, extensions and app bookkeeping

| Claude Code | Codex | pi | What it is | Session Player |
|---|---|---|---|---|
| `hook_success.command, hookName, hookEvent, stdout, stderr, exitCode, durationMs, content, toolUseID`<br>`hook_system_message.*`<br>`system stop_hook_summary.*` | `HookPrompt item` | `custom.customType, data` | Hook and extension records. | **Not used**. — |
| `system away_summary, informational, bridge_status`<br>`bridge-session.*`<br>`remote_session_change.*`<br>`pr-link.prNumber, prRepository, prUrl` | `thread_settings (rest), thread_rolled_back.num_turns` | — | Notices, remote sessions, pull requests, rollbacks. Rolled-back Codex turns are still shown. | **Not used**. — |
| `api-request.* (base, tail, keep, params, cacheControl, thread, querySource, requestDigest, shapeHash, echoWireToolInputs)`<br>`api-request-shape.shape`<br>`api-request-blob.hash, message`<br>`atis-latch.atis`<br>`promptCacheRequested`<br>`serverClassifierRequest`<br>`container, context_management, diagnostics, input_transformations`<br>`dataFlowOn`<br>`data-flow-records`<br>`data-flow-incomplete`<br>`session_cron_carry.tasks` | `security_risk_score`<br>`realtime_item`<br>`response_item metadata (harness bookkeeping)`<br>`inter_agent_communication_metadata`<br>`internal_chat_message_metadata_passthrough`<br>`comp_hash`<br>`multi_agent_version`<br>`context_window`<br>`memory_mode`<br>`realtime_active`<br>`cyber_access_program`<br>`direct_only_tool_namespaces`<br>`disabled_plugin_ids`<br>`subagent_history_start_ordinal`<br>`attached_thread` | — | Internal request, safety and replay data. | **Not used**. — |
| `file-history-snapshot.snapshot, messageId`<br>`file-history-delta.trackingPath, backup` | — | — | File backups for undo. | **Not used**. — |

## Seen in the example logs only

| Claude Code | Codex | pi | What it is | Session Player |
|---|---|---|---|---|
| — | `turn_context.workspace_roots, current_date, timezone, personality, summary, sandbox_policy, file_system_sandbox_policy` | — | Per-turn environment, in Codex 0.143.0 as well as 0.174.0. | **Partly used**. cwd and model only |
| — | `task_started.started_at, model_context_window, collaboration_mode_kind`<br>`task_complete.completed_at, duration_ms, time_to_first_token_ms, last_agent_message` | — | Turn start and end, in seconds (not milliseconds). | **Not used**. — |
| — | `token_count.rate_limits.primary, secondary (used_percent, window_minutes, resets_at), plan_type, limit_id` | — | Account rate limit status. | **Not used**. — |
| — | `world_state.state.agents_md (directory, text), environments, skills, plugins_instructions, apps_instructions` | — | Instructions and environment in a separate record. Same AGENTS.md text also arrives as a user message, which the parser reads. | **Partly used**. — |
| — | `message.phase "commentary" or "final_answer"`<br>`response_item.id on calls and messages` | — | Interim notes versus the final reply. | **Partly used**. Both shown as Assistant |
| — | `session_meta.context_window.window_id`<br>`session_meta.history_mode "paginated"` | — | Context window id and history mode. | **Not used**. — |
| — | — | `toolResult.details.diff, patch, firstChangedLine (edit)`<br>`details.results (web_search)` | Structured edit and search results. | **Not used**. — |
| — | — | `message.sections.cwd, docs, rules, skills, tools, preamble, project_context (system message)`<br>`toolsAdded` | The system prompt split into parts. | **Partly used**. Only preamble, addendum, project_context read |
| — | — | `assistant.api, provider, durationMs, rawStopReason, responseId`<br>`usage.reasoning, cost.*` | Provider, timing and cost per reply. | **Not used**. — |

## Claude Code only: remaining sub-fields

| Claude Code | Codex | pi | What it is | Session Player |
|---|---|---|---|---|
| `system.subtype` | — | — | Kind of system record. | **Used**. Chooses the parser branch |
| `attachment.rendered, renderedRole, renderedInHumanTurn, renderedBesideToolResult` | — | — | Text the attachment became in the prompt, and where it was placed. | **Not used**. — |
| `agent_listing_delta.addedTypes, addedLines, removedTypes, builtInTypes, builtInPluginTypes, isInitial, showConcurrencyNote` | — | — | Changes to the list of available agent types. | **Not used**. — |
| `deferred_tools_delta.addedNames, addedLines, readdedNames, removedNames, replacedNames, removedByBlock, surfacedNames, surfacedDefinitions, wireHiddenNames, causeNeutral, tellsWhenToLoad, failedMcpServers, pendingMcpServers, needsAuthMcpServers, needsAuthRedials`<br>`deferred_tools_record.entries, toolInputCopies` | — | — | Tools loaded on demand and MCP server connection state. | **Not used**. — |
| `skill_listing.names, skillCount, digests, content, isInitial`<br>`task_reminder.content, itemCount` | — | — | Skill list and task list reminders. | **Not used**. — |
| `auto_mode.autoModeConsentFlow, bashFirst, bashFirstSteer, bypass, finishExposedWork, steerOnly`<br>`plan_mode_exit.planExists, planFilePath` | — | — | Auto mode and plan mode settings. | **Not used**. — |
| `prompt_snapshot.contextRendering, cutAtBoundary, keptReminders, reminderFold, systemTurns, toolChangeHeader` | — | — | How the prompt was assembled. | **Not used**. — |
| `thinking_drop.blockHashes, newlyDropped, thinkingBlocksSent, thinkingTurnsSent, clientChange, firstReportForThreadInProcess`<br>`edited_text_file.rereadEntry` | — | — | Reasoning blocks left out of a request; file re-read marker. | **Not used**. — |
| `stop_hook_summary.hookCount, hookInfos, hookErrors, hookAdditionalContext, hasOutput, preventedContinuation, failedHookErrorIndexes`<br>`hook_success.accountMemoryBatch` | — | — | Results of stop hooks. | **Not used**. — |
| `bridge-session.bridgeSessionId, lastSequenceNum, ownerAccountUuid, ownerOrganizationUuid`<br>`bridge_status.url`<br>`remote_session_change.url, commit, pr, managedCommit, managedPr, sendUserFileHint` | — | — | Remote session connection and its commit and pull request settings. | **Not used**. — |
| `file-history-snapshot.isSnapshotUpdate`<br>`file-history-delta.snapshotMessageId`<br>`data-flow-*.v, codes, records`<br>`api-request params.output_config`<br>`toolUseResult.timeoutMs` | — | — | Format versions and request bookkeeping. | **Not used**. — |
