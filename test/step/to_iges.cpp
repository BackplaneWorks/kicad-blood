// A STEP file as IGES: to_iges IN.step OUT.igs MODE, where mode 1 writes solids and 0 trimmed faces
#include <STEPControl_Reader.hxx>
#include <IGESControl_Writer.hxx>
#include <IGESControl_Controller.hxx>
#include <string>
int main(int c,char**v){ STEPControl_Reader r; if(r.ReadFile(v[1])!=IFSelect_RetDone) return 2; r.TransferRoots(); TopoDS_Shape s=r.OneShape(); if(s.IsNull()) return 3;
 IGESControl_Controller::Init(); IGESControl_Writer w("MM",atoi(v[3])); if(!w.AddShape(s)) return 4; w.ComputeModel(); return w.Write(v[2])?0:5; }
