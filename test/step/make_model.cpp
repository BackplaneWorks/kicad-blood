// Writes small test parts: make_model OUT.(step|igs) X Y Z [box|hole|fil] [IGES mode, 1 for solids]
#include <BRepPrimAPI_MakeBox.hxx>
#include <BRepPrimAPI_MakeCylinder.hxx>
#include <BRepAlgoAPI_Cut.hxx>
#include <BRepAlgoAPI_Fuse.hxx>
#include <BRepFilletAPI_MakeFillet.hxx>
#include <TopExp_Explorer.hxx>
#include <TopoDS.hxx>
#include <STEPControl_Writer.hxx>
#include <IGESControl_Writer.hxx>
#include <IGESControl_Controller.hxx>
#include <Interface_Static.hxx>
#include <string>
#include <iostream>
int main(int c,char**v){ std::string f=v[1]; double x=atof(v[2]),y=atof(v[3]),z=atof(v[4]); std::string k=c>5?v[5]:"box";
 TopoDS_Shape s=BRepPrimAPI_MakeBox(x,y,z).Shape();
 if(k!="box"){ s=BRepAlgoAPI_Cut(s,BRepPrimAPI_MakeCylinder(gp_Ax2(gp_Pnt(x/2,y/2,-1),gp_Dir(0,0,1)),std::min(x,y)/4,z+2).Shape()).Shape();}
 if(k=="fil"){ BRepFilletAPI_MakeFillet m(s); int n=0; for(TopExp_Explorer e(s,TopAbs_EDGE);e.More();e.Next()) if(n++<8) m.Add(0.1*std::min(x,std::min(y,z)),TopoDS::Edge(e.Current())); s=m.Shape(); }
 if(f.substr(f.size()-4)==".igs"){ IGESControl_Controller::Init(); int br=c>6?atoi(v[6]):0; IGESControl_Writer w("MM",br); w.AddShape(s); w.ComputeModel(); return !w.Write(v[1]); }
 STEPControl_Writer w; w.Transfer(s,STEPControl_AsIs); return w.Write(v[1])!=IFSelect_RetDone; }
