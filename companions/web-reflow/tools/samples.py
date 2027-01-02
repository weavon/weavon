"""Write the two original, deterministic one-page examples."""
from pathlib import Path
from textwrap import wrap
HERE=Path(__file__).resolve().parents[1]/"samples"

def page(name,draw):
    ops=[]
    def line(x,y,s,size=11,bold=False):
        safe=s.replace("\\","\\\\").replace("(","\\(").replace(")","\\)")
        ops.append(f"BT /F{int(bold)} {size} Tf {x} {y} Td ({safe}) Tj ET")
    def para(y,text):
        for i,s in enumerate(wrap(text,86)):
            line(52,y-16*i,s)
    draw(line,para,ops)
    stream="\n".join(ops)
    objects=["<< /Type /Catalog /Pages 2 0 R >>",
             "<< /Type /Pages /Count 1 /Kids [3 0 R] >>",
             "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F0 4 0 R /F1 5 0 R >> >> /Contents 6 0 R >>",
             "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
             "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>",
             f"<< /Length {len(stream)} >>\nstream\n{stream}\nendstream"]
    doc="%PDF-1.7\n"
    xref="xref\n0 7\n0000000000 65535 f \n"
    for i,obj in enumerate(objects,1):
        xref+=f"{len(doc):010d} 00000 n \n"
        doc+=f"{i} 0 obj\n{obj}\nendobj\n"
    doc+=xref+f"trailer\n<< /Size 7 /Root 1 0 R >>\nstartxref\n{len(doc)}\n%%EOF\n"
    (HERE/name).write_bytes(doc.encode("ascii"))

def ledger(line,para,ops):
    line(52,718,"Harbour ferry service agreement",22,True)
    line(52,678,"Schedule of fees",15,True)
    para(650,"West Quay will operate the morning ferry for the port authority for twelve weeks. Each fee covers a return crossing, including embarkation and landing.")
    for x in (52,238,340,440,554): ops.append(f"{x} 590 m {x} 440 l S")
    for i in range(6): ops.append(f"52 {590-i*30} m 554 {590-i*30} l S")
    for i,row in enumerate([("Service","Trips","Fare","Total"),("Weekday","120","85.00","10,200.00"),("Saturday","24","95.00","2,280.00"),("Sunday","12","110.00","1,320.00"),("Total","156","","13,800.00")]):
        for x,s in zip((62,248,350,450),row):
            if s: line(x,570-i*30,s,11,i==0)
    line(52,396,"Payment terms",15,True)
    para(366,"The operator will send an itemised invoice on the last day of each month. The port authority will pay approved charges within 21 days of receipt.")
    line(52,290,"Weather delays",15,True)
    para(260,"If a crossing is cancelled because of rough seas, both parties will agree a replacement date. The port authority pays only for completed trips.")
    line(52,159,"Signed for West Quay",11,True)
    line(52,134,"Mara Chen, Operations Director")
def resume(line,para,ops):
    line(52,725,"Robin Ellis",24,True)
    line(52,696,"Transport planner     Bristol, UK     robin@example.org")
    line(52,646,"Profile",15,True)
    para(617,"I design bus routes and walking connections for cities on the coast. My work combines passenger interviews with timetable data to identify journeys that take too long.")
    line(52,545,"Experience",15,True)
    line(52,515,"Route planner, West Quay Transit",12,True)
    para(491,"Redesigned the evening service with drivers and dispatchers. The revised timetable cut the wait at the ferry terminal by nine minutes without adding a bus.")
    line(52,418,"Research assistant, City Mobility Lab",12,True)
    para(393,"Interviewed 180 passengers and mapped the walking routes between the railway station and the waterfront. The city used the results to move two stops.")
    line(52,312,"Education",15,True)
    para(283,"MSc Transport Planning, University of Leeds")
    line(52,224,"Tools and languages",15,True)
    para(195,"QGIS, Python, SQL and timetable analysis. English and French.")
page("agreement.pdf",ledger)
page("resume.pdf",resume)
page("blank.pdf",lambda line,para,ops: ops.append("0.8 g 20 20 500 300 re f"))
