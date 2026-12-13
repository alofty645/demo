# Executive demo script (20 minutes)

The story: **engineering data lives in spreadsheets today. Here it lives in linked
tables that check themselves, sit next to Windchill, record who changed what, and
cannot be changed behind the approver's back.** One act per executive theme.

| Act | Theme | Minutes |
|-----|-------|---------|
| 1 | Time saved and data quality | 7 |
| 2 | A flexible extension of Windchill | 3 |
| 3 | Reliability | 3 |
| 4 | Configuration control | 2 |
| 5 | Security and control | 4 |
| Close | The programme view | 1 |

Rehearsed end to end on fresh demo data on 2026-12-12; the numbers below are what
that run showed.

## Before the demo (10 minutes, not on stage)

1. Start from clean demo data (your `.env` needs `SEED_DEMO=true`, as in `.env.example`):
   `docker compose down -v && docker compose up -d --build`,
   then open <http://localhost:3000>. The app lands on **My work** (Sam's records via the
   Mechanical design group). Click **Data quality** in the sidebar before you start.
2. Have `demo/messy-parts-list.xlsx` and a small Excel sheet holding `DWG-1300` and
   `DWG-1301` in one column ready.
3. Open a second browser tab on the app (for Act 3) and a third on the stand-in
   Windchill at <http://localhost:8090/Windchill/app/> (for Act 2).
4. Top right should read **Acting as: Sam Lee, Design Engineer**.
5. Save the baseline Act 4 compares against: **Baselines** → **Save a baseline** →
   **All tables (whole product)**, name `HX-200 design review`, *Why:* `Product as
   reviewed with the customer`, **Save baseline of 168 records** (113 of the
   product's own plus the 55 Windchill parts, so it also records which Windchill
   revision each part was at).

The demo data is one product, the HX-200 pump skid: 8 Suppliers, 60 Parts,
10 Assemblies, 15 Requirements and 20 Tests, linked to each other, in a mix of
Draft, In Review and Released, with a week of activity from four people, plus the
55 Windchill parts they refer to.

---

## Act 1: Time saved and data quality (7 min)

**Say:** "Every team here keeps a parts list in Excel. Nobody can tell you how
good that data is. This page can."

0. *(Optional, 30 s)* **My work.** "This is what an engineer sees each morning: what waits on
   them, the suspect links and rule problems on records they own, through their team's group."
1. **Data quality.** Point at the big number (95.8% clean overall) and the Parts
   card (88.3%, *Needs a tidy-up*).
   **Say:** "This is checked live against the rules each team set on its own
   columns: required values, no duplicate drawing numbers, weights between 0 and
   500 kg, drawing numbers in the DWG-1234 format."
2. On the Parts card click **Wrong format**: the grid opens on just the 2 bad
   drawing numbers (`dwg 77`, `TBC`). **Say:** "One click from the number to the
   exact rows."
3. Back to **Data quality**, click **Duplicates** on Parts: BRK-1005 and FST-2009
   both say `DWG-1211`. Click the **Drawing No.** cell of the first row, copy the
   two cells from your Excel sheet and press Ctrl/Cmd+V. Both rows save at once
   (*Pasted 2 cells into 2 rows*) and the banner says *All fixed*.
   **Say:** "Paste from Excel works, but bad data can't come in with it: a value in
   the wrong format is refused, cell by cell." (Even Ctrl+Z won't bring the
   duplicate back: *Can't undo: it would break the column rules*.)
4. **It still feels like Excel (1 min).** Click **Show all records**.
   - Drag down the **Weight kg** column: the strip under the grid shows count, sum,
     average, min and max.
   - **Formatting → Add rule**: *Weight kg* · *is more than* · `20` · red. **Save
     rules**: heavy parts turn red for everyone who opens Parts.
   - **Export → Excel (.xlsx)**: the file keeps the colours and filters.
   **Say:** "Selection totals, fill handle, undo, formatting, Excel out. What
   changes is that it's one shared, checked copy instead of thirty."
   (Delete the rule afterwards: **Formatting**, bin icon, **Save rules**.)
5. **Import the old spreadsheet.** Click **Import** and choose
   `messy-parts-list.xlsx`. Every column is matched by name, **Part Number** is the
   record ID, **Notes** is ignored. Click **Check rows**:
   **100 ready · 16 problems · 4 already exist.** Scroll: supplier typos
   (`No Suppliers called 'Acme Ltd.'`), an unknown supplier (`Zenith Pumps`),
   missing names, weights over 500 kg, repeated part numbers.
   **Say:** "This is the same 120-row list a team keeps today. Twenty rows were
   wrong and nobody knew. Nothing is saved yet; this was a dry run."
   Click **Download problem rows** (a CSV to hand back to the team), then
   **Import 100 records**.
6. Click **View in Activity** on the toast: 100 *Imported* entries, filtered to
   this one import, each stamped with Sam Lee and the time.
7. **Parts → Dashboard.** **Parts progress over time** jumps today by the 100
   imported parts; **Parts by material** already includes them. Click a bar: the
   **Table** tab opens on just those parts.
   **Say:** "Nobody built a report for this. Every table opens on its own
   dashboard, counted live from the records."

## Act 2: A flexible extension of Windchill (3 min)

**Say:** "Windchill stays the master for parts and change notices. This app reads
from it, so engineers can work with that data next to their own, and it tells them
when Windchill moves underneath them."

1. **Parts → Table**, scroll right to **Windchill part**: each row carries a **WC**
   chip with the Windchill number and name, plus its Windchill revision and state.
   The arrow opens the part in Windchill.
2. **BRK-1012** has no Windchill part yet: double-click its empty **Windchill part**
   cell, type `BRK-1012` (the search is live against Windchill) and press Enter.
   **Say:** "Search or paste a Windchill number; nobody retypes it."
3. In the Windchill tab, click **BRK-1002**, then **New revision (with change
   notice)**: it moves to B.1, In Work, change notice CN-24113.
4. Back in the app, sidebar **Sync now**: *Windchill sync: 1 changed, 1 link flagged
   for review*. BRK-1002's chip turns amber; open it (eye icon): *Changed in
   Windchill: state Released → In Work, revision A.2 → B.1*.
   **Say:** "Every record that depends on that part is flagged, with what changed,
   before anyone builds on stale data. A flagged record can't go for approval
   until someone clears it."

## Act 3: Reliability (3 min)

**Say:** "Spreadsheets get overwritten. Released data here can't be."

1. **Parts → Table**: **BRK-1002** has a lock and a green Rev badge. Double-click a
   cell: nothing. Hover the lock: *Released records can't be edited. Create a new
   revision to change it.*
2. **Relationship map** (sidebar), **Whole product**, then the **suspect links** card
   on the right: the skid fades back and only the records that need a look stay lit:
   ASM-103 (its part BRK-1003 was revised after it was linked) and BRK-1002 (flagged
   by the Windchill sync). Double-click ASM-103 to open it.
   **Say:** "This is the whole product on one screen. In spreadsheets nobody can
   draw this picture, so nobody knows what a change touches."
3. **Two people at once.** In tabs 1 and 2 open **BRK-1006** (eye icon). In tab 1
   change **Weight kg** to 20 and click **Save Changes**. In tab 2 change it to 21
   and save: *Sam Lee changed this just now. Reload to see their changes.*
   Nothing is silently overwritten.
4. **Say:** "Behind this: every change to the software runs over 120 automated
   tests before it can ship, and backups are taken nightly with a restore that has
   been practised, not just configured." (Have the README's green CI badge and
   `docs/restore-drill.md` open if asked.)

## Act 4: Configuration control (2 min)

**Say:** "A spreadsheet can't tell you what it looked like last month. This can,
for the whole product."

1. **Baselines** → **HX-200 design review** → **Compare with today**. One line per
   table, then the differences: under **Parts**, the 100 imported parts as *Added
   since*, and as *Changed* the two drawing numbers fixed by paste, the weight from
   Act 3 and the Windchill link added to BRK-1012, each with the value then and
   now. Tables nobody touched say *no differences*.
   **Say:** "This is the product as the customer saw it at the review, and every
   change since. That question takes days to answer from emailed spreadsheets."

## Act 5: Security and control (4 min)

**Say:** "Every change is attributed, and nobody signs off their own work."

1. **Activity.** Filter **Action: Rejected**: Alex Chen sent VLV-4006 back with
   *"Weight doesn't match the drawing"*. Click **Export CSV**.
   **Say:** "One audit trail across every table, filterable, exportable for an
   auditor."
2. **Approvals → Approval flows**: Parts need any one approver; **Assemblies** go
   *Engineering review (Priya)* → *Quality sign-off (Alex)*. **Say:** "Each team
   sets its own sign-off route, without a developer."
3. Switch **Acting as** to **Alex Chen, Quality Lead**. The bell shows 2. Click
   *BRK-1003 Rev B is waiting for your approval*. The review page shows exactly
   what Rev B changes against the released Rev A: **Material** Steel S355 →
   Stainless 316, **Weight kg** 7.9 → 8.3, and Jordan Taylor's note. Type
   *Checked against REQ-011*, click **Approve and release**.
   **Say:** "The approver sees the change itself, not a spreadsheet to compare by
   eye."
4. Switch back to **Sam Lee**, open **Approvals**: nothing is waiting on Sam, and
   any record Sam submitted says *You submitted this, so another approver must
   decide.* **Say:** "The server refuses it too, so a script can't get round the
   screen. Sign-in with Microsoft accounts is built and waiting for IT to switch
   on; the identity on every action is already in place."

## Close: the programme view (1 min)

1. **Dashboards → HX-200 programme overview**: parts, tests and requirements from
   three tables on one page, test results in pass/fail colours.
   Click **Save as PDF**. **Say:** "This is the page that replaces the weekly
   status spreadsheet: always current, never copied."
2. **Say:** "One messy spreadsheet in, 100 clean linked records out in under a
   minute, with every problem named. Windchill stays the master, and we see the
   moment it moves. Data quality you can measure, releases nobody can quietly
   change, and a record of who did what."

---

### If they ask (not in the 20 minutes)

- **Revision history:** eye on **BRK-1003** → **Revisions**: who started and who
  signed off each revision, and the compare between them.
- **Two-step approval:** as Alex, **Approvals** → **ASM-109**: Priya already approved
  *Engineering review*; approving *Quality sign-off* releases it and Sam's bell says so.
- **More Excel:** fill handle (drag the small square on a cell), **Group by**
  Material with subtotals, **Find** (`bracket`: replaces only Drafts, locked rows
  left alone), saved personal **views**, a rollup column (**Assemblies → Add Column
  → From linked records**, *Sum* of *Weight kg*).
- **Where used:** **Suppliers → Table**, eye on **ACME**: *Used by N Parts*.
- **Attachments:** **Tests → Table**, eye on **TST-001** → **Files**: the test report
  PDF and rig data CSV preview in place. **ACME**, **BOLTCO** and **CASTEC** in Suppliers
  carry their ISO 9001 certificate. On a Draft (e.g. **TST-012**, the failed test), drop
  a PDF or photo onto **Files**; the upload shows in **Activity** as *Attached file*. Try renaming a text file to `.pdf`: it's
  refused, because the app checks what's inside. Released revisions keep their files fixed;
  **New revision** carries them over. Files are in the nightly backup with everything else.
- **What does this change touch?** Sidebar **Impact**, pick change notice
  **CN-24009** (VLV-4005 Check valve DN80): 8 records, one column per link away,
  the valve's part, its assembly, 2 requirements and 4 tests, 3 of them Released.
  Click a test to see why it's affected (the chain of links back to the valve);
  **CSV** downloads the list. After Act 2, **Impact** next to BRK-1002 in the sync
  details does the same for the part Windchill just revised, and every record's
  panel has an **Impact** button beside **Map**.
  **Say:** "Before anyone signs a change notice, they see every test and
  requirement it reaches, not just the parts on it."
- **Build a chart live:** **Add chart** on any Dashboard tab; the preview updates
  as you pick.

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
  at all. Save `HX-200 design review 2` now, make one change (Act 3 step 3) and compare.
- **Paste does nothing:** click a cell first (paste starts at the top-left cell
  of the selection) and make sure the cell isn't being edited.
- **The grid is missing columns or sorted oddly:** a saved view is open. Pick
  **Default view** from the views button above the grid.
- **The Windchill part column isn't on screen:** scroll the grid right, or click a
  cell in the row and press the right arrow until it shows.
