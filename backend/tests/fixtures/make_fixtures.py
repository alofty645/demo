"""Regenerate the .xlsx fixtures for import_tests.rs: python3 make_fixtures.py"""
import datetime
import re
import shutil
import zipfile

from openpyxl import Workbook


def save(wb, name):
    wb.save(name)


# simple.xlsx: a clean parts list
wb = Workbook()
ws = wb.active
ws.append(["Part Number", "Name", "Weight kg"])
ws.append(["P-100", "Bolt", 0.5])
ws.append(["P-101", "Nut", 0.1])
ws.append(["P-102", "Washer", 0.05])
save(wb, "simple.xlsx")

# values.xlsx: numbers stored as text, a formula, a date, a boolean
wb = Workbook()
ws = wb.active
ws.append(["Code", "Qty", "Total", "Made", "Active"])
ws.append(["A-1", "42", "=B2*2", datetime.date(2026, 3, 14), True])
ws["B2"].data_type = "s"
save(wb, "values.xlsx")
# openpyxl writes formulas without a cached value; add one as Excel would
tmp = "values.tmp.xlsx"
with zipfile.ZipFile("values.xlsx") as zin, zipfile.ZipFile(tmp, "w", zipfile.ZIP_DEFLATED) as zout:
    for item in zin.infolist():
        data = zin.read(item.filename)
        if item.filename == "xl/worksheets/sheet1.xml":
            xml = data.decode()
            xml = re.sub(r'<c r="C2"([^>]*)><f>B2\*2</f><v\s*/?>(</v>)?', r'<c r="C2"\1><f>B2*2</f><v>84</v>', xml)
            xml = xml.replace("<f>B2*2</f></c>", "<f>B2*2</f><v>84</v></c>")
            data = xml.encode()
        zout.writestr(item, data)
shutil.move(tmp, "values.xlsx")

# blanks.xlsx: a blank-named column, blank rows in the middle and at the end
wb = Workbook()
ws = wb.active
ws.append(["Code", None, "Name"])
ws.append(["B-1", "junk", "First"])
ws.append([None, None, None])
ws.append(["B-2", None, "Second"])
ws.append([None, None, None])
ws.append([None, None, None])
ws["A8"] = "   "
save(wb, "blanks.xlsx")

# dup_headers.xlsx
wb = Workbook()
ws = wb.active
ws.append(["Name", "Weight", "name"])
ws.append(["x", 1, "y"])
save(wb, "dup_headers.xlsx")

# far_cell.xlsx: one value in the sheet's last cell, so the used range claims
# 16,384 x 1,048,576 cells (the parser must refuse it without allocating that)
wb = Workbook()
ws = wb.active
ws.append(["ID", "Name"])
ws.append(["P-1", "Pump"])
ws["XFD1048576"] = "far"
save(wb, "far_cell.xlsx")

# far_row.xlsx: data in row 2 and the sheet's last row, nothing between
wb = Workbook()
ws = wb.active
ws.append(["ID", "Name"])
ws.append(["P-1", "Pump"])
ws["A1048576"] = "P-2"
ws["B1048576"] = "Valve"
save(wb, "far_row.xlsx")
