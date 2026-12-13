# Approve table and dashboard changes: design

Status: draft. Approach "draft, then publish" is recommended and waiting on Aden's pick.

## Intent

Aden (2026-12-13): "Any changes to tables or dashboards should go through the approval flow."

Records already follow this rule: Draft, then submit, then approve, then Released. Today the *design* of a table (its columns, rules, colours, owner, approval flow) and every dashboard (charts, commentary) can be changed by anyone, and the change is live at once. In a POC for senior execs that sells data quality and control, an unreviewed column delete or a quietly edited exec dashboard undercuts the story. Two things are missing: a review step, and a trail of who changed the structure. Today structure changes write only an outbox event, with no person attached.

## Goals

- Nobody changes the live design of a table or dashboard without approval.
- One review covers a batch of related edits, such as "add three columns and a rule".
- The reviewer sees a diff, like the record review screen.
- Every published design change leaves an audit trail: who proposed it, who approved it, what changed, and when.
- Reuse the approval flows, deciders, groups, notifications and My work that already exist.

## Non-goals

- Record edits. They already go through approval.
- Personal settings: saved grid views, dashboard filters in the URL, and drill-down.
- Scheduled reports and Windchill pulls. These are not tables or dashboards (my call; can be added later).
- Merging two people's drafts of the same thing. One open draft per table or dashboard.

## Anti-goals

- An engineer has to wait for approval just to *try* a chart. The builder preview must keep working on drafts.
- The live dashboard or grid changes while a review is in progress.

## Approaches

1. **Draft, then publish (recommended).** Editing opens a draft copy of the table's design or the dashboard. Only the author and the deciders see it. The author submits it. Deciders see a diff and approve or reject it. Approval applies the whole draft to live in one transaction. Same model as records; one review per batch; the live version never changes mid-review.
2. **One request per change.** Each edit becomes a pending request that applies once approved. Simpler to build, but there are many small approvals and no way to review related edits together.
3. **Apply now, review after.** Edits go live and queue for sign-off, and a rejection rolls them back. Fastest for authors, but unapproved changes are live, which is what Aden wants to stop.

## Design (approach 1)

### What a draft holds

- `design_drafts(id, target_kind: table|dashboard, item_type_id?, dashboard_id?, base_version, content JSONB, state: draft|in_review|rejected|published|discarded, created_by, created_at, updated_at, submitted_at, decided_at)`. There is at most one open draft (`draft` or `in_review`) per target.
- **Table draft content:** the full desired design: `fields` (key, name, type, config, required, order), `format_rules`, `owner` and `approval_flow`. The table's own dashboard charts are in a separate *dashboard* draft for that table.
- **Dashboard draft content:** `name`, `description`, and `charts` (each with id or new, title, kind, config, table and order). This covers table tabs and shared dashboards alike. Commentary is a chart of kind `note`, so notes are covered too.
- **Base version:** `item_types.design_version` and `dashboards.design_version` (new int columns, plus one for each table's own dashboard tab) are bumped on every publish. Publishing a draft whose base is older returns 409 ("someone else's change was published; refresh your draft").

### Editing

- The existing editing endpoints and UI (add column, column rules, format rules, chart builder, commentary, reorder) keep their shapes. They gain one rule: when the target needs approval, they write to the caller's open draft (created on first edit) instead of live, and return the draft's view.
- The grid and the dashboard show a banner such as "You're editing a draft: 3 changes. Submit for approval · Discard". Live users see nothing new. Deciders see "1 design change waiting".
- Previews (chart builder, commentary values) run against the draft content, so authors see exactly what will publish.
- Validation runs on every draft edit and again at publish, against live data at that moment. Examples: unique rule violations reported, a column in use can't be deleted, and formula references must be valid.

### Approval

- **Who decides:** the target's approval flow.
  - Table design and a table's own dashboard tab use the table's approval flow (the same steps, people and groups that release its records).
  - Shared dashboards get an optional owner (person or group) plus an approval flow of their own, set up like a table flow. If a shared dashboard has no flow, the default is one step that any Approver can decide.
- The author never approves their own draft, the same rule as records. Submit is refused if a step would have nobody but the author.
- Steps work exactly as for records (any/all, groups expanded live). The last approval publishes.
- **Review screen:** a git-style diff of the design. Columns are listed as added, removed or changed with before and after config. Rules are listed as added or removed. For dashboards, charts are listed as added, removed or changed with the config diff and a live preview of old and new.
- Notifications and My work: the existing `approval_waiting`, `approved` and `rejected` notifications get a design-change variant. My work's "Waiting on you" lists design reviews beside record approvals.

### Publishing and audit

- Publish applies the draft in one transaction. Fields are added, changed or removed through the same code paths as today. Format rules, owner, flow and charts are replaced. The design version is bumped.
- A new `design_audit` table gets one row per changed element: target, element (field, rule, chart, owner or flow), action, before, after, the draft id, the proposer and the approver. The existing outbox events still fire.
- **Activity page:** a "Design changes" filter shows these rows next to record activity.

### What stays direct (no draft)

- Creating a brand-new table or a brand-new shared dashboard. Nothing depends on it yet. Everything after the first save goes through drafts (my call).
- Seed and import of a new table from a spreadsheet, which is the same as creating one.
- Saved views and URL filters.

### Windchill tables

- Their columns are fixed by the sync, so there are no table drafts for them. Their dashboard tabs do take dashboard drafts.

## Calls I made (to check)

1. A table's dashboard tab is approved by the table's flow. A shared dashboard gets its own owner and flow, defaulting to any Approver.
2. Creating a new table or dashboard is direct. Changes after that need approval.
3. Owner and approval-flow changes to a table are part of its design and need approval too. A flow change is approved by the *current* flow.
4. Scheduled reports and Windchill pulls are out of scope.
5. There is one open draft per table or dashboard. A second person editing joins the same draft only if they're its author; otherwise they're told who has it open.

## Left to the builder

- Exact banner and review-screen layout. Reuse the record review page's diff components where possible.
- Migration number: next free, currently 0023.
- How the existing endpoints detect "needs approval". All tables and dashboards need it after creation; there is no per-target switch in the POC.
