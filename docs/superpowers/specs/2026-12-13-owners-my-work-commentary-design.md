# Owners, groups, "My work" and dashboard commentary

Date: 2026-12-13. Agreed with Aden in the project thread "Brainstorm next features for the POC".

## Intent

Two aims for the next round of the PLM POC:

1. **Tables engineers want to use day to day.** An engineer opens the app and sees their own work (what they own, what waits on them, what needs fixing), and gets to it in one click.
2. **Reporting up the chain is automatic.** Today status goes up as slide packs. Aden wants live dashboards execs open themselves, including summary dashboards over several tables and Windchill. The slide pack's commentary is vital, and its headline sentences ("82% of parts released, 4 change notices open") should write themselves from live data.

Data sources are this app's tables plus the Windchill tables. No other integrations yet.

## Not in scope (other threads own them)

Dashboard-wide filters, scheduled Windchill pulls of new objects, scheduled reports ("Add dashboard filters and scheduled reports"), impact view, file attachments. This work must not duplicate them. Commentary values follow a table dashboard's filters now; they follow shared-dashboard filters once that thread lands.

## Approaches considered

| Choice | Options | Picked |
|---|---|---|
| Where groups live | A: groups managed in the app. B: Entra security groups | **A**, works in demo mode and today. Entra link later |
| Live values in text | A: named values built with KPI-style pickers, used as `{name}`. B: inline formula language | **A**, no new language, numbers match charts |
| RAG colour | manual / rule-driven / rule suggests + person confirms | **Rules a person sets, colour calculated automatically** (Aden) |

## PR 1: owners, groups, "My work"

### Groups
- A group has a name (unique, case-insensitive, 1-60 chars), optional description and members (users).
- Groups page lists groups with members; anyone can create/edit (POC has no admin role; same as dashboards).
- Delete is refused (409) while the group owns a table or record, or is named in an approval flow, with where it's used.
- Group changes write an outbox event (`GROUP_CHANGED`), no audit row (not record data; like format rules).

### Owners
- An owner is one user **or** one group.
- **Table owner**: the default owner of every record in the table. Set from the table header.
- **Record owner**: optional override on a record. Clearing it goes back to the table owner.
- **Effective owner** = record owner, else table owner, else whoever created the revision (so nothing is ownerless).
- Owner is metadata, not product data: it can be changed in any lifecycle state, including Released, does not bump `updated_at` (so it never causes edit conflicts), and is copied to the new revision on revise. Windchill tables can have a table owner; their records can't be given an owner (read-only, 409).
- Setting a record owner (one or many selected rows) writes one `SET_OWNER` audit row per record plus an outbox event, in one transaction. Table owner change writes an outbox event.
- Hydrated records carry `owner: { kind: user|group, id, name, source: record|table|creator }`.
- Grid shows an Owner column; selecting rows offers "Set owner".
- Suspect-link notifications go to the effective owner (every member, for a group) instead of the revision creator.

### Approval groups
- An approval step can name groups as well as people. Deciders = named people + current members of named groups; nobody named = every Approver (unchanged). The submitter is still left out.
- Group membership is read at decision time (a person who leaves the group stops being asked). The step list itself is still copied at submit.
- "Everyone must approve" needs at least two deciders after expanding groups.

### "My work" page
- New landing page (`/my-work`) for everyone; data quality stays in the sidebar.
- Sections, each item opening the record in its table:
  1. **Waiting on you**: approvals the acting user can decide.
  2. **Suspect links to check**: owned records with suspect links.
  3. **Breaking a rule**: owned records with rule violations (missing required, duplicate, out of range, pattern, obsolete link).
  4. **In progress**: owned records in Draft or In Review.
- Counts at the top; "owned" includes records owned via a group the user is in.
- API: `GET /api/my-work`.

## PR 2: commentary blocks (designed here, built after PR 1)

- A new dashboard item kind `note`, on table and shared dashboards, sitting in the chart order like any chart.
- Config: `title`, `text`, `values: [{ name, table, measure: count|sum|avg|min|max|percent, value_field?, filters?, of_filters?, places? }]`, `rag_rules: [{ value, operator, threshold, color: red|amber|green }]`, `default_color?`.
- `{name}` in the text is replaced by the live value (formatted, unit kept). `percent` = records matching `filters` over records matching `of_filters` (default all) in that table. Values use the same engine as KPI charts, so link paths and Windchill tables work.
- RAG: rules checked in order, first match wins, else `default_color` (none = no flag). The block shows which rule set the colour.
- Each save keeps a version (text, config, who, when); the block shows "updated by X, date" and earlier versions can be viewed.
- PDF export and the scheduled reports from the other thread include notes as rendered text.

## Left to the builder
Exact layout, wording, icons; migration numbering at merge time (PR 1 took 0020; 0018 left for the filters thread).
