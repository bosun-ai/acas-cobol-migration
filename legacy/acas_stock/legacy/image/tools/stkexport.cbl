       >>source free
*> Seed exporter (case tooling, not ACAS source).
*> Run in an ACAS data directory. Writes the stock control data in the
*> documented seed layout (contract.md, "Seed data") into the directory
*> named by STKOUT: system.csv, items.csv, history.csv, suppliers.csv,
*> analysis-codes.csv and audit.csv. STKSEP overrides the field separator
*> (default ","). Uses ACAS's own record layouts and opens files read-only.
 identification division.
 program-id. stkexport.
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
     select Analysis-File assign "analysis.dat"
            access dynamic organization indexed status Fs-Reply
            record key PA-Code.
     select optional Stock-Audit assign "staudit.dat"
            access sequential status Fs-Reply.
     select System-File assign "system.dat"
            access dynamic organization relative relative key Rrn
            status Fs-Reply.
     select Out-File assign ws-Out-Path organization line sequential
            status Fs-Reply.
 data division.
 file section.
 copy "fdstock.cob".
 copy "fdpl.cob".
 copy "fdanal.cob".
 copy "fdaudit.cob".
 fd  System-File.
 copy "wssystem.cob".
 fd  Out-File.
 01  Out-Line                pic x(1024).
 working-storage section.
 01  Fs-Reply                pic xx.
 01  Rrn                     binary-long unsigned value 1.
 01  ws-Out-Dir              pic x(256).
 01  ws-Out-Path             pic x(300).
 01  ws-Sep                  pic x value ",".
 01  ws-Sep-Env              pic x(8).
 01  ws-Ptr                  pic 9(4).
 01  ws-Text                 pic x(64).
 01  ws-Len                  pic 99.
 01  ws-Int                  pic s9(12).
 01  ws-Int-Ed               pic -(12)9.
 01  ws-Money                pic s9(11)v9999.
 01  ws-Money2-Ed            pic -(11)9.99.
 01  ws-Money4-Ed            pic -(11)9.9999.
 01  ws-Bin                  binary-long.
 01  ws-Date8                pic 9(8).
 01  ws-Iso                  pic x(10).
 01  ws-M                    pic 99.
 01  ws-Run-Date-Bin         binary-long.
 procedure division.
     accept   ws-Out-Dir from environment "STKOUT"
     if       ws-Out-Dir = spaces
              display "STKOUT not set" upon syserr
              stop run returning 2
     end-if
     accept   ws-Sep-Env from environment "STKSEP"
     if       ws-Sep-Env = "TAB"
              move x"09" to ws-Sep
     else
      if      ws-Sep-Env not = spaces
              move ws-Sep-Env (1:1) to ws-Sep
      end-if
     end-if
     perform  export-system
     perform  export-items
     perform  export-suppliers
     perform  export-analysis
     perform  export-audit
     stop run.

 open-out.
     open     output Out-File
     if       Fs-Reply not = "00"
              display "cannot write " function trim (ws-Out-Path) upon syserr
              stop run returning 1
     end-if.

 new-line.
     move     spaces to Out-Line
     move     1 to ws-Ptr.

 add-sep.
     if       ws-Ptr > 1
              string ws-Sep delimited by size into Out-Line pointer ws-Ptr
     end-if.

 add-text.
     perform  add-sep
     if       ws-Text not = spaces
              string function trim (ws-Text trailing) delimited by size
                     into Out-Line pointer ws-Ptr
     end-if.

 add-int.
     perform  add-sep
     move     ws-Int to ws-Int-Ed
     string   function trim (ws-Int-Ed) delimited by size into Out-Line pointer ws-Ptr.

 add-money2.
     perform  add-sep
     move     ws-Money to ws-Money2-Ed
     string   function trim (ws-Money2-Ed) delimited by size into Out-Line pointer ws-Ptr.

 add-money4.
     perform  add-sep
     move     ws-Money to ws-Money4-Ed
     string   function trim (ws-Money4-Ed) delimited by size into Out-Line pointer ws-Ptr.

 to-iso.
     move     spaces to ws-Iso
     if       ws-Bin > zero
              move function date-of-integer (ws-Bin) to ws-Date8
              string ws-Date8 (1:4) "-" ws-Date8 (5:2) "-" ws-Date8 (7:2)
                     delimited by size into ws-Iso
     end-if.

 add-date.
     perform  to-iso
     move     ws-Iso to ws-Text
     perform  add-text.

 path.
     move     spaces to ws-Out-Path
     string   function trim (ws-Out-Dir) "/" function trim (ws-Text) delimited by size
              into ws-Out-Path.

 kv-line.
*>   key in Out-Line already, value in ws-Text
     perform  add-text
     write    Out-Line.

 export-system.
     open     input System-File
     move     1 to Rrn
     read     System-File
     if       Fs-Reply not = "00"
              display "system record read " Fs-Reply upon syserr
              stop run returning 1
     end-if
     close    System-File
     move     "system.csv" to ws-Text
     perform  path
     perform  open-out
     move     "key" to Out-Line
     move     4 to ws-Ptr
     move     "value" to ws-Text
     perform  kv-line
     perform  new-line
     string   "company_name" delimited by size into Out-Line pointer ws-Ptr
     move     Usera to ws-Text
     perform  kv-line
     perform  new-line
     string   "business_date" delimited by size into Out-Line pointer ws-Ptr
     move     Run-Date to ws-Bin
     perform  to-iso
     move     ws-Iso to ws-Text
     perform  kv-line
     perform  new-line
     string   "average_valuation" delimited by size into Out-Line pointer ws-Ptr
     if       Stock-Averaging move "Y" to ws-Text else move "N" to ws-Text end-if
     perform  kv-line
     perform  new-line
     string   "audit_used" delimited by size into Out-Line pointer ws-Ptr
     if       Stk-Audit-Used = 1 move "Y" to ws-Text else move "N" to ws-Text end-if
     perform  kv-line
     perform  new-line
     string   "current_period" delimited by size into Out-Line pointer ws-Ptr
     move     Stk-Period-Cur to ws-Text
     perform  kv-line
     perform  new-line
     string   "to_date_period" delimited by size into Out-Line pointer ws-Ptr
     move     Stk-Period-Dat to ws-Text
     perform  kv-line
     perform  new-line
     string   "audit_batch" delimited by size into Out-Line pointer ws-Ptr
     move     Stk-Audit-No to ws-Int
     move     ws-Int to ws-Int-Ed
     move     function trim (ws-Int-Ed) to ws-Text
     perform  kv-line
     perform  new-line
     string   "audit_reports_run" delimited by size into Out-Line pointer ws-Ptr
     if       Stk-Activity-Rep-Run = zero move "N" to ws-Text else move "Y" to ws-Text end-if
     perform  kv-line
     close    Out-File.

 export-items.
     move     "items.csv" to ws-Text
     perform  path
     perform  open-out
     move     "stock_number,abbrev,description,location,supplier_1,supplier_2,supplier_3,sales_code,purchase_code,services_only,quantity_held,reorder_point,reorder_quantity,on_order,back_ordered,sales_orders_outstanding,retail_price,average_cost,last_cost,stock_value,date_ordered,date_due,period_additions,period_deductions"
              to Out-Line
     inspect  Out-Line replacing all "," by ws-Sep
     write    Out-Line
     close    Out-File
     move     "history.csv" to ws-Text
     perform  path
     open     output Out-File
     move     "stock_number,month,additions,deductions" to Out-Line
     inspect  Out-Line replacing all "," by ws-Sep
     write    Out-Line
     close    Out-File
     open     input Stock-File
     if       Fs-Reply not = "00"
              display "stock file open " Fs-Reply upon syserr
              stop run returning 1
     end-if
     perform  until exit
              read Stock-File next record at end exit perform end-read
              move "items.csv" to ws-Text
              perform path
              open extend Out-File
              perform new-line
              move Stock-Key to ws-Text          perform add-text
              move Stock-Abrev-Key to ws-Text    perform add-text
              move Stock-Desc to ws-Text         perform add-text
              move Stock-Location to ws-Text     perform add-text
              move Stock-Supplier-P1 to ws-Text  perform add-text
              move Stock-Supplier-P2 to ws-Text  perform add-text
              move Stock-Supplier-P3 to ws-Text  perform add-text
              move Stock-SA-Group to ws-Text     perform add-text
              move Stock-PA-Group to ws-Text     perform add-text
              if   Stock-Services-Flag = "Y" move "Y" to ws-Text else move "N" to ws-Text end-if
              perform add-text
              move Stock-Held to ws-Int          perform add-int
              move Stock-ReOrder-Pnt to ws-Int   perform add-int
              move Stock-Std-ReOrder to ws-Int   perform add-int
              move Stock-On-Order to ws-Int      perform add-int
              move Stock-Back-Ordered to ws-Int  perform add-int
              move Stock-Pre-Sales to ws-Int     perform add-int
              move Stock-Retail to ws-Money      perform add-money2
              move Stock-Cost to ws-Money        perform add-money4
              move Stock-Last-Actual-Cost to ws-Money perform add-money2
              move Stock-Value to ws-Money       perform add-money2
              move Stock-Order-Date to ws-Bin    perform add-date
              move Stock-Order-Due to ws-Bin     perform add-date
              move Stock-Adds to ws-Int          perform add-int
              move Stock-Deducts to ws-Int       perform add-int
              write Out-Line
              close Out-File
              move "history.csv" to ws-Text
              perform path
              open extend Out-File
              perform varying ws-M from 1 by 1 until ws-M > 12
                   if  Stock-TD-Adds (ws-M) not = zero or Stock-TD-Deds (ws-M) not = zero
                       perform new-line
                       move Stock-Key to ws-Text perform add-text
                       move ws-M to ws-Int perform add-int
                       move Stock-TD-Adds (ws-M) to ws-Int perform add-int
                       move Stock-TD-Deds (ws-M) to ws-Int perform add-int
                       write Out-Line
                   end-if
              end-perform
              close Out-File
     end-perform
     close    Stock-File.

 export-suppliers.
     move     "suppliers.csv" to ws-Text
     perform  path
     perform  open-out
     move     "supplier_code,name" to Out-Line
     inspect  Out-Line replacing all "," by ws-Sep
     write    Out-Line
     open     input Purchase-File
     if       Fs-Reply = "00"
              perform until exit
                   read Purchase-File next record at end exit perform end-read
                   perform new-line
                   move Purch-Key to ws-Text  perform add-text
                   move Purch-Name to ws-Text perform add-text
                   write Out-Line
              end-perform
              close Purchase-File
     end-if
     close    Out-File.

 export-analysis.
     move     "analysis-codes.csv" to ws-Text
     perform  path
     perform  open-out
     move     "ledger,code,description" to Out-Line
     inspect  Out-Line replacing all "," by ws-Sep
     write    Out-Line
     open     input Analysis-File
     if       Fs-Reply = "00"
              perform until exit
                   read Analysis-File next record at end exit perform end-read
                   if   PA-System = "S" or "P"
                        perform new-line
                        move PA-System to ws-Text perform add-text
                        move PA-Group to ws-Text  perform add-text
                        move PA-Desc to ws-Text   perform add-text
                        write Out-Line
                   end-if
              end-perform
              close Analysis-File
     end-if
     close    Out-File.

 export-audit.
     move     "audit.csv" to ws-Text
     perform  path
     perform  open-out
     move     "batch,type,stock_number,description,date,quantity,unit_cost,value_change,reversal" to Out-Line
     inspect  Out-Line replacing all "," by ws-Sep
     write    Out-Line
     open     input Stock-Audit
     if       Fs-Reply = "00" or "05"
              perform until exit
                   read Stock-Audit at end exit perform end-read
                   perform new-line
                   move Audit-No to ws-Int perform add-int
                   evaluate true
                     when Add-Record   move "addition"  to ws-Text
                     when Del-Record   move "deduction" to ws-Text
                     when other        move Audit-Type  to ws-Text
                   end-evaluate
                   perform add-text
                   move Audit-Stock-Key to ws-Text perform add-text
                   move Audit-Desc to ws-Text      perform add-text
*>                 Audit-Process-Date is dd/mm/ccyy (UK form, as set up)
                   move spaces to ws-Text
                   if   Audit-Process-Date not = spaces
                        string Audit-Process-Date (7:4) "-" Audit-Process-Date (4:2) "-"
                               Audit-Process-Date (1:2) delimited by size into ws-Text
                   end-if
                   perform add-text
                   move Audit-Transaction-Qty to ws-Int    perform add-int
                   move Audit-Unit-Cost to ws-Money        perform add-money4
                   move Audit-Stock-Value-Change to ws-Money perform add-money2
                   if   Audit-Reverse-Transaction = 1 move "Y" to ws-Text else move "N" to ws-Text end-if
                   perform add-text
                   write Out-Line
              end-perform
              close Stock-Audit
     end-if
     close    Out-File.
