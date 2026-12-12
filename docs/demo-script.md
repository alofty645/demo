# Executive demo script (23 minutes)

The story: **engineering data lives in spreadsheets today. Here it lives in linked
tables that check themselves, record who changed what, and cannot be changed
behind the approver's back.** Three acts, one per executive theme.

## Before the demo

1. Start from clean demo data: `docker compose down -v && docker compose up -d --build`,
   then open <http://localhost:3000>. The app lands on **Data quality**.
2. Have `demo/messy-parts-list.xlsx` ready in a Downloads folder.
3. Open a second browser tab on the same address (for Act 2).
4. Top right should read **Acting as: Sam Lee, Design Engineer**.
5. Save the baseline Act 3 compares against: **Baselines** (sidebar) → **Save a
   baseline** → **All tables (whole product)**, name it `HX-200 design review`,
   *Why:* `Product as reviewed with the customer`, click **Save baseline of 169
   records** (113 of the product's own plus the 56 Windchill parts, so the baseline also
   records which Windchill revision each part was at). (Do it before Act 1, so everything the demo changes shows up
   against it.)
6. For Act 3b, open a third tab on the stand-in Windchill at
   <http://localhost:8090/Windchill/app/> (it starts with the stack and lists the demo
   parts, drawings and change notices).

The demo data is one product, the HX-200 pump skid: 8 Suppliers, 60 Parts,
10 Assemblies, 15 Requirements and 20 Tests, linked to each other, in a mix of
Draft, In Review and Released, with a week of activity from four people.

---

## Act 1: Time saved and data quality (9 min)

**Say:** "Every team here keeps a parts list in Excel. Nobody can tell you how
good that data is. This page can."

1. **Data quality** (sidebar). Point at the big number (about 94% clean overall)
   and the Parts card (about 88%, *Needs a tidy-up*).
   **Say:** "This is checked live against the rules each team set on its own
   columns: required values, no duplicate drawing numbers, weights between 0 and
   500 kg, drawing numbers in the DWG-1234 format."
2. On the Parts card, click **Wrong format**. The Parts table opens showing only
   the 2 records with a bad drawing number (`dwg 77`, `TBC`).
   **Say:** "One click from the number to the exact rows."
3. Click **Show all records**, then go back to **Data quality** and click
   **Duplicates** on Parts. Two parts share `DWG-1211`.
4. Click the Drawing No. cell of the first row (BRK-1005). In Excel, copy two
   cells `DWG-1300` and `DWG-1301` in a column, then press Ctrl/Cmd+V in the grid.
   Both rows save at once (toast: *Pasted 2 cells into 2 rows*) and drop out of
   the filtered list: *All fixed: no records left with duplicates*.
   *Optional, to show the guard rail:* paste `DWG-1300` and `DWG 1301` instead.
   Nothing is saved, the bad cell is outlined in red and the toast explains the
   format. **Say:** "Paste from Excel works, but bad data can't come in with it."
   Press **Undo** (the arrow left of *Default view*, or Ctrl/Cmd+Z): both drawing
   numbers go back and the duplicates return. Press **Redo** (Ctrl/Cmd+Y) to fix
   them again. **Say:** "Undo is a normal save: the rules, the locks and the audit
   trail all still apply."
4b. **It works like Excel (2 min).** Click **Show all records**.
   - Click the **Weight kg** cell of BRK-1001 and drag down to BRK-1012 (or
     Shift+click). The strip under the grid shows the count, sum, average, min
     and max of the selection in kg. Ctrl/Cmd+C copies the block as Excel-ready
     text.
   - Click the **Drawing No.** of BRK-1008 (`DWG-1049`). Drag the small square on
     the cell's bottom-right corner down two rows: BRK-1009 and BRK-1010 become
     `DWG-1050` and `DWG-1051`, saved in one go. **Say:** "Fill handle, like
     Excel: copies a value, or carries on a sequence." Press Ctrl/Cmd+Z to put
     them back.
   - Keyboard: type into a Draft cell and press Enter to save and move down, Tab
     moves right, Delete clears the selected cells, Ctrl/Cmd+↓ jumps to the last
     part. Released rows stay locked whatever the keyboard does.
   - **Columns**: untick *Drawing No.*, click the **Weight kg** header twice to
     sort heaviest first. Then **Default view → Save current layout as a new
     view…**, name it `Heavy parts`. Switch *Acting as* to Priya Shah: her Parts
     table opens on the default layout. Switch back to Sam: *Heavy parts* is
     still his. **Say:** "Everyone keeps their own views of the same data,
     instead of their own copy of the spreadsheet."
4c. **Excel's power tools, on linked data (2 min).** Still on the **Parts** table.
   - **Formatting → Add rule**: *Weight kg* · *is more than* · `20` · red · cell.
     Add a second rule: *Material* · *is* · *Aluminium 6082* · blue · whole row.
     **Save rules**. Heavy parts turn red and aluminium rows blue, for everyone
     who opens Parts. **Say:** "Conditional formatting, but agreed once for the
     whole team."
   - **Group by → Material**. Each material gets a header row with its count and
     the total weight. Click a header to collapse it; sorting stays inside groups.
   - **Find** (Ctrl/Cmd+F): find `bracket`, replace with `brkt`. The summary says
     how many matches sit in locked (Released) records; **Replace all** changes
     only the Drafts, through the same column rules as typing. Press Ctrl/Cmd+Z
     to put them all back.
   - **Export → Excel (.xlsx)** and open the file: the colours, group rows and
     subtotals, frozen ID column and filters come across. **Say:** "When someone
     still needs a spreadsheet, they get a good one, made from the live data."
   - Open **Assemblies → Add Column → From linked records**: link *Parts*,
     summary *Sum*, column *Weight kg*. Each assembly now shows its total weight
     from its linked parts, and it updates when a part changes.
   - Afterwards set **Group by** back to *None* and delete the two rules
     (**Formatting**, bin icon, **Save rules**) so the rest of the demo looks as
     planned.
5. **Import the old spreadsheet.** Open **Parts** (it opens on its **Dashboard**),
   click the **Table** tab, then **Import**, and choose
   `messy-parts-list.xlsx`.
   - *Map columns:* every column is matched to the Parts column of the same name;
     **Part Number** is the record ID; **Notes** is ignored. Click **Check rows**.
   - *Check:* **100 ready · 16 problems · 4 already exist.** Scroll the list:
     supplier typos (`No Suppliers called 'Acme Ltd.'`), a supplier nobody knows
     (`Zenith Pumps`), missing names and materials, weights of 650 kg and -2 kg,
     part numbers repeated in the file or already in the table.
   **Say:** "This is the same 120-row list a team keeps today. Twenty rows were
   wrong and nobody knew. Nothing has been saved yet; this was a dry run."
   - Click **Download problem rows**: a CSV of just the 20 rows with an *error*
     column, ready to hand back to the team to fix and re-import.
   - Click **Import 100 records**. The toast offers **View in Activity**.
6. Click **View in Activity**: 100 *Imported* entries, one per record, filtered
   to this one import, each stamped with Sam Lee and the time.
7. **The dashboard.** Click the **Dashboard** tab on Parts. The tiles at the top
   count Draft, In review and Released parts; **Parts released over time** shows
   the week's work and a jump today: the 100 parts just imported (hover the line
   for the day's numbers). **Parts by material** and **Parts per approved
   supplier** already include them.
   **Say:** "Nobody built a report for this. Every table opens on its own
   dashboard, counted live from the records."
   Click any bar in **Parts by material** (or a slice of the lifecycle pie): the
   **Table** tab opens with just those parts and a *Showing N records where
   Material is …* banner. **Show all records** clears it.
   *Build one live (30 seconds):* click **Add chart**, pick **Bar**, group by
   **Approved Suppliers**, show **Total of Weight kg**, click **Add chart**. The
   new chart lands at the end; the arrows move it, the pencil changes it.
8. Open **Suppliers**, click the **Table** tab, then the eye on **ACME**. Under **Where used**:
   *Used by N Parts*; expand it to list them.
   **Say:** "In Excel, answering 'what uses this supplier?' is a VLOOKUP across
   files. Here it's built in, because the links are real."
9. Back on **Data quality**: Parts has moved up after the paste fix, and the
   imported parts arrived clean.

## Act 2: Reliability (3 min)

**Say:** "Spreadsheets get overwritten. Released data here can't be."

1. Open **Parts**, **Table** tab, find a row with the lock icon and a green Rev badge
   (e.g. **BRK-1002**, Released). Double-click a cell: nothing happens. Hover the
   lock: *Released records can't be edited. Create a new revision to change it.*
   **Say:** "Once approved, a part is frozen. Changes go into a new revision, and
   anything that used the old one is flagged."
2. Open **Assemblies**, **Table** tab, eye on **ASM-103**: it shows a **Suspect link**, because
   BRK-1003 was revised after the assembly linked it.
   **The map.** Click **Map** at the top of the panel. The relationship map opens
   centred on ASM-103: its parts, their suppliers, and the requirements and tests
   that hang off it, each table in its own colour. The amber dashed line is the
   suspect link to BRK-1003. Click **Whole product**, then the **1 suspect link**
   card on the right: the whole HX-200 skid fades back and only the records
   that need a look stay lit. Double-click any dot to open that record.
   **Say:** "This is the whole product on one screen. In spreadsheets nobody can
   draw this picture, so nobody knows what a change touches."
3. **Two people editing at once.** In tab 1 and tab 2 open Parts, eye on the same
   Draft part (e.g. **BRK-1006**) on the **Table** tab. In tab 1 change the Weight and save. In tab 2
   change the Weight too: the save is refused with *Sam Lee changed this just now.
   Reload to see their changes.* Nothing is silently overwritten.
4. **Automated checks.** Show the repository's README: the green **CI** badge.
   **Say:** "Every change to this software runs over 120 automated tests,
   including the import you just saw, before it can ship."
5. **Backups.** Show `docs/restore-drill.md` (from the hardening work): nightly
   backups and a restore that has been practised, not just configured.

## Act 3: Configuration control (3 min)

**Say:** "A spreadsheet can't tell you what it looked like last month. This can,
for one part or for the whole list."

1. **Revision history.** Open **Parts**, tab **Table**, eye on **BRK-1003**, tab **Revisions**.
   Rev A was started by Sam Lee and released by its approver; Rev B was started
   by Jordan Taylor and is waiting for approval. The compare underneath shows exactly
   what Rev B changes: **Material** Steel S355 → Stainless 316, **Weight kg**
   7.9 → 8.3. Click **Open** on Rev A to show it is still there, read-only.
   **Say:** "Every revision is kept, with who started it and who signed it off,
   and you can see the difference between any two."
2. **Baselines** (sidebar) → **HX-200 design review**, saved before the demo
   started. It spans all five tables. *Compare with today* opens with one line per
   table, then the differences grouped by table. Under **Parts**: the 100
   imported parts under **Added since**, and under **Changed** the two drawing
   numbers fixed by paste and the weight changed in Act 2, each with the value
   then and now. Tables nobody touched say *no differences*.
   **Say:** "This is the whole product as the customer saw it at the review:
   parts, assemblies, requirements, tests and suppliers, and every change made
   since. That question takes days to answer from emailed spreadsheets."
3. Click **Records in the baseline**: the frozen lists, table by table, every
   record at the revision and values it had, even Drafts edited since.
   *Optional:* a single table can be baselined on its own from the **Save
   baseline** button on its **Table** tab, or just the rows a filter shows.

## Act 3b: Working alongside Windchill (3 min)

**Say:** "Windchill stays the master for parts and change notices. This app reads
from it, so engineers can work with that data next to their own, and it tells them
when Windchill moves underneath them."

1. **Parts**, tab **Table**. Scroll right to **Windchill part**: each row carries a
   **WC** chip with the Windchill number and name, plus its Windchill revision,
   state and latest change notice. The arrow opens the part in Windchill.
   **Say:** "One click from the row to the master record. Nobody retypes it."
2. **BRK-1012** (a Draft) has no Windchill part yet: double-click its empty
   **Windchill part** cell and type `BRK-1012`: the search is live against Windchill.
   Pick the hit. **Say:** "Paste or search a Windchill number; the app pulls
   in the fields you chose."
3. In the Windchill tab, click **BRK-1002** in the Parts list and click **New revision (with change
   notice)**. It moves to revision B.1, state In Work, change notice CN-24113.
4. Back in the app, sidebar under **Windchill**, click **Sync now**. In a second:
   *1 changed, 1 link flagged for review*. Click the status line to see what moved.
   **BRK-1002**'s chip now shows the amber suspect flag.
   **Say:** "Windchill changed the part. Every record here that depends on it is
   flagged, with what changed, before anyone builds on stale data."
5. Eye on **BRK-1002**: *Changed in Windchill: state Released → In Work, revision
   A.2 → B.1*. Sam's bell has the same message. Click **Clear** once reviewed.
   (A record with an open suspect link can't be submitted for approval.)
6. **Windchill Parts** (sidebar): the read-only copy, with its own dashboard
   (*Windchill parts by lifecycle state*). Its cells can't be edited here.
   **Say:** "The same charts, baselines and relationship map work on Windchill data,
   without changing how Windchill is run."

## Act 4: Security and control (6 min)

**Say:** "Every change is attributed, and nobody signs off their own work."

1. **Activity** (sidebar). Filter **User: Priya Shah**: her approvals and the
   comments. Clear it, filter **Action: Rejected**: Alex Chen sent VLV-4006 back
   with *"Weight doesn't match the drawing"*. Click **Export CSV**.
   **Say:** "One audit trail across every table, filterable, exportable for an
   auditor."
2. **Approval flows.** Switch **Acting as** to **Priya Shah, Engineering Manager**.
   **Approvals** (sidebar) → **Approval flows**. Parts use the default (one step,
   any approver); **Assemblies** go *Engineering review (Priya)* → *Quality
   sign-off (Alex)*; **Tests** need Alex. Click **Edit flow** on Assemblies to show
   the builder: steps in order, who approves each, *any one* or *all of them*.
   Cancel. **Say:** "Each team sets its own sign-off route, without a developer."
3. **The notification bell.** Switch to **Alex Chen, Quality Lead**. The bell
   (top right) shows 2: *BRK-1003 Rev B is waiting for your approval* and
   *ASM-109 is waiting for your approval, step 2 of 2*. The sidebar badge counts
   what is waiting on Alex.
4. **Review like a code diff.** Click the BRK-1003 notification. The review page
   shows exactly what Rev B changes against the released Rev A, red for the old
   value and green for the new: **Material** Steel S355 → Stainless 316,
   **Weight kg** 7.9 → 8.3. On the right, the flow: submitted by Jordan with his
   note, waiting on Alex or Priya. Type *Checked against REQ-011* and click
   **Approve and release**.
   **Say:** "The approver sees the change itself, not a spreadsheet to compare by
   eye."
5. **Two-step approval.** **Approvals** → **Review** on **ASM-109**: Priya has
   already approved *Engineering review* with her comment; Alex is on *Quality
   sign-off*. Click **Approve and release**. Switch to **Sam Lee**: his bell has
   *ASM-109 was approved and released*, plus *ASM-103 has a suspect link* from
   the BRK-1003 revision and the earlier rejection of VLV-4006.
6. **No self-approval.** As Sam, on **Approvals** the *Waiting on me* tab is
   empty and every review says who decides. Open any record you submitted: *You
   submitted this, so another approver must decide.* The server refuses it too,
   so a script can't get round the screen.
7. Close on `SECURITY.md` (from the hardening work): secrets out of the code,
   non-root containers, request limits. **Say:** "Sign-in is the next step; the
   identity on every action is already in place for it."

## Wrap-up (1 min)

**Say:** "One messy spreadsheet in, 100 clean linked records out in under a
minute, with every problem named. Data quality you can measure, releases nobody
can quietly change, and a record of who did what."

---

### If something goes wrong on stage

- **Numbers differ from the script:** the data isn't fresh. Run
  `docker compose down -v && docker compose up -d --build` and reload.
- **Windchill section missing or Sync now fails:** the stand-in isn't running. Check
  `docker compose ps windchill-mock` and that `.env` has the `WINDCHILL_*` lines from
  `.env.example`.
- **Import says the table has no column called …:** the file was edited; use the
  committed `demo/messy-parts-list.xlsx` (rebuild it with `python3 demo/make_messy.py`).
- **A table opens on charts, not rows:** that's its Dashboard; the **Table** tab
  next to the name has the grid. Links from Data quality and Activity open the grid.
- **Baseline shows no differences:** it was saved after the demo changes, or not
  at all. Save `HX-200 design review 2` now, make one change (Act 2 step 3) and compare.
- **Paste does nothing:** click a cell first (paste starts at the top-left cell
  of the selection) and make sure the cell isn't being edited.
- **The grid is missing columns or sorted oddly:** a saved view is open. Pick
  **Default view** from the views button above the grid.
- **Ctrl+Z does nothing:** click a grid cell first so the keys go to the grid,
  or use the Undo button above it. Undo only covers your own edits on this page
  since it was opened, and refuses a cell someone else has changed since.
