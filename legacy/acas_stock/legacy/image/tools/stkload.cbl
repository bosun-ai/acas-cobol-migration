       >>source free
*> Seed loader (case tooling, not ACAS source).
*> Run in an ACAS data directory that the first-run set-up (sys002) has
*> created. Reads the seed export layout (items.csv, history.csv,
*> suppliers.csv; see contract.md) from the directory named by STKSEED and
*> writes the ACAS stock file, the purchase ledger supplier file, and marks
*> the stock file as created in the system record, using ACAS's own record
*> layouts (fdstock.cob, fdpl.cob, wssystem.cob).
 identification division.
 program-id. stkload.
 environment division.
 input-output section.
 file-control.
     select Stock-File assign "stockctl.dat"
            access dynamic organization indexed status Fs-Reply
            record key Stock-Key
            alternate record key Stock-Abrev-Key
            alternate record key Stock-Desc with duplicates.
     select Purchase-File assign "purchled.dat"
            access dynamic organization indexed status Fs-Reply
            record key Purch-Key.
     select System-File assign "system.dat"
            access dynamic organization relative relative key Rrn
            status Fs-Reply.
     select Csv-File assign ws-Csv-Path organization line sequential
            status Fs-Reply.
 data division.
 file section.
 copy "fdstock.cob".
 copy "fdpl.cob".
 fd  System-File.
 copy "wssystem.cob".
 fd  Csv-File.
 01  Csv-Line                pic x(1024).
 working-storage section.
 01  Fs-Reply                pic xx.
 01  Rrn                     binary-long unsigned value 1.
 01  ws-Seed-Dir             pic x(256).
 01  ws-Csv-Path             pic x(300).
 01  ws-Count                pic 9(5) value zero.
 01  ws-Fields.
     03  ws-F                pic x(40) occurs 24.
 01  ws-I                    pic 99.
 01  ws-Date                 pic x(40).
 01  ws-Date-Num             pic 9(8).
 01  ws-Month                pic 99.
 01  ws-Bin                  binary-long.
 procedure division.
     accept   ws-Seed-Dir from environment "STKSEED"
     if       ws-Seed-Dir = spaces
              display "STKSEED not set" upon syserr
              stop run returning 2
     end-if
     perform  load-suppliers
     perform  load-items
     perform  load-history
     perform  mark-stock-file
     display  "stkload: " ws-Count " records"
     stop run.

 open-csv.
     open     input Csv-File
     if       Fs-Reply not = "00"
              display "cannot open " function trim (ws-Csv-Path) " " Fs-Reply upon syserr
              stop run returning 1
     end-if
     read     Csv-File at end continue end-read.      *> header line

 split-line.
     move     spaces to ws-Fields
     unstring Csv-Line delimited by ","
              into ws-F (1) ws-F (2) ws-F (3) ws-F (4) ws-F (5) ws-F (6)
                   ws-F (7) ws-F (8) ws-F (9) ws-F (10) ws-F (11) ws-F (12)
                   ws-F (13) ws-F (14) ws-F (15) ws-F (16) ws-F (17) ws-F (18)
                   ws-F (19) ws-F (20) ws-F (21) ws-F (22) ws-F (23) ws-F (24)
     end-unstring.

 load-suppliers.
     move     spaces to ws-Csv-Path
     string   function trim (ws-Seed-Dir) "/suppliers.csv" delimited by size into ws-Csv-Path
     perform  open-csv
     open     output Purchase-File
     perform  until exit
              read Csv-File at end exit perform end-read
              if   Csv-Line = spaces exit perform cycle end-if
              perform split-line
              initialize Purch-Record
              move ws-F (1) to Purch-Key
              move ws-F (2) to Purch-Name
              move 1 to Purch-Status
              write Purch-Record
              if   Fs-Reply not = "00"
                   display "supplier write " Fs-Reply " " ws-F (1) upon syserr
                   stop run returning 1
              end-if
     end-perform
     close    Purchase-File Csv-File.

 to-bin-date.
*>   ws-Date holds YYYY-MM-DD or nothing; ACAS keeps dates as day numbers.
     move     zero to ws-Bin
     if       ws-Date not = spaces
              move ws-Date (1:4) to ws-Date-Num (1:4)
              move ws-Date (6:2) to ws-Date-Num (5:2)
              move ws-Date (9:2) to ws-Date-Num (7:2)
              compute ws-Bin = function integer-of-date (ws-Date-Num)
     end-if.

 load-items.
     move     spaces to ws-Csv-Path
     string   function trim (ws-Seed-Dir) "/items.csv" delimited by size into ws-Csv-Path
     perform  open-csv
     open     output Stock-File
     perform  until exit
              read Csv-File at end exit perform end-read
              if   Csv-Line = spaces exit perform cycle end-if
              perform split-line
              initialize Stock-Record
              move ws-F (1)  to Stock-Key
              move ws-F (2)  to Stock-Abrev-Key
              move ws-F (3)  to Stock-Desc
              move ws-F (4)  to Stock-Location
              move ws-F (5)  to Stock-Supplier-P1
              move ws-F (6)  to Stock-Supplier-P2
              move ws-F (7)  to Stock-Supplier-P3
              if   ws-F (8) not = spaces
                   move "S" to Stock-SA-System
                   move ws-F (8) to Stock-SA-Group
              end-if
              if   ws-F (9) not = spaces
                   move "P" to Stock-PA-System
                   move ws-F (9) to Stock-PA-Group
              end-if
              move ws-F (10) to Stock-Services-Flag
              compute Stock-Held          = function numval (ws-F (11))
              compute Stock-ReOrder-Pnt   = function numval (ws-F (12))
              compute Stock-Std-ReOrder   = function numval (ws-F (13))
              compute Stock-On-Order      = function numval (ws-F (14))
              compute Stock-Back-Ordered  = function numval (ws-F (15))
              compute Stock-Pre-Sales     = function numval (ws-F (16))
              compute Stock-Retail        = function numval (ws-F (17))
              compute Stock-Cost          = function numval (ws-F (18))
              compute Stock-Last-Actual-Cost = function numval (ws-F (19))
              compute Stock-Value         = function numval (ws-F (20))
              move ws-F (21) to ws-Date
              perform to-bin-date
              move ws-Bin to Stock-Order-Date
              move ws-F (22) to ws-Date
              perform to-bin-date
              move ws-Bin to Stock-Order-Due
              compute Stock-Adds    = function numval (ws-F (23))
              compute Stock-Deducts = function numval (ws-F (24))
              write Stock-Record
              if   Fs-Reply not = "00"
                   display "stock write " Fs-Reply " " ws-F (1) upon syserr
                   stop run returning 1
              end-if
              add  1 to ws-Count
     end-perform
     close    Stock-File Csv-File.

 load-history.
     move     spaces to ws-Csv-Path
     string   function trim (ws-Seed-Dir) "/history.csv" delimited by size into ws-Csv-Path
     perform  open-csv
     open     i-o Stock-File
     perform  until exit
              read Csv-File at end exit perform end-read
              if   Csv-Line = spaces exit perform cycle end-if
              perform split-line
              move ws-F (1) to Stock-Key
              read Stock-File key Stock-Key
              if   Fs-Reply not = "00"
                   display "history for unknown item " ws-F (1) upon syserr
                   stop run returning 1
              end-if
              compute ws-Month = function numval (ws-F (2))
              compute Stock-TD-Adds (ws-Month) = function numval (ws-F (3))
              compute Stock-TD-Deds (ws-Month) = function numval (ws-F (4))
              rewrite Stock-Record
     end-perform
     close    Stock-File Csv-File.

 mark-stock-file.
     open     i-o System-File
     move     1 to Rrn
     read     System-File
     if       Fs-Reply not = "00"
              display "system record read " Fs-Reply upon syserr
              stop run returning 1
     end-if
     move     1 to File-Status (11)
     rewrite  System-Record
     close    System-File.
