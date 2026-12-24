// Folds points with the fork's own header. Reads: bends thickness datum x y z, then per bend
// start x y, end x y (nm), angle radius neutral left fraction. Bends come in folding order.
#include <cstdio>
#include <cstdint>
#include "backplane_rigid_flex_geometry.h"
using namespace BACKPLANE_RIGID_FLEX;
int main()
{
    int n;
    double t, z;
    VECTOR3D p;
    while( scanf( "%d %lf %lf %lf %lf %lf", &n, &t, &z, &p.x, &p.y, &p.z ) == 6 )
    {
        std::vector<BEND_SPEC> v;
        for( int i = 0; i < n; i++ )
        {
            double a, b, c, d, angle, r, neutral, f;
            int    left;
            if( scanf( "%lf %lf %lf %lf %lf %lf %lf %d %lf", &a, &b, &c, &d, &angle, &r, &neutral, &left, &f ) != 9 )
                return 1;
            BEND_SPEC s;
            s.axis.origin = VECTOR2D( a * 1e-6, b * 1e-6 );
            s.axis.z = z;
            s.axis.direction = VECTOR2D( ( c - a ) * 1e-6, ( d - b ) * 1e-6 );
            s.innerRadius = r;
            s.neutralAxisOffset = neutral >= 0 ? neutral : std::numeric_limits<double>::quiet_NaN();
            s.angleRadians = angle * M_PI / 180.0;
            s.foldFraction = f;
            s.movingSide = left ? 1 : -1;
            v.push_back( s );
        }
        VECTOR3D q = transformPointSequence( v, t, p );
        printf( "%.17g %.17g %.17g\n", q.x, q.y, q.z );
    }
}
