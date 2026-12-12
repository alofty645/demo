"""Build messy-parts-list.xlsx, the spreadsheet for the import demo.

120 parts for the HX-200 skid as a team might really keep them, with the
problems the import should catch:
  - 5 supplier typos ("Acme Ltd." for "Acme Ltd")     -> problems
  - 2 suppliers nobody has heard of ("Zenith Pumps")   -> problems
  - 6 missing required values (name or material)       -> problems
  - 3 weights out of range (over 500 kg or negative)   -> problems
  - 4 duplicate part numbers: 2 repeated in the file,
    2 already in the Parts table                       -> already exist
Everything else (100 rows) imports cleanly, including harmless mess the
import tidies up: numbers typed as text, stray spaces, lower-case names.

Run: python3 make_messy.py   (needs openpyxl)
"""
from openpyxl import Workbook
from openpyxl.styles import Font, PatternFill

SUPPLIERS = ["Acme Ltd", "Bolt Co", "Castec Foundry", "Dynaflex Seals", "Elm Precision",
             "Galvatek Coatings", "ACME", "bolt co"]
MATERIALS = ["Steel S355", "Stainless 316", "Aluminium 6082", "Bronze", "Nylon", "EPDM",
             "stainless 316", "Steel S355 "]
NOUNS = ["Bracket", "Spacer", "Bush", "Plate", "Cover", "Guard", "Shim", "Collar",
         "Clamp", "Housing", "Liner", "Sleeve"]
SIZES = ["10mm", "12mm", "16mm", "20mm", "25mm", "DN50", "DN80", "DN100"]

rows = []
for i in range(120):
    pn = f"HX-{6001 + i}"
    name = f"{NOUNS[i % len(NOUNS)]} {SIZES[(i * 5) % len(SIZES)]}"
    drawing = f"DWG-{6001 + i}"
    material = MATERIALS[(i * 3) % len(MATERIALS)]
    weight = round(((i * 13) % 97) / 4 + 0.5, 2)
    s1 = SUPPLIERS[i % len(SUPPLIERS)]
    suppliers = s1 if i % 3 else f"{s1}, {SUPPLIERS[(i + 2) % 6]}"
    notes = "" if i % 7 else "check finish"
    rows.append([pn, name, drawing, material, weight, suppliers, notes])

# Harmless mess the import handles
for i in (3, 17, 44, 88):
    rows[i][4] = str(rows[i][4])           # number typed as text
for i in (8, 52):
    rows[i][1] = f"  {rows[i][1]}  "       # stray spaces

# Supplier typos
for i, typo in zip((10, 23, 37, 61, 95), ("Acme Ltd.", "Bolt Co.", "Castec Foundary", "Dynaflex Seal", "Elm Precison")):
    rows[i][5] = typo
# Unknown suppliers
for i in (48, 77):
    rows[i][5] = "Zenith Pumps"
# Missing required values
for i in (5, 29, 66):
    rows[i][1] = None
for i in (14, 83, 110):
    rows[i][3] = None
# Out of range
rows[19][4] = 650
rows[57][4] = -2
rows[101][4] = 1200
# Duplicate part numbers: two repeat earlier rows, two already exist
rows[40][0] = rows[39][0]
rows[115][0] = rows[2][0]
rows[70][0] = "BRK-1002"
rows[106][0] = "PIP-5004"

wb = Workbook()
ws = wb.active
ws.title = "Parts list"
headers = ["Part Number", "Name", "Drawing No.", "Material", "Weight (kg)", "Approved Suppliers", "Notes"]
ws.append(headers)
for cell in ws[1]:
    cell.font = Font(bold=True)
    cell.fill = PatternFill("solid", fgColor="DDEBF7")
for r in rows:
    ws.append(r)
for col, width in zip("ABCDEFG", (14, 22, 14, 16, 12, 34, 16)):
    ws.column_dimensions[col].width = width
ws.freeze_panes = "A2"
wb.save("messy-parts-list.xlsx")
print("wrote messy-parts-list.xlsx")
