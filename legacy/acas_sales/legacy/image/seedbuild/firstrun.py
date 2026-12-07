"""Seed build, step 1: ACAS first-run set-up for Sales + General + Stock, through the real screens.

`sales` on an empty data directory goes into System Set-Up (sys002): company, ledgers used (General,
Sales, Invoicing, Stock), User, OPS, G-L, S-L and Stock Data, then Start of Day. Then, still in
`sales`: two customers (sl010) and the invoicing fixed data (sl900: stock audit on, VAT account).
Then `general`: the chart of accounts the sales postings name (gl030).

GL accounts are nnnn-ss; gl030 refuses main accounts starting with the sales (1) or purchase (2)
range digit, and its digits are the hierarchy (n000 is a level-1 header, nn00 sits under n000),
so each account here is its own level-1 header.
Usage: firstrun.py DATA_DIR DATE(dd/mm/yyyy)
"""
import sys

from menus import back_to_menu, choose, leave, open_menu, start
from screen import CR, TAB

DATA, DATE = sys.argv[1], sys.argv[2]
DEBTORS, SALES, BANK, VAT = "300000", "400000", "500000", "600000"
CUSTOMERS = [("ACME01", "Acme Builders", "2 Mill Lane\\Leeds", "0010000"),
             ("BRIG02", "Bright Homes", "9 Park Road\\York", "0005000")]
ACCOUNTS = [("3000", "Debtors Control", "F"), ("4000", "Sales", "A"),
            ("5000", "Bank", "F"), ("6000", "VAT Output", "G")]


def step(s, needle, keys, done=None):
    s.wait(lambda s: s.shows(needle), needle)
    s.send(keys)
    if done:                                   # the "... Complete / OK to file" box
        s.wait(lambda s: s.shows(done), done)
        s.send(CR)


s = start("sales", DATA)
step(s, "Enter the Company Name", "Applewood Hardware Ltd" + CR)
step(s, "Please verify", CR)
step(s, "Using Order Entry", "".join(r + CR for r in "YNYYYN"))   # GL, PL, SL, Invoicing, Stock, O/E
step(s, "Please confirm", "Y" + CR)
step(s, "User Data", "1 High Street" + TAB * 4 + "AB1 2CD" + TAB + "UK" + TAB + "1" + TAB + "01/01/2026" + TAB
     + "31/12/2026" + TAB + "048" + TAB + "20.00" + TAB * 5 + "01" + CR, "User Data Complete")
step(s, "OPS  Data 1", TAB + "6" + CR)
step(s, "Cups Print Spooler name 1", "lp" + CR, "OPS Data 1 Complete")
step(s, "G-L  Data", TAB * 11 + "N" + CR, "G-L Data Complete")              # GL, not IRS
step(s, "S-L  Data 1", TAB * 10 + "00001" + TAB + "Y" + TAB + BANK + TAB + SALES + TAB + DEBTORS + CR,
     "S-L Data Complete")                                                  # batch 1, stock link Y
step(s, "S-L  Data 2", CR, "S-L Data 2 Complete")
step(s, "Audit Number", TAB * 3 + "1" + TAB + "1" + TAB + "M" + TAB + "Y" + TAB + "1" + TAB + "0" + TAB + "001" + CR,
     "Stock Data Complete")                                                # as the stock case's seed
step(s, "printed copy", "N" + CR)
step(s, "Enter todays date", DATE + CR)
back_to_menu(s, "sales")

choose(s, "B", "SL104 Do you wish to create them")
s.send("Y" + CR)
for code, name, address, limit in CUSTOMERS:
    s.at(7, 43, "customer maintenance menu")
    choose(s, "1", "Customer Record Creation")
    s.field(4, 17, code)
    s.at(6, 17, "customer name")
    s.send(name + TAB + address + TAB * 19 + limit + CR)                  # credit limit, 20 fields on
    s.wait(lambda s: s.shows("Escape Code [S]"), "escape code")
    s.send(CR)                                                             # S = save
    s.at(4, 17, "next customer")
    s.send(CR)
s.at(7, 43, "customer maintenance menu")
s.send("9")
back_to_menu(s, "sales")

choose(s, "T", "Invoicing Fixed Data")                                    # first use opens it directly
for row, col, value in [(5, 48, "00000001"), (7, 48, ""), (13, 48, ""), (14, 37, ""), (15, 37, "Y"),
                        (16, 48, ""), (17, 48, VAT), (19, 48, ""), (21, 48, "Y")]:
    s.field(row, col, value)                               # next invoice 1, stock audit Y, VAT account
s.at(5, 43, "invoicing menu")
s.send("9")
back_to_menu(s, "sales")
leave(s)

g = open_menu("general", DATA, DATE)
choose(g, "B", "Chart Of Account Utilities")
g.at(8, 43, "chart of accounts menu")
choose(g, "1" + CR, "Chart of Accounts Set-Up")
for row, (number, name, placement) in enumerate(ACCOUNTS, start=6):
    for col, value in [(2, number), (11, "00"), (24, name), (52, "0"), (61, placement), (70, "1")]:
        g.field(row, col, value, what=f"account {number} column {col}")
g.field(len(ACCOUNTS) + 6, 2, "0000")
g.at(8, 43, "chart of accounts menu")
g.send("9" + CR)
back_to_menu(g, "general")
leave(g)
print("first-run set-up done")
